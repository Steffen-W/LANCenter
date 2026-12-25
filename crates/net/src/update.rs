//! Weitergabe signierter Updates zwischen Mitgliedern.
//!
//! Der Kanal hat eine eigene Protokollkennung, die sich nie ändert. So können sich
//! auch Versionen aktualisieren, die nicht mehr zusammen spielen können. Zutritt
//! hat nur, wer das Geheimnis der Gruppe kennt; ob ein Paket echt ist, entscheidet
//! allein die Signatur des Entwicklers (siehe `lancenter-update`).

use std::{
    fmt, io,
    sync::{Arc, Mutex, PoisonError},
    time::Duration,
};

use iroh::{
    Endpoint, EndpointAddr,
    endpoint::{Connection, RecvStream, SendStream},
};
use lancenter_update::{
    Bundle, BundleError, BundleReceiver, PREFIX_LENGTH, Release, StagedUpdate, Version,
    header_length,
};
use serde::{Deserialize, Serialize};
use tokio::{
    io::AsyncReadExt,
    sync::{OwnedSemaphorePermit, Semaphore, watch},
    time::timeout,
};
use tokio_util::sync::{CancellationToken, DropGuard};

use crate::{
    PlayerName,
    contact::Contact,
    dial::Reception,
    endpoint::connect,
    group::Dialed,
    invite::Secret,
    protocol::{CloseCode, HANDSHAKE_TIMEOUT, RejectReason, read_frame, write_frame},
};

/// Darf sich nie ändern, ebenso wenig wie die Nachrichten in dieser Datei.
pub(crate) const UPDATE_ALPN: &[u8] = b"lancenter-update/1";

/// So lange darf die Übertragung ohne neue Daten stocken.
const STALL_TIMEOUT: Duration = Duration::from_secs(30);
const CHUNK: usize = 64 * 1024;
/// Gleichzeitige Übertragungen, damit laufende Spiele nicht zu sehr leiden.
const MAX_UPLOADS: usize = 2;

#[derive(Debug, Serialize, Deserialize)]
struct Request {
    secret: Secret,
    intent: Intent,
}

#[derive(Debug, Serialize, Deserialize)]
enum Intent {
    /// „Schick mir dein Paket.“
    Fetch,
    /// „Das bin ich, und diese Version habe ich.“
    Introduce { version: Version, contact: Contact },
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
enum Answer {
    /// Das Paket folgt.
    Go,
    Unavailable,
    InvalidInvite,
    Busy,
    /// Antwort auf `Introduce`.
    Version {
        version: Version,
        name: PlayerName,
    },
}

#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum UpdateError {
    #[error("Das Mitglied ist nicht erreichbar")]
    Unreachable,
    #[error("Das Mitglied ist nicht mehr in dieser Gruppe")]
    InvalidInvite,
    #[error("Das Mitglied hat kein Update-Paket zum Weitergeben")]
    Unavailable,
    #[error("Das Mitglied versorgt gerade schon andere, bitte gleich noch einmal")]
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

/// Protokolliert die Ursache; angezeigt wird nur, dass es nicht geklappt hat.
fn interrupted(error: impl fmt::Display) -> UpdateError {
    tracing::info!(%error, "Update-Verbindung gestört");
    UpdateError::Interrupted
}

/// Wartet höchstens so lange auf eine Antwort der Gegenseite.
async fn within<T, E: fmt::Display>(
    limit: Duration,
    work: impl Future<Output = Result<T, E>>,
) -> Result<T, UpdateError> {
    timeout(limit, work).await.map_err(interrupted)?.map_err(interrupted)
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TransferState {
    Connecting,
    Transferring {
        done: u64,
        total: u64,
    },
    /// Vollständig empfangen und geprüft, siehe [`Transfer::take_update`].
    Received,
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

impl TransferDriver {
    pub(crate) fn fail(&self, error: UpdateError) {
        self.state.send_replace(TransferState::Failed(error));
    }
}

/// Lädt das Paket eines anderen Mitglieds.
pub(crate) async fn fetch(
    endpoint: Endpoint,
    addr: EndpointAddr,
    secret: Secret,
    release: Arc<Release>,
    driver: TransferDriver,
) {
    let exchange = async {
        let connection =
            connect(&endpoint, &addr, &[UPDATE_ALPN]).await.ok_or(UpdateError::Unreachable)?;
        let (mut send, mut recv) = connection.open_bi().await.map_err(interrupted)?;
        let request = Request { secret, intent: Intent::Fetch };
        write_frame(&mut send, &request).await.map_err(interrupted)?;
        match within(HANDSHAKE_TIMEOUT, read_frame(&mut recv)).await? {
            Answer::Go => {}
            Answer::Unavailable => return Err(UpdateError::Unavailable),
            Answer::InvalidInvite => return Err(UpdateError::InvalidInvite),
            Answer::Busy => return Err(UpdateError::Busy),
            Answer::Version { .. } => return Err(UpdateError::Interrupted),
        }
        let update = receive(&mut recv, &release, &driver.state).await?;
        CloseCode::Delivered.close(&connection);
        Ok(update)
    };
    match driver.cancel.run_until_cancelled(exchange).await {
        None => {}
        Some(Ok(update)) => {
            tracing::info!(version = %update.version(), "Update empfangen");
            put(&driver.received, update);
            driver.state.send_replace(TransferState::Received);
        }
        Some(Err(error)) => {
            tracing::warn!(%error, "Update nicht empfangen");
            driver.fail(error);
        }
    }
}

/// Teilt dem Gegenüber die eigene Version mit und erfährt dessen.
pub(crate) async fn exchange_versions(
    connection: &Connection,
    secret: Secret,
    contact: Contact,
    version: Version,
) -> io::Result<Dialed> {
    let (mut send, mut recv) = connection.open_bi().await?;
    let intent = Intent::Introduce { version, contact };
    write_frame(&mut send, &Request { secret, intent }).await?;
    Ok(match read_frame(&mut recv).await? {
        Answer::Version { version, name } => Dialed::OtherVersion { version, name },
        Answer::InvalidInvite => Dialed::Rejected(RejectReason::InvalidInvite),
        _ => Dialed::Unreachable,
    })
}

/// Beantwortet Verbindungen des Update-Kanals.
pub(crate) struct UpdateService {
    uploads: Semaphore,
}

impl Default for UpdateService {
    fn default() -> Self {
        Self { uploads: Semaphore::new(MAX_UPLOADS) }
    }
}

impl UpdateService {
    /// Liefert das Gegenüber und dessen Version, falls es sich vorgestellt hat.
    /// `permit` begrenzt, wie viele Fremde gleichzeitig verbunden sein können. Es wird
    /// erst für die Übertragung frei, denn die bekommt nur, wer das Geheimnis kennt.
    pub(crate) async fn serve(
        &self,
        connection: &Connection,
        permit: OwnedSemaphorePermit,
        reception: &Reception,
    ) -> Option<(Contact, Version)> {
        let result = self.try_serve(connection, permit, reception).await;
        CloseCode::Rejected.close(connection);
        result
            .inspect_err(|error| tracing::info!(%error, "Update-Anfrage nicht erfüllt"))
            .ok()
            .flatten()
    }

    async fn try_serve(
        &self,
        connection: &Connection,
        permit: OwnedSemaphorePermit,
        reception: &Reception,
    ) -> Result<Option<(Contact, Version)>, UpdateError> {
        let (mut send, request) = within(HANDSHAKE_TIMEOUT, async {
            let (send, mut recv) = connection.accept_bi().await?;
            let request = read_frame::<Request>(&mut recv).await?;
            io::Result::Ok((send, request))
        })
        .await?;

        if request.secret != reception.secret {
            answer(connection, &mut send, Answer::InvalidInvite).await?;
            return Ok(None);
        }
        match request.intent {
            Intent::Introduce { version, contact } => {
                let (own, name) = (reception.release.version, reception.name.clone());
                answer(connection, &mut send, Answer::Version { version: own, name }).await?;
                Ok((contact.id() == connection.remote_id()).then_some((contact, version)))
            }
            Intent::Fetch => {
                let Some(bundle) = reception.release.bundle() else {
                    answer(connection, &mut send, Answer::Unavailable).await?;
                    return Ok(None);
                };
                let Ok(_upload) = self.uploads.try_acquire() else {
                    answer(connection, &mut send, Answer::Busy).await?;
                    return Ok(None);
                };
                drop(permit);
                write_frame(&mut send, &Answer::Go).await.map_err(interrupted)?;
                upload(&bundle, connection, &mut send).await?;
                Ok(None)
            }
        }
    }
}

/// Schickt eine kurze Antwort und wartet, bis sie angekommen ist.
async fn answer(
    connection: &Connection,
    send: &mut SendStream,
    answer: Answer,
) -> Result<(), UpdateError> {
    write_frame(send, &answer).await.map_err(interrupted)?;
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
) -> Result<(), UpdateError> {
    let total = bundle.size();
    let mut file = tokio::fs::File::open(bundle.path()).await.map_err(interrupted)?.take(total);
    let mut buffer = vec![0; CHUNK];
    loop {
        let length = file.read(&mut buffer).await.map_err(interrupted)?;
        let Some(chunk) = buffer.get(..length).filter(|chunk| !chunk.is_empty()) else { break };
        within(STALL_TIMEOUT, send.write_all(chunk)).await?;
    }
    send.finish().map_err(interrupted)?;
    // Der Empfänger schließt erst nach erfolgreicher Prüfung mit `Delivered`.
    let closed = timeout(STALL_TIMEOUT, connection.closed()).await.map_err(interrupted)?;
    if CloseCode::Delivered.matches(&closed) { Ok(()) } else { Err(UpdateError::Interrupted) }
}

/// Empfängt und prüft ein Paket. Geschrieben wird erst nach geprüfter Signatur.
async fn receive(
    recv: &mut RecvStream,
    release: &Release,
    progress: &watch::Sender<TransferState>,
) -> Result<StagedUpdate, UpdateError> {
    let mut prefix = [0; PREFIX_LENGTH];
    within(STALL_TIMEOUT, recv.read_exact(&mut prefix)).await?;
    let mut header = prefix.to_vec();
    header.resize(header_length(&prefix)?, 0);
    let body = header.get_mut(PREFIX_LENGTH..).unwrap_or_default();
    within(STALL_TIMEOUT, recv.read_exact(body)).await?;

    let mut receiver = BundleReceiver::start(header, release)?;
    let mut buffer = vec![0; CHUNK];
    loop {
        let (done, total) = receiver.progress();
        progress.send_replace(TransferState::Transferring { done, total });
        let length = within(STALL_TIMEOUT, recv.read(&mut buffer)).await?;
        let Some(chunk) = length.and_then(|length| buffer.get(..length)) else { break };
        // Festplattenzugriffe sollen die übrigen Verbindungen nicht aufhalten.
        tokio::task::block_in_place(|| receiver.write(chunk))?;
    }
    Ok(tokio::task::block_in_place(|| receiver.finish())?)
}

#[cfg(test)]
mod tests {
    use data_encoding::HEXLOWER;
    use iroh::SecretKey;

    use super::*;

    /// Schlägt dieser Test fehl, können sich ältere Versionen nicht mehr aktualisieren.
    #[test]
    fn message_formats_never_change() {
        let version = Version::new(0, 2, 202_612_251_935);
        let secret: Secret = postcard::from_bytes(&[9; 16]).unwrap();
        let addr = EndpointAddr::new(SecretKey::from_bytes(&[7; 32]).public())
            .with_ip_addr(([192, 168, 1, 20], 47800).into());
        let contact = Contact { addr, name: "Anna".into() };
        let introduce = Intent::Introduce { version, contact };
        for (intent, expected) in [
            (Intent::Fetch, "0909090909090909090909090909090900"),
            (
                introduce,
                "090909090909090909090909090909090100029fba86e5f20500ea4a6c63e29c520abef5507b132ec5f9954776aebebe7b92421eea691446d22c010100c0a80114b8f50204416e6e61",
            ),
        ] {
            let bytes = postcard::to_stdvec(&Request { secret, intent }).unwrap();
            assert_eq!(HEXLOWER.encode(&bytes), expected);
        }
        for (answer, expected) in [
            (Answer::Go, "00"),
            (Answer::Unavailable, "01"),
            (Answer::InvalidInvite, "02"),
            (Answer::Busy, "03"),
            (Answer::Version { version, name: "Anna".into() }, "0400029fba86e5f2050004416e6e61"),
        ] {
            assert_eq!(HEXLOWER.encode(&postcard::to_stdvec(&answer).unwrap()), expected);
        }
    }
}
