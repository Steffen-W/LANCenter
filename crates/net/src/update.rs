//! Weitergabe signierter Updates von Spieler zu Spieler.
//!
//! Der Kanal hat eine eigene Protokollkennung, die sich nie ändert. So können sich
//! auch Versionen aktualisieren, die nicht mehr zusammen spielen können. Zutritt
//! hat nur, wer die Einladung kennt; ob ein Paket echt ist, entscheidet allein die
//! Signatur des Entwicklers (siehe `lancenter-update`).

use std::{
    io,
    sync::{Arc, Mutex, PoisonError},
    time::Duration,
};

use iroh::endpoint::{Connection, RecvStream, SendStream};
use lancenter_update::{
    Bundle, BundleError, BundleReceiver, PREFIX_LENGTH, Release, StagedUpdate, Version,
    header_length,
};
use serde::{Deserialize, Serialize};
use tokio::{
    io::AsyncReadExt,
    sync::{Semaphore, mpsc, watch},
    time::timeout,
};
use tokio_util::sync::{CancellationToken, DropGuard};

use crate::{
    Invite, NetworkMode, PlayerName,
    endpoint::{bind_client, connect},
    invite::Secret,
    protocol::{CloseCode, HANDSHAKE_TIMEOUT, read_frame, write_frame},
};

/// Darf sich nie ändern, ebenso wenig wie die Nachrichten in dieser Datei.
pub(crate) const UPDATE_ALPN: &[u8] = b"lancenter-update/1";

/// So lange darf die Übertragung ohne neue Daten stocken.
const STALL_TIMEOUT: Duration = Duration::from_secs(30);
/// So lange hat der Host Zeit, ein Angebot anzunehmen.
const ANSWER_TIMEOUT: Duration = Duration::from_mins(5);
const CHUNK: usize = 64 * 1024;
/// Gleichzeitige Übertragungen, damit das laufende Spiel nicht zu sehr leidet.
const MAX_UPLOADS: usize = 2;

#[derive(Debug, Serialize, Deserialize)]
struct Request {
    secret: Secret,
    name: PlayerName,
    intent: Intent,
}

#[derive(Debug, Serialize, Deserialize)]
enum Intent {
    /// „Schick mir dein Paket.“
    Fetch,
    /// „Ich habe ein neueres.“ Enthält den signierten Kopf als Nachweis.
    Offer(Vec<u8>),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
enum Answer {
    /// Das Paket folgt (bei `Fetch`) oder wird erwartet (bei `Offer`).
    Go,
    Declined,
    Unavailable,
    InvalidInvite,
    Busy,
}

#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum UpdateError {
    #[error("Das Netzwerk konnte nicht gestartet werden: {0}")]
    Network(String),
    #[error("Der andere Rechner ist nicht erreichbar")]
    Unreachable,
    #[error("Dieser Einladungscode gilt nicht mehr")]
    InvalidInvite,
    #[error("Der Host hat kein Update-Paket zum Weitergeben")]
    Unavailable,
    #[error("Der Host hat das Update abgelehnt")]
    Declined,
    #[error("Der Host ist gerade mit einem anderen Update beschäftigt")]
    Busy,
    #[error("Die Übertragung ist abgebrochen")]
    Interrupted,
    #[error("{0}")]
    Bundle(String),
}

impl From<BundleError> for UpdateError {
    fn from(error: BundleError) -> Self {
        Self::Bundle(error.to_string())
    }
}

impl From<io::Error> for UpdateError {
    fn from(error: io::Error) -> Self {
        tracing::info!(%error, "Update-Verbindung gestört");
        Self::Interrupted
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TransferState {
    Connecting,
    /// Der Host entscheidet noch, ob er das Update annimmt.
    WaitingForAnswer,
    Transferring {
        done: u64,
        total: u64,
    },
    /// Vollständig empfangen und geprüft, siehe [`Transfer::take_update`].
    Received,
    /// Der andere hat das Paket vollständig erhalten.
    Delivered,
    Failed(UpdateError),
}

type Slot = Arc<Mutex<Option<StagedUpdate>>>;

fn take(slot: &Slot) -> Option<StagedUpdate> {
    slot.lock().unwrap_or_else(PoisonError::into_inner).take()
}

fn put(slot: &Slot, update: StagedUpdate) {
    *slot.lock().unwrap_or_else(PoisonError::into_inner) = Some(update);
}

/// Laufende Übertragung. Wird sie verworfen, bricht sie ab.
pub struct Transfer {
    state: watch::Receiver<TransferState>,
    received: Slot,
    _cancel_on_drop: DropGuard,
}

impl Transfer {
    pub fn state(&self) -> TransferState {
        self.state.borrow().clone()
    }

    /// Das empfangene Paket, einmalig nach [`TransferState::Received`].
    pub fn take_update(&self) -> Option<StagedUpdate> {
        take(&self.received)
    }
}

pub(crate) struct TransferDriver {
    state: watch::Sender<TransferState>,
    received: Slot,
    cancel: CancellationToken,
}

pub(crate) fn channel() -> (Transfer, TransferDriver) {
    let (state_tx, state) = watch::channel(TransferState::Connecting);
    let received = Slot::default();
    let cancel = CancellationToken::new();
    (
        Transfer {
            state,
            received: received.clone(),
            _cancel_on_drop: cancel.clone().drop_guard(),
        },
        TransferDriver { state: state_tx, received, cancel },
    )
}

/// Was der Gast vom Host möchte.
pub(crate) enum Task {
    Fetch,
    Offer(Bundle),
}

/// Gast: lädt das Paket des Hosts oder bietet ihm das eigene an.
pub(crate) async fn run(
    task: Task,
    release: Arc<Release>,
    invite: Invite,
    name: PlayerName,
    mode: NetworkMode,
    driver: TransferDriver,
) {
    let endpoint = match bind_client(mode).await {
        Ok(endpoint) => endpoint,
        Err(error) => {
            let error = UpdateError::Network(error.to_string());
            driver.state.send_replace(TransferState::Failed(error));
            return;
        }
    };
    let exchange = async {
        let connection =
            connect(&endpoint, &invite, UPDATE_ALPN).await.ok_or(UpdateError::Unreachable)?;
        let (mut send, mut recv) =
            connection.open_bi().await.map_err(|_| UpdateError::Interrupted)?;
        let intent = match &task {
            Task::Fetch => Intent::Fetch,
            Task::Offer(bundle) => Intent::Offer(bundle.header().to_vec()),
        };
        write_frame(&mut send, &Request { secret: invite.secret, name, intent }).await?;

        let patience = match &task {
            Task::Fetch => HANDSHAKE_TIMEOUT,
            Task::Offer(_) => {
                driver.state.send_replace(TransferState::WaitingForAnswer);
                ANSWER_TIMEOUT + HANDSHAKE_TIMEOUT
            }
        };
        let answer = timeout(patience, read_frame(&mut recv))
            .await
            .map_err(|_| UpdateError::Interrupted)??;
        match answer {
            Answer::Go => {}
            Answer::Declined => return Err(UpdateError::Declined),
            Answer::Unavailable => return Err(UpdateError::Unavailable),
            Answer::InvalidInvite => return Err(UpdateError::InvalidInvite),
            Answer::Busy => return Err(UpdateError::Busy),
        }
        match &task {
            Task::Fetch => {
                let update = receive(&mut recv, &release, &driver.state).await?;
                put(&driver.received, update);
                CloseCode::Left.close(&connection);
                Ok(TransferState::Received)
            }
            Task::Offer(bundle) => {
                upload(bundle, &connection, &mut send, &driver.state).await?;
                Ok(TransferState::Delivered)
            }
        }
    };
    tokio::select! {
        () = driver.cancel.cancelled() => {}
        result = exchange => {
            driver.state.send_replace(result.unwrap_or_else(TransferState::Failed));
        }
    }
    endpoint.close().await;
}

/// Angebot eines Gasts mit neuerer Version, aus Sicht des Hosts.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum HostUpdate {
    Offered {
        from: PlayerName,
        version: Version,
    },
    Transferring {
        done: u64,
        total: u64,
    },
    /// Empfangen und geprüft, siehe [`crate::Session::take_update`].
    Received,
    Failed(UpdateError),
}

/// Oberflächenseite des Hosts.
pub(crate) struct UpdateInbox {
    pub state: watch::Receiver<Option<HostUpdate>>,
    pub answers: mpsc::Sender<bool>,
    received: Slot,
}

impl UpdateInbox {
    pub(crate) fn take_update(&self) -> Option<StagedUpdate> {
        take(&self.received)
    }
}

/// Netzwerkseite des Hosts; beantwortet alle Verbindungen des Update-Kanals.
pub(crate) struct UpdateService {
    state: watch::Sender<Option<HostUpdate>>,
    /// Wer die Sperre hält, führt das einzige laufende Angebot.
    answers: tokio::sync::Mutex<mpsc::Receiver<bool>>,
    received: Slot,
    uploads: Semaphore,
}

pub(crate) fn inbox() -> (UpdateInbox, UpdateService) {
    let (state_tx, state) = watch::channel(None);
    let (answers, answers_rx) = mpsc::channel(1);
    let received = Slot::default();
    (
        UpdateInbox { state, answers, received: received.clone() },
        UpdateService {
            state: state_tx,
            answers: answers_rx.into(),
            received,
            uploads: Semaphore::new(MAX_UPLOADS),
        },
    )
}

impl UpdateService {
    pub(crate) async fn serve(&self, connection: &Connection, secret: Secret, release: &Release) {
        // `Left` bestätigt dem Absender, dass sein Paket vollständig und gültig ist.
        let code = match self.try_serve(connection, secret, release).await {
            Ok(()) => CloseCode::Left,
            Err(error) => {
                tracing::info!(%error, "Update nicht übertragen");
                CloseCode::Rejected
            }
        };
        code.close(connection);
    }

    async fn try_serve(
        &self,
        connection: &Connection,
        secret: Secret,
        release: &Release,
    ) -> Result<(), UpdateError> {
        let (mut send, mut recv, request) = timeout(HANDSHAKE_TIMEOUT, async {
            let (send, mut recv) = connection.accept_bi().await.map_err(io::Error::other)?;
            let request = read_frame::<Request>(&mut recv).await?;
            io::Result::Ok((send, recv, request))
        })
        .await
        .map_err(|_| UpdateError::Interrupted)??;

        if request.secret != secret {
            return refuse(connection, &mut send, Answer::InvalidInvite).await;
        }
        match request.intent {
            Intent::Fetch => {
                let Some(bundle) = release.bundle() else {
                    return refuse(connection, &mut send, Answer::Unavailable).await;
                };
                let Ok(_permit) = self.uploads.try_acquire() else {
                    return refuse(connection, &mut send, Answer::Busy).await;
                };
                write_frame(&mut send, &Answer::Go).await?;
                let (ignored, _) = watch::channel(TransferState::Connecting);
                upload(&bundle, connection, &mut send, &ignored).await
            }
            Intent::Offer(header) => {
                self.consider(connection, &mut send, &mut recv, &header, request.name, release)
                    .await
            }
        }
    }

    /// Legt dem Host ein Angebot vor und nimmt das Paket nach Zustimmung an.
    async fn consider(
        &self,
        connection: &Connection,
        send: &mut SendStream,
        recv: &mut RecvStream,
        header: &[u8],
        from: PlayerName,
        release: &Release,
    ) -> Result<(), UpdateError> {
        // Erst die Signatur prüfen: Niemand kann den Host mit erfundenen
        // Versionen behelligen.
        let Ok(version) = BundleReceiver::check_offer(header, release) else {
            return refuse(connection, send, Answer::Declined).await;
        };
        let Ok(mut answers) = self.answers.try_lock() else {
            return refuse(connection, send, Answer::Busy).await;
        };
        // Bereits empfangen, der Host startet gleich neu.
        if *self.state.borrow() == Some(HostUpdate::Received) {
            return refuse(connection, send, Answer::Busy).await;
        }
        while answers.try_recv().is_ok() {}
        self.state.send_replace(Some(HostUpdate::Offered { from, version }));
        // Auch wenn dieser Task abgebrochen wird, darf keine Frage stehen bleiben.
        let _withdraw = Withdraw(&self.state);

        let accepted = tokio::select! {
            answer = timeout(ANSWER_TIMEOUT, answers.recv()) => matches!(answer, Ok(Some(true))),
            _ = connection.closed() => return Err(UpdateError::Interrupted),
        };
        if !accepted {
            return refuse(connection, send, Answer::Declined).await;
        }
        self.state.send_replace(Some(HostUpdate::Transferring { done: 0, total: 0 }));

        let (progress, mut updates) = watch::channel(TransferState::Connecting);
        let transfer = async {
            write_frame(send, &Answer::Go).await?;
            receive(recv, release, &progress).await
        };
        tokio::pin!(transfer);
        let result = loop {
            tokio::select! {
                result = &mut transfer => break result,
                Ok(()) = updates.changed() => {
                    if let TransferState::Transferring { done, total } = *updates.borrow_and_update() {
                        self.state.send_replace(Some(HostUpdate::Transferring { done, total }));
                    }
                }
            }
        };
        match result {
            Ok(update) => {
                put(&self.received, update);
                self.state.send_replace(Some(HostUpdate::Received));
                Ok(())
            }
            Err(error) => {
                self.state.send_replace(Some(HostUpdate::Failed(error.clone())));
                Err(error)
            }
        }
    }
}

/// Nimmt ein unbeantwortetes oder abgebrochenes Angebot zurück.
struct Withdraw<'a>(&'a watch::Sender<Option<HostUpdate>>);

impl Drop for Withdraw<'_> {
    fn drop(&mut self) {
        self.0.send_if_modified(|state| {
            let open =
                matches!(state, Some(HostUpdate::Offered { .. } | HostUpdate::Transferring { .. }));
            if open {
                *state = None;
            }
            open
        });
    }
}

async fn refuse(
    connection: &Connection,
    send: &mut SendStream,
    answer: Answer,
) -> Result<(), UpdateError> {
    write_frame(send, &answer).await?;
    send.finish().ok();
    // Der Empfänger schließt, sobald er die Antwort gelesen hat.
    timeout(Duration::from_secs(3), connection.closed()).await.ok();
    Ok(())
}

/// Schickt das ganze Paket und wartet, bis der Empfänger es bestätigt.
async fn upload(
    bundle: &Bundle,
    connection: &Connection,
    send: &mut SendStream,
    progress: &watch::Sender<TransferState>,
) -> Result<(), UpdateError> {
    let total = bundle.size();
    let mut file = tokio::fs::File::open(bundle.path()).await?.take(total);
    let mut buffer = vec![0; CHUNK];
    let mut done = 0;
    loop {
        let length = file.read(&mut buffer).await?;
        let Some(chunk) = buffer.get(..length).filter(|chunk| !chunk.is_empty()) else { break };
        timeout(STALL_TIMEOUT, send.write_all(chunk))
            .await
            .map_err(|_| UpdateError::Interrupted)?
            .map_err(io::Error::other)?;
        done += length as u64;
        progress.send_replace(TransferState::Transferring { done, total });
    }
    send.finish().map_err(io::Error::other)?;
    // Der Empfänger schließt erst nach erfolgreicher Prüfung mit `Left`.
    let closed =
        timeout(STALL_TIMEOUT, connection.closed()).await.map_err(|_| UpdateError::Interrupted)?;
    if CloseCode::Left.matches(&closed) { Ok(()) } else { Err(UpdateError::Interrupted) }
}

/// Empfängt und prüft ein Paket. Geschrieben wird erst nach geprüfter Signatur.
async fn receive(
    recv: &mut RecvStream,
    release: &Release,
    progress: &watch::Sender<TransferState>,
) -> Result<StagedUpdate, UpdateError> {
    let header = timeout(STALL_TIMEOUT, async {
        let mut prefix = [0; PREFIX_LENGTH];
        recv.read_exact(&mut prefix).await.map_err(io::Error::other)?;
        let mut header = prefix.to_vec();
        header.resize(header_length(&prefix)?, 0);
        let body = header.get_mut(PREFIX_LENGTH..).unwrap_or_default();
        recv.read_exact(body).await.map_err(io::Error::other)?;
        Ok::<_, UpdateError>(header)
    })
    .await
    .map_err(|_| UpdateError::Interrupted)??;

    let mut receiver = BundleReceiver::start(header, release)?;
    let mut buffer = vec![0; CHUNK];
    loop {
        let (done, total) = receiver.progress();
        progress.send_replace(TransferState::Transferring { done, total });
        let length = timeout(STALL_TIMEOUT, recv.read(&mut buffer))
            .await
            .map_err(|_| UpdateError::Interrupted)?
            .map_err(io::Error::other)?;
        let Some(chunk) = length.and_then(|length| buffer.get(..length)) else { break };
        // Festplattenzugriffe sollen die übrigen Verbindungen nicht aufhalten.
        tokio::task::block_in_place(|| receiver.write(chunk))?;
    }
    Ok(tokio::task::block_in_place(|| receiver.finish())?)
}
