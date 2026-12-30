//! Netzwerkzugang dieses Geräts: Port, Relays und Verbindungsaufbau.

use std::{
    io,
    net::{IpAddr, Ipv4Addr, Ipv6Addr, SocketAddr, UdpSocket},
    sync::Arc,
    time::Duration,
};

use iroh::{
    Endpoint, EndpointAddr, RelayMode, SecretKey,
    endpoint::{
        Accepting, BindOpts, ConnectError, ConnectOptions, Connection, ConnectionError, Incoming,
        IncomingAddr, QuicTransportConfig, QuicTransportConfigBuilder, presets,
    },
};
use lancenter_update::Version;
use noq_proto::congestion::Bbr3Config;

use crate::{
    contact::is_public, files::files_alpn, protocol::game_alpn, recipient::recipient_alpn,
    unlock::UNLOCK_ALPN, update::UPDATE_ALPN,
};

/// Bevorzugter UDP-Port. Er ist fest, damit sich bei Bedarf eine Portfreigabe im
/// Router einrichten lässt.
pub const PORT: u16 = 47800;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum NetworkMode {
    /// Direkte Verbindung; öffentliche Relays helfen beim Hole Punching und
    /// springen ein, wenn es keinen direkten Weg gibt.
    #[default]
    Automatic,
    /// Kein Kontakt zu fremden Servern. Außerhalb des LANs muss eines der beiden
    /// Mitglieder über IPv6, `UPnP` oder eine Portfreigabe erreichbar sein.
    DirectOnly,
}

/// Öffnet den Netzwerkzugang. Am besten auf dem zuletzt benutzten Port, denn den
/// haben die anderen Mitglieder gespeichert. Ist auch der feste Port belegt, wird
/// ein freier benutzt.
pub(crate) async fn bind(
    mode: NetworkMode,
    version: Version,
    key: &SecretKey,
    last_port: Option<u16>,
) -> io::Result<Endpoint> {
    for port in last_port.into_iter().chain([PORT]) {
        match bind_port(mode, version, key, port).await {
            Ok(endpoint) => return Ok(endpoint),
            Err(error) => tracing::info!(%error, port, "Port ist nicht verfügbar"),
        }
    }
    bind_port(mode, version, key, 0).await
}

/// Lokaler UDP-Port für IPv4.
pub(crate) fn local_port(endpoint: &Endpoint) -> u16 {
    endpoint.bound_sockets().iter().find(|a| a.is_ipv4()).map_or(0, SocketAddr::port)
}

async fn bind_port(
    mode: NetworkMode,
    version: Version,
    key: &SecretKey,
    port: u16,
) -> io::Result<Endpoint> {
    // `Minimal` statt `N0`: Adressen werden nirgends veröffentlicht, sie stehen
    // nur in Einladungen und bei den Mitgliedern.
    Endpoint::builder(presets::Minimal)
        .secret_key(key.clone())
        .transport_config(transport().build())
        .relay_mode(match mode {
            NetworkMode::Automatic => RelayMode::Default,
            NetworkMode::DirectOnly => RelayMode::Disabled,
        })
        // Die Reihenfolge zählt: Nur wer eine andere Version hat, landet beim
        // Update-Kanal.
        .alpns(vec![
            game_alpn(version),
            UPDATE_ALPN.to_vec(),
            files_alpn(version),
            UNLOCK_ALPN.to_vec(),
        ])
        .bind_addr((Ipv4Addr::UNSPECIFIED, port))
        .map_err(io::Error::other)?
        .bind_addr_with_opts(
            (Ipv6Addr::UNSPECIFIED, port),
            BindOpts::default().set_is_required(false),
        )
        .map_err(io::Error::other)?
        .bind()
        .await
        .map_err(io::Error::other)
}

/// Wer eine Verbindung aufbaut, öffnet darin genau einen Stream.
fn transport() -> QuicTransportConfigBuilder {
    QuicTransportConfig::builder()
        .max_concurrent_bidi_streams(1u32.into())
        .max_concurrent_uni_streams(0u32.into())
}

/// Nimmt eine Verbindung an, über die Dateien hinausgehen.
///
/// Das übliche Verfahren (Cubic) hält jedes verlorene Paket für ein Zeichen von Überlast und
/// kommt im Mobilfunk deshalb kaum voran: Bei 2 % Verlust lädt BBR etwa siebenmal so schnell. Im
/// lokalen Netz geht dagegen kaum etwas verloren, und BBR bleibt dort unter 200 MB/s.
pub(crate) fn accept_transfer(
    endpoint: &Endpoint,
    incoming: Incoming,
    alpn: &[u8],
) -> Result<Accepting, ConnectionError> {
    if matches!(incoming.remote_addr(), IncomingAddr::Ip(addr) if !is_public(addr.ip())) {
        return incoming.accept();
    }
    let transport =
        transport().congestion_controller_factory(Arc::new(Bbr3Config::default())).build();
    let config = endpoint
        .create_server_config_builder(vec![alpn.to_vec()])
        .set_transport_config(transport)
        .build();
    incoming.accept_with(Arc::new(config))
}

/// Verbindet sich, um Dateien zu laden. Wird nebenher gespielt (`gentle`), ist immer nur wenig
/// zugleich unterwegs, denn auf einer langsamen Leitung müssten die Pakete des Spiels dahinter
/// warten.
pub(crate) async fn connect_transfer(
    endpoint: &Endpoint,
    addr: &EndpointAddr,
    alpn: &[u8],
    gentle: bool,
) -> Option<Connection> {
    const GENTLE_WINDOW: u32 = 64 * 1024;
    let mut transport = transport();
    if gentle {
        transport = transport.stream_receive_window(GENTLE_WINDOW.into());
    }
    connect_with(endpoint, addr, &[alpn], transport.build()).await
}

/// Verbindet sich mit einem Mitglied. Scheitert ein Versuch sofort, etwa durch
/// einen Netzwechsel, folgen innerhalb der Frist weitere. Welches der angebotenen
/// Protokolle gilt, entscheidet die Gegenseite.
pub(crate) async fn connect(
    endpoint: &Endpoint,
    addr: &EndpointAddr,
    alpns: &[&[u8]],
) -> Option<Connection> {
    connect_with(endpoint, addr, alpns, transport().build()).await
}

async fn connect_with(
    endpoint: &Endpoint,
    addr: &EndpointAddr,
    alpns: &[&[u8]],
    transport: QuicTransportConfig,
) -> Option<Connection> {
    const TIMEOUT: Duration = Duration::from_secs(20);
    const ATTEMPTS: u32 = 4;
    const PAUSE: Duration = Duration::from_millis(400);

    let (first, others) = alpns.split_first()?;
    let attempt = async || -> Result<Connection, ConnectError> {
        let options = ConnectOptions::new().with_additional_alpns(
            others.iter().map(|alpn| alpn.to_vec()).chain([recipient_alpn(addr.id)]).collect(),
        );
        let options = options.with_transport_config(transport.clone());
        Ok(endpoint.connect_with_opts(addr.clone(), first, options).await?.await?)
    };
    let attempts = async {
        for number in 1..=ATTEMPTS {
            if number > 1 {
                tokio::time::sleep(PAUSE).await;
            }
            match attempt().await {
                Ok(connection) => return Some(connection),
                Err(error) => {
                    tracing::info!(%error, number, "Verbindungsaufbau fehlgeschlagen");
                }
            }
        }
        None
    };
    tokio::time::timeout(TIMEOUT, attempts).await.ok().flatten()
}

/// Eigene Adresse in Richtung Internet, also die des eigentlichen Netzwerks und
/// nicht die von virtuellen Netzen wie Docker. Es wird dabei nichts gesendet:
/// `connect` legt bei UDP nur den Weg fest.
pub(crate) fn primary_address() -> Option<IpAddr> {
    let socket = UdpSocket::bind((Ipv4Addr::UNSPECIFIED, 0)).ok()?;
    // 192.0.2.1 ist für Dokumentation reserviert und nie erreichbar.
    socket.connect((Ipv4Addr::new(192, 0, 2, 1), 9)).ok()?;
    Some(socket.local_addr().ok()?.ip())
}
