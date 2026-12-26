//! Spiele innerhalb der Gruppe.
//!
//! Wer ein Spiel startet, richtet es auf seinem Rechner aus und entscheidet über
//! jeden Zug. Alle anderen bekommen nach jeder Änderung den vollständigen Stand.
//! Dieses Modul kennt keine Verbindungen und ist dadurch einzeln testbar.

use std::{collections::BTreeMap, sync::Arc, time::Duration};

use lancenter_arena::{
    InputPacket, InputQueue, MAX_PLAYERS, PlayerId, Snapshot, TICKS_PER_SNAPSHOT, World,
};
use lancenter_games::{Board, BoardKind, Side};
use serde::{Deserialize, Serialize};

use crate::{PlayerName, group::MemberId, protocol::Request};

/// So lange bleibt der Platz am Brett nach einem Verbindungsabbruch reserviert.
pub(crate) const RESERVATION: Duration = Duration::from_secs(45);

/// Zufällige Nummer eines Spiels.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct MatchId(u32);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum GameKind {
    Board(BoardKind),
    /// Echtzeitspiel aus `lancenter-arena`.
    Arena,
}

impl GameKind {
    pub const ALL: [Self; 3] =
        [Self::Board(BoardKind::ConnectFour), Self::Board(BoardKind::Chess), Self::Arena];

    pub fn max_players(self) -> usize {
        match self {
            Self::Board(_) => 2,
            Self::Arena => MAX_PLAYERS,
        }
    }
}

/// Mitspieler auf seinem Platz.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Seat {
    pub id: PlayerId,
    pub member: MemberId,
    pub name: PlayerName,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum Stage {
    /// Platz 0 spielt [`Side::One`], Platz 1 [`Side::Two`].
    Board(Board),
    /// Der Zustand kommt getrennt davon als Folge von Snapshots.
    Arena,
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
        }
    }

    /// Zahl der bisherigen Züge; `None` in der Arena.
    pub fn turn(&self) -> Option<u16> {
        match &self.stage {
            Stage::Board(board) => Some(board.turn()),
            Stage::Arena => None,
        }
    }

    pub fn is_full(&self) -> bool {
        self.players.len() >= self.kind().max_players()
    }

    pub fn seat(&self, member: MemberId) -> Option<&Seat> {
        self.players.iter().find(|seat| seat.member == member)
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
            .find(|&side| self.player(side).is_some_and(|seat| seat.member == member))
    }

    /// Ob die Angaben von diesem Absender stammen können.
    pub(crate) fn is_plausible(&self, starter: MemberId) -> bool {
        self.players.len() <= self.kind().max_players()
            && self.players.first().is_some_and(|seat| seat.member == starter)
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
    arena: Option<Arena>,
}

impl Hosted {
    pub(crate) fn new(kind: GameKind, starter: MemberId, name: PlayerName) -> Self {
        let (stage, arena) = match kind {
            GameKind::Board(kind) => (Stage::Board(Board::new(kind, Side::One)), None),
            GameKind::Arena => (Stage::Arena, Some(Arena::new())),
        };
        let info = MatchInfo { id: MatchId(rand::random()), players: Vec::new(), stage };
        let mut hosted = Self { info, arena };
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
            Request::Play { turn, action } => {
                let ready = self.info.is_full();
                let Some(side) = self.info.side(from) else { return Outcome::Unchanged };
                let Stage::Board(board) = &mut self.info.stage else { return Outcome::Unchanged };
                if ready && board.turn() == turn && board.play(side, action).is_ok() {
                    Outcome::Changed
                } else {
                    Outcome::Unchanged
                }
            }
            Request::Rematch => {
                if self.info.side(from).is_none() {
                    return Outcome::Unchanged;
                }
                match &mut self.info.stage {
                    Stage::Board(board) if board.is_over() => {
                        // Beim nächsten Mal beginnt der andere.
                        *board = Board::new(board.kind(), board.first().other());
                        Outcome::Changed
                    }
                    _ => Outcome::Unchanged,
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
        let id = match &mut self.arena {
            Some(arena) => arena.join(),
            None => Some(PlayerId(self.info.players.len() as u8)),
        };
        let Some(id) = id else { return Outcome::Refused };
        self.info.players.push(Seat { id, member, name });
        Outcome::Changed
    }

    /// Der Mitspieler hat aufgehört oder ist endgültig weg.
    pub(crate) fn leave(&mut self, member: MemberId) -> Outcome {
        let Some(id) = self.info.seat(member).map(|seat| seat.id) else {
            return Outcome::Unchanged;
        };
        let Some(arena) = &mut self.arena else { return Outcome::Ended };
        arena.leave(id);
        self.info.players.retain(|seat| seat.member != member);
        Outcome::Changed
    }

    /// Die Verbindung zum Mitspieler ist abgebrochen, vielleicht nur kurz. Am
    /// Brett bleibt sein Platz reserviert, die Arena läuft ohne ihn weiter.
    pub(crate) fn lost(&mut self, member: MemberId) -> Outcome {
        if self.is_arena() { self.leave(member) } else { Outcome::Unchanged }
    }

    pub(crate) fn is_arena(&self) -> bool {
        self.arena.is_some()
    }

    pub(crate) fn input(&mut self, from: MemberId, id: MatchId, packet: &InputPacket) {
        if id != self.info.id {
            return;
        }
        if let (Some(arena), Some(seat)) = (&mut self.arena, self.info.seat(from)) {
            arena.input(seat.id, packet);
        }
    }

    /// Rechnet einen Schritt der Arena und liefert fällige Zustände je Mitspieler.
    pub(crate) fn tick(&mut self) -> Vec<(MemberId, Snapshot)> {
        let Some(arena) = &mut self.arena else { return Vec::new() };
        let snapshots = arena.tick();
        let members = |id| self.info.players.iter().find(|seat| seat.id == id).map(|s| s.member);
        snapshots.into_iter().filter_map(|(id, state)| Some((members(id)?, state))).collect()
    }
}

/// Verbindliche Simulation der Arena.
struct Arena {
    world: World,
    queues: BTreeMap<PlayerId, InputQueue>,
    tick: u32,
}

impl Arena {
    fn new() -> Self {
        Self { world: World::new(rand::random()), queues: BTreeMap::new(), tick: 0 }
    }

    fn join(&mut self) -> Option<PlayerId> {
        let id = self.world.spawn()?;
        self.queues.insert(id, InputQueue::default());
        Some(id)
    }

    fn leave(&mut self, id: PlayerId) {
        self.world.remove(id);
        self.queues.remove(&id);
    }

    fn input(&mut self, id: PlayerId, packet: &InputPacket) {
        if let Some(queue) = self.queues.get_mut(&id) {
            queue.push(packet);
        }
    }

    fn tick(&mut self) -> Vec<(PlayerId, Snapshot)> {
        self.tick = self.tick.wrapping_add(1);
        for (&id, queue) in &mut self.queues {
            for input in queue.take_for_tick() {
                self.world.apply(id, input);
            }
        }
        self.world.advance();
        if !self.tick.is_multiple_of(TICKS_PER_SNAPSHOT) {
            return Vec::new();
        }
        // Alle bekommen denselben Zustand, nur die Bestätigung unterscheidet sich.
        let state = Arc::new(self.world.state());
        self.queues
            .iter()
            .map(|(&id, queue)| {
                let acknowledged_input = queue.last_applied();
                (id, Snapshot { tick: self.tick, acknowledged_input, state: state.clone() })
            })
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use iroh::SecretKey;
    use lancenter_arena::{FUSE_TICKS, Input, Phase};
    use lancenter_games::{Move, Status, chess};

    use super::*;

    const CONNECT_FOUR: GameKind = GameKind::Board(BoardKind::ConnectFour);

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
            Stage::Arena => panic!("kein Brettspiel"),
        }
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
        assert_eq!(board(&hosted).status(), Status::Won(Side::One));
        assert_eq!(ask(&mut hosted, member(), Request::Rematch), Outcome::Unchanged);
        assert_eq!(ask(&mut hosted, b, Request::Rematch), Outcome::Changed);
        assert_eq!(board(&hosted).status(), Status::Turn(Side::Two));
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
        assert_eq!(board(&hosted).status(), Status::Turn(Side::One));

        assert_eq!(ask(&mut hosted, member(), resign(2)), Outcome::Unchanged);
        assert_eq!(ask(&mut hosted, b, resign(1)), Outcome::Unchanged);
        assert_eq!(ask(&mut hosted, b, Request::Rematch), Outcome::Unchanged);
        // B gibt auf, obwohl A am Zug ist.
        assert_eq!(ask(&mut hosted, b, resign(2)), Outcome::Changed);
        assert_eq!(board(&hosted).status(), Status::Won(Side::One));
        assert_eq!(ask(&mut hosted, a, resign(3)), Outcome::Unchanged);

        // In der Revanche spielt B Weiß.
        assert_eq!(ask(&mut hosted, a, Request::Rematch), Outcome::Changed);
        assert_eq!((board(&hosted).first(), board(&hosted).turn()), (Side::Two, 0));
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

    #[test]
    fn arena_goes_on_without_a_player_and_ignores_old_inputs() {
        let (a, b) = (member(), member());
        let mut hosted = Hosted::new(GameKind::Arena, a, "A".into());
        assert_eq!(ask(&mut hosted, b, Request::Join), Outcome::Changed);
        let position = |hosted: &mut Hosted| {
            let states = std::iter::repeat_with(|| hosted.tick()).find(|s| !s.is_empty()).unwrap();
            states[0].1.state.player(PlayerId(1)).map(|player| player.position)
        };
        let before = position(&mut hosted).unwrap();
        // Platz 1 startet in der Ecke unten rechts.
        let packet = InputPacket { newest: 1, inputs: vec![Input::new(false, false, true, false)] };
        hosted.input(b, MatchId(hosted.info.id.0.wrapping_add(1)), &packet);
        assert_eq!(position(&mut hosted), Some(before));
        let id = hosted.info.id;
        hosted.input(b, id, &packet);
        assert_ne!(position(&mut hosted), Some(before));

        assert_eq!(hosted.lost(b), Outcome::Changed);
        assert_eq!(position(&mut hosted), None);
        assert_eq!(hosted.info.players.len(), 1);
    }

    #[test]
    fn arena_runs_rounds_and_tells_everyone_the_same() {
        let (a, b) = (member(), member());
        let mut hosted = Hosted::new(GameKind::Arena, a, "A".into());
        let alone = hosted.tick();
        assert_eq!(alone.len(), 1);
        assert_eq!(alone[0].1.state.phase, Phase::Free);
        ask(&mut hosted, b, Request::Join);
        let bomb = Input::default().with_bomb(true);
        let id = hosted.info.id;
        hosted.input(b, id, &InputPacket { newest: 1, inputs: vec![bomb] });
        let states = hosted.tick();
        assert_eq!(states.iter().map(|(member, _)| *member).collect::<Vec<_>>(), [a, b]);
        assert!(Arc::ptr_eq(&states[0].1.state, &states[1].1.state));
        assert_eq!((states[0].1.acknowledged_input, states[1].1.acknowledged_input), (0, 1));
        let state = &states[0].1.state;
        assert!(matches!(state.phase, Phase::Playing { .. }));
        assert_eq!(state.bombs.iter().map(|bomb| bomb.owner).collect::<Vec<_>>(), [PlayerId(1)]);
        // Wer auf seiner Bombe stehen bleibt, verliert die Runde.
        let over = std::iter::repeat_with(|| hosted.tick())
            .take(usize::from(FUSE_TICKS) + 1)
            .find_map(|states| match states[0].1.state.phase {
                Phase::Over { winner, .. } => Some(winner),
                _ => None,
            });
        assert_eq!(over, Some(Some(PlayerId(0))));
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
}
