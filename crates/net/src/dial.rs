//! Handschlag zwischen zwei Mitgliedern, von beiden Seiten.

use std::{sync::Arc, time::Duration};

use iroh::{
    Endpoint, EndpointAddr,
    endpoint::{Connection, Incoming, IncomingAddr},
};
use lancenter_update::{Release, Version};
use tokio::sync::{OwnedSemaphorePermit, Semaphore, mpsc};
use tokio_util::{sync::CancellationToken, task::TaskTracker};

use crate::{
    PlayerName,
    endpoint::{accept_transfer, connect},
    files::Files,
    group::{Dialed, Event},
    invite::Secret,
    link::Streams,
    protocol::{
        CloseCode, HANDSHAKE_TIMEOUT, Hello, RejectReason, Reply, game_alpn, read_frame,
        write_frame,
    },
    recipient::{is_for_someone_else, offers},
    unlock::{Gate, UNLOCK_ALPN},
    update::{self, UPDATE_ALPN, UpdateService},
};

/// Gleichzeitig laufende Handschläge. Begrenzt die Last durch Fremde.
const MAX_PENDING: usize = 32;

/// Verbindet sich mit einem Mitglied und stellt sich vor.
pub(crate) async fn dial(
    endpoint: &Endpoint,
    addr: EndpointAddr,
    hello: Hello,
    version: Version,
) -> Dialed {
    let alpns = [game_alpn(version), UPDATE_ALPN.to_vec()];
    let alpns: Vec<&[u8]> = alpns.iter().map(Vec::as_slice).collect();
    let Some(connection) = connect(endpoint, &addr, &alpns).await else {
        return Dialed::Unreachable;
    };
    let exchange = async {
        if connection.alpn() == UPDATE_ALPN {
            return update::exchange_versions(&connection, hello.secret, hello.contact, version)
                .await;
        }
        let (mut send, mut recv) = connection.open_bi().await?;
        write_frame(&mut send, &hello).await?;
        Ok(match read_frame(&mut recv).await? {
            Reply::Welcome { session, contact } if contact.id() == connection.remote_id() => {
                Dialed::Linked {
                    connection: connection.clone(),
                    streams: (send, recv),
                    session,
                    contact,
                }
            }
            Reply::Welcome { .. } => Dialed::Unreachable,
            Reply::Duplicate => Dialed::Duplicate,
            Reply::Rejected(reason) => Dialed::Rejected(reason),
        })
    };
    let result = match tokio::time::timeout(HANDSHAKE_TIMEOUT, exchange).await {
        Ok(Ok(result)) => result,
        Ok(Err(error)) => {
            tracing::info!(%error, "Handschlag fehlgeschlagen");
            Dialed::Unreachable
        }
        Err(_) => Dialed::Unreachable,
    };
    if !matches!(result, Dialed::Linked { .. }) {
        CloseCode::Rejected.close(&connection);
    }
    result
}

/// Was eingehende Verbindungen brauchen, ohne den Gruppen-Task zu fragen.
pub(crate) struct Reception {
    pub release: Arc<Release>,
    pub name: PlayerName,
    pub secret: Secret,
    pub gate: Gate,
    pub updates: UpdateService,
    pub files: Arc<Files>,
    pub events: mpsc::Sender<Event>,
    pub cancel: CancellationToken,
}

/// Nimmt Verbindungen an, bis der Endpunkt geschlossen wird.
pub(crate) async fn receive(endpoint: Endpoint, reception: Arc<Reception>, tasks: TaskTracker) {
    let pending = Arc::new(Semaphore::new(MAX_PENDING));
    while let Some(incoming) = endpoint.accept().await {
        if is_for_someone_else(&incoming, endpoint.id()) {
            incoming.ignore();
            continue;
        }
        // Unter Last müssen neue Absender erst beweisen, dass ihre IP-Adresse echt
        // ist (RFC 9000, Abschnitt 8.1.2). Immer verlangt würde das Beitritte
        // verhindern, wenn jemand über wechselnde Adressen sendet. Bei Relays
        // bürgt das Relay für die Herkunft.
        let busy = pending.available_permits() < MAX_PENDING / 2;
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
        let (endpoint, reception) = (endpoint.clone(), reception.clone());
        tasks.spawn(async move {
            let cancel = reception.cancel.clone();
            cancel.run_until_cancelled(greet(&endpoint, incoming, permit, &reception)).await;
        });
    }
}

/// Der Platz bleibt belegt, bis geklärt ist, ob das Gegenüber dazugehört.
async fn greet(
    endpoint: &Endpoint,
    incoming: Incoming,
    permit: OwnedSemaphorePermit,
    reception: &Reception,
) {
    let files = reception.files.alpn();
    let accepting = if offers(&incoming, files) {
        accept_transfer(endpoint, incoming, files)
    } else {
        incoming.accept()
    };
    let handshake = async { accepting.ok()?.await.ok() };
    let Ok(Some(connection)) = tokio::time::timeout(HANDSHAKE_TIMEOUT, handshake).await else {
        return;
    };
    if connection.alpn() == files {
        return reception.files.serve(&connection, permit).await;
    }
    if connection.alpn() == UNLOCK_ALPN {
        return reception.gate.serve(&connection, permit).await;
    }
    if connection.alpn() == UPDATE_ALPN {
        let updates = &reception.updates;
        if let Some((contact, version)) = updates.serve(&connection, permit, reception).await {
            reception.events.send(Event::OtherVersion { contact, version }).await.ok();
        }
        return;
    }
    let introduction = async {
        let (send, mut recv) = connection.accept_bi().await?;
        let hello = read_frame::<Hello>(&mut recv).await?;
        std::io::Result::Ok(((send, recv), hello))
    };
    let Ok(Ok((streams, hello))) = tokio::time::timeout(HANDSHAKE_TIMEOUT, introduction).await
    else {
        return CloseCode::ProtocolViolation.close(&connection);
    };
    if hello.secret != reception.secret {
        return reject(connection, streams, Reply::Rejected(RejectReason::InvalidInvite)).await;
    }
    if hello.contact.id() != connection.remote_id() {
        return CloseCode::ProtocolViolation.close(&connection);
    }
    reception.events.send(Event::Arrived { connection, streams, hello }).await.ok();
}

/// Schickt eine Absage und wartet kurz, bis sie angekommen ist.
pub(crate) async fn reject(connection: Connection, (mut send, _recv): Streams, reply: Reply) {
    if write_frame(&mut send, &reply).await.is_ok() {
        send.finish().ok();
        // Der Empfänger schließt, sobald er die Antwort gelesen hat.
        tokio::time::timeout(Duration::from_secs(3), connection.closed()).await.ok();
    }
    CloseCode::Rejected.close(&connection);
}

#[cfg(test)]
mod tests {
    use iroh::SecretKey;
    use lancenter_update::Trust;

    use super::*;
    use crate::{
        NetworkMode,
        endpoint::{bind, local_port},
        protocol::Latest,
    };

    /// Wer das Geheimnis nicht kennt, darf auch über den Update-Kanal nicht beliebig
    /// viele Verbindungen offen halten.
    #[tokio::test]
    async fn silent_strangers_cannot_exceed_the_limit() {
        let version = Version::new(1, 0, 0);
        let open = async || {
            bind(NetworkMode::DirectOnly, version, &SecretKey::generate(), Some(0)).await.unwrap()
        };
        let (own, stranger) = (open().await, open().await);
        let (events, _events) = mpsc::channel(1);
        let release = Release { version, trust: Trust::developer(), executable: "nichts".into() };
        let secret = Secret::generate();
        let reception = Arc::new(Reception {
            release: Arc::new(release),
            name: "A".into(),
            secret,
            gate: Gate::new(tokio::sync::watch::channel(Latest::default()).1, secret),
            updates: UpdateService::default(),
            files: Arc::new(Files::new(version, secret)),
            events,
            cancel: CancellationToken::new(),
        });
        tokio::spawn(receive(own.clone(), reception, TaskTracker::new()));

        let address = ([127, 0, 0, 1], local_port(&own)).into();
        let addr = EndpointAddr::new(own.id()).with_ip_addr(address);
        let mut silent = Vec::new();
        while let Ok(connection) = stranger.connect(addr.clone(), UPDATE_ALPN).await {
            silent.push(connection);
            assert!(silent.len() <= MAX_PENDING, "Grenze überschritten");
        }
        assert_eq!(silent.len(), MAX_PENDING);
    }
}
