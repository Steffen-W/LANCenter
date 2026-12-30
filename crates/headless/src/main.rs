//! `LANCenter` ohne Grafik, zum Testen von Verbindungen zwischen zwei Rechnern.
//! Der Testspieler macht bei jedem offenen Spiel mit und gibt regelmäßig den
//! Zustand der Gruppe aus.

mod arena;
mod chess;
mod derby;
mod files;
mod ludo;
mod scrapyard;

use std::{
    path::PathBuf,
    process::ExitCode,
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
    time::{Duration, Instant},
};

use lancenter_games::{Board, BoardKind, COLUMNS, Move, Side, Status};
use lancenter_net::{
    Entry, GameKind, Group, GroupConfig, GroupStatus, GroupView, Identity, Invite, MatchId,
    MatchInfo, Net, NetworkMode, PlayerName, Presence, Stage,
};
use lancenter_realtime::{PlayerId, TICK_RATE};
use lancenter_update::Release;

const USAGE: &str = "\
Aufruf:
  lancenter-headless create [OPTIONEN]        Gruppe erstellen und Einladungscode ausgeben
  lancenter-headless join   [OPTIONEN] CODE   Gruppe per Einladungscode beitreten
  lancenter-headless lan    [OPTIONEN]        erster gefundener Gruppe im LAN beitreten

  --direct      keine fremden Relay-Server benutzen
  --hidden      nicht im LAN anzeigen
  --arena       selbst die Bombenarena starten
  --scrapyard   selbst Schrottwache starten
  --derby       selbst Blechschaden starten
  --race        selbst Blechrennen starten
  --four        selbst „Vier gewinnt“ starten
  --chess       selbst Schach starten
  --ludo        selbst das Würfelrennen starten und beginnen, sobald jemand mitspielt
  --moves=ZÜGE  Schach: zuerst diese eigenen Züge spielen, etwa e7e5,g8f6,e7e8q
  --offer=PFAD  Datei oder Ordner anbieten, mehrfach möglich
  --fetch=ORDNER  alles, was andere anbieten, in diesen Ordner laden
  --name=NAME   Name des Testspielers";

fn main() -> ExitCode {
    tracing_subscriber::fmt()
        .with_env_filter(
            tracing_subscriber::EnvFilter::try_from_default_env()
                .unwrap_or_else(|_| "error".into()),
        )
        .with_writer(std::io::stderr)
        .init();
    match run() {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            eprintln!("{error}");
            ExitCode::FAILURE
        }
    }
}

struct Options {
    mode: NetworkMode,
    visible: bool,
    start: Option<GameKind>,
    name: PlayerName,
    script: chess::Script,
    courier: files::Courier,
}

fn run() -> Result<(), String> {
    let mut options = Options {
        mode: NetworkMode::Automatic,
        visible: true,
        start: None,
        name: "Testspieler".into(),
        script: chess::Script::default(),
        courier: files::Courier::default(),
    };
    let mut words = Vec::new();
    for argument in std::env::args().skip(1) {
        match argument.as_str() {
            "--direct" => options.mode = NetworkMode::DirectOnly,
            "--hidden" => options.visible = false,
            "--arena" => options.start = Some(GameKind::Arena),
            "--scrapyard" => options.start = Some(GameKind::Scrapyard),
            "--derby" => options.start = Some(GameKind::Derby),
            "--race" => options.start = Some(GameKind::Race),
            "--four" => options.start = Some(GameKind::Board(BoardKind::ConnectFour)),
            "--chess" => options.start = Some(GameKind::Board(BoardKind::Chess)),
            "--ludo" => options.start = Some(GameKind::Board(BoardKind::Ludo)),
            option if option.starts_with("--name=") => {
                options.name = option.trim_start_matches("--name=").into();
            }
            option if option.starts_with("--offer=") => {
                options.courier.offer.push(option.trim_start_matches("--offer=").into());
            }
            option if option.starts_with("--fetch=") => {
                let folder = PathBuf::from(option.trim_start_matches("--fetch="));
                options.courier.fetch = Some(folder);
            }
            option if option.starts_with("--moves=") => {
                options.script = chess::Script::parse(option.trim_start_matches("--moves="));
            }
            option if option.starts_with("--") => {
                return Err(format!("Unbekannte Option {option}\n\n{USAGE}"));
            }
            _ => words.push(argument),
        }
    }

    let net = Release::running().and_then(Net::new).map_err(|error| error.to_string())?;
    let words: Vec<_> = words.iter().map(String::as_str).collect();
    let entry = match words.as_slice() {
        ["create"] => Entry::Create,
        ["join", code @ ..] if !code.is_empty() => {
            Entry::Join(Invite::find_in(&code.join(" ")).map_err(|error| error.to_string())?)
        }
        ["lan"] => Entry::Join(search_lan(&net)?),
        _ => return Err(USAGE.into()),
    };
    let group = net.enter(GroupConfig {
        identity: Identity::temporary(),
        name: options.name,
        mode: options.mode,
        visible_in_lan: options.visible,
        entry,
    });
    let result = Bot::new(group, options.start, options.script, options.courier).run();
    net.shutdown();
    result
}

fn search_lan(net: &Net) -> Result<Invite, String> {
    let browser = net.browse_lan();
    let deadline = Instant::now() + Duration::from_secs(10);
    loop {
        if let Some(found) = browser.groups().iter().find(|group| !group.locked) {
            let names: Vec<_> = found.names.iter().map(PlayerName::as_str).collect();
            println!("Gefunden: {}", names.join(", "));
            return Ok(found.invite.clone());
        }
        if Instant::now() > deadline {
            return Err("Keine Gruppe ohne Passwort im LAN gefunden".into());
        }
        std::thread::sleep(Duration::from_millis(50));
    }
}

struct Bot {
    group: Group,
    start: Option<GameKind>,
    script: chess::Script,
    courier: files::Courier,
    gathering: ludo::Gathering,
    arena: Option<Session<arena::Pilot, lancenter_arena::Predictor>>,
    scrapyard: Option<Session<scrapyard::Pilot, lancenter_scrapyard::Predictor>>,
    derby: Option<Session<derby::Pilot, lancenter_derby::Predictor>>,
}

/// Laufendes Echtzeitspiel.
struct Session<Pilot, Predictor> {
    id: MatchId,
    /// Der eigene Platz; `None` beim Zusehen.
    me: Option<PlayerId>,
    predictor: Predictor,
    pilot: Pilot,
    /// Seit der letzten Statuszeile angekommene Zustände.
    snapshots: u32,
}

impl<Pilot: Default, Predictor: Default> Session<Pilot, Predictor> {
    /// Setzt das Spiel in `slot` fort oder beginnt dort ein neues.
    fn enter<'a>(slot: &'a mut Option<Self>, view: &GroupView, info: &MatchInfo) -> &'a mut Self {
        let session = slot.take().filter(|session| session.id == info.id);
        let session = slot.insert(session.unwrap_or_else(|| Self {
            id: info.id,
            me: None,
            predictor: Predictor::default(),
            pilot: Pilot::default(),
            snapshots: 0,
        }));
        session.me = info.seat(view.me).map(|seat| seat.id);
        session
    }
}

impl Bot {
    fn new(
        group: Group,
        start: Option<GameKind>,
        script: chess::Script,
        courier: files::Courier,
    ) -> Self {
        Self {
            group,
            start,
            script,
            courier,
            gathering: ludo::Gathering::default(),
            arena: None,
            scrapyard: None,
            derby: None,
        }
    }

    fn run(mut self) -> Result<(), String> {
        let stop = stop_on_ctrl_c();
        let mut printed_invite = None;
        for tick in 0u32.. {
            if stop.load(Ordering::Relaxed) {
                self.group.leave();
                return Ok(());
            }
            let view = self.group.view();
            if let GroupStatus::Ended(reason) = &view.status {
                return Err(reason.to_string());
            }
            if view.invite != printed_invite {
                if let Some(info) = &view.invite {
                    println!("[{:?}] Einladung: {}", info.reachability, info.invite);
                }
                printed_invite.clone_from(&view.invite);
            }
            if view.status == GroupStatus::Active {
                self.play(&view, tick);
                self.courier.work(&self.group, &view);
            }
            if tick.is_multiple_of(TICK_RATE) {
                self.report(&view);
            }
            std::thread::sleep(Duration::from_secs(1) / TICK_RATE);
        }
        Ok(())
    }

    fn play(&mut self, view: &GroupView, tick: u32) {
        let Some(key) = view.playing else {
            let open = view.matches.iter().find(|(_, info)| !info.is_full());
            if let Some(kind) = self.start.take() {
                self.group.start_match(kind);
            } else if let Some((key, _)) = open {
                self.group.join_match(*key);
            }
            return;
        };
        let Some(info) = view.match_info(key) else { return };
        match &info.stage {
            Stage::Arena => self.walk(view, info),
            Stage::Scrapyard => self.guard(view, info, tick),
            Stage::Derby | Stage::Race => self.ram(view, info),
            // Vier Züge pro Sekunde, damit man zusehen kann.
            Stage::Board(board) if tick.is_multiple_of(TICK_RATE / 4) => {
                let Some(player) = info.seat(view.me).map(|seat| usize::from(seat.id.0)) else {
                    return;
                };
                if matches!(board, Board::Ludo(None)) {
                    if self.gathering.is_complete(view, info, tick) {
                        self.group.begin_match();
                    }
                } else if matches!(board, Board::Ludo(_)) && !tick.is_multiple_of(ludo::PACE) {
                    // Würfel und Figuren brauchen länger, bis man gesehen hat, was geschah.
                } else if info.is_full()
                    && let Some(action) = choose(board, player, &mut self.script, tick)
                {
                    self.group.play(action);
                }
            }
            Stage::Board(_) => {}
        }
    }

    /// Spielt in der Bombenarena mit.
    fn walk(&mut self, view: &GroupView, info: &MatchInfo) {
        let session = Session::enter(&mut self.arena, view, info);
        while let Some((id, snapshot)) = self.group.poll_arena_snapshot() {
            if id != info.id {
                continue;
            }
            session.snapshots += 1;
            if let Some(me) = session.me {
                session.predictor.reconcile(me, &snapshot);
            }
            session.pilot.observe(snapshot.state);
        }
        let Some(me) = session.me else { return };
        let input = session.pilot.steer(me, session.predictor.position(0.0));
        self.group.send_arena_input(info.id, session.predictor.advance(input, 0.0));
    }

    /// Spielt in Schrottwache mit.
    fn guard(&mut self, view: &GroupView, info: &MatchInfo, tick: u32) {
        let session = Session::enter(&mut self.scrapyard, view, info);
        while let Some((id, snapshot)) = self.group.poll_scrapyard_snapshot() {
            if id != info.id {
                continue;
            }
            session.snapshots += 1;
            if let Some(me) = session.me {
                session.predictor.reconcile(me, &snapshot);
            }
            session.pilot.observe(snapshot);
        }
        let Some(me) = session.me else { return };
        let input = session.pilot.steer(me, session.predictor.position(0.0), tick);
        self.group.send_scrapyard_input(info.id, session.predictor.advance(input, 0.0));
    }

    /// Spielt in Blechschaden oder Blechrennen mit.
    fn ram(&mut self, view: &GroupView, info: &MatchInfo) {
        let session = Session::enter(&mut self.derby, view, info);
        while let Some((id, snapshot)) = self.group.poll_derby_snapshot() {
            if id != info.id {
                continue;
            }
            session.snapshots += 1;
            if let Some(me) = session.me {
                session.predictor.reconcile(me, &snapshot);
            }
            session.pilot.observe(snapshot.state);
        }
        let Some(me) = session.me else { return };
        let input = session.pilot.steer(me, session.predictor.position(0.0));
        self.group.send_derby_input(info.id, session.predictor.advance(input, 0.0));
    }

    fn report(&mut self, view: &GroupView) {
        let members: Vec<_> = view
            .members
            .iter()
            .map(|member| {
                let presence = match member.presence {
                    Presence::Me => "ich".into(),
                    Presence::Online(Some(link)) => {
                        let path = if link.relayed { "Relay" } else { "direkt" };
                        format!("{path}, {} ms", link.ping.as_millis())
                    }
                    other => format!("{other:?}"),
                };
                format!("{} ({presence})", member.name)
            })
            .collect();
        let game =
            view.playing.and_then(|key| view.match_info(key)).map(|info| match &info.stage {
                Stage::Board(Board::Chess(game)) => chess::status(game),
                Stage::Board(Board::Ludo(game)) => ludo::status(game.as_ref(), info),
                Stage::Board(board) => format!("Zug {}, {:?}", board.turn(), board.status()),
                Stage::Arena => {
                    let status = self.arena.as_mut().map(|session| {
                        let snapshots = std::mem::take(&mut session.snapshots);
                        format!("{}, {snapshots} Zustände/s", session.pilot.status(session.me))
                    });
                    format!("Bombenarena, {}", status.unwrap_or_default())
                }
                Stage::Scrapyard => {
                    let status = self.scrapyard.as_mut().map(|session| {
                        let snapshots = std::mem::take(&mut session.snapshots);
                        format!("{}, {snapshots} Zustände/s", session.pilot.report(session.me))
                    });
                    format!("Schrottwache, {}", status.unwrap_or_default())
                }
                Stage::Derby | Stage::Race => {
                    let status = self.derby.as_mut().map(|session| {
                        let snapshots = std::mem::take(&mut session.snapshots);
                        format!("{}, {snapshots} Zustände/s", session.pilot.status(session.me))
                    });
                    let race = matches!(info.stage, Stage::Race);
                    let name = if race { "Blechrennen" } else { "Blechschaden" };
                    format!("{name}, {}", status.unwrap_or_default())
                }
            });
        println!("{:?} | {} | {}", view.status, members.join(" "), game.unwrap_or_default());
        self.courier.report(view);
    }
}

/// Ein erlaubter Zug des Mitspielers mit dieser Nummer, wenn er am Zug ist; wo die
/// Regeln nichts vorschlagen, irgendeiner, abhängig vom Zeitpunkt.
fn choose(board: &Board, player: usize, script: &mut chess::Script, tick: u32) -> Option<Move> {
    let on_turn = |side: Side| usize::from(side == Side::Two) == player;
    match board {
        Board::ConnectFour(game) => {
            let Status::Turn(side) = game.status() else { return None };
            if !on_turn(side) {
                return None;
            }
            let start = (tick / 7 % u32::from(COLUMNS)) as u8;
            (0..COLUMNS)
                .map(|offset| (start + offset) % COLUMNS)
                .find(|&column| game.landing_row(column).is_some())
                .map(|column| Move::ConnectFour { column })
        }
        Board::Chess(game) => {
            let Status::Turn(side) = game.status() else { return None };
            on_turn(side).then(|| script.next(game, tick).map(Move::Chess))?
        }
        Board::Ludo(game) => ludo::choose(game.as_ref()?, player),
    }
}

fn stop_on_ctrl_c() -> Arc<AtomicBool> {
    let stop = Arc::new(AtomicBool::new(false));
    std::thread::spawn({
        let stop = stop.clone();
        move || {
            let runtime = tokio::runtime::Builder::new_current_thread().enable_all().build();
            if runtime.is_ok_and(|runtime| runtime.block_on(tokio::signal::ctrl_c()).is_ok()) {
                stop.store(true, Ordering::Relaxed);
            }
        }
    });
    stop
}
