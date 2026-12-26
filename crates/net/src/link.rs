//! Verbindung zu genau einem Mitglied.

use std::time::Duration;

use bytes::Bytes;
use iroh::endpoint::{Connection, RecvStream, SendDatagramError, SendStream};
use tokio::{sync::mpsc, time::Instant};

use crate::{
    group::{Event, MemberId},
    protocol::{
        CloseCode, Message, Packet, Reply, encode_frame, read_frame, send_frame, write_frame,
    },
};

pub(crate) type Streams = (SendStream, RecvStream);

/// Aktueller Weg und Ping einer Verbindung.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct LinkInfo {
    pub relayed: bool,
    pub ping: Duration,
}

/// Sendeseite. Senden wartet nie, damit ein langsames Mitglied niemanden aufhält.
pub(crate) struct Link {
    /// Unterscheidet aufeinanderfolgende Verbindungen zum selben Mitglied.
    pub number: u64,
    /// Programmlauf der Gegenseite, siehe [`crate::protocol::Hello`].
    pub session: u64,
    pub since: Instant,
    connection: Connection,
    /// Fertig serialisierte Nachrichten.
    outbox: mpsc::Sender<Bytes>,
    /// Ob schon gemeldet wurde, dass Datagramme nicht zustellbar sind. In einem
    /// Echtzeitspiel beträfe das viele Pakete pro Sekunde.
    datagrams_failed: bool,
}

impl Link {
    /// Legt die Verbindung an. Das zweite Ergebnis muss als Task laufen.
    pub(crate) fn new(
        (number, session): (u64, u64),
        connection: Connection,
        streams: Streams,
        greeting: Option<Reply>,
        events: mpsc::Sender<Event>,
    ) -> (Self, impl Future<Output = ()> + Send) {
        let (outbox, messages) = mpsc::channel(64);
        let task = run(number, connection.clone(), streams, greeting, messages, events);
        let since = Instant::now();
        (Self { number, session, since, connection, outbox, datagrams_failed: false }, task)
    }

    pub(crate) fn send(&self, message: &Message) {
        if let Some(frame) = encode(message) {
            self.send_encoded(frame);
        }
    }

    /// Schickt eine Nachricht aus [`encode`], die an mehrere Mitglieder geht.
    pub(crate) fn send_encoded(&self, frame: Bytes) {
        if let Err(mpsc::error::TrySendError::Full(_)) = self.outbox.try_send(frame) {
            tracing::warn!("Mitglied nimmt keine Nachrichten mehr an");
            self.close(CloseCode::Replaced);
        }
    }

    /// Schickt ein Datagramm. Dass jedes [`Packet`] hineinpasst, stellt ein Test in
    /// `protocol.rs` sicher; ein zu großes entfiele hier mit einer Warnung.
    pub(crate) fn send_packet(&mut self, packet: &Packet) {
        let Ok(payload) = postcard::to_stdvec(packet) else { return };
        match self.connection.send_datagram(Bytes::from(payload)) {
            // Ein Abbruch wird über `closed()` behandelt.
            Ok(()) | Err(SendDatagramError::ConnectionLost(_)) => {}
            Err(error) => {
                if !std::mem::replace(&mut self.datagrams_failed, true) {
                    let peer = self.connection.remote_id();
                    tracing::warn!(peer = %peer.fmt_short(), %error, "Datagramme nicht zustellbar");
                }
            }
        }
    }

    pub(crate) fn info(&self) -> Option<LinkInfo> {
        let paths = self.connection.paths();
        let path = paths.iter().find(iroh::endpoint::Path::is_selected)?;
        Some(LinkInfo { relayed: path.is_relay(), ping: path.rtt() })
    }

    pub(crate) fn close(&self, code: CloseCode) {
        code.close(&self.connection);
    }
}

/// Serialisiert eine Nachricht. Alle Bestandteile sind begrenzt und passen zusammen in
/// einen Rahmen, scheitern kann das also nur durch einen Programmierfehler.
pub(crate) fn encode(message: &Message) -> Option<Bytes> {
    encode_frame(message)
        .inspect_err(|error| tracing::error!(%error, "Nachricht nicht darstellbar"))
        .ok()
}

/// Wie ein Mitglied die Verbindung beendet hat.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Departure {
    /// Abgebrochen; ein neuer Versuch lohnt sich.
    Interrupted,
    Offline,
    Left,
}

async fn run(
    number: u64,
    connection: Connection,
    (mut send, mut recv): Streams,
    greeting: Option<Reply>,
    mut messages: mpsc::Receiver<Bytes>,
    events: mpsc::Sender<Event>,
) {
    let peer: MemberId = connection.remote_id();
    // Jeder Teil läuft durch, bis einer endet. Er wird nie mittendrin neu
    // begonnen, das wäre beim Lesen von Nachrichten nicht sicher.
    let write = async {
        if let Some(greeting) = greeting
            && write_frame(&mut send, &greeting).await.is_err()
        {
            return;
        }
        while let Some(frame) = messages.recv().await {
            if send_frame(&mut send, &frame).await.is_err() {
                return;
            }
        }
    };
    let read = async {
        loop {
            match read_frame(&mut recv).await {
                Ok(message) => {
                    if events.send(Event::Message { peer, number, message }).await.is_err() {
                        return;
                    }
                }
                Err(error) if error.kind() == std::io::ErrorKind::InvalidData => {
                    tracing::warn!(%error, "Ungültige Nachricht");
                    return CloseCode::ProtocolViolation.close(&connection);
                }
                Err(_) => return,
            }
        }
    };
    let datagrams = async {
        while let Ok(datagram) = connection.read_datagram().await {
            let Ok(packet) = postcard::from_bytes(&datagram) else {
                return CloseCode::ProtocolViolation.close(&connection);
            };
            // Bei Überlast entfällt das Paket, das nächste enthält alles Nötige.
            events.try_send(Event::Packet { peer, number, packet }).ok();
        }
    };
    tokio::select! {
        () = write => {}
        () = read => {}
        () = datagrams => {}
        _ = connection.closed() => {}
    }
    // Bricht nur ein Teil ab, hat die Gegenseite vielleicht schon den Grund
    // geschickt. Sonst wird die Verbindung hier beendet.
    let reason = tokio::time::timeout(Duration::from_millis(500), connection.closed()).await;
    CloseCode::Replaced.close(&connection);
    if let Ok(error) = &reason {
        tracing::info!(peer = %peer.fmt_short(), %error, "Verbindung geschlossen");
    }
    let departure = match reason {
        Ok(error) if CloseCode::Left.matches(&error) => Departure::Left,
        Ok(error) if CloseCode::Offline.matches(&error) => Departure::Offline,
        _ => Departure::Interrupted,
    };
    events.send(Event::Closed { peer, number, departure }).await.ok();
}
