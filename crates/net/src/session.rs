use std::{collections::BTreeMap, time::Duration};

use iroh::endpoint::Connection;
use lancenter_core::{InputPacket, PlayerId, Snapshot};
use lancenter_update::StagedUpdate;
use tokio::sync::{mpsc, watch};
use tokio_util::sync::{CancellationToken, DropGuard};

use crate::{
    host::HostInfo,
    protocol::{RejectReason, Roster},
    update::{self, HostUpdate, UpdateInbox, UpdateService},
};

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SessionState {
    Connecting,
    /// Verbindung verloren, wird automatisch neu aufgebaut.
    Reconnecting,
    Active {
        me: PlayerId,
        roster: Roster,
        /// Erhöht sich mit jedem Beitritt; die Vorhersage beginnt dann neu.
        epoch: u32,
    },
    Ended(EndReason),
}

#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum EndReason {
    #[error("Der Host hat die Runde beendet")]
    HostClosed,
    #[error("Dieser Einladungscode gilt nicht mehr")]
    InvalidInvite,
    #[error("Die Runde ist bereits voll")]
    Full,
    #[error("Der Host spielt mit einer anderen Version")]
    VersionMismatch,
    #[error("Der Host ist nicht erreichbar")]
    Unreachable,
    #[error("Die Verbindung zum Host ist abgebrochen")]
    ConnectionLost,
    #[error("Der Host hat ungültige Daten geschickt")]
    ProtocolViolation,
    #[error("Das Netzwerk konnte nicht gestartet werden: {0}")]
    Network(String),
}

impl From<RejectReason> for EndReason {
    fn from(reason: RejectReason) -> Self {
        match reason {
            RejectReason::InvalidInvite => Self::InvalidInvite,
            RejectReason::Full => Self::Full,
        }
    }
}

/// Aktueller Weg und Ping einer Verbindung.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct LinkInfo {
    pub relayed: bool,
    pub ping: Duration,
}

impl LinkInfo {
    pub(crate) fn of(connection: &Connection) -> Option<Self> {
        let paths = connection.paths();
        let path = paths.iter().find(iroh::endpoint::Path::is_selected)?;
        Some(Self { relayed: path.is_relay(), ping: path.rtt() })
    }
}

/// Verbindungsdaten je Gegenüber: beim Host alle Mitspieler, sonst nur der Host.
pub(crate) type Links = BTreeMap<PlayerId, LinkInfo>;

/// Laufende Runde aus Sicht der Oberfläche, egal ob als Host oder Mitspieler.
/// Wird sie verworfen, meldet sich der Spieler ab; beim Host endet die Runde.
pub struct Session {
    state: watch::Receiver<SessionState>,
    host_info: watch::Receiver<Option<HostInfo>>,
    links: watch::Receiver<Links>,
    snapshots: mpsc::Receiver<Snapshot>,
    inputs: mpsc::Sender<InputPacket>,
    updates: UpdateInbox,
    _cancel_on_drop: DropGuard,
}

impl Session {
    pub fn state(&self) -> SessionState {
        self.state.borrow().clone()
    }

    /// Einladung und Erreichbarkeit; nur beim Host vorhanden.
    pub fn host_info(&self) -> Option<HostInfo> {
        self.host_info.borrow().clone()
    }

    pub fn link(&self, player: PlayerId) -> Option<LinkInfo> {
        self.links.borrow().get(&player).copied()
    }

    /// Nächster eingetroffener Spielzustand, ohne zu warten.
    pub fn poll_snapshot(&mut self) -> Option<Snapshot> {
        self.snapshots.try_recv().ok()
    }

    /// Schickt Eingaben an den Host. Bei Überlast entfallen sie; das nächste
    /// Paket enthält sie noch einmal.
    pub fn send_input(&self, packet: InputPacket) {
        self.inputs.try_send(packet).ok();
    }

    /// Update, das ein Mitspieler dem Host anbietet, oder dessen Übertragung.
    pub fn update(&self) -> Option<HostUpdate> {
        self.updates.state.borrow().clone()
    }

    /// Beantwortet [`HostUpdate::Offered`].
    pub fn answer_update(&self, accept: bool) {
        self.updates.answers.try_send(accept).ok();
    }

    /// Das empfangene Paket, einmalig nach [`HostUpdate::Received`].
    pub fn take_update(&self) -> Option<StagedUpdate> {
        self.updates.take_update()
    }
}

/// Gegenstück zur [`Session`] im Hintergrund.
pub(crate) struct Driver {
    pub state: watch::Sender<SessionState>,
    pub host_info: watch::Sender<Option<HostInfo>>,
    pub links: watch::Sender<Links>,
    pub snapshots: mpsc::Sender<Snapshot>,
    pub(crate) inputs: mpsc::Receiver<InputPacket>,
    /// Wird nur beim Host benutzt; er entnimmt ihn beim Start.
    pub(crate) updates: Option<UpdateService>,
    pub cancel: CancellationToken,
}

impl Driver {
    pub(crate) fn end(&self, reason: EndReason) {
        self.links.send_replace(Links::new());
        self.state.send_replace(SessionState::Ended(reason));
    }
}

pub(crate) fn channel() -> (Session, Driver) {
    let (state_tx, state) = watch::channel(SessionState::Connecting);
    let (host_info_tx, host_info) = watch::channel(None);
    let (links_tx, links) = watch::channel(Links::new());
    let (snapshots_tx, snapshots) = mpsc::channel(64);
    let (inputs, inputs_rx) = mpsc::channel(16);
    let (inbox, service) = update::inbox();
    let cancel = CancellationToken::new();
    let session = Session {
        state,
        host_info,
        links,
        snapshots,
        inputs,
        updates: inbox,
        _cancel_on_drop: cancel.clone().drop_guard(),
    };
    let driver = Driver {
        state: state_tx,
        host_info: host_info_tx,
        links: links_tx,
        snapshots: snapshots_tx,
        inputs: inputs_rx,
        updates: Some(service),
        cancel,
    };
    (session, driver)
}
