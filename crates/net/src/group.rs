//! Gruppe aus Sicht der Oberfläche.
//!
//! Alle Mitglieder sind gleichberechtigt und direkt miteinander verbunden. Die
//! Gruppe besteht, solange irgendein Mitglied online ist. Die Arbeit im
//! Hintergrund erledigt [`crate::actor`].

use std::{
    fmt,
    path::PathBuf,
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
};

use iroh::{EndpointId, endpoint::Connection};
use lancenter_arena as arena;
use lancenter_derby as derby;
use lancenter_files::{ContentId, ScanError, Source};
use lancenter_games::Move;
use lancenter_realtime::Level;
use lancenter_scrapyard as scrapyard;
use lancenter_update::Version;
use tokio::sync::{mpsc, watch};
use tokio_util::sync::{CancellationToken, DropGuard};

use crate::{
    GameKind, GroupName, Identity, Invite, NetworkMode, Password, PlayerName, SavedGroup, Transfer,
    contact::Contact,
    files::{self, Download, DownloadDriver, Offer},
    link::{Departure, LinkInfo, Streams},
    matches::{MatchId, MatchInfo},
    protocol::{Hello, Message, Packet, RejectReason},
    update::{self, TransferDriver},
};

/// Kennung eines Mitglieds: der öffentliche Schlüssel seines Geräts.
pub type MemberId = EndpointId;

/// So viele Mitglieder können gleichzeitig online sein.
pub const MAX_MEMBERS: usize = 8;
/// Treten zwei Neue gleichzeitig über verschiedene Mitglieder bei, können es kurz
/// mehr sein. Hier ist aber endgültig Schluss.
pub(crate) const MAX_LINKED: usize = 11;

pub struct GroupConfig {
    pub identity: Identity,
    pub name: PlayerName,
    pub mode: NetworkMode,
    /// Gruppe im lokalen Netzwerk anzeigen. Ohne Passwort kann dort jeder beitreten.
    pub visible_in_lan: bool,
    pub entry: Entry,
}

/// Wie man in die Gruppe kommt.
pub enum Entry {
    Create,
    Join(Invite),
    /// In eine Gruppe aus dem LAN, die ein Passwort verlangt.
    Unlock(Invite, Password),
    /// Zurück in eine frühere Gruppe. Klappt auch, wenn gerade niemand da ist:
    /// Sobald ein Mitglied online kommt, verbinden sich beide.
    Resume(SavedGroup),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum GroupStatus {
    Connecting,
    Active,
    Ended(EndReason),
}

#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum EndReason {
    #[error("Dieser Einladungscode gilt nicht mehr")]
    InvalidInvite,
    #[error("Das Passwort stimmt nicht")]
    WrongPassword,
    #[error("Die Gruppe ist bereits voll")]
    Full,
    #[error("Niemand erreichbar: Ist das einladende Mitglied noch online?")]
    Unreachable,
    #[error("Das Netzwerk konnte nicht gestartet werden: {0}")]
    Network(String),
}

/// Was man anderen schicken kann und wie weit es reicht.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct InviteInfo {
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

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Member {
    pub id: MemberId,
    pub name: PlayerName,
    pub presence: Presence,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Presence {
    /// Dieser Rechner.
    Me,
    /// `None`, bis der Weg feststeht.
    Online(Option<LinkInfo>),
    /// Abgebrochen, wird gerade wieder aufgebaut.
    Interrupted,
    Offline,
    /// Erreichbar, spielt aber eine andere Version.
    OtherVersion(Version),
}

/// Ein Spiel innerhalb der Gruppe.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct MatchKey {
    /// Auf dessen Rechner läuft das Spiel.
    pub starter: MemberId,
    pub id: MatchId,
}

/// Dateien, die ein Mitglied anbietet.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OfferInfo {
    pub owner: MemberId,
    pub offer: Offer,
    /// Wie viele es gerade laden. Das weiß nur, wer es anbietet.
    pub takers: usize,
}

/// Meldung für die Oberfläche. Die Nummer unterscheidet gleichlautende.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Notice {
    pub number: u32,
    pub text: String,
}

/// Vollständiger Zustand der Gruppe.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GroupView {
    pub status: GroupStatus,
    pub me: MemberId,
    /// Name der Gruppe, für alle Mitglieder derselbe.
    pub name: GroupName,
    /// Passwort für den Beitritt aus dem LAN. Eine Einladung gilt auch ohne.
    pub password: Password,
    /// Dieser Rechner zuerst.
    pub members: Vec<Member>,
    pub matches: Vec<(MatchKey, MatchInfo)>,
    /// Spiel, an dem man teilnimmt. Kurz nach dem Beitritt steht man dort
    /// eventuell noch nicht unter den Mitspielern.
    pub playing: Option<MatchKey>,
    /// Eigene Angebote zuerst.
    pub offers: Vec<OfferInfo>,
    /// Abgelegte Dateien werden noch eingelesen.
    pub scanning: bool,
    pub invite: Option<InviteInfo>,
    /// Zum Speichern; `None`, solange noch kein Beitritt gelungen ist.
    pub saved: Option<SavedGroup>,
    pub notice: Option<Notice>,
}

impl GroupView {
    pub fn match_info(&self, key: MatchKey) -> Option<&MatchInfo> {
        self.matches.iter().find(|(other, _)| *other == key).map(|(_, info)| info)
    }

    pub fn offer(&self, owner: MemberId, id: ContentId) -> Option<&OfferInfo> {
        self.offers.iter().find(|info| info.owner == owner && info.offer.id == id)
    }

    /// Ob gerade jemand eigene Dateien lädt.
    pub fn is_uploading(&self) -> bool {
        self.offers.iter().any(|info| info.takers > 0)
    }

    pub fn member(&self, id: MemberId) -> Option<&Member> {
        self.members.iter().find(|member| member.id == id)
    }
}

pub(crate) enum Command {
    Start(GameKind),
    Join(MatchKey),
    LeaveMatch,
    Play(Move),
    Rematch,
    Begin,
    AddBot(Level),
    RemoveBot,
    Choose(derby::Layout),
    Abort,
    Forget(MemberId),
    Rename(GroupName),
    SetPassword(Password),
    FetchUpdate(MemberId, TransferDriver),
    Offer(Vec<PathBuf>),
    Withdraw(ContentId),
    Download {
        owner: MemberId,
        id: ContentId,
        folder: PathBuf,
        driver: DownloadDriver,
    },
    #[cfg(feature = "test-util")]
    Interrupt,
}

/// Mitgliedschaft in einer Gruppe. Wird sie verworfen, ist man für die anderen
/// offline, bleibt aber Mitglied.
pub struct Group {
    view: watch::Receiver<Arc<GroupView>>,
    commands: mpsc::UnboundedSender<Command>,
    inputs: mpsc::Sender<Packet>,
    snapshots: mpsc::Receiver<(MatchId, arena::Snapshot)>,
    scrapyard_snapshots: mpsc::Receiver<(MatchId, scrapyard::Snapshot)>,
    derby_snapshots: mpsc::Receiver<(MatchId, derby::Snapshot)>,
    leaving: Arc<AtomicBool>,
    _cancel_on_drop: DropGuard,
}

impl Group {
    /// Aktueller Zustand. Ein Abruf kostet nichts, solange sich nichts ändert.
    pub fn view(&self) -> Arc<GroupView> {
        self.view.borrow().clone()
    }

    /// Verlässt die Gruppe endgültig; die anderen vergessen dieses Mitglied.
    pub fn leave(self) {
        self.leaving.store(true, Ordering::Release);
    }

    /// Startet ein Spiel und nimmt selbst daran teil.
    pub fn start_match(&self, kind: GameKind) {
        self.command(Command::Start(kind));
    }

    pub fn join_match(&self, key: MatchKey) {
        self.command(Command::Join(key));
    }

    /// Zurück in die Gruppe. Ein selbst gestartetes Spiel endet damit für alle.
    pub fn leave_match(&self) {
        self.command(Command::LeaveMatch);
    }

    pub fn play(&self, action: Move) {
        self.command(Command::Play(action));
    }

    pub fn rematch(&self) {
        self.command(Command::Rematch);
    }

    /// Beginnt im selbst gestarteten Spiel, was auf Mitspieler wartet: die Partie des
    /// Würfelrennens mit denen, die Platz genommen haben, oder in Bombenarena, Blechschaden und
    /// Blechrennen die Runde, auch wenn noch nicht alle bereit sind. 10 s nach dem ersten
    /// Zieleinlauf im Blechrennen beendet es das Rennen. Von anderen bleibt das ohne Wirkung.
    pub fn begin_match(&self) {
        self.command(Command::Begin);
    }

    /// Setzt einen Bot in das selbst gestartete Spiel, sofern es Bots kennt. Von anderen und
    /// während einer laufenden Runde bleibt das ohne Wirkung.
    pub fn add_bot(&self, level: Level) {
        self.command(Command::AddBot(level));
    }

    /// Nimmt den zuletzt gekommenen Bot wieder heraus, unter denselben Bedingungen.
    pub fn remove_bot(&self) {
        self.command(Command::RemoveBot);
    }

    /// Wählt im selbst gestarteten Spiel die Arena oder Strecke, siehe
    /// [`lancenter_derby::World::choose`]. Von anderen bleibt das ohne Wirkung.
    pub fn choose(&self, layout: derby::Layout) {
        self.command(Command::Choose(layout));
    }

    /// Bricht in der selbst gestarteten Bombenarena, in Blechschaden oder Blechrennen die
    /// laufende Runde ohne Sieger ab. Alle bleiben dabei und stehen wieder am Start. Von anderen
    /// bleibt das ohne Wirkung.
    pub fn abort_round(&self) {
        self.command(Command::Abort);
    }

    /// Schickt Eingaben für die Bombenarena. Bei Überlast entfallen sie; das nächste
    /// Paket enthält sie noch einmal.
    pub fn send_arena_input(&self, id: MatchId, input: arena::InputPacket) {
        self.inputs.try_send(Packet::ArenaInput { id, input }).ok();
    }

    /// Wie [`Self::send_arena_input`], für Schrottwache.
    pub fn send_scrapyard_input(&self, id: MatchId, input: scrapyard::InputPacket) {
        self.inputs.try_send(Packet::ScrapyardInput { id, input }).ok();
    }

    /// Wie [`Self::send_arena_input`], für Blechschaden.
    pub fn send_derby_input(&self, id: MatchId, input: derby::InputPacket) {
        self.inputs.try_send(Packet::DerbyInput { id, input }).ok();
    }

    /// Nächster eingetroffener Zustand der Bombenarena, ohne zu warten.
    pub fn poll_arena_snapshot(&mut self) -> Option<(MatchId, arena::Snapshot)> {
        self.snapshots.try_recv().ok()
    }

    /// Nächster eingetroffener Zustand von Schrottwache, ohne zu warten.
    pub fn poll_scrapyard_snapshot(&mut self) -> Option<(MatchId, scrapyard::Snapshot)> {
        self.scrapyard_snapshots.try_recv().ok()
    }

    /// Nächster eingetroffener Zustand von Blechschaden, ohne zu warten.
    pub fn poll_derby_snapshot(&mut self) -> Option<(MatchId, derby::Snapshot)> {
        self.derby_snapshots.try_recv().ok()
    }

    /// Entfernt ein Mitglied, das nicht mehr kommt, aus der eigenen Liste.
    pub fn forget(&self, member: MemberId) {
        self.command(Command::Forget(member));
    }

    /// Benennt die Gruppe für alle um. Wer offline ist, erfährt es beim nächsten Verbinden.
    pub fn rename(&self, name: GroupName) {
        self.command(Command::Rename(name));
    }

    /// Verlangt beim Beitritt aus dem LAN künftig dieses Passwort, oder keines, wenn es leer
    /// ist. Es gilt für die ganze Gruppe.
    pub fn set_password(&self, password: Password) {
        self.command(Command::SetPassword(password));
    }

    /// Lädt die neuere Version eines Mitglieds herunter.
    pub fn fetch_update(&self, member: MemberId) -> Transfer {
        let (transfer, driver) = update::channel();
        self.command(Command::FetchUpdate(member, driver));
        transfer
    }

    /// Bietet Dateien und Ordner zusammen als ein Angebot an. Sie bleiben, wo sie sind.
    pub fn offer(&self, paths: Vec<PathBuf>) {
        self.command(Command::Offer(paths));
    }

    /// Zieht ein eigenes Angebot zurück. Wer es gerade lädt, bekommt den Rest nicht mehr.
    pub fn withdraw(&self, id: ContentId) {
        self.command(Command::Withdraw(id));
    }

    /// Lädt ein Angebot in einen Ordner oder setzt einen früheren Download davon fort.
    pub fn download(&self, owner: MemberId, id: ContentId, folder: PathBuf) -> Download {
        let (download, driver) = files::channel();
        self.command(Command::Download { owner, id, folder, driver });
        download
    }

    /// Kappt alle Verbindungen, als wäre das Netzwerk kurz ausgefallen.
    #[cfg(feature = "test-util")]
    pub fn interrupt(&self) {
        self.command(Command::Interrupt);
    }

    fn command(&self, command: Command) {
        // Schlägt nur fehl, wenn die Gruppe bereits beendet ist.
        self.commands.send(command).ok();
    }
}

/// Hintergrundseite der [`Group`].
pub(crate) struct Driver {
    pub view: watch::Sender<Arc<GroupView>>,
    pub commands: mpsc::UnboundedReceiver<Command>,
    /// Eigene Eingaben, fertig verpackt für den ausrichtenden Rechner.
    pub inputs: mpsc::Receiver<Packet>,
    pub snapshots: mpsc::Sender<(MatchId, arena::Snapshot)>,
    pub scrapyard_snapshots: mpsc::Sender<(MatchId, scrapyard::Snapshot)>,
    pub derby_snapshots: mpsc::Sender<(MatchId, derby::Snapshot)>,
    pub leaving: Arc<AtomicBool>,
    pub cancel: CancellationToken,
}

pub(crate) fn channel(me: MemberId, name: PlayerName) -> (Group, Driver) {
    let (view_tx, view) = watch::channel(Arc::new(GroupView {
        status: GroupStatus::Connecting,
        me,
        name: GroupName::default(),
        password: Password::default(),
        members: vec![Member { id: me, name, presence: Presence::Me }],
        matches: Vec::new(),
        playing: None,
        offers: Vec::new(),
        scanning: false,
        invite: None,
        saved: None,
        notice: None,
    }));
    let (commands, commands_rx) = mpsc::unbounded_channel();
    let (inputs, inputs_rx) = mpsc::channel(16);
    let (snapshots_tx, snapshots) = mpsc::channel(64);
    let (scrapyard_snapshots_tx, scrapyard_snapshots) = mpsc::channel(64);
    let (derby_snapshots_tx, derby_snapshots) = mpsc::channel(64);
    let leaving = Arc::new(AtomicBool::new(false));
    let cancel = CancellationToken::new();
    let group = Group {
        view,
        commands,
        inputs,
        snapshots,
        scrapyard_snapshots,
        derby_snapshots,
        leaving: leaving.clone(),
        _cancel_on_drop: cancel.clone().drop_guard(),
    };
    let driver = Driver {
        view: view_tx,
        commands: commands_rx,
        inputs: inputs_rx,
        snapshots: snapshots_tx,
        scrapyard_snapshots: scrapyard_snapshots_tx,
        derby_snapshots: derby_snapshots_tx,
        leaving,
        cancel,
    };
    (group, driver)
}

/// Was Verbindungen dem Gruppen-Task melden.
pub(crate) enum Event {
    /// Jemand mit gültigem Geheimnis möchte sich verbinden.
    Arrived {
        connection: Connection,
        streams: Streams,
        hello: Hello,
    },
    /// Ergebnis des eigenen Verbindungsaufbaus.
    Dialed {
        peer: MemberId,
        result: Dialed,
    },
    OtherVersion {
        contact: Contact,
        version: Version,
    },
    /// Abgelegte Dateien sind eingelesen.
    Scanned(Result<Source, ScanError>),
    Message {
        peer: MemberId,
        number: u64,
        message: Message,
    },
    Packet {
        peer: MemberId,
        number: u64,
        packet: Packet,
    },
    Closed {
        peer: MemberId,
        number: u64,
        departure: Departure,
    },
}

pub(crate) enum Dialed {
    Linked { connection: Connection, streams: Streams, session: u64, contact: Contact },
    Duplicate,
    Rejected(RejectReason),
    OtherVersion { version: Version, name: PlayerName },
    Unreachable,
}

/// Kurzform für Protokolle.
impl fmt::Display for Dialed {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Linked { .. } => f.write_str("verbunden"),
            Self::Duplicate => f.write_str("bereits verbunden"),
            Self::Rejected(reason) => write!(f, "abgelehnt: {reason:?}"),
            Self::OtherVersion { version, .. } => write!(f, "andere Version: {version}"),
            Self::Unreachable => f.write_str("nicht erreichbar"),
        }
    }
}
