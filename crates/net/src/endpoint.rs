use std::{
    io,
    net::{Ipv4Addr, Ipv6Addr},
    time::Duration,
};

use iroh::{
    Endpoint, RelayMode,
    endpoint::{BindOpts, Connection, QuicTransportConfig, presets},
};

use lancenter_update::Version;

use crate::{invite::Invite, protocol::game_alpn, update::UPDATE_ALPN};

/// Bevorzugter UDP-Port des Hosts. Er ist fest, damit sich bei Bedarf eine
/// Portfreigabe im Router einrichten lässt.
pub const HOST_PORT: u16 = 47800;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum NetworkMode {
    /// Direkte Verbindung; öffentliche Relays helfen beim Hole Punching und
    /// springen ein, wenn es keinen direkten Weg gibt.
    #[default]
    Automatic,
    /// Kein Kontakt zu fremden Servern. Außerhalb des LANs muss der Host dafür
    /// über IPv6, `UPnP` oder eine Portfreigabe erreichbar sein.
    DirectOnly,
}

/// Zugang für den Host. Ist der feste Port belegt, wird ein freier benutzt.
pub(crate) async fn bind_host(mode: NetworkMode, version: Version) -> io::Result<Endpoint> {
    match bind(mode, Role::Host { version, port: HOST_PORT }).await {
        Ok(endpoint) => Ok(endpoint),
        Err(error) => {
            tracing::info!(%error, "Port {HOST_PORT} ist nicht verfügbar, nehme einen freien");
            bind(mode, Role::Host { version, port: 0 }).await
        }
    }
}

pub(crate) async fn bind_client(mode: NetworkMode) -> io::Result<Endpoint> {
    bind(mode, Role::Client).await
}

/// Verbindet sich mit dem Host. Scheitert ein Versuch sofort, etwa durch einen
/// Netzwechsel, folgen innerhalb der Frist weitere.
pub(crate) async fn connect(
    endpoint: &Endpoint,
    invite: &Invite,
    alpn: &[u8],
) -> Option<Connection> {
    const TIMEOUT: Duration = Duration::from_secs(20);
    const ATTEMPTS: u32 = 4;
    const PAUSE: Duration = Duration::from_millis(400);

    let attempts = async {
        for attempt in 1..=ATTEMPTS {
            match endpoint.connect(invite.host.clone(), alpn).await {
                Ok(connection) => return Some(connection),
                Err(error) => tracing::info!(%error, attempt, "Verbindungsaufbau fehlgeschlagen"),
            }
            tokio::time::sleep(PAUSE).await;
        }
        None
    };
    tokio::time::timeout(TIMEOUT, attempts).await.ok().flatten()
}

enum Role {
    Host { version: Version, port: u16 },
    Client,
}

/// Jeder Zugang erhält einen neuen, zufälligen Schlüssel. Einladungen verlieren
/// dadurch mit dem Ende der Runde ihre Gültigkeit.
async fn bind(mode: NetworkMode, role: Role) -> io::Result<Endpoint> {
    // Mitspieler öffnen genau einen Stream, der Host keinen.
    let incoming_streams = match role {
        Role::Host { .. } => 1u32,
        Role::Client => 0,
    };
    let transport = QuicTransportConfig::builder()
        .max_concurrent_bidi_streams(incoming_streams.into())
        .max_concurrent_uni_streams(0u32.into())
        .build();

    // `Minimal` statt `N0`: Adressen werden nirgends veröffentlicht, sie stehen
    // nur in der Einladung.
    let mut builder =
        Endpoint::builder(presets::Minimal).transport_config(transport).relay_mode(match mode {
            NetworkMode::Automatic => RelayMode::Default,
            NetworkMode::DirectOnly => RelayMode::Disabled,
        });

    if let Role::Host { version, port } = role {
        builder = builder
            .alpns(vec![game_alpn(version), UPDATE_ALPN.to_vec()])
            .bind_addr((Ipv4Addr::UNSPECIFIED, port))
            .map_err(io::Error::other)?
            .bind_addr_with_opts(
                (Ipv6Addr::UNSPECIFIED, port),
                BindOpts::default().set_is_required(false),
            )
            .map_err(io::Error::other)?;
    }
    builder.bind().await.map_err(io::Error::other)
}
