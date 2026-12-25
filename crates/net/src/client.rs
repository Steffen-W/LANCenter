use std::time::Duration;

use iroh::{
    Endpoint,
    endpoint::{Connection, ConnectionError, RecvStream, SendStream},
};
use lancenter_core::PlayerId;
use lancenter_update::Version;
use tokio::{sync::mpsc, time::Instant};

use crate::{
    NetworkMode, PlayerName,
    endpoint::{bind_client, connect},
    host::send_datagram,
    invite::Invite,
    protocol::{
        CloseCode, HANDSHAKE_TIMEOUT, Hello, Reply, Roster, game_alpn, read_frame, write_frame,
    },
    session::{Driver, EndReason, LinkInfo, Links, SessionState},
};

/// So lange wird nach einem Abbruch versucht, die Runde fortzusetzen.
const RECONNECT_WINDOW: Duration = Duration::from_secs(45);
const RECONNECT_PAUSE: Duration = Duration::from_secs(1);
/// Der Host steht immer auf dem ersten Platz.
const HOST: PlayerId = PlayerId(0);

struct Joined {
    connection: Connection,
    /// Muss offen bleiben: der Host erkennt daran einen sauberen Beitritt.
    _send: SendStream,
    recv: RecvStream,
    me: PlayerId,
    roster: Roster,
}

pub(crate) async fn run(
    version: Version,
    invite: Invite,
    name: PlayerName,
    mode: NetworkMode,
    mut driver: Driver,
) {
    if invite.version() != version {
        return driver.end(EndReason::VersionMismatch);
    }
    let endpoint = match bind_client(mode).await {
        Ok(endpoint) => endpoint,
        Err(error) => return driver.end(EndReason::Network(error.to_string())),
    };
    let cancel = driver.cancel.clone();
    tokio::select! {
        // Der Spieler verlässt die Runde; `close` meldet das dem Host.
        () = cancel.cancelled() => {}
        reason = stay_connected(&endpoint, &invite, &name, &mut driver) => driver.end(reason),
    }
    endpoint.close().await;
}

/// Tritt bei und verbindet nach Abbrüchen neu, bis es endgültig vorbei ist.
async fn stay_connected(
    endpoint: &Endpoint,
    invite: &Invite,
    name: &PlayerName,
    driver: &mut Driver,
) -> EndReason {
    let mut epoch = 0;
    let mut deadline: Option<Instant> = None;
    loop {
        match join(endpoint, invite, name).await {
            Ok(joined) => {
                epoch += 1;
                if let Some(reason) = play(joined, epoch, driver).await {
                    return reason;
                }
                driver.links.send_replace(Links::new());
                driver.state.send_replace(SessionState::Reconnecting);
                deadline = Some(Instant::now() + RECONNECT_WINDOW);
            }
            Err(EndReason::Unreachable) => match deadline {
                None => return EndReason::Unreachable,
                Some(deadline) if Instant::now() >= deadline => return EndReason::ConnectionLost,
                Some(_) => {}
            },
            Err(reason) => return reason,
        }
        tokio::time::sleep(RECONNECT_PAUSE).await;
    }
}

async fn join(
    endpoint: &Endpoint,
    invite: &Invite,
    name: &PlayerName,
) -> Result<Joined, EndReason> {
    let alpn = game_alpn(invite.version());
    let connection = connect(endpoint, invite, &alpn).await.ok_or(EndReason::Unreachable)?;

    let handshake = async {
        let (mut send, mut recv) = connection.open_bi().await?;
        write_frame(&mut send, &Hello { secret: invite.secret, name: name.clone() }).await?;
        let reply = read_frame::<Reply>(&mut recv).await?;
        std::io::Result::Ok((send, recv, reply))
    };
    match tokio::time::timeout(HANDSHAKE_TIMEOUT, handshake).await {
        Ok(Ok((send, recv, Reply::Welcome { you, roster }))) => {
            Ok(Joined { connection, _send: send, recv, me: you, roster })
        }
        Ok(Ok((.., Reply::Rejected(reason)))) => {
            CloseCode::Left.close(&connection);
            Err(reason.into())
        }
        Ok(Err(error)) => {
            tracing::info!(%error, "Beitritt fehlgeschlagen");
            Err(connection
                .close_reason()
                .and_then(|r| final_reason(&r))
                .unwrap_or(EndReason::Unreachable))
        }
        Err(_) => Err(EndReason::Unreachable),
    }
}

/// Spielt, bis die Verbindung endet. `None` bedeutet: neu verbinden.
async fn play(joined: Joined, epoch: u32, driver: &mut Driver) -> Option<EndReason> {
    let Joined { connection, _send, recv, me, roster } = joined;
    driver.state.send_replace(SessionState::Active { me, roster, epoch });

    // Eigener Task, weil sich `read_frame` nicht gefahrlos abbrechen lässt.
    let (rosters_tx, mut rosters) = mpsc::channel(4);
    let reader = tokio::spawn(read_rosters(recv, rosters_tx));
    let _stop_reader = tokio_util::task::AbortOnDropHandle::new(reader);

    let mut link_refresh = tokio::time::interval(Duration::from_secs(1));
    loop {
        tokio::select! {
            error = connection.closed() => {
                tracing::info!(%error, "Verbindung beendet");
                return final_reason(&error);
            }
            Ok(datagram) = connection.read_datagram() => {
                if let Ok(snapshot) = postcard::from_bytes(&datagram) { driver.snapshots.try_send(snapshot).ok(); } else {
                    CloseCode::ProtocolViolation.close(&connection);
                    return Some(EndReason::ProtocolViolation);
                }
            }
            Some(packet) = driver.inputs.recv() => {
                if !send_datagram(&connection, &packet) {
                    CloseCode::ProtocolViolation.close(&connection);
                    return Some(EndReason::ProtocolViolation);
                }
            }
            Some(roster) = rosters.recv() => {
                driver.state.send_replace(SessionState::Active { me, roster, epoch });
            }
            _ = link_refresh.tick() => {
                let link = LinkInfo::of(&connection).map(|link| (HOST, link));
                driver.links.send_replace(link.into_iter().collect());
            }
        }
    }
}

async fn read_rosters(mut recv: RecvStream, rosters: mpsc::Sender<Roster>) {
    while let Ok(roster) = read_frame(&mut recv).await {
        if rosters.send(roster).await.is_err() {
            return;
        }
    }
}

/// Endgültiges Ende oder `None`, wenn sich ein neuer Versuch lohnt.
fn final_reason(error: &ConnectionError) -> Option<EndReason> {
    if !matches!(error, ConnectionError::ApplicationClosed(_)) {
        return None;
    }
    let is = |code: CloseCode| code.matches(error);
    if is(CloseCode::ProtocolViolation) || is(CloseCode::Rejected) {
        Some(EndReason::ProtocolViolation)
    } else if is(CloseCode::Replaced) {
        Some(EndReason::ConnectionLost)
    } else {
        Some(EndReason::HostClosed)
    }
}
