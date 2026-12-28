//! Weitergabe von Dateien zwischen Mitgliedern.
//!
//! Wer etwas anbietet, behält es auf seiner Festplatte und beantwortet Anfragen danach. Jeder
//! Download hat eine eigene Verbindung, damit er die der Spiele nicht aufhält. Sie darf jederzeit
//! abreißen: Der Empfänger nennt beim nächsten Versuch, ab welchem Byte ihm etwas fehlt.
//!
//! Zutritt hat nur, wer das Geheimnis der Gruppe kennt.

mod fetch;
mod pace;

use std::{
    collections::BTreeMap,
    io,
    sync::{
        Arc, Mutex, MutexGuard, PoisonError,
        atomic::{AtomicBool, Ordering},
    },
    time::Duration,
};

use iroh::endpoint::{Connection, SendStream};
use lancenter_files::{BlockError, BlockHeader, BlockReader, ContentId, Source};
use lancenter_update::Version;
use serde::{Deserialize, Serialize};
use tokio::{
    sync::{OwnedMutexGuard, OwnedSemaphorePermit, mpsc, watch},
    time::timeout,
};
use tokio_util::sync::CancellationToken;

pub use self::fetch::{Download, DownloadError, DownloadState, Progress};
pub(crate) use self::fetch::{DownloadDriver, Job, Route, channel, download};
use self::pace::Pace;
use crate::{
    group::MemberId,
    invite::Secret,
    protocol::{CloseCode, HANDSHAKE_TIMEOUT, PlayerName, read_frame, write_frame, write_last},
};

/// So viele Angebote kann jedes Mitglied gleichzeitig machen.
pub const MAX_OFFERS: usize = 8;

/// So lange darf die Übertragung ohne neue Daten stocken. Danach baut der Empfänger eine neue
/// Verbindung auf, denn die alte findet nach einem Funkloch oft nicht mehr zurück.
const STALL_TIMEOUT: Duration = Duration::from_secs(15);
/// Der Anbieter wartet etwas länger, damit der Empfänger entscheidet.
const SEND_TIMEOUT: Duration = Duration::from_secs(30);
/// In solchen Stücken wird geschrieben. Auch bei wenigen Kilobyte pro Sekunde geht jedes davon
/// rechtzeitig hinaus.
const CHUNK: usize = 8 * 1024;
/// So viele Blöcke liegen zwischen Festplatte und Netzwerk bereit.
const READY_BLOCKS: usize = 32;

/// Protokollkennung. Wie Spiele gibt es Dateien nur zwischen gleichen Versionen.
pub(crate) fn files_alpn(version: Version) -> Vec<u8> {
    format!("lancenter-files/{version}").into_bytes()
}

/// Anzeigename eines Angebots: ohne Steuerzeichen, gekürzt und nie leer.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(from = "String")]
pub struct OfferName(String);

impl OfferName {
    pub(crate) const MAX_CHARS: usize = 100;

    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl From<String> for OfferName {
    fn from(raw: String) -> Self {
        let name: String =
            raw.chars().filter(|&c| PlayerName::is_allowed(c)).take(Self::MAX_CHARS).collect();
        Self(if name.trim().is_empty() { "Ohne Namen".into() } else { name })
    }
}

/// Was ein Mitglied anbietet.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Offer {
    pub id: ContentId,
    pub name: OfferName,
    pub files: u32,
    pub bytes: u64,
}

impl Offer {
    fn of(source: &Source) -> Self {
        let manifest = source.manifest();
        Self {
            id: manifest.id(),
            name: manifest.name().into(),
            files: manifest.files(),
            bytes: manifest.bytes(),
        }
    }
}

/// Anfrage des Empfängers, die erste und einzige Nachricht.
#[derive(Debug, Serialize, Deserialize)]
struct Request {
    secret: Secret,
    id: ContentId,
    start: Start,
}

/// Was dem Empfänger als Nächstes fehlt.
#[derive(Debug, Clone, Copy, Serialize, Deserialize)]
enum Start {
    /// Das gepackte Verzeichnis ab diesem Byte und danach der ganze Inhalt.
    Manifest(u32),
    /// Der Inhalt ab diesem Byte.
    Content(u64),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
enum Answer {
    /// Es folgen Länge und Rest des Verzeichnisses, falls verlangt, und die Blöcke.
    Go,
    /// Das Angebot gibt es nicht oder nicht mehr.
    Gone,
    InvalidInvite,
}

/// Länge des gepackten Verzeichnisses.
type ManifestLength = [u8; 4];

/// Eigene Angebote und alles, was sich Übertragungen teilen.
pub(crate) struct Files {
    alpn: Vec<u8>,
    secret: Secret,
    shelf: Mutex<Vec<Shelved>>,
    takers_changed: AtomicBool,
    /// Je Inhalt, der gerade geladen wird, eine Sperre, siehe [`Self::turn`].
    turns: Mutex<BTreeMap<ContentId, Arc<tokio::sync::Mutex<()>>>>,
    /// Was der Anbieter noch nicht erfahren hat.
    problem: Mutex<Option<String>>,
    pace: Pace,
    /// Ändert sich der Wert, setzen alle Übertragungen mit einer neuen Verbindung fort.
    round: watch::Sender<u32>,
}

struct Shelved {
    offer: Offer,
    source: Arc<Source>,
    /// Wer gerade lädt, mit der Zahl seiner Verbindungen. Eine abgerissene kann noch eine Weile
    /// neben der neuen bestehen.
    takers: BTreeMap<MemberId, u32>,
    withdrawn: CancellationToken,
}

/// Warum ein neues Angebot nicht dazukam.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Refusal {
    Known,
    Full,
}

impl Files {
    pub(crate) fn new(version: Version, secret: Secret) -> Self {
        Self {
            alpn: files_alpn(version),
            secret,
            shelf: Mutex::default(),
            takers_changed: AtomicBool::new(false),
            turns: Mutex::default(),
            problem: Mutex::default(),
            pace: Pace::default(),
            round: watch::Sender::new(0),
        }
    }

    pub(crate) fn alpn(&self) -> &[u8] {
        &self.alpn
    }

    /// Solange gespielt wird, nehmen Übertragungen Rücksicht. `delay` nennt dann, wie viel länger
    /// als sonst die Pakete des Spiels gerade unterwegs sind.
    pub(crate) fn be_gentle(&self, delay: Option<Duration>) {
        if self.pace.follow(delay) {
            // Was schon unterwegs ist oder bereitliegt, hielte das Spiel noch lange auf.
            self.renew();
        }
    }

    pub(crate) fn is_at_lowest_pace(&self) -> bool {
        self.pace.is_lowest()
    }

    /// Lässt alle Übertragungen sofort mit einer neuen Verbindung weitermachen.
    pub(crate) fn renew(&self) {
        self.round.send_modify(|round| *round = round.wrapping_add(1));
    }

    /// Endet beim nächsten [`Self::renew`] nach diesem Aufruf, auch wenn erst später jemand
    /// darauf wartet.
    fn renewed(&self) -> impl Future<Output = ()> + use<> {
        let mut round = self.round.subscribe();
        async move {
            round.changed().await.ok();
        }
    }

    /// Wartet, bis kein anderer Download denselben Inhalt mehr auf der Festplatte bearbeitet.
    async fn turn(&self, id: ContentId) -> OwnedMutexGuard<()> {
        let turn = {
            let mut turns = self.turns.lock().unwrap_or_else(PoisonError::into_inner);
            turns.retain(|_, turn| Arc::strong_count(turn) > 1);
            turns.entry(id).or_default().clone()
        };
        turn.lock_owned().await
    }

    fn problem(&self) -> MutexGuard<'_, Option<String>> {
        self.problem.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Meldung für den Anbieter, falls sich ein Angebot nicht mehr weitergeben lässt.
    pub(crate) fn take_problem(&self) -> Option<String> {
        self.problem().take()
    }

    fn shelf(&self) -> MutexGuard<'_, Vec<Shelved>> {
        self.shelf.lock().unwrap_or_else(PoisonError::into_inner)
    }

    pub(crate) fn add(&self, source: Source) -> Result<Offer, Refusal> {
        let offer = Offer::of(&source);
        let mut offered = self.shelf();
        if offered.iter().any(|shelved| shelved.offer.id == offer.id) {
            return Err(Refusal::Known);
        }
        if offered.len() >= MAX_OFFERS {
            return Err(Refusal::Full);
        }
        offered.push(Shelved {
            offer: offer.clone(),
            source: Arc::new(source),
            takers: BTreeMap::new(),
            withdrawn: CancellationToken::new(),
        });
        Ok(offer)
    }

    /// Beendet auch laufende Übertragungen.
    pub(crate) fn withdraw(&self, id: ContentId) {
        self.shelf().retain(|shelved| {
            let stays = shelved.offer.id != id;
            if !stays {
                shelved.withdrawn.cancel();
            }
            stays
        });
    }

    /// Eigene Angebote und wie viele Mitglieder jedes gerade laden.
    pub(crate) fn offers(&self) -> Vec<(Offer, usize)> {
        self.shelf().iter().map(|shelved| (shelved.offer.clone(), shelved.takers.len())).collect()
    }

    /// Ob seit dem letzten Aufruf jemand begonnen oder aufgehört hat zu laden.
    pub(crate) fn takers_changed(&self) -> bool {
        self.takers_changed.swap(false, Ordering::Relaxed)
    }

    /// Beantwortet eine Anfrage. `permit` begrenzt, wie viele Fremde gleichzeitig verbunden sein
    /// können, und wird frei, sobald das Gegenüber das Geheimnis genannt hat.
    pub(crate) async fn serve(
        self: &Arc<Self>,
        connection: &Connection,
        permit: OwnedSemaphorePermit,
    ) {
        let served = tokio::select! {
            served = self.try_serve(connection, permit) => served,
            () = self.renewed() => Ok(()),
        };
        if let Err(error) = served {
            tracing::info!(peer = %connection.remote_id().fmt_short(), %error, "Weitergabe beendet");
        }
        CloseCode::Rejected.close(connection);
    }

    async fn try_serve(
        self: &Arc<Self>,
        connection: &Connection,
        permit: OwnedSemaphorePermit,
    ) -> io::Result<()> {
        let introduction = async {
            let (send, mut recv) = connection.accept_bi().await?;
            io::Result::Ok((send, read_frame::<Request>(&mut recv).await?))
        };
        let (mut send, request) = timeout(HANDSHAKE_TIMEOUT, introduction).await??;
        if request.secret != self.secret {
            return write_last(connection, &mut send, &Answer::InvalidInvite).await;
        }
        drop(permit);
        let Some(taking) = Taking::begin(self, request.id, connection.remote_id()) else {
            return write_last(connection, &mut send, &Answer::Gone).await;
        };
        write_frame(&mut send, &Answer::Go).await?;
        tokio::select! {
            result = self.send(&mut send, &taking.source, request.start) => result?,
            () = taking.withdrawn.cancelled() => return Ok(()),
        }
        send.finish().ok();
        // Der Empfänger schließt, sobald er alles hat. Auf einer langsamen Leitung ist noch viel
        // unterwegs. Antwortet niemand mehr, endet die Verbindung von selbst.
        connection.closed().await;
        Ok(())
    }

    async fn send(
        &self,
        send: &mut SendStream,
        source: &Arc<Source>,
        start: Start,
    ) -> io::Result<()> {
        if let Start::Manifest(from) = start {
            let source = source.clone();
            let packed = tokio::task::spawn_blocking(move || source.manifest().pack()).await??;
            let length = u32::try_from(packed.len()).map_err(io::Error::other)?;
            self.write_all(send, &length.to_be_bytes()).await?;
            let rest = packed.get(from as usize..).unwrap_or_default();
            self.write_all(send, rest).await?;
        }
        let position = match start {
            Start::Manifest(_) => 0,
            Start::Content(position) => position,
        };
        let mut blocks = read_ahead(source.clone(), position);
        while let Some(block) = blocks.recv().await {
            match block {
                Ok(block) => self.write_all(send, &block).await?,
                Err(error) => {
                    tracing::warn!(%error, "Angebot nicht mehr lesbar");
                    let problem = match error {
                        BlockError::Changed => "hat sich geändert, bitte neu anbieten",
                        _ => "lässt sich nicht mehr ganz lesen, bitte neu anbieten",
                    };
                    let name = OfferName::from(source.manifest().name());
                    *self.problem() = Some(format!("„{}“ {problem}", name.as_str()));
                    self.write_all(send, &BlockHeader::failure(&error)).await?;
                }
            }
        }
        Ok(())
    }

    async fn write_all(&self, send: &mut SendStream, bytes: &[u8]) -> io::Result<()> {
        for chunk in bytes.chunks(CHUNK) {
            self.pace.wait(chunk.len()).await;
            timeout(SEND_TIMEOUT, send.write_all(chunk)).await??;
        }
        Ok(())
    }
}

/// Liest und packt in einem eigenen Thread, während die vorigen Blöcke unterwegs sind. Nach einem
/// Fehler kommt nichts mehr.
fn read_ahead(source: Arc<Source>, position: u64) -> mpsc::Receiver<Result<Vec<u8>, BlockError>> {
    let (ready, blocks) = mpsc::channel(READY_BLOCKS);
    tokio::task::spawn_blocking(move || {
        let mut reader = match BlockReader::new(source, position) {
            Ok(reader) => reader,
            Err(error) => return drop(ready.blocking_send(Err(error.into()))),
        };
        while let Some(block) = reader.next_block().transpose() {
            let failed = block.is_err();
            if ready.blocking_send(block).is_err() || failed {
                break;
            }
        }
    });
    blocks
}

/// Zählt ein Mitglied mit, solange es lädt.
struct Taking<'a> {
    files: &'a Files,
    id: ContentId,
    member: MemberId,
    source: Arc<Source>,
    withdrawn: CancellationToken,
}

impl<'a> Taking<'a> {
    fn begin(files: &'a Files, id: ContentId, member: MemberId) -> Option<Self> {
        let mut shelf = files.shelf();
        let shelved = shelf.iter_mut().find(|shelved| shelved.offer.id == id)?;
        *shelved.takers.entry(member).or_default() += 1;
        files.takers_changed.store(true, Ordering::Relaxed);
        let (source, withdrawn) = (shelved.source.clone(), shelved.withdrawn.clone());
        Some(Self { files, id, member, source, withdrawn })
    }
}

impl Drop for Taking<'_> {
    fn drop(&mut self) {
        self.files.takers_changed.store(true, Ordering::Relaxed);
        let mut offered = self.files.shelf();
        let Some(shelved) = offered.iter_mut().find(|shelved| shelved.offer.id == self.id) else {
            return;
        };
        if let Some(count) = shelved.takers.get_mut(&self.member) {
            *count = count.saturating_sub(1);
            if *count == 0 {
                shelved.takers.remove(&self.member);
            }
        }
    }
}
