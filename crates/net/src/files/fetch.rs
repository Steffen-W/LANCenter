//! Seite des Empfängers: lädt ein Angebot, notfalls in vielen Anläufen.

use std::{
    fmt, io, mem,
    path::{Path, PathBuf},
    sync::{
        Arc,
        atomic::{AtomicBool, AtomicU64, Ordering::Relaxed},
    },
    time::{Duration, Instant},
};

use iroh::{Endpoint, EndpointAddr, endpoint::RecvStream};
use lancenter_files::{
    BlockError, BlockHeader, ContentId, HEADER_LENGTH, MAX_MANIFEST, Manifest, Meter, Speed, Store,
    StoreError,
};
use tokio::{
    sync::{mpsc, watch},
    task::{JoinError, JoinHandle},
    time::{MissedTickBehavior, interval, sleep, timeout},
};
use tokio_util::sync::{CancellationToken, DropGuard};

use super::{Answer, Files, ManifestLength, Pace, READY_BLOCKS, Request, STALL_TIMEOUT, Start};
use crate::{
    endpoint::connect_transfer,
    protocol::{CloseCode, HANDSHAKE_TIMEOUT, read_frame, write_frame},
};

/// Pause nach einem Abbruch. Sie verdoppelt sich, solange kein Versuch vorankommt. Lang wird sie
/// nie, denn ein Funkloch endet ohne Ankündigung.
const FIRST_PAUSE: Duration = Duration::from_millis(250);
const LAST_PAUSE: Duration = Duration::from_secs(8);
/// So lange wartet ein Download, bis ein voriger mit demselben Inhalt aufgeräumt hat: gleich nach
/// „Abbrechen“, aber auch nach einem Neustart oder einem Wechsel der Gruppe.
const PATIENCE: Duration = Duration::from_secs(10);
/// Nach so vielen Sekunden ohne ein einziges Byte gilt der Download als unterbrochen, gleich ob die
/// Verbindung noch besteht. Kürzere Pausen sind auf einer langsamen Leitung normal.
const SILENCE: u32 = 3;
/// So oft erfährt die Oberfläche vom Fortschritt.
const TICKS_PER_SECOND: u32 = 4;

/// Warum ein Download endgültig nicht weitergeht.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum DownloadError {
    #[error("Wird nicht mehr angeboten")]
    Gone,
    #[error("Das Mitglied gehört nicht mehr zur Gruppe")]
    MemberLeft,
    #[error("Beim Anbieter hat sich eine Datei geändert, er muss neu anbieten")]
    Changed,
    #[error("Beim Anbieter lässt sich eine Datei nicht lesen, er muss neu anbieten")]
    Unreadable,
    #[error("Die empfangenen Daten sind ungültig")]
    Damaged,
    #[error("{0}")]
    Store(String),
}

impl From<StoreError> for DownloadError {
    fn from(error: StoreError) -> Self {
        match error {
            StoreError::Damaged => Self::Damaged,
            error => Self::Store(error.to_string()),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum DownloadState {
    /// Es besteht keine Verbindung. Sobald wieder eine möglich ist, geht es von selbst weiter.
    Connecting,
    Loading,
    /// Alles ist da und bekommt seinen endgültigen Platz.
    Finishing,
    /// Fertig; hier liegt es.
    Done(PathBuf),
    /// Was schon da ist, bleibt für einen neuen Versuch liegen.
    Failed(DownloadError),
}

#[derive(Debug, Clone, PartialEq)]
pub struct Progress {
    pub state: DownloadState,
    pub done: u64,
    pub total: u64,
    pub speed: Speed,
}

/// Ein Download. Wird er verworfen, hält er an und lässt sich später fortsetzen.
pub struct Download {
    progress: watch::Receiver<Progress>,
    discard: Arc<AtomicBool>,
    _cancel_on_drop: DropGuard,
}

impl Download {
    pub fn progress(&self) -> Progress {
        self.progress.borrow().clone()
    }

    /// Ob noch etwas übertragen wird oder werden soll.
    pub fn is_running(&self) -> bool {
        !matches!(self.progress.borrow().state, DownloadState::Done(_) | DownloadState::Failed(_))
    }

    /// Bricht ab und löscht, was schon da ist, auch nach einem Fehler. Ein fertiger Download
    /// bleibt.
    pub fn discard(self) {
        self.discard.store(true, Relaxed);
    }
}

pub(crate) struct DownloadDriver {
    progress: watch::Sender<Progress>,
    discard: Arc<AtomicBool>,
    cancel: CancellationToken,
}

pub(crate) fn channel() -> (Download, DownloadDriver) {
    let (progress_tx, progress) = watch::channel(Progress {
        state: DownloadState::Connecting,
        done: 0,
        total: 0,
        speed: Speed::default(),
    });
    let discard = Arc::new(AtomicBool::new(false));
    let cancel = CancellationToken::new();
    (
        Download {
            progress,
            discard: discard.clone(),
            _cancel_on_drop: cancel.clone().drop_guard(),
        },
        DownloadDriver { progress: progress_tx, discard, cancel },
    )
}

impl DownloadDriver {
    fn show(&self, state: DownloadState) {
        self.progress.send_modify(|progress| progress.state = state);
    }

    pub(crate) fn fail(&self, error: DownloadError) {
        self.show(DownloadState::Failed(error));
    }
}

/// Wie der Anbieter gerade zu erreichen ist. Unterwegs ändert sich das.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Route {
    pub addr: EndpointAddr,
    /// Nummer der bestehenden Verbindung in der Gruppe.
    pub link: Option<u64>,
}

/// Was geladen werden soll.
pub(crate) struct Job {
    pub endpoint: Endpoint,
    pub files: Arc<Files>,
    pub id: ContentId,
    /// Laut Angebot, bis das Verzeichnis da ist.
    pub total: u64,
    pub folder: PathBuf,
    /// Endet, wenn das Mitglied nicht mehr zur Gruppe gehört.
    pub route: watch::Receiver<Route>,
    /// Die Gruppe endet.
    pub cancel: CancellationToken,
}

/// Warum ein einzelner Anlauf endete.
enum Setback {
    /// Ein neuer Versuch lohnt sich.
    Interrupted(String),
    Fatal(DownloadError),
}

impl Setback {
    fn interrupted(error: impl fmt::Display) -> Self {
        Self::Interrupted(error.to_string())
    }
}

impl From<DownloadError> for Setback {
    fn from(error: DownloadError) -> Self {
        Self::Fatal(error)
    }
}

impl From<StoreError> for Setback {
    fn from(error: StoreError) -> Self {
        Self::Fatal(error.into())
    }
}

/// Zählerstände für die Anzeige.
#[derive(Default)]
struct Counters {
    /// Ob es schon einmal eine Verbindung gab.
    started: AtomicBool,
    /// Bytes auf der Leitung.
    received: AtomicU64,
    /// Stelle im Inhalt, bis zu der alles empfangen ist.
    position: AtomicU64,
    total: AtomicU64,
}

/// Schreibt in einem eigenen Thread, damit eine langsame Festplatte keine Verbindung aufhält.
struct Writer {
    blocks: mpsc::Sender<(BlockHeader, Vec<u8>)>,
    task: JoinHandle<(Store, Result<(), StoreError>)>,
}

impl Writer {
    fn start(mut store: Store) -> Self {
        let (blocks, mut waiting) = mpsc::channel(READY_BLOCKS);
        let task = tokio::task::spawn_blocking(move || {
            while let Some((header, packed)) = waiting.blocking_recv() {
                if let Err(error) = store.write(header, packed) {
                    return (store, Err(error));
                }
            }
            (store, Ok(()))
        });
        Self { blocks, task }
    }

    /// Wartet, bis alles geschrieben ist.
    async fn close(self) -> Option<(Store, Result<(), StoreError>)> {
        drop(self.blocks);
        self.task.await.ok()
    }
}

/// Stand auf der Festplatte.
///
/// Eine begonnene Arbeit läuft auch weiter, wenn niemand mehr auf sie wartet, und hält so lange die
/// Sperre des Downloads. Sie bleibt deshalb hier, bis ihr Ergebnis abgeholt ist, auch wenn der
/// Anlauf oder der ganze Download unterdessen endet.
#[derive(Default)]
enum Disk {
    #[default]
    Empty,
    /// Ein Download wird angelegt oder ein früherer gesucht.
    Opening(JoinHandle<Result<Option<Store>, StoreError>>),
    Writing(Writer),
    /// Alles ist empfangen, der Rest wird geschrieben und umbenannt.
    Finishing(JoinHandle<Result<PathBuf, StoreError>>),
}

/// Was beim Anhalten auf der Festplatte liegt.
enum Remains {
    Nothing,
    Partial(Box<Store>),
    Complete(PathBuf),
}

impl Disk {
    fn open(&mut self, work: impl FnOnce() -> Result<Option<Store>, StoreError> + Send + 'static) {
        *self = Self::Opening(tokio::task::spawn_blocking(work));
    }

    /// Wartet auf [`Self::open`], falls das noch läuft.
    async fn opened(&mut self, counters: &Counters) -> Result<(), DownloadError> {
        let Self::Opening(task) = self else { return Ok(()) };
        let result = task.await;
        *self = Self::Empty;
        if let Some(store) = result.map_err(|error| crashed(&error))?? {
            counters.position.store(store.position(), Relaxed);
            counters.total.store(store.manifest().bytes(), Relaxed);
            *self = Self::Writing(Writer::start(store));
        }
        Ok(())
    }

    async fn finish(&mut self) -> Result<PathBuf, DownloadError> {
        let Self::Writing(writer) = mem::take(self) else { return Err(DownloadError::Damaged) };
        *self = Self::Finishing(tokio::spawn(async move {
            let (store, written) = writer.close().await.ok_or(StoreError::Damaged)?;
            written?;
            let finish = tokio::task::spawn_blocking(move || store.finish());
            finish.await.map_err(|error| StoreError::Io(io::Error::other(error)))?
        }));
        let Self::Finishing(task) = self else { return Err(DownloadError::Damaged) };
        let result = task.await;
        *self = Self::Empty;
        Ok(result.map_err(|error| crashed(&error))??)
    }

    /// Wartet, bis nichts mehr läuft.
    async fn stop(self) -> Remains {
        match self {
            Self::Empty => Remains::Nothing,
            Self::Opening(task) => match task.await {
                Ok(Ok(Some(store))) => Remains::Partial(Box::new(store)),
                _ => Remains::Nothing,
            },
            Self::Writing(writer) => match writer.close().await {
                Some((store, _)) => Remains::Partial(Box::new(store)),
                None => Remains::Nothing,
            },
            Self::Finishing(task) => match task.await {
                Ok(Ok(path)) => Remains::Complete(path),
                _ => Remains::Nothing,
            },
        }
    }
}

fn crashed(error: &JoinError) -> DownloadError {
    DownloadError::Store(error.to_string())
}

/// Lädt, bis alles da ist, der Download abgebrochen wird oder es endgültig nicht weitergeht.
pub(crate) async fn download(mut job: Job, driver: DownloadDriver) {
    // Wer hier abbricht, hat noch nichts angelegt. Was da ist, gehört dem vorigen Download.
    let turn = tokio::select! {
        biased;
        () = driver.cancel.cancelled() => return,
        () = job.cancel.cancelled() => return,
        turn = timeout(PATIENCE, job.files.turn(job.id)) => turn,
    };
    let Ok(turn) = turn else {
        return driver.fail(StoreError::Busy.into());
    };
    let counters = Counters::default();
    counters.total.store(job.total, Relaxed);
    let mut disk = Disk::default();
    let mut manifest = Vec::new();
    let (id, folder, cancel) = (job.id, job.folder.clone(), job.cancel.clone());
    tracing::info!(%id, folder = %folder.display(), "Download beginnt");
    let old = folder.clone();
    // Darauf wartet niemand.
    tokio::task::spawn_blocking(move || Store::clean_up(&old));
    let result = tokio::select! {
        biased;
        () = driver.cancel.cancelled() => None,
        () = cancel.cancelled() => None,
        () = observe(&counters, &driver.progress) => None,
        result = job.run(&counters, &driver, &mut manifest, &mut disk) => Some(result),
    };
    // Auch nach einem Abbruch gehört erst auf die Festplatte, was schon empfangen ist.
    let remains = disk.stop().await;
    let discard = result.is_none() && driver.discard.load(Relaxed);
    let tidy = tokio::task::spawn_blocking(move || match remains {
        Remains::Partial(store) if discard => Some(store.discard()),
        Remains::Partial(mut store) => {
            if let Err(error) = store.save() {
                tracing::warn!(%error, "Stand des Downloads nicht gesichert");
            }
            None
        }
        // Fertig geworden, während jemand auf „Abbrechen“ klickte.
        Remains::Complete(path) if discard => Some(Store::discard_finished(&folder, id, &path)),
        Remains::Nothing if discard => Some(Store::discard_stopped(&folder, id)),
        Remains::Nothing | Remains::Complete(_) => None,
    });
    let discarded = tidy.await.ok().flatten();
    drop(turn);
    if let Some(discarded) = discarded {
        tokio::task::spawn_blocking(|| discarded.delete()).await.ok();
    }
    match result {
        None => tracing::info!(%id, discard, "Download angehalten"),
        Some(Ok(path)) => {
            tracing::info!(%id, path = %path.display(), "Download fertig");
            driver.progress.send_modify(|progress| {
                progress.done = progress.total;
                progress.state = DownloadState::Done(path);
            });
        }
        Some(Err(error)) => {
            tracing::warn!(%id, %error, "Download gescheitert");
            driver.fail(error);
            // Ein neuer Versuch setzt den Teilstand fort. Vielleicht will ihn aber niemand mehr.
            tokio::select! {
                () = driver.cancel.cancelled() => {}
                () = cancel.cancelled() => {}
            }
            // Lädt ein anderer Download gerade denselben Inhalt, gehört der Teilstand jetzt ihm.
            if driver.discard.load(Relaxed)
                && let Ok(turn) = timeout(Duration::ZERO, job.files.turn(id)).await
            {
                let folder = job.folder;
                let work = move || {
                    let discarded = Store::discard_stopped(&folder, id);
                    drop(turn);
                    discarded.delete();
                };
                tokio::task::spawn_blocking(work).await.ok();
            }
        }
    }
}

/// Wartet notfalls auf ein Programm oder eine Gruppe, die gerade erst endet.
fn resume_patiently(folder: &Path, id: ContentId) -> Result<Option<Store>, StoreError> {
    let started = Instant::now();
    loop {
        match Store::resume(folder, id) {
            Err(StoreError::Busy) if started.elapsed() < PATIENCE => {
                std::thread::sleep(Duration::from_millis(50));
            }
            result => return result,
        }
    }
}

/// Misst das Tempo und meldet den Fortschritt. Endet nie von selbst.
async fn observe(counters: &Counters, progress: &watch::Sender<Progress>) {
    let mut meter = Meter::default();
    let mut before = None;
    let mut silent = 0;
    let mut ticks = interval(Duration::from_secs(1) / TICKS_PER_SECOND);
    ticks.set_missed_tick_behavior(MissedTickBehavior::Skip);
    let mut tick = 0;
    loop {
        ticks.tick().await;
        let received = counters.received.load(Relaxed);
        let position = counters.position.load(Relaxed);
        let total = counters.total.load(Relaxed);
        // Ist alles empfangen, gibt es nichts mehr zu messen.
        if tick == 0 && (position < total || received == 0) {
            // Ein fortgesetzter Download beginnt nicht mit einem Sprung im Tempo.
            let (last_received, last_position) = before.unwrap_or((received, position));
            let advance = (received - last_received, position.saturating_sub(last_position));
            silent = if advance.0 == 0 { silent + 1 } else { 0 };
            let connected = counters.started.load(Relaxed) && silent < SILENCE;
            meter.record(connected.then_some(advance));
            before = (position > 0 || received > 0).then_some((received, position));
        }
        tick = (tick + 1) % TICKS_PER_SECOND;
        progress.send_modify(|progress| {
            progress.done = position;
            progress.total = total;
            progress.speed = meter.speed(total.saturating_sub(position));
        });
    }
}

impl Job {
    async fn run(
        &mut self,
        counters: &Counters,
        driver: &DownloadDriver,
        manifest: &mut Vec<u8>,
        disk: &mut Disk,
    ) -> Result<PathBuf, DownloadError> {
        let (id, folder) = (self.id, self.folder.clone());
        disk.open(move || {
            let store = resume_patiently(&folder, id)?;
            if let Some(store) = &store {
                let position = store.position();
                tracing::info!(%id, position, "Früherer Download wird fortgesetzt");
            }
            Ok(store)
        });
        let mut pause = FIRST_PAUSE;
        loop {
            disk.opened(counters).await?;
            let before = counters.received.load(Relaxed);
            let link = self.route.borrow_and_update().link;
            let attempt = self.attempt(link, counters, driver, manifest, disk).await;
            match attempt {
                Ok(()) => break,
                Err(Setback::Fatal(error)) => return Err(error),
                Err(Setback::Interrupted(reason)) => {
                    let position = counters.position.load(Relaxed);
                    tracing::info!(%id, reason, position, "Download unterbrochen");
                    if counters.received.load(Relaxed) > before {
                        pause = FIRST_PAUSE;
                    }
                }
            }
            driver.show(DownloadState::Connecting);
            tokio::select! {
                () = sleep(pause) => {}
                () = relinked(&mut self.route, link) => {}
            }
            if self.route.has_changed().is_err() {
                return Err(DownloadError::MemberLeft);
            }
            pause = (2 * pause).min(LAST_PAUSE);
        }
        driver.show(DownloadState::Finishing);
        disk.finish().await
    }

    /// Ein Anlauf mit einer Verbindung. Gelingt er, ist alles empfangen.
    async fn attempt(
        &mut self,
        link: Option<u64>,
        counters: &Counters,
        driver: &DownloadDriver,
        manifest: &mut Vec<u8>,
        disk: &mut Disk,
    ) -> Result<(), Setback> {
        let renewed = self.files.renewed();
        let addr = self.route.borrow().addr.clone();
        let connection = tokio::select! {
            connection = connect_transfer(
                &self.endpoint,
                &addr,
                self.files.alpn(),
                self.files.pace.is_limited(),
            ) => connection,
            // Wieder da, vielleicht unter einer neuen Adresse.
            () = relinked(&mut self.route, link) => None,
        };
        let connection = connection.ok_or_else(|| Setback::interrupted("nicht erreichbar"))?;
        let (mut send, mut recv) = connection.open_bi().await.map_err(Setback::interrupted)?;
        let start = match disk {
            Disk::Writing(_) => Start::Content(counters.position.load(Relaxed)),
            // Das Verzeichnis ist auf 32 MB begrenzt.
            _ => Start::Manifest(manifest.len() as u32),
        };
        let request = Request { secret: self.files.secret, id: self.id, start };
        write_frame(&mut send, &request).await.map_err(Setback::interrupted)?;
        let answer = timeout(HANDSHAKE_TIMEOUT, read_frame(&mut recv));
        match answer.await.map_err(Setback::interrupted)?.map_err(Setback::interrupted)? {
            Answer::Go => {}
            Answer::Gone => return Err(DownloadError::Gone.into()),
            Answer::InvalidInvite => return Err(DownloadError::MemberLeft.into()),
        }
        counters.started.store(true, Relaxed);
        driver.show(DownloadState::Loading);
        let mut stream =
            Stream { recv: &mut recv, received: &counters.received, pace: &self.files.pace };
        tokio::select! {
            result = self.receive(&mut stream, counters, manifest, disk) => result?,
            () = renewed => return Err(Setback::interrupted("neue Verbindung")),
        }
        CloseCode::Delivered.close(&connection);
        Ok(())
    }

    async fn receive(
        &self,
        stream: &mut Stream<'_>,
        counters: &Counters,
        manifest: &mut Vec<u8>,
        disk: &mut Disk,
    ) -> Result<(), Setback> {
        if !matches!(disk, Disk::Writing(_)) {
            let length =
                u32::from_be_bytes(stream.array::<{ size_of::<ManifestLength>() }>().await?);
            let length = length as usize;
            if length > MAX_MANIFEST {
                return Err(DownloadError::Damaged.into());
            }
            stream.extend(manifest, length).await?;
            let packed = mem::take(manifest);
            let (id, folder) = (self.id, self.folder.clone());
            disk.open(move || {
                let manifest = Manifest::unpack(&packed, id).map_err(|_| StoreError::Damaged)?;
                Store::create(&folder, manifest).map(Some)
            });
            disk.opened(counters).await?;
        }
        let Disk::Writing(Writer { blocks, .. }) = disk else {
            return Err(DownloadError::Damaged.into());
        };
        let blocks = blocks.clone();
        let total = counters.total.load(Relaxed);
        loop {
            let position = counters.position.load(Relaxed);
            if position == total {
                return Ok(());
            }
            let header = stream.array::<HEADER_LENGTH>().await?;
            let header = BlockHeader::decode(header).map_err(|error| match error {
                BlockError::Changed => DownloadError::Changed,
                BlockError::Unreadable => DownloadError::Unreadable,
                BlockError::Damaged | BlockError::Io(_) => DownloadError::Damaged,
            })?;
            let after = position + header.content as u64;
            if after > total {
                return Err(DownloadError::Damaged.into());
            }
            let packed = stream.bytes(header.packed).await?;
            if blocks.send((header, packed)).await.is_err() {
                // Das Schreiben ist gescheitert, und der Thread nennt den Grund.
                drop(blocks);
                let reason = match mem::take(disk) {
                    Disk::Writing(writer) => {
                        writer.close().await.and_then(|(_, result)| result.err())
                    }
                    _ => None,
                };
                return Err(reason.map_or(DownloadError::Damaged, Into::into).into());
            }
            counters.position.store(after, Relaxed);
        }
    }
}

/// Wartet auf eine neue Verbindung in der Gruppe oder darauf, dass das Mitglied sie verlässt.
async fn relinked(route: &mut watch::Receiver<Route>, before: Option<u64>) {
    route.wait_for(|route| route.link.is_some() && route.link != before).await.ok();
}

/// Liest mit Frist und zählt mit.
struct Stream<'a> {
    recv: &'a mut RecvStream,
    received: &'a AtomicU64,
    pace: &'a Pace,
}

impl Stream<'_> {
    async fn fill(&mut self, mut rest: &mut [u8]) -> Result<(), Setback> {
        while !rest.is_empty() {
            let read = timeout(STALL_TIMEOUT, self.recv.read(rest)).await;
            let length = read
                .map_err(Setback::interrupted)?
                .map_err(Setback::interrupted)?
                .ok_or_else(|| Setback::interrupted("Datenstrom endet vorzeitig"))?;
            self.received.fetch_add(length as u64, Relaxed);
            rest = rest.get_mut(length..).unwrap_or_default();
            // Wer langsamer liest, bekommt auch weniger geschickt.
            self.pace.wait(length).await;
        }
        Ok(())
    }

    async fn array<const LENGTH: usize>(&mut self) -> Result<[u8; LENGTH], Setback> {
        let mut bytes = [0; LENGTH];
        self.fill(&mut bytes).await?;
        Ok(bytes)
    }

    /// Ergänzt, was bis zu dieser Länge noch fehlt. Auch nach einem Abbruch bleibt erhalten, was
    /// schon da ist.
    async fn extend(&mut self, bytes: &mut Vec<u8>, length: usize) -> Result<(), Setback> {
        const PART: usize = 8 * 1024;
        while bytes.len() < length {
            let part = self.bytes(PART.min(length - bytes.len())).await?;
            bytes.extend(part);
        }
        Ok(())
    }

    async fn bytes(&mut self, length: usize) -> Result<Vec<u8>, Setback> {
        let mut bytes = vec![0; length];
        self.fill(&mut bytes).await?;
        Ok(bytes)
    }
}
