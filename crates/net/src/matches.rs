//! Spiele innerhalb der Gruppe.
//!
//! Wer ein Spiel startet, richtet es auf seinem Rechner aus und entscheidet über
//! jeden Zug. Alle anderen bekommen nach jeder Änderung den vollständigen Stand.
//! Dieses Modul kennt keine Verbindungen und ist dadurch einzeln testbar.

use std::{collections::BTreeMap, sync::Arc, time::Duration};

use lancenter_arena as arena;
use lancenter_derby as derby;
use lancenter_games::{Board, BoardKind, Side};
use lancenter_realtime::{InputPacket, InputQueue, Level, PlayerId, Snapshot, World};
use lancenter_scrapyard as scrapyard;
use serde::{Deserialize, Serialize};

use crate::{
    PlayerName,
    group::MemberId,
    protocol::{Packet, Request},
};

/// So lange bleibt der Platz am Brett nach einem Verbindungsabbruch reserviert.
pub(crate) const RESERVATION: Duration = Duration::from_secs(45);

/// Namen der Bots, einer je Platz neben dem Starter; mehr Plätze hat kein Spiel mit Bots. Die
/// Vorsilbe verrät sie überall, wo Namen stehen.
const BOT_NAMES: [&str; arena::MAX_PLAYERS - 1] =
    ["Bot Ada", "Bot Ben", "Bot Cleo", "Bot Dirk", "Bot Eva", "Bot Finn", "Bot Gila"];

// Sonst ließe sich dort nicht jeder Platz mit einem Bot füllen.
const _: () = assert!(derby::MAX_PLAYERS <= arena::MAX_PLAYERS);

/// Zufällige Nummer eines Spiels.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct MatchId(u32);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum GameKind {
    Board(BoardKind),
    /// Echtzeitspiel aus `lancenter-arena`.
    Arena,
    /// Echtzeitspiel aus `lancenter-scrapyard`.
    Scrapyard,
    /// Echtzeitspiel aus `lancenter-derby`.
    Derby,
    /// Dasselbe auf Rennstrecken.
    Race,
}

impl GameKind {
    pub const ALL: [Self; 7] = [
        Self::Board(BoardKind::ConnectFour),
        Self::Board(BoardKind::Chess),
        Self::Board(BoardKind::Ludo),
        Self::Arena,
        Self::Scrapyard,
        Self::Derby,
        Self::Race,
    ];

    pub fn max_players(self) -> usize {
        match self {
            Self::Board(kind) => kind.max_players(),
            Self::Arena => arena::MAX_PLAYERS,
            Self::Scrapyard => scrapyard::MAX_PLAYERS,
            Self::Derby | Self::Race => derby::MAX_PLAYERS,
        }
    }

    /// Ob der Starter freie Plätze mit Bots füllen kann.
    pub fn has_bots(self) -> bool {
        match self {
            Self::Board(_) | Self::Scrapyard => false,
            Self::Arena | Self::Derby | Self::Race => true,
        }
    }
}

/// Wer auf einem Platz sitzt.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum Occupant {
    Member(MemberId),
    /// Computergegner. Er rechnet beim Starter mit und gehört zu keinem Mitglied.
    Bot(Level),
}

/// Mitspieler auf seinem Platz.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Seat {
    pub id: PlayerId,
    pub occupant: Occupant,
    pub name: PlayerName,
}

impl Seat {
    /// `None` für Bots.
    pub fn member(&self) -> Option<MemberId> {
        match self.occupant {
            Occupant::Member(member) => Some(member),
            Occupant::Bot(_) => None,
        }
    }

    /// Stufe des Bots; `None` für Mitglieder.
    pub fn bot(&self) -> Option<Level> {
        match self.occupant {
            Occupant::Member(_) => None,
            Occupant::Bot(level) => Some(level),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum Stage {
    /// Die Nummer des Platzes ist die des Mitspielers am Brett: Platz 0 spielt zu
    /// zweit [`Side::One`], Platz 1 [`Side::Two`].
    Board(Board),
    /// Der Zustand kommt getrennt davon als Folge von Snapshots.
    Arena,
    /// Wie [`Self::Arena`].
    Scrapyard,
    /// Wie [`Self::Arena`].
    Derby,
    /// Wie [`Self::Arena`], mit denselben Zuständen wie [`Self::Derby`].
    Race,
}

/// Öffentlicher Stand eines Spiels. Damit kann jedes Mitglied auch zusehen.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct MatchInfo {
    pub id: MatchId,
    pub players: Vec<Seat>,
    pub stage: Stage,
}

impl MatchInfo {
    pub fn kind(&self) -> GameKind {
        match &self.stage {
            Stage::Board(board) => GameKind::Board(board.kind()),
            Stage::Arena => GameKind::Arena,
            Stage::Scrapyard => GameKind::Scrapyard,
            Stage::Derby => GameKind::Derby,
            Stage::Race => GameKind::Race,
        }
    }

    /// Zahl der bisherigen Züge; `None` in Echtzeitspielen.
    pub fn turn(&self) -> Option<u16> {
        match &self.stage {
            Stage::Board(board) => Some(board.turn()),
            Stage::Arena | Stage::Scrapyard | Stage::Derby | Stage::Race => None,
        }
    }

    /// Ob kein Mitglied mehr dazukommen kann: Jeder Platz ist vergeben, oder die Partie
    /// läuft schon ohne die übrigen. Bots zählen nicht: Sie machen Platz.
    pub fn is_full(&self) -> bool {
        let closed = matches!(&self.stage, Stage::Board(board) if !board.is_open());
        let members = self.players.iter().filter(|seat| seat.bot().is_none()).count();
        closed || members >= self.kind().max_players()
    }

    /// Ob jeder Platz besetzt ist, sei es von einem Bot.
    pub fn is_crowded(&self) -> bool {
        self.players.len() >= self.kind().max_players()
    }

    pub fn seat(&self, member: MemberId) -> Option<&Seat> {
        self.players.iter().find(|seat| seat.member() == Some(member))
    }

    /// Wer das Spiel ausrichtet: Er sitzt immer auf dem ersten Platz.
    pub fn starter(&self) -> Option<MemberId> {
        self.players.first().and_then(Seat::member)
    }

    pub fn player(&self, side: Side) -> Option<&Seat> {
        let id = match side {
            Side::One => PlayerId(0),
            Side::Two => PlayerId(1),
        };
        self.players.iter().find(|seat| seat.id == id)
    }

    /// Partei am Brett; `None` für Zuschauer.
    pub fn side(&self, member: MemberId) -> Option<Side> {
        [Side::One, Side::Two]
            .into_iter()
            .find(|&side| self.player(side).is_some_and(|seat| seat.member() == Some(member)))
    }

    /// Ob die Angaben von diesem Absender stammen können.
    pub(crate) fn is_plausible(&self, starter: MemberId) -> bool {
        let bots = self.players.iter().any(|seat| seat.bot().is_some());
        self.players.len() <= self.kind().max_players()
            && self.starter() == Some(starter)
            && (self.kind().has_bots() || !bots)
    }
}

/// Folge einer Anfrage.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Outcome {
    Unchanged,
    /// Alle müssen den neuen Stand erfahren.
    Changed,
    Refused,
    /// Ohne diesen Mitspieler geht es nicht weiter.
    Ended,
}

/// Spiel, das dieser Rechner ausrichtet.
pub(crate) struct Hosted {
    pub info: MatchInfo,
    /// `None` am Brett.
    realtime: Option<Realtime>,
}

impl Hosted {
    pub(crate) fn new(kind: GameKind, starter: MemberId, name: PlayerName) -> Self {
        let (stage, realtime) = match kind {
            GameKind::Board(kind) => (Stage::Board(Board::new(kind, Side::One)), None),
            GameKind::Arena => (Stage::Arena, Some(Realtime::Arena(Staffed::new()))),
            GameKind::Scrapyard => {
                (Stage::Scrapyard, Some(Realtime::Scrapyard(Box::new(Simulation::new()))))
            }
            GameKind::Derby => (Stage::Derby, Some(Realtime::Derby(Staffed::new()))),
            GameKind::Race => {
                let race = Staffed::with(derby::World::race(rand::random()));
                (Stage::Race, Some(Realtime::Derby(race)))
            }
        };
        let info = MatchInfo { id: MatchId(rand::random()), players: Vec::new(), stage };
        let mut hosted = Self { info, realtime };
        hosted.join(starter, name);
        hosted
    }

    pub(crate) fn handle(
        &mut self,
        from: MemberId,
        name: &PlayerName,
        request: Request,
    ) -> Outcome {
        match request {
            Request::Join => self.join(from, name.clone()),
            Request::Leave => self.leave(from),
            Request::Begin => {
                let players = self.info.players.len();
                let hosts = self.info.starter() == Some(from);
                if hosts && let Some(realtime) = &mut self.realtime {
                    realtime.begin();
                }
                if hosts && self.board().is_some_and(|board| board.begin(players)) {
                    Outcome::Changed
                } else {
                    Outcome::Unchanged
                }
            }
            Request::Play { turn, action } => {
                let ready = self.info.is_full();
                let Some(player) = self.info.seat(from).map(|seat| seat.id) else {
                    return Outcome::Unchanged;
                };
                let Some(board) = self.board() else { return Outcome::Unchanged };
                // Der Würfel fällt hier, bei jedem Auftrag neu: Wer spielt, kann ihn weder
                // wählen noch aus dem Stand vorhersehen.
                let die = rand::random_range(1..=6);
                if ready && board.turn() == turn && board.play(player.0.into(), action, die).is_ok()
                {
                    Outcome::Changed
                } else {
                    Outcome::Unchanged
                }
            }
            Request::AddBot(level) => self.add_bot(from, level),
            Request::RemoveBot => self.remove_bot(from),
            Request::Abort => {
                if self.info.starter() == Some(from)
                    && let Some(realtime) = &mut self.realtime
                {
                    realtime.abort();
                }
                Outcome::Unchanged
            }
            Request::Choose(layout) => {
                if self.info.starter() == Some(from)
                    && let Some(derby) = self.derby()
                {
                    derby.choose(layout);
                }
                // Alle erfahren es mit dem nächsten Zustand.
                Outcome::Unchanged
            }
            Request::Rematch => {
                if self.info.seat(from).is_none() {
                    return Outcome::Unchanged;
                }
                let players = self.info.players.len();
                // Beim nächsten Mal beginnt der Nächste.
                if self.board().is_some_and(|board| board.rematch(players)) {
                    self.number_seats();
                    Outcome::Changed
                } else {
                    Outcome::Unchanged
                }
            }
        }
    }

    fn join(&mut self, member: MemberId, name: PlayerName) -> Outcome {
        if self.info.seat(member).is_some() {
            return Outcome::Unchanged;
        }
        if self.info.is_full() {
            return Outcome::Refused;
        }
        if self.info.is_crowded() {
            // Ein Mensch geht vor.
            self.drop_bot();
        }
        let id = match &mut self.realtime {
            Some(realtime) => realtime.join(),
            None => Some(PlayerId(self.info.players.len() as u8)),
        };
        let Some(id) = id else { return Outcome::Refused };
        self.info.players.push(Seat { id, occupant: Occupant::Member(member), name });
        Outcome::Changed
    }

    /// Ob dieses Mitglied die Bots gerade umstellen darf: nur der Starter, und nie während
    /// einer Runde.
    fn may_staff(&self, member: MemberId) -> bool {
        self.info.starter() == Some(member)
            && !self.realtime.as_ref().is_some_and(Realtime::is_running)
    }

    /// Bots gibt es nur in Spielen, die sie kennen.
    fn add_bot(&mut self, from: MemberId, level: Level) -> Outcome {
        if !self.may_staff(from) || self.info.is_crowded() {
            return Outcome::Unchanged;
        }
        // Nur unter Bots: Ein Mensch, der sich so nennt, nimmt keinem den Namen weg.
        let bots = || self.info.players.iter().filter(|seat| seat.bot().is_some());
        let name = BOT_NAMES.iter().find(|&&name| bots().all(|seat| seat.name.as_str() != name));
        let Some(&name) = name else { return Outcome::Unchanged };
        let id = self.realtime.as_mut().and_then(|realtime| realtime.add_bot(level));
        let Some(id) = id else { return Outcome::Unchanged };
        self.info.players.push(Seat { id, occupant: Occupant::Bot(level), name: name.into() });
        Outcome::Changed
    }

    fn remove_bot(&mut self, from: MemberId) -> Outcome {
        if self.may_staff(from) && self.drop_bot() { Outcome::Changed } else { Outcome::Unchanged }
    }

    /// Nimmt den zuletzt gekommenen Bot aus dem Spiel.
    fn drop_bot(&mut self) -> bool {
        let Some(index) = self.info.players.iter().rposition(|seat| seat.bot().is_some()) else {
            return false;
        };
        let seat = self.info.players.remove(index);
        if let Some(realtime) = &mut self.realtime {
            realtime.leave(seat.id);
        }
        true
    }

    /// Der Mitspieler hat aufgehört oder ist endgültig weg.
    pub(crate) fn leave(&mut self, member: MemberId) -> Outcome {
        let Some(id) = self.info.seat(member).map(|seat| seat.id) else {
            return Outcome::Unchanged;
        };
        let hosts = self.info.starter() == Some(member);
        if let Some(realtime) = &mut self.realtime {
            realtime.leave(id);
        } else if hosts || !self.board().is_some_and(|board| board.leave(id.0.into())) {
            // Ohne den Starter gibt es das Spiel nicht, und nicht jedes Brettspiel geht
            // mit einem Platz weniger weiter.
            return Outcome::Ended;
        }
        self.info.players.retain(|seat| seat.member() != Some(member));
        if self.board().is_some_and(|board| board.is_open()) {
            self.number_seats();
        }
        Outcome::Changed
    }

    fn board(&mut self) -> Option<&mut Board> {
        match &mut self.info.stage {
            Stage::Board(board) => Some(board),
            Stage::Arena | Stage::Scrapyard | Stage::Derby | Stage::Race => None,
        }
    }

    /// Die Welt von Blechschaden oder Blechrennen.
    fn derby(&mut self) -> Option<&mut derby::World> {
        match &mut self.realtime {
            Some(Realtime::Derby(derby)) => Some(&mut derby.simulation.world),
            _ => None,
        }
    }

    /// Nummeriert die Plätze am Brett fortlaufend, nachdem jemand gegangen ist. Nur
    /// zwischen den Partien: In einer laufenden behält jeder seine Nummer.
    fn number_seats(&mut self) {
        for (number, seat) in (0..).zip(&mut self.info.players) {
            seat.id = PlayerId(number);
        }
    }

    /// Die Verbindung zum Mitspieler ist abgebrochen, vielleicht nur kurz. Am
    /// Brett bleibt sein Platz reserviert, Echtzeitspiele laufen ohne ihn weiter.
    pub(crate) fn lost(&mut self, member: MemberId) -> Outcome {
        if self.is_realtime() { self.leave(member) } else { Outcome::Unchanged }
    }

    pub(crate) fn is_realtime(&self) -> bool {
        self.realtime.is_some()
    }

    /// Übernimmt Eingaben. Solche für ein anderes Spiel bleiben ohne Wirkung.
    pub(crate) fn input(&mut self, from: MemberId, packet: &Packet) {
        if packet.id() != self.info.id {
            return;
        }
        let Some(id) = self.info.seat(from).map(|seat| seat.id) else { return };
        match (&mut self.realtime, packet) {
            (Some(Realtime::Arena(arena)), Packet::ArenaInput { input, .. }) => {
                arena.simulation.input(id, input);
            }
            (Some(Realtime::Scrapyard(yard)), Packet::ScrapyardInput { input, .. }) => {
                yard.input(id, input);
            }
            (Some(Realtime::Derby(derby)), Packet::DerbyInput { input, .. }) => {
                derby.simulation.input(id, input);
            }
            _ => {}
        }
    }

    /// Rechnet einen Schritt des Echtzeitspiels und liefert fällige Zustände je Mitspieler.
    pub(crate) fn tick(&mut self) -> Vec<(MemberId, Packet)> {
        let id = self.info.id;
        let packets = match &mut self.realtime {
            None => Vec::new(),
            Some(Realtime::Arena(arena)) => {
                arena.tick(|snapshot| Packet::ArenaSnapshot { id, snapshot })
            }
            Some(Realtime::Derby(derby)) => {
                derby.tick(|snapshot| Packet::DerbySnapshot { id, snapshot })
            }
            Some(Realtime::Scrapyard(yard)) => {
                yard.tick(|_| {}, |snapshot| Packet::ScrapyardSnapshot { id, snapshot })
            }
        };
        let member = |id| self.info.players.iter().find(|seat| seat.id == id)?.member();
        packets.into_iter().filter_map(|(id, packet)| Some((member(id)?, packet))).collect()
    }
}

/// Verbindliche Simulation eines Echtzeitspiels.
enum Realtime {
    Arena(Staffed<arena::World, arena::Bot>),
    Scrapyard(Box<Simulation<scrapyard::World>>),
    Derby(Staffed<derby::World, derby::Bot>),
}

impl Realtime {
    fn join(&mut self) -> Option<PlayerId> {
        match self {
            Self::Arena(arena) => arena.simulation.join(),
            Self::Scrapyard(yard) => yard.join(),
            Self::Derby(derby) => derby.simulation.join(),
        }
    }

    fn leave(&mut self, id: PlayerId) {
        match self {
            Self::Arena(arena) => arena.leave(id),
            Self::Scrapyard(yard) => yard.leave(id),
            Self::Derby(derby) => derby.leave(id),
        }
    }

    /// `None`, wenn das Spiel keine Bots kennt oder voll ist.
    fn add_bot(&mut self, level: Level) -> Option<PlayerId> {
        match self {
            Self::Arena(arena) => arena.add_bot(level),
            Self::Scrapyard(_) => None,
            Self::Derby(derby) => derby.add_bot(level),
        }
    }

    /// Ob gerade eine Runde läuft, in der niemand die Bots umstellt. Schrottwache kennt keine.
    fn is_running(&self) -> bool {
        match self {
            Self::Arena(arena) => arena.simulation.world.is_running(),
            Self::Scrapyard(_) => false,
            Self::Derby(derby) => derby.simulation.world.is_running(),
        }
    }

    /// Beginnt die Runde, auch wenn noch nicht alle bereit sind. In Schrottwache wartet niemand.
    fn begin(&mut self) {
        match self {
            Self::Arena(arena) => arena.simulation.world.begin(),
            Self::Scrapyard(_) => {}
            Self::Derby(derby) => derby.simulation.world.begin(),
        }
    }

    /// Bricht die laufende Runde ab. In Schrottwache spielen alle gemeinsam weiter.
    fn abort(&mut self) {
        match self {
            Self::Arena(arena) => arena.simulation.world.abort(),
            Self::Scrapyard(_) => {}
            Self::Derby(derby) => derby.simulation.world.abort(),
        }
    }
}

/// Computergegner eines Spiels.
trait Robot<W: World> {
    fn new(level: Level, seed: u64) -> Self;

    /// Eingabe für den nächsten Schritt; `None`, wenn der Bot im Spiel nicht vorkommt.
    fn steer(&mut self, state: &W::State, me: PlayerId) -> Option<W::Input>;
}

impl Robot<arena::World> for arena::Bot {
    fn new(level: Level, seed: u64) -> Self {
        Self::new(level, seed)
    }

    fn steer(&mut self, state: &arena::State, me: PlayerId) -> Option<arena::Input> {
        Some(self.step(state, me, state.player(me)?.position))
    }
}

impl Robot<derby::World> for derby::Bot {
    fn new(level: Level, seed: u64) -> Self {
        Self::new(level, seed)
    }

    fn steer(&mut self, state: &derby::State, me: PlayerId) -> Option<derby::Input> {
        Some(self.step(state, me, state.car(me)?.body))
    }
}

/// Echtzeitspiel, in dem auch Bots sitzen. Sie rechnen hier mit und brauchen kein Netz.
struct Staffed<W: World, B> {
    simulation: Simulation<W>,
    bots: BTreeMap<PlayerId, B>,
}

impl<W: World, B: Robot<W>> Staffed<W, B> {
    fn new() -> Self {
        Self::with(W::new(rand::random()))
    }

    fn with(world: W) -> Self {
        Self { simulation: Simulation::with(world), bots: BTreeMap::new() }
    }

    fn add_bot(&mut self, level: Level) -> Option<PlayerId> {
        let id = self.simulation.seat()?;
        self.bots.insert(id, B::new(level, rand::random()));
        Some(id)
    }

    fn leave(&mut self, id: PlayerId) {
        self.simulation.leave(id);
        self.bots.remove(&id);
    }

    fn tick(&mut self, pack: impl Fn(Snapshot<W::State>) -> Packet) -> Vec<(PlayerId, Packet)> {
        let bots = &mut self.bots;
        // Jeder Bot sieht denselben Stand und gibt wie ein Mensch eine Eingabe je Schritt.
        let steer = |world: &mut W| {
            if bots.is_empty() {
                return;
            }
            let state = world.state();
            for (&id, bot) in bots {
                if let Some(input) = bot.steer(&state, id) {
                    world.apply(id, input);
                }
            }
        };
        self.simulation.tick(steer, pack)
    }
}

struct Simulation<W: World> {
    world: W,
    queues: BTreeMap<PlayerId, InputQueue<W::Input>>,
    tick: u32,
}

impl<W: World> Simulation<W> {
    fn new() -> Self {
        Self::with(W::new(rand::random()))
    }

    fn with(world: W) -> Self {
        Self { world, queues: BTreeMap::new(), tick: 0 }
    }

    fn join(&mut self) -> Option<PlayerId> {
        let id = self.world.spawn()?;
        self.queues.insert(id, InputQueue::default());
        Some(id)
    }

    /// Platz ohne Eingaben aus dem Netz, für einen Bot.
    fn seat(&mut self) -> Option<PlayerId> {
        self.world.spawn()
    }

    fn leave(&mut self, id: PlayerId) {
        self.world.remove(id);
        self.queues.remove(&id);
    }

    fn input(&mut self, id: PlayerId, packet: &InputPacket<W::Input>) {
        if let Some(queue) = self.queues.get_mut(&id) {
            queue.push(packet);
        }
    }

    /// `steer` lässt nach den Eingaben der Menschen mitrechnen, wer hier ohne Netz spielt.
    fn tick(
        &mut self,
        steer: impl FnOnce(&mut W),
        pack: impl Fn(Snapshot<W::State>) -> Packet,
    ) -> Vec<(PlayerId, Packet)> {
        self.tick = self.tick.wrapping_add(1);
        for (&id, queue) in &mut self.queues {
            for input in queue.take_for_tick() {
                self.world.apply(id, input);
            }
        }
        steer(&mut self.world);
        self.world.advance();
        if !self.tick.is_multiple_of(W::TICKS_PER_SNAPSHOT) {
            return Vec::new();
        }
        // Alle bekommen denselben Zustand, nur die Bestätigung unterscheidet sich.
        let state = Arc::new(self.world.state());
        self.queues
            .iter()
            .map(|(&id, queue)| {
                let acknowledged_input = queue.last_applied();
                let snapshot =
                    Snapshot { tick: self.tick, acknowledged_input, state: state.clone() };
                (id, pack(snapshot))
            })
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use iroh::SecretKey;
    use lancenter_arena::{FUSE_TICKS, Input, Phase};
    use lancenter_games::{Ludo, Move, Status, chess, ludo};

    use super::*;

    const CONNECT_FOUR: GameKind = GameKind::Board(BoardKind::ConnectFour);
    const LUDO: GameKind = GameKind::Board(BoardKind::Ludo);

    fn member() -> MemberId {
        SecretKey::generate().public()
    }

    fn ask(hosted: &mut Hosted, from: MemberId, request: Request) -> Outcome {
        hosted.handle(from, &"X".into(), request)
    }

    fn drop_disc(turn: u16, column: u8) -> Request {
        Request::Play { turn, action: Move::ConnectFour { column } }
    }

    fn board(hosted: &Hosted) -> &Board {
        match &hosted.info.stage {
            Stage::Board(board) => board,
            Stage::Arena | Stage::Scrapyard | Stage::Derby | Stage::Race => {
                panic!("kein Brettspiel")
            }
        }
    }

    /// Ein Schritt der Bombenarena.
    fn arena_tick(hosted: &mut Hosted) -> Vec<(MemberId, arena::Snapshot)> {
        let unpack = |(member, packet)| match packet {
            Packet::ArenaSnapshot { snapshot, .. } => (member, snapshot),
            other => panic!("{other:?}"),
        };
        hosted.tick().into_iter().map(unpack).collect()
    }

    /// Rechnet bis zum nächsten verschickten Zustand von Blechschaden.
    fn derby_states(hosted: &mut Hosted) -> Vec<(MemberId, derby::Snapshot)> {
        let unpack = |(member, packet)| match packet {
            Packet::DerbySnapshot { snapshot, .. } => (member, snapshot),
            other => panic!("{other:?}"),
        };
        let packets = std::iter::repeat_with(|| hosted.tick()).find(|sent| !sent.is_empty());
        packets.unwrap().into_iter().map(unpack).collect()
    }

    /// Rechnet bis zum nächsten verschickten Zustand von Schrottwache.
    fn scrapyard_states(hosted: &mut Hosted) -> Vec<(MemberId, scrapyard::Snapshot)> {
        let unpack = |(member, packet)| match packet {
            Packet::ScrapyardSnapshot { snapshot, .. } => (member, snapshot),
            other => panic!("{other:?}"),
        };
        let packets = std::iter::repeat_with(|| hosted.tick()).find(|sent| !sent.is_empty());
        packets.unwrap().into_iter().map(unpack).collect()
    }

    #[test]
    fn only_the_player_whose_turn_it_is_can_move() {
        let (a, b, stranger) = (member(), member(), member());
        let mut hosted = Hosted::new(CONNECT_FOUR, a, "A".into());
        // Allein lässt sich nicht beginnen.
        assert_eq!(ask(&mut hosted, a, drop_disc(0, 0)), Outcome::Unchanged);
        assert_eq!(ask(&mut hosted, b, Request::Join), Outcome::Changed);
        assert_eq!(ask(&mut hosted, stranger, Request::Join), Outcome::Refused);

        assert_eq!(ask(&mut hosted, stranger, drop_disc(0, 0)), Outcome::Unchanged);
        assert_eq!(ask(&mut hosted, b, drop_disc(0, 0)), Outcome::Unchanged);
        assert_eq!(ask(&mut hosted, a, drop_disc(0, 0)), Outcome::Changed);
        // Doppelklick: derselbe Zug ein zweites Mal.
        assert_eq!(ask(&mut hosted, a, drop_disc(0, 0)), Outcome::Unchanged);
        assert_eq!(ask(&mut hosted, b, drop_disc(0, 1)), Outcome::Unchanged);
        assert_eq!(ask(&mut hosted, b, drop_disc(1, 1)), Outcome::Changed);
        assert_eq!(board(&hosted).turn(), 2);
    }

    #[test]
    fn a_rematch_is_only_possible_afterwards_and_swaps_the_first_move() {
        let (a, b) = (member(), member());
        let mut hosted = Hosted::new(CONNECT_FOUR, a, "A".into());
        ask(&mut hosted, b, Request::Join);
        for (turn, column) in (0..).zip([0, 1, 0, 1, 0, 1]) {
            let from = if turn % 2 == 0 { a } else { b };
            assert_eq!(ask(&mut hosted, from, drop_disc(turn, column)), Outcome::Changed);
        }
        assert_eq!(ask(&mut hosted, b, Request::Rematch), Outcome::Unchanged);
        ask(&mut hosted, a, drop_disc(6, 0));
        assert_eq!(board(&hosted).status(), Some(Status::Won(Side::One)));
        assert_eq!(ask(&mut hosted, member(), Request::Rematch), Outcome::Unchanged);
        assert_eq!(ask(&mut hosted, b, Request::Rematch), Outcome::Changed);
        assert_eq!(board(&hosted).status(), Some(Status::Turn(Side::Two)));
    }

    #[test]
    fn chess_checks_moves_and_lets_either_player_resign() {
        let square = |file, rank| chess::Square::new(file, rank).unwrap();
        let step = |turn, from, to| {
            let request = chess::Move { from, to, promotion: None };
            Request::Play { turn, action: Move::Chess(chess::Action::Move(request)) }
        };
        let resign = |turn| Request::Play { turn, action: Move::Chess(chess::Action::Resign) };
        let (e2, e4, e5, e7) = (square(4, 1), square(4, 3), square(4, 4), square(4, 6));
        let (a, b) = (member(), member());
        let mut hosted = Hosted::new(GameKind::Board(BoardKind::Chess), a, "A".into());
        // Allein lässt sich weder ziehen noch aufgeben.
        assert_eq!(ask(&mut hosted, a, resign(0)), Outcome::Unchanged);
        ask(&mut hosted, b, Request::Join);

        assert_eq!(ask(&mut hosted, b, step(0, e7, e5)), Outcome::Unchanged);
        assert_eq!(ask(&mut hosted, a, step(0, e2, e5)), Outcome::Unchanged);
        assert_eq!(ask(&mut hosted, a, step(0, e2, e4)), Outcome::Changed);
        // Doppelt und verspätet: Der Stand, auf den sich der Zug bezieht, ist vorbei.
        assert_eq!(ask(&mut hosted, a, step(0, e2, e4)), Outcome::Unchanged);
        assert_eq!(ask(&mut hosted, b, step(0, e7, e5)), Outcome::Unchanged);
        assert_eq!(ask(&mut hosted, b, step(1, e7, e5)), Outcome::Changed);
        assert_eq!(board(&hosted).status(), Some(Status::Turn(Side::One)));

        assert_eq!(ask(&mut hosted, member(), resign(2)), Outcome::Unchanged);
        assert_eq!(ask(&mut hosted, b, resign(1)), Outcome::Unchanged);
        assert_eq!(ask(&mut hosted, b, Request::Rematch), Outcome::Unchanged);
        // B gibt auf, obwohl A am Zug ist.
        assert_eq!(ask(&mut hosted, b, resign(2)), Outcome::Changed);
        assert_eq!(board(&hosted).status(), Some(Status::Won(Side::One)));
        assert_eq!(ask(&mut hosted, a, resign(3)), Outcome::Unchanged);

        // In der Revanche spielt B Weiß.
        assert_eq!(ask(&mut hosted, a, Request::Rematch), Outcome::Changed);
        assert_eq!(board(&hosted).status(), Some(Status::Turn(Side::Two)));
        assert_eq!(board(&hosted).turn(), 0);
        assert_eq!(ask(&mut hosted, a, step(0, e2, e4)), Outcome::Unchanged);
        assert_eq!(ask(&mut hosted, b, step(0, e2, e4)), Outcome::Changed);
    }

    #[test]
    fn a_seat_at_the_board_survives_a_short_interruption() {
        let (a, b) = (member(), member());
        let mut hosted = Hosted::new(CONNECT_FOUR, a, "A".into());
        ask(&mut hosted, b, Request::Join);
        assert_eq!(hosted.lost(b), Outcome::Unchanged);
        assert!(hosted.info.seat(b).is_some());
        assert_eq!(ask(&mut hosted, b, Request::Leave), Outcome::Ended);
    }

    /// Die laufende Partie des Würfelrennens.
    fn race(hosted: &Hosted) -> &Ludo {
        match board(hosted) {
            Board::Ludo(Some(game)) => game,
            other => panic!("{other:?}"),
        }
    }

    /// Würfelrennen, das `members[0]` gestartet und mit allen begonnen hat.
    fn racing(members: &[MemberId]) -> Hosted {
        let mut hosted = Hosted::new(LUDO, members[0], "A".into());
        for &member in &members[1..] {
            assert_eq!(ask(&mut hosted, member, Request::Join), Outcome::Changed);
        }
        assert_eq!(ask(&mut hosted, members[0], Request::Begin), Outcome::Changed);
        hosted
    }

    fn act(hosted: &Hosted, action: ludo::Action) -> Request {
        Request::Play { turn: race(hosted).step(), action: Move::Ludo(action) }
    }

    /// Mitglied auf einem Platz des Würfelrennens.
    fn seated(hosted: &Hosted, seat: ludo::Seat) -> MemberId {
        let player = race(hosted).player(seat).unwrap();
        let taken = hosted.info.players.iter().find(|taken| usize::from(taken.id.0) == player);
        taken.unwrap().member().unwrap()
    }

    /// Wer am Zug ist, tut, was die Regeln vorschlagen, bis die Partie endet oder die
    /// Bedingung gilt.
    fn race_until(hosted: &mut Hosted, done: impl Fn(&Ludo) -> bool) {
        for _ in 0..100_000 {
            let game = race(hosted);
            let (Some(seat), false) = (game.to_move(), done(game)) else { return };
            let request = act(hosted, game.suggest().unwrap());
            let member = seated(hosted, seat);
            assert_eq!(ask(hosted, member, request), Outcome::Changed);
        }
        panic!("die Partie endet nicht");
    }

    #[test]
    fn ludo_gathers_players_until_the_starter_begins() {
        let [a, b, c, d, late] = std::array::from_fn(|_| member());
        let mut hosted = Hosted::new(LUDO, a, "A".into());
        let roll = Request::Play { turn: 0, action: Move::Ludo(ludo::Action::Roll) };
        // Allein beginnt niemand, und vor dem Beginn wird nicht gewürfelt.
        assert_eq!(ask(&mut hosted, a, Request::Begin), Outcome::Unchanged);
        assert_eq!(ask(&mut hosted, b, Request::Join), Outcome::Changed);
        assert_eq!(ask(&mut hosted, a, roll), Outcome::Unchanged);
        assert_eq!(ask(&mut hosted, b, Request::Begin), Outcome::Unchanged);
        assert_eq!(ask(&mut hosted, c, Request::Join), Outcome::Changed);
        assert_eq!(ask(&mut hosted, d, Request::Join), Outcome::Changed);
        assert!(hosted.info.is_full());
        assert_eq!(ask(&mut hosted, late, Request::Join), Outcome::Refused);

        // Wer vorher geht, macht seinen Platz frei; die anderen rücken auf.
        assert_eq!(ask(&mut hosted, c, Request::Leave), Outcome::Changed);
        assert_eq!(ask(&mut hosted, late, Request::Join), Outcome::Changed);
        let ids = |hosted: &Hosted| {
            let seat = |member| hosted.info.seat(member).map(|seat| seat.id.0);
            [a, b, c, d, late].map(seat)
        };
        assert_eq!(ids(&hosted), [Some(0), Some(1), None, Some(2), Some(3)]);
        assert_eq!(*board(&hosted), Board::Ludo(None));
        assert!(hosted.info.is_plausible(a));

        assert_eq!(ask(&mut hosted, a, Request::Begin), Outcome::Changed);
        assert_eq!(race(&hosted).seats().count(), 4);
        assert_eq!(race(&hosted).to_move(), Some(ludo::Seat::One));
        assert_eq!(ask(&mut hosted, a, Request::Begin), Outcome::Unchanged);
        assert_eq!(ask(&mut hosted, a, roll), Outcome::Changed);
    }

    #[test]
    fn ludo_seats_two_players_opposite_and_lets_latecomers_only_watch() {
        let (a, b, late) = (member(), member(), member());
        let mut hosted = racing(&[a, b]);
        assert_eq!(race(&hosted).seats().collect::<Vec<_>>(), [ludo::Seat::One, ludo::Seat::Three]);
        assert_eq!(seated(&hosted, ludo::Seat::Three), b);
        // Zwei Plätze sind frei, aber die Partie läuft schon.
        assert!(hosted.info.is_full() && !hosted.info.is_crowded());
        assert_eq!(ask(&mut hosted, late, Request::Join), Outcome::Refused);
        let roll = act(&hosted, ludo::Action::Roll);
        assert_eq!(ask(&mut hosted, late, roll), Outcome::Unchanged);
        assert_eq!(ask(&mut hosted, late, Request::Rematch), Outcome::Unchanged);
        assert_eq!(race(&hosted).step(), 0);
    }

    #[test]
    fn ludo_rolls_on_the_host_and_drops_late_requests() {
        let (a, b) = (member(), member());
        let mut hosted = racing(&[a, b]);
        let roll = act(&hosted, ludo::Action::Roll);
        let step = act(&hosted, ludo::Action::Move { token: 0 });
        assert_eq!(ask(&mut hosted, b, roll), Outcome::Unchanged);
        assert_eq!(ask(&mut hosted, a, step), Outcome::Unchanged);
        assert_eq!(ask(&mut hosted, a, roll), Outcome::Changed);
        // Doppelklick: Der Stand, auf den sich der Wurf bezieht, ist vorbei.
        assert_eq!(ask(&mut hosted, a, roll), Outcome::Unchanged);
        assert_eq!(race(&hosted).step(), 1);
        assert_eq!(race(&hosted).last_roll().map(|roll| roll.seat), Some(ludo::Seat::One));

        // Die Augenzahl steht in keiner Anfrage: Sie fällt hier, jedes Mal neu.
        let mut seen = [false; 6];
        for _ in 0..200 {
            let before = race(&hosted).step();
            race_until(&mut hosted, |game| game.step() != before);
            if race(&hosted).last_change() == ludo::Change::Roll {
                let value = race(&hosted).last_roll().unwrap().value;
                seen[usize::from(value) - 1] = true;
            }
        }
        assert_eq!(seen, [true; 6]);
    }

    #[test]
    fn ludo_goes_on_without_a_player_and_ranks_everyone() {
        use ludo::Seat::{One, Three, Two};
        let (a, b, c) = (member(), member(), member());
        let mut hosted = racing(&[a, b, c]);
        race_until(&mut hosted, |game| game.step() >= 40);
        // Eine Unterbrechung kostet den Platz noch nicht.
        assert_eq!(hosted.lost(b), Outcome::Unchanged);
        assert_eq!(race(&hosted).state(Two), ludo::SeatState::Playing);

        assert_eq!(ask(&mut hosted, b, Request::Leave), Outcome::Changed);
        assert_eq!(race(&hosted).state(Two), ludo::SeatState::Retired);
        assert_eq!(hosted.info.seat(b), None);
        assert_eq!(ask(&mut hosted, b, Request::Leave), Outcome::Unchanged);
        assert_eq!(ask(&mut hosted, b, Request::Join), Outcome::Refused);
        // Die anderen behalten ihre Plätze und spielen weiter.
        assert_eq!((seated(&hosted, One), seated(&hosted, Three)), (a, c));
        assert!(!race(&hosted).is_over());
        let before = race(&hosted).step();
        race_until(&mut hosted, |game| game.step() >= before + 20);
        assert_eq!(ask(&mut hosted, a, Request::Rematch), Outcome::Unchanged);

        // Zu zweit gewinnt, wer bleibt.
        assert_eq!(ask(&mut hosted, c, Request::Leave), Outcome::Changed);
        assert!(race(&hosted).is_over());
        assert_eq!(race(&hosted).ranking(), [One, Three, Two]);
        // Allein gibt es keine Revanche, und ohne den Starter kein Spiel.
        assert_eq!(ask(&mut hosted, a, Request::Rematch), Outcome::Unchanged);
        assert_eq!(ask(&mut hosted, a, Request::Leave), Outcome::Ended);
    }

    #[test]
    fn ludo_is_played_to_the_end_and_repeated_by_those_who_stayed() {
        use ludo::Seat::{One, Three, Two};
        let (a, b, c) = (member(), member(), member());
        let mut hosted = racing(&[a, b, c]);
        assert_eq!(ask(&mut hosted, b, Request::Rematch), Outcome::Unchanged);
        race_until(&mut hosted, |_| false);
        let game = race(&hosted).clone();
        assert!(game.is_over());
        let mut ranking = game.ranking();
        assert_eq!(game.place(ranking[0]), Some(1));
        ranking.sort_by_key(|seat| seat.index());
        assert_eq!(ranking, [One, Two, Three]);
        let roll = act(&hosted, ludo::Action::Roll);
        assert_eq!(ask(&mut hosted, a, roll), Outcome::Unchanged);

        // In der Revanche beginnt der Nächste.
        assert_eq!(ask(&mut hosted, member(), Request::Rematch), Outcome::Unchanged);
        assert_eq!(ask(&mut hosted, c, Request::Rematch), Outcome::Changed);
        assert_eq!((race(&hosted).step(), race(&hosted).to_move()), (0, Some(Two)));
        race_until(&mut hosted, |_| false);

        // Wer nach dem Ende geht, fehlt in der nächsten Partie; die anderen rücken auf.
        assert_eq!(ask(&mut hosted, b, Request::Leave), Outcome::Changed);
        assert_eq!(race(&hosted).ranking().len(), 3);
        assert_eq!(ask(&mut hosted, a, Request::Rematch), Outcome::Changed);
        assert_eq!(race(&hosted).seats().collect::<Vec<_>>(), [One, Three]);
        assert_eq!((seated(&hosted, One), seated(&hosted, Three)), (a, c));
        assert!(hosted.info.is_plausible(a));
    }

    #[test]
    fn arena_goes_on_without_a_player_and_ignores_old_inputs() {
        let (a, b) = (member(), member());
        let mut hosted = Hosted::new(GameKind::Arena, a, "A".into());
        assert_eq!(ask(&mut hosted, b, Request::Join), Outcome::Changed);
        ask(&mut hosted, a, Request::Begin);
        let position = |hosted: &mut Hosted| {
            arena_tick(hosted)[0].1.state.player(PlayerId(1)).map(|player| player.position)
        };
        let before = position(&mut hosted).unwrap();
        // Platz 1 startet in der Ecke unten rechts.
        let input = InputPacket { newest: 1, inputs: vec![Input::new(false, false, true, false)] };
        let id = MatchId(hosted.info.id.0.wrapping_add(1));
        hosted.input(b, &Packet::ArenaInput { id, input: input.clone() });
        assert_eq!(position(&mut hosted), Some(before));
        let id = hosted.info.id;
        hosted.input(b, &Packet::ArenaInput { id, input });
        assert_ne!(position(&mut hosted), Some(before));

        assert_eq!(hosted.lost(b), Outcome::Changed);
        assert_eq!(position(&mut hosted), None);
        assert_eq!(hosted.info.players.len(), 1);
    }

    #[test]
    fn arena_runs_rounds_and_tells_everyone_the_same() {
        let (a, b) = (member(), member());
        let mut hosted = Hosted::new(GameKind::Arena, a, "A".into());
        let alone = arena_tick(&mut hosted);
        assert_eq!(alone.len(), 1);
        assert_eq!(alone[0].1.state.phase, Phase::Free);
        ask(&mut hosted, b, Request::Join);
        assert_eq!(arena_tick(&mut hosted)[0].1.state.phase, Phase::Waiting);
        ask(&mut hosted, a, Request::Begin);
        let bomb = Input::default().with_bomb(true);
        let id = hosted.info.id;
        let input = InputPacket { newest: 1, inputs: vec![bomb] };
        hosted.input(b, &Packet::ArenaInput { id, input });
        let states = arena_tick(&mut hosted);
        assert_eq!(states.iter().map(|(member, _)| *member).collect::<Vec<_>>(), [a, b]);
        assert!(Arc::ptr_eq(&states[0].1.state, &states[1].1.state));
        assert_eq!((states[0].1.acknowledged_input, states[1].1.acknowledged_input), (0, 1));
        let state = &states[0].1.state;
        assert!(matches!(state.phase, Phase::Playing { .. }));
        assert_eq!(state.bombs.iter().map(|bomb| bomb.owner).collect::<Vec<_>>(), [PlayerId(1)]);
        // Wer auf seiner Bombe stehen bleibt, verliert die Runde.
        let over = std::iter::repeat_with(|| arena_tick(&mut hosted))
            .take(usize::from(FUSE_TICKS) + 1)
            .find_map(|states| match states[0].1.state.phase {
                Phase::Over { winner, .. } => Some(winner),
                _ => None,
            });
        assert_eq!(over, Some(Some(PlayerId(0))));
    }

    fn bots(hosted: &Hosted) -> Vec<Level> {
        hosted.info.players.iter().filter_map(Seat::bot).collect()
    }

    /// Echtzeitspiele, in denen Bots freie Plätze füllen.
    const STAFFED: [GameKind; 3] = [GameKind::Arena, GameKind::Derby, GameKind::Race];

    #[test]
    fn only_the_starter_sets_bots() {
        for kind in STAFFED {
            let (a, b) = (member(), member());
            let mut hosted = Hosted::new(kind, a, "A".into());
            ask(&mut hosted, b, Request::Join);
            for stranger in [b, member()] {
                let refused = ask(&mut hosted, stranger, Request::AddBot(Level::Hard));
                assert_eq!(refused, Outcome::Unchanged);
            }
            assert_eq!(bots(&hosted), []);
            for level in Level::ALL {
                assert_eq!(ask(&mut hosted, a, Request::AddBot(level)), Outcome::Changed);
            }
            assert_eq!(bots(&hosted), Level::ALL);
            let names: Vec<_> = hosted.info.players.iter().map(|seat| seat.name.as_str()).collect();
            assert_eq!(names, ["A", "X", "Bot Ada", "Bot Ben", "Bot Cleo"]);
            assert!(hosted.info.is_plausible(a));

            assert_eq!(ask(&mut hosted, b, Request::RemoveBot), Outcome::Unchanged);
            assert_eq!(ask(&mut hosted, a, Request::RemoveBot), Outcome::Changed);
            // Der zuletzt gekommene geht; sein Name ist danach wieder frei.
            assert_eq!(bots(&hosted), [Level::Easy, Level::Medium]);
            assert_eq!(ask(&mut hosted, a, Request::AddBot(Level::Easy)), Outcome::Changed);
            assert_eq!(hosted.info.players[4].name.as_str(), "Bot Cleo");
            for _ in 0..3 {
                assert_eq!(ask(&mut hosted, a, Request::RemoveBot), Outcome::Changed);
            }
            assert_eq!(ask(&mut hosted, a, Request::RemoveBot), Outcome::Unchanged);
            assert_eq!(hosted.info.players.len(), 2);
        }
    }

    #[test]
    fn bots_stay_as_they_are_during_a_round() {
        for kind in STAFFED {
            let a = member();
            let mut hosted = Hosted::new(kind, a, "A".into());
            let (add, remove) = (Request::AddBot(Level::Easy), Request::RemoveBot);
            // Allein und vor dem Start.
            for _ in 0..2 {
                assert_eq!(ask(&mut hosted, a, add), Outcome::Changed);
            }
            assert_eq!(ask(&mut hosted, a, remove), Outcome::Changed);
            assert_eq!(ask(&mut hosted, a, add), Outcome::Changed);
            ask(&mut hosted, a, Request::Begin);
            for request in [add, remove] {
                assert_eq!(ask(&mut hosted, a, request), Outcome::Unchanged, "{kind:?}");
            }
            assert_eq!(bots(&hosted).len(), 2);

            // Für einen Menschen macht trotzdem einer Platz.
            ask(&mut hosted, a, Request::Abort);
            while !hosted.info.is_crowded() {
                assert_eq!(ask(&mut hosted, a, add), Outcome::Changed);
            }
            ask(&mut hosted, a, Request::Begin);
            assert_eq!(ask(&mut hosted, member(), Request::Join), Outcome::Changed);
            assert_eq!(bots(&hosted).len(), kind.max_players() - 2);
            assert_eq!(ask(&mut hosted, a, remove), Outcome::Unchanged, "{kind:?}");

            ask(&mut hosted, a, Request::Abort);
            assert_eq!(ask(&mut hosted, a, remove), Outcome::Changed);
        }
    }

    #[test]
    fn bots_may_change_in_the_break_after_a_round() {
        let a = member();
        let mut hosted = Hosted::new(GameKind::Arena, a, "A".into());
        ask(&mut hosted, a, Request::AddBot(Level::Easy));
        ask(&mut hosted, a, Request::Begin);
        // Der Mensch bleibt auf seiner Bombe stehen.
        let input = InputPacket { newest: 1, inputs: vec![Input::default().with_bomb(true)] };
        hosted.input(a, &Packet::ArenaInput { id: hosted.info.id, input });
        let over = std::iter::repeat_with(|| arena_tick(&mut hosted))
            .take(usize::from(FUSE_TICKS) + 1)
            .any(|states| matches!(states[0].1.state.phase, Phase::Over { .. }));
        assert!(over);
        assert_eq!(ask(&mut hosted, a, Request::AddBot(Level::Hard)), Outcome::Changed);
        assert_eq!(ask(&mut hosted, a, Request::RemoveBot), Outcome::Changed);
    }

    #[test]
    fn other_games_know_no_bots() {
        for kind in GameKind::ALL.into_iter().filter(|kind| !STAFFED.contains(kind)) {
            let a = member();
            let mut hosted = Hosted::new(kind, a, "A".into());
            let refused = ask(&mut hosted, a, Request::AddBot(Level::Easy));
            assert_eq!(refused, Outcome::Unchanged, "{kind:?}");
            assert_eq!(hosted.info.players.len(), 1);
        }
    }

    #[test]
    fn a_bot_makes_room_for_a_human() {
        for kind in STAFFED {
            let (a, seats) = (member(), kind.max_players());
            let mut hosted = Hosted::new(kind, a, "A".into());
            for _ in 1..seats {
                assert_eq!(ask(&mut hosted, a, Request::AddBot(Level::Medium)), Outcome::Changed);
            }
            assert_eq!(ask(&mut hosted, a, Request::AddBot(Level::Medium)), Outcome::Unchanged);
            assert!(hosted.info.is_crowded() && !hosted.info.is_full());

            for left in (0..seats - 1).rev() {
                let human = member();
                assert_eq!(ask(&mut hosted, human, Request::Join), Outcome::Changed);
                assert!(hosted.info.seat(human).is_some());
                assert_eq!((bots(&hosted).len(), hosted.info.players.len()), (left, seats));
                assert!(hosted.info.is_plausible(a));
            }
            // Jeder Platz hat eine eigene Figur.
            let mut ids: Vec<_> = hosted.info.players.iter().map(|seat| seat.id).collect();
            ids.sort_unstable();
            ids.dedup();
            assert_eq!(ids.len(), seats);
            assert!(hosted.info.is_full());
            assert_eq!(ask(&mut hosted, member(), Request::Join), Outcome::Refused);
        }
    }

    #[test]
    fn bots_play_rounds_and_stay_when_humans_come_and_go() {
        let (a, b) = (member(), member());
        let mut hosted = Hosted::new(GameKind::Arena, a, "A".into());
        ask(&mut hosted, a, Request::AddBot(Level::Hard));
        ask(&mut hosted, a, Request::AddBot(Level::Easy));
        ask(&mut hosted, b, Request::Join);
        let state = |hosted: &mut Hosted| {
            let states =
                std::iter::repeat_with(|| arena_tick(hosted)).find(|s| !s.is_empty()).unwrap();
            // Zustände gehen nur an Menschen.
            let to: Vec<_> = states.iter().map(|(member, _)| *member).collect();
            (to, states[0].1.state.clone())
        };
        state(&mut hosted);
        let (to, first) = state(&mut hosted);
        assert_eq!(to, [a, b]);
        // Auf die Bots wartet niemand, auf die Menschen schon.
        assert_eq!(first.phase, Phase::Waiting);
        let ready: Vec<_> = first.players.iter().map(|player| player.ready).collect();
        assert_eq!(ready, [false, true, true, false]);

        // Nur der Starter wartet nicht länger, und nur er bricht ab. Danach sind alle noch da.
        let round = first.round;
        ask(&mut hosted, b, Request::Begin);
        assert_eq!(state(&mut hosted).1.phase, Phase::Waiting);
        ask(&mut hosted, a, Request::Begin);
        ask(&mut hosted, b, Request::Abort);
        let running = state(&mut hosted).1;
        assert!(running.phase.is_running() && running.round == round);
        ask(&mut hosted, a, Request::Abort);
        let again = state(&mut hosted).1;
        assert_eq!((again.phase, again.players.len()), (Phase::Waiting, 4));
        ask(&mut hosted, a, Request::Begin);
        let first = state(&mut hosted).1;

        assert_eq!(hosted.lost(b), Outcome::Changed);
        assert_eq!(ask(&mut hosted, b, Request::Leave), Outcome::Unchanged);
        assert_eq!(bots(&hosted), [Level::Hard, Level::Easy]);
        let (to, _) = state(&mut hosted);
        assert_eq!(to, [a]);

        // Der Mensch steht still und überlebt deshalb; die Bots laufen und legen Bomben.
        let bomber = std::iter::repeat_with(|| state(&mut hosted).1)
            .take(usize::from(FUSE_TICKS))
            .find_map(|state| state.bombs.first().map(|bomb| bomb.owner));
        assert!(bomber.is_some_and(|owner| owner != PlayerId(0)));
        let later = state(&mut hosted).1;
        let moved =
            |id| later.player(id).map(|p| p.position) != first.player(id).map(|p| p.position);
        assert!(!moved(PlayerId(0)) && moved(PlayerId(1)) && moved(PlayerId(2)));
    }

    #[test]
    fn derby_tells_everyone_the_same_and_goes_on_without_a_player() {
        let (a, b) = (member(), member());
        let mut hosted = Hosted::new(GameKind::Derby, a, "A".into());
        assert_eq!(derby_states(&mut hosted)[0].1.state.phase, derby::Phase::Free);
        assert_eq!(ask(&mut hosted, b, Request::Join), Outcome::Changed);
        assert!(hosted.is_realtime());
        let sent = (0..60).filter(|_| !hosted.tick().is_empty()).count();
        assert_eq!(sent as u32, 60 / derby::TICKS_PER_SNAPSHOT);

        let id = hosted.info.id;
        let input = InputPacket { newest: 1, inputs: vec![derby::Input::new(1.0, 0.0)] };
        // Eingaben eines anderen Spiels und der falschen Art zählen nicht.
        let old = MatchId(id.0.wrapping_add(1));
        hosted.input(b, &Packet::DerbyInput { id: old, input: input.clone() });
        let arena = InputPacket { newest: 1, inputs: vec![Input::default()] };
        hosted.input(b, &Packet::ArenaInput { id, input: arena });
        assert_eq!(derby_states(&mut hosted)[1].1.acknowledged_input, 0);
        hosted.input(b, &Packet::DerbyInput { id, input });
        let states = derby_states(&mut hosted);
        assert_eq!(states.iter().map(|(member, _)| *member).collect::<Vec<_>>(), [a, b]);
        assert!(Arc::ptr_eq(&states[0].1.state, &states[1].1.state));
        assert_eq!((states[0].1.acknowledged_input, states[1].1.acknowledged_input), (0, 1));
        assert_eq!(states[0].1.state.cars.len(), 2);
        assert_ne!(states[0].1.state.phase, derby::Phase::Free);

        assert_eq!(hosted.lost(b), Outcome::Changed);
        let states = derby_states(&mut hosted);
        assert_eq!((states.len(), states[0].1.state.cars.len()), (1, 1));
        assert_eq!(hosted.info.players.len(), 1);
    }

    #[test]
    fn derby_bots_drive_and_stay_when_humans_come_and_go() {
        let (a, b) = (member(), member());
        let mut hosted = Hosted::new(GameKind::Derby, a, "A".into());
        ask(&mut hosted, a, Request::AddBot(Level::Hard));
        ask(&mut hosted, a, Request::AddBot(Level::Easy));
        ask(&mut hosted, b, Request::Join);
        let first = derby_states(&mut hosted);
        // Zustände gehen nur an Menschen.
        assert_eq!(first.iter().map(|(member, _)| *member).collect::<Vec<_>>(), [a, b]);
        let first = first[0].1.state.clone();
        assert_eq!(first.cars.len(), 4);
        assert_eq!(first.phase, derby::Phase::Waiting);
        // Nur der Starter wählt die Arena und wartet nicht länger auf die anderen.
        ask(&mut hosted, b, Request::Choose(derby::Layout::Ring));
        ask(&mut hosted, b, Request::Begin);
        let still = derby_states(&mut hosted)[0].1.state.clone();
        assert_eq!((still.layout, still.phase), (first.layout, derby::Phase::Waiting));
        ask(&mut hosted, a, Request::Choose(derby::Layout::Ring));
        // Eine Rennstrecke gibt es in Blechschaden nicht.
        ask(&mut hosted, a, Request::Choose(derby::Layout::Dirt));
        ask(&mut hosted, a, Request::Begin);
        let first = derby_states(&mut hosted)[0].1.state.clone();
        assert_eq!(first.layout, derby::Layout::Ring);
        // Auch abbrechen kann nur er. Danach sind alle noch da.
        ask(&mut hosted, b, Request::Abort);
        assert_eq!(derby_states(&mut hosted)[0].1.state.round, first.round);
        ask(&mut hosted, a, Request::Abort);
        let again = derby_states(&mut hosted)[0].1.state.clone();
        assert_eq!((again.phase, again.layout), (derby::Phase::Waiting, first.layout));
        assert_eq!(again.cars.len(), first.cars.len());
        ask(&mut hosted, a, Request::Begin);
        let first = derby_states(&mut hosted)[0].1.state.clone();
        assert!(matches!(first.phase, derby::Phase::Countdown { .. }));

        assert_eq!(hosted.lost(b), Outcome::Changed);
        assert_eq!(bots(&hosted), [Level::Hard, Level::Easy]);
        // Vor dem Start stehen alle, kurz danach fahren die Bots.
        let start = u32::from(derby::COUNTDOWN_TICKS);
        let later = std::iter::repeat_with(|| derby_states(&mut hosted))
            .nth((start * 4 / 3 / derby::TICKS_PER_SNAPSHOT) as usize)
            .unwrap();
        assert_eq!(later.iter().map(|(member, _)| *member).collect::<Vec<_>>(), [a]);
        let place = |state: &derby::State, id| state.car(PlayerId(id)).unwrap().body.position;
        for bot in [1, 2] {
            let driven = place(&later[0].1.state, bot).distance(place(&first, bot));
            assert!(driven > 0.5, "Bot {bot} fuhr nur {driven} Kacheln");
        }
    }

    #[test]
    fn scrapyard_tells_everyone_the_same_and_goes_on_without_a_player() {
        let (a, b) = (member(), member());
        let mut hosted = Hosted::new(GameKind::Scrapyard, a, "A".into());
        assert_eq!(ask(&mut hosted, b, Request::Join), Outcome::Changed);
        assert!(hosted.is_realtime());
        let sent = (0..60).filter(|_| !hosted.tick().is_empty()).count();
        assert_eq!(sent as u32, 60 / scrapyard::TICKS_PER_SNAPSHOT);

        let id = hosted.info.id;
        let inputs = vec![scrapyard::Input::towards(1.0, 0.0).aiming(1.0)];
        let input = InputPacket { newest: 1, inputs };
        // Eingaben eines anderen Spiels und der falschen Art zählen nicht.
        let old = MatchId(id.0.wrapping_add(1));
        hosted.input(b, &Packet::ScrapyardInput { id: old, input: input.clone() });
        let arena = InputPacket { newest: 1, inputs: vec![Input::default()] };
        hosted.input(b, &Packet::ArenaInput { id, input: arena });
        assert_eq!(scrapyard_states(&mut hosted)[1].1.acknowledged_input, 0);
        hosted.input(b, &Packet::ScrapyardInput { id, input });
        let states = scrapyard_states(&mut hosted);
        assert_eq!(states.iter().map(|(member, _)| *member).collect::<Vec<_>>(), [a, b]);
        assert!(Arc::ptr_eq(&states[0].1.state, &states[1].1.state));
        assert_eq!((states[0].1.acknowledged_input, states[1].1.acknowledged_input), (0, 1));
        assert_eq!(states[0].1.state.players.len(), 2);

        assert_eq!(hosted.lost(b), Outcome::Changed);
        let states = scrapyard_states(&mut hosted);
        assert_eq!((states.len(), states[0].1.state.players.len()), (1, 1));
        assert_eq!(hosted.info.players.len(), 1);
    }

    #[test]
    fn realtime_games_refuse_players_until_a_seat_is_free() {
        for kind in [GameKind::Arena, GameKind::Scrapyard, GameKind::Derby, GameKind::Race] {
            let guest = member();
            let mut hosted = Hosted::new(kind, member(), "A".into());
            assert_eq!(ask(&mut hosted, guest, Request::Join), Outcome::Changed);
            for _ in 2..kind.max_players() {
                assert_eq!(ask(&mut hosted, member(), Request::Join), Outcome::Changed);
            }
            let late = member();
            assert_eq!(ask(&mut hosted, late, Request::Join), Outcome::Refused);
            assert_eq!(ask(&mut hosted, guest, Request::Leave), Outcome::Changed);
            assert_eq!(ask(&mut hosted, late, Request::Join), Outcome::Changed);
            assert_eq!(hosted.info.seat(late).map(|seat| seat.id), Some(PlayerId(1)));
        }
    }

    #[test]
    fn forged_match_information_is_recognised() {
        let (a, b) = (member(), member());
        let mut info = Hosted::new(CONNECT_FOUR, a, "A".into()).info;
        assert!(info.is_plausible(a));
        assert!(!info.is_plausible(b));
        let seat = info.players[0].clone();
        info.players.extend([seat.clone(), seat]);
        assert!(!info.is_plausible(a));
    }

    #[test]
    fn forged_bot_seats_are_recognised() {
        let (a, b) = (member(), member());
        let bot = |id| Seat {
            id: PlayerId(id),
            occupant: Occupant::Bot(Level::Hard),
            name: "Bot Ada".into(),
        };
        // Am Brett und in Schrottwache sitzt nie ein Bot.
        for kind in GameKind::ALL.into_iter().filter(|kind| !STAFFED.contains(kind)) {
            let mut info = Hosted::new(kind, a, "A".into()).info;
            info.players.push(bot(1));
            assert!(!info.is_plausible(a), "{kind:?}");
        }
        for kind in STAFFED {
            let mut info = Hosted::new(kind, a, "A".into()).info;
            info.players.push(bot(1));
            assert!(info.is_plausible(a));
            // Ein Spiel gehört dem, der es ausrichtet, auch wenn darin nur Bots sitzen.
            assert!(!info.is_plausible(b));
            info.players.remove(0);
            assert!(!info.is_plausible(a));
            // Mehr Plätze als Figuren gibt es auch mit Bots nicht.
            let mut crowd = Hosted::new(kind, a, "A".into()).info;
            crowd.players.extend((1..=kind.max_players() as u8).map(bot));
            assert!(!crowd.is_plausible(a));
        }
    }
}
