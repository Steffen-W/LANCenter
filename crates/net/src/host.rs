use std::{
    net::{IpAddr, Ipv4Addr, UdpSocket},
    sync::Arc,
    time::Duration,
};

use bytes::Bytes;
use iroh::{
    Endpoint, Watcher,
    endpoint::{Connection, Incoming, IncomingAddr, RecvStream, SendStream},
};
use lancenter_core::{InputPacket, Snapshot};
use lancenter_update::{Release, Version};
use tokio::sync::{OwnedSemaphorePermit, Semaphore};
use tokio_util::{sync::CancellationToken, task::TaskTracker};

use crate::{
    NetworkMode, PlayerName,
    endpoint::bind_host,
    game::{self, GameHandle, Seat},
    invite::{Invite, Secret, is_public},
    lan,
    protocol::{CloseCode, HANDSHAKE_TIMEOUT, Hello, RejectReason, Reply, read_frame, write_frame},
    session::{Driver, EndReason, LinkInfo, Links, SessionState},
    update::{UPDATE_ALPN, UpdateService},
};

#[derive(Debug, Clone)]
pub struct HostConfig {
    pub name: PlayerName,
    pub mode: NetworkMode,
    /// Runde im lokalen Netzwerk anzeigen. Dort kann dann jeder beitreten.
    pub visible_in_lan: bool,
}

/// Was der Host seinen Mitspielern schicken kann und wie weit es reicht.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HostInfo {
    pub invite: Invite,
    pub reachability: Reachability,
    /// Lokaler UDP-Port, etwa für eine Portfreigabe im Router.
    pub port: u16,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Reachability {
    /// Die Internetadressen werden noch ermittelt.
    Checking,
    /// Verbindungen aus dem Internet klappen notfalls über ein Relay.
    Internet,
    /// Es gibt eine öffentliche Adresse; ob der Router Verbindungen dorthin
    /// durchlässt, lässt sich ohne fremde Hilfe nicht prüfen.
    PublicAddress,
    LanOnly,
}

/// Gleichzeitig laufende Beitritte. Begrenzt die Last durch Fremde.
const MAX_PENDING_JOINS: usize = 32;

struct Context {
    release: Arc<Release>,
    updates: UpdateService,
    secret: Secret,
    game: GameHandle,
    links: tokio::sync::watch::Sender<Links>,
    cancel: CancellationToken,
}

pub(crate) async fn run(release: Arc<Release>, config: HostConfig, mut driver: Driver) {
    let Some(updates) = driver.updates.take() else { return };
    let version = release.version;
    let endpoint = match bind_host(config.mode, version).await {
        Ok(endpoint) => endpoint,
        Err(error) => return driver.end(EndReason::Network(error.to_string())),
    };
    let secret = Secret::generate();
    // Bleibt bis zum Ende der Runde bestehen, sonst endet die Bekanntgabe.
    let advertisement = config
        .visible_in_lan
        .then(|| lan::advertise(&endpoint, version, secret, &config.name))
        .flatten();

    let (game, simulation, stop_game) = game::channel();
    let tasks = TaskTracker::new();
    tasks.spawn(simulation);

    // Der Host spielt über denselben Weg mit wie alle anderen, nur ohne Netz.
    let Some(seat) = game.join(config.name, None).await else {
        return driver.end(EndReason::Network("Simulation nicht gestartet".into()));
    };

    let context = Arc::new(Context {
        release,
        updates,
        secret,
        game,
        links: driver.links.clone(),
        cancel: driver.cancel.clone(),
    });
    let cancel = driver.cancel.clone();
    tokio::select! {
        () = cancel.cancelled() => {}
        () = accept_players(&endpoint, &context, &tasks) => {
            driver.end(EndReason::ConnectionLost);
        }
        () = publish_invite(&endpoint, version, config.mode, secret, &driver.host_info) => {}
        () = play_locally(seat, &driver.state, &driver.snapshots, &mut driver.inputs) => {}
    }

    // Ab jetzt soll die Runde in keiner LAN-Liste mehr auftauchen.
    drop(advertisement);
    if let Ok(services) = endpoint.address_lookup() {
        services.clear();
    }
    // Erst alle Mitspieler abmelden, dann Simulation und Endpunkt beenden.
    driver.cancel.cancel();
    stop_game.cancel();
    tasks.close();
    tokio::time::timeout(Duration::from_secs(2), tasks.wait()).await.ok();
    endpoint.close().await;
}

/// Verbindet die Oberfläche des Hosts direkt mit der Simulation.
async fn play_locally(
    mut seat: Seat,
    state: &tokio::sync::watch::Sender<SessionState>,
    snapshots: &tokio::sync::mpsc::Sender<Snapshot>,
    inputs: &mut tokio::sync::mpsc::Receiver<InputPacket>,
) {
    let publish = |roster| {
        state.send_replace(SessionState::Active { me: seat.id, roster, epoch: 1 });
    };
    publish(seat.roster.borrow_and_update().clone());
    loop {
        tokio::select! {
            Some(snapshot) = seat.snapshots.recv() => { snapshots.try_send(snapshot).ok(); }
            Some(packet) = inputs.recv() => { seat.inputs.try_send(packet).ok(); }
            Ok(()) = seat.roster.changed() => publish(seat.roster.borrow_and_update().clone()),
            else => return,
        }
    }
}

/// Eigene Adresse in Richtung Internet, also die des eigentlichen Netzwerks und
/// nicht die von virtuellen Netzen wie Docker. Es wird dabei nichts gesendet:
/// `connect` legt bei UDP nur den Weg fest.
fn primary_address() -> Option<IpAddr> {
    let socket = UdpSocket::bind((Ipv4Addr::UNSPECIFIED, 0)).ok()?;
    // 192.0.2.1 ist für Dokumentation reserviert und nie erreichbar.
    socket.connect((Ipv4Addr::new(192, 0, 2, 1), 9)).ok()?;
    Some(socket.local_addr().ok()?.ip())
}

/// Hält die Einladung aktuell, solange sich Adressen ändern. Kehrt nie zurück.
async fn publish_invite(
    endpoint: &Endpoint,
    version: Version,
    mode: NetworkMode,
    secret: Secret,
    host_info: &tokio::sync::watch::Sender<Option<HostInfo>>,
) {
    let mut addresses = endpoint.watch_addr();
    let settled = tokio::time::sleep(Duration::from_secs(iroh::NET_REPORT_TIMEOUT));
    tokio::pin!(settled);
    let mut checking = true;
    let port =
        endpoint.bound_sockets().iter().find(|a| a.is_ipv4()).map_or(0, std::net::SocketAddr::port);
    loop {
        let address = addresses.get();
        let reachability =
            if mode == NetworkMode::Automatic && address.relay_urls().next().is_some() {
                Reachability::Internet
            } else if checking {
                Reachability::Checking
            } else if address.ip_addrs().any(|address| is_public(address.ip())) {
                Reachability::PublicAddress
            } else {
                Reachability::LanOnly
            };
        let info = HostInfo {
            invite: Invite::new(version, address, secret, primary_address()),
            reachability,
            port,
        };
        host_info.send_if_modified(|current| {
            let changed = current.as_ref() != Some(&info);
            if changed {
                *current = Some(info);
            }
            changed
        });
        tokio::select! {
            () = &mut settled, if checking => checking = false,
            changed = addresses.updated() => {
                if changed.is_err() {
                    std::future::pending::<()>().await;
                }
            }
        }
    }
}

async fn accept_players(endpoint: &Endpoint, context: &Arc<Context>, tasks: &TaskTracker) {
    let pending = Arc::new(Semaphore::new(MAX_PENDING_JOINS));
    while let Some(incoming) = endpoint.accept().await {
        // Unter Last müssen neue Absender erst beweisen, dass ihre IP-Adresse echt
        // ist (RFC 9000, Abschnitt 8.1.2). Immer verlangt würde das Beitritte
        // verhindern, wenn ein Gast über wechselnde Adressen sendet. Bei Relays
        // bürgt das Relay für die Herkunft.
        let busy = pending.available_permits() < MAX_PENDING_JOINS / 2;
        let unproven = matches!(incoming.remote_addr(), IncomingAddr::Ip(_))
            && !incoming.remote_addr_validated();
        if busy && unproven {
            incoming.retry().ok();
            continue;
        }
        let Ok(permit) = pending.clone().try_acquire_owned() else {
            incoming.refuse();
            continue;
        };
        let context = context.clone();
        tasks.spawn(async move { welcome(incoming, permit, &context).await });
    }
}

/// Betreut eine Verbindung vom Handschlag bis zu ihrem Ende.
async fn welcome(incoming: Incoming, permit: OwnedSemaphorePermit, context: &Context) {
    let handshake =
        tokio::time::timeout(HANDSHAKE_TIMEOUT, async { incoming.accept().ok()?.await.ok() });
    let Some(Ok(Some(connection))) = context.cancel.run_until_cancelled(handshake).await else {
        return;
    };
    if connection.alpn() == UPDATE_ALPN {
        drop(permit);
        let service = context.updates.serve(&connection, context.secret, &context.release);
        if context.cancel.run_until_cancelled(service).await.is_none() {
            CloseCode::HostClosed.close(&connection);
        }
        return;
    }
    let admission = tokio::time::timeout(HANDSHAKE_TIMEOUT, admit(&connection, context));
    let admitted = context.cancel.run_until_cancelled(admission).await;
    drop(permit);
    match admitted {
        Some(Ok(Some((stream, seat)))) => serve(&connection, stream, seat, context).await,
        Some(_) => CloseCode::Rejected.close(&connection),
        None => CloseCode::HostClosed.close(&connection),
    }
}

/// Prüft das Geheimnis und weist einen Platz zu.
async fn admit(
    connection: &Connection,
    context: &Context,
) -> Option<((SendStream, RecvStream), Seat)> {
    let (mut send, mut recv) = connection.accept_bi().await.ok()?;
    let Ok(hello) = read_frame::<Hello>(&mut recv).await else {
        CloseCode::ProtocolViolation.close(connection);
        return None;
    };

    let seat = if hello.secret == context.secret {
        context.game.join(hello.name, Some(connection.remote_id())).await.ok_or(RejectReason::Full)
    } else {
        Err(RejectReason::InvalidInvite)
    };
    match seat {
        Ok(seat) => {
            let roster = seat.roster.borrow().clone();
            write_frame(&mut send, &Reply::Welcome { you: seat.id, roster }).await.ok()?;
            Some(((send, recv), seat))
        }
        Err(reason) => {
            write_frame(&mut send, &Reply::Rejected(reason)).await.ok()?;
            send.finish().ok()?;
            // Der Empfänger schließt, sobald er die Antwort gelesen hat.
            tokio::time::timeout(Duration::from_secs(3), connection.closed()).await.ok();
            CloseCode::Rejected.close(connection);
            None
        }
    }
}

/// Versorgt einen Mitspieler bis zum Ende seiner Verbindung.
async fn serve(
    connection: &Connection,
    (mut send, _recv): (SendStream, RecvStream),
    mut seat: Seat,
    context: &Context,
) {
    let mut link_refresh = tokio::time::interval(Duration::from_secs(1));
    let code = loop {
        tokio::select! {
            () = context.cancel.cancelled() => break CloseCode::HostClosed,
            _ = connection.closed() => break CloseCode::Left,
            datagram = connection.read_datagram() => {
                let Ok(datagram) = datagram else { break CloseCode::Left };
                let Ok(packet) = postcard::from_bytes(&datagram) else {
                    break CloseCode::ProtocolViolation;
                };
                seat.inputs.try_send(packet).ok();
            }
            snapshot = seat.snapshots.recv() => {
                let Some(snapshot) = snapshot else { break CloseCode::Replaced };
                if !send_datagram(connection, &snapshot) {
                    break CloseCode::ProtocolViolation;
                }
            }
            Ok(()) = seat.roster.changed() => {
                let roster = seat.roster.borrow_and_update().clone();
                if write_frame(&mut send, &roster).await.is_err() {
                    break CloseCode::ProtocolViolation;
                }
            }
            _ = link_refresh.tick() => {
                if let Some(link) = LinkInfo::of(connection) {
                    context.links.send_modify(|links| { links.insert(seat.id, link); });
                }
            }
        }
    };
    code.close(connection);
    // Nach einem Wiederbeitritt gehört der Eintrag bereits der neuen Verbindung.
    if code != CloseCode::Replaced {
        context.links.send_modify(|links| {
            links.remove(&seat.id);
        });
    }
}

/// `false`, wenn die Gegenseite grundsätzlich keine Datagramme annimmt.
pub(crate) fn send_datagram<T: serde::Serialize>(connection: &Connection, message: &T) -> bool {
    use iroh::endpoint::SendDatagramError;

    let Ok(payload) = postcard::to_stdvec(message) else { return false };
    match connection.send_datagram(Bytes::from(payload)) {
        // Ein Abbruch wird über `closed()` behandelt.
        Ok(()) | Err(SendDatagramError::ConnectionLost(_)) => true,
        Err(error) => {
            tracing::warn!(%error, "Datagramm nicht zustellbar");
            false
        }
    }
}
