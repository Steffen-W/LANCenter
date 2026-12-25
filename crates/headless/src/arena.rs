//! Der Testspieler in der Arena: sprengt sich zu den anderen durch und weicht
//! Explosionen aus. Kein Gegner zum Fürchten, aber einer, dem man zusehen kann.

use std::{collections::VecDeque, sync::Arc};

use lancenter_arena::{
    Input, Phase, PlayerId, PlayerState, Position, State, Tile, TileKind, TileSet, blast,
};

/// So nah an der Mitte einer Kachel gilt sie als erreicht.
const ARRIVED: f32 = 0.06;
/// Je größer, desto später bremst die Figur vor ihrem Ziel.
const EAGERNESS: f32 = 8.0;

/// Steuert die eigene Figur von Kachelmitte zu Kachelmitte.
#[derive(Default)]
pub(crate) struct Pilot {
    state: Option<Arc<State>>,
    /// Nachbarkachel, zu der die Figur gerade läuft.
    target: Option<Tile>,
}

impl Pilot {
    pub(crate) fn observe(&mut self, state: Arc<State>) {
        self.state = Some(state);
    }

    /// Eingabe für diesen Schritt; `position` ist die vorhergesagte eigene.
    pub(crate) fn steer(&mut self, me: PlayerId, position: Option<Position>, tick: u32) -> Input {
        let (Some(state), Some(position)) = (self.state.as_deref(), position) else {
            self.target = None;
            return Input::default();
        };
        let Some(me) = state.player(me) else { return Input::default() };
        let sight = Sight::new(state);
        let here = Tile::containing(position);
        let reached = |tile: Tile| {
            let center = tile.center();
            (center.x - position.x).hypot(center.y - position.y) < ARRIVED
        };
        let mut bomb = false;
        if self.target.is_none_or(|target| reached(target) || !sight.open(target)) {
            let plan = sight.plan(me, here, tick);
            (self.target, bomb) = (Some(plan.next.unwrap_or(here)), plan.bomb);
        }
        let goal = self.target.unwrap_or(here).center();
        Input::towards((goal.x - position.x) * EAGERNESS, (goal.y - position.y) * EAGERNESS)
            .with_bomb(bomb)
    }

    /// Kurzfassung für die Statuszeile.
    pub(crate) fn status(&self, me: Option<PlayerId>) -> String {
        let Some(state) = &self.state else { return "warte auf Zustand".into() };
        let phase = match state.phase {
            Phase::Free => "allein".into(),
            Phase::Playing { .. } => {
                let seconds = state.phase.seconds_left().unwrap_or_default() as u32;
                format!("noch {}:{:02}", seconds / 60, seconds % 60)
            }
            Phase::Over { winner: Some(winner), .. } => format!("Platz {} gewinnt", winner.0),
            Phase::Over { winner: None, .. } => "unentschieden".into(),
        };
        let own = me.and_then(|me| state.player(me)).map_or_else(String::new, |me| {
            let alive = if me.alive { "" } else { ", tot" };
            format!(", {} Punkte{alive}", me.score)
        });
        format!("Runde {}, {phase}{own}", state.round)
    }
}

struct Plan {
    /// Nächste Kachel; `None` heißt stehen bleiben.
    next: Option<Tile>,
    bomb: bool,
}

/// Was der Testspieler vom Feld wissen muss.
struct Sight<'a> {
    state: &'a State,
    bombs: TileSet,
    /// Kacheln, die brennen oder gleich brennen werden.
    danger: TileSet,
}

impl<'a> Sight<'a> {
    fn new(state: &'a State) -> Self {
        let mut danger = state.flames;
        for bomb in &state.bombs {
            blast(bomb.tile, bomb.range, &state.blocks).iter().for_each(|tile| danger.insert(tile));
        }
        Self { state, bombs: state.obstacles().bombs, danger }
    }

    /// Ob man die Kachel betreten kann, ohne sofort zu sterben.
    fn open(&self, tile: Tile) -> bool {
        self.state.tile(tile) == TileKind::Floor
            && !self.bombs.contains(tile)
            && !self.state.flames.contains(tile)
    }

    fn safe(&self, tile: Tile) -> bool {
        self.open(tile) && !self.danger.contains(tile)
    }

    fn plan(&self, me: &PlayerState, here: Tile, tick: u32) -> Plan {
        if self.danger.contains(here) {
            let next = route(here, |tile| self.open(tile), |tile| !self.danger.contains(tile));
            return Plan { next, bomb: false };
        }
        // Eine Bombe lohnt sich neben einem Block oder wenn sie jemanden erreicht, aber
        // nur mit einem Fluchtweg.
        let reach = blast(here, me.range, &self.state.blocks);
        let rival = |tile| self.rivals(me.id).any(|rival| Tile::containing(rival.position) == tile);
        let worthwhile = reach.iter().any(|tile| self.state.blocks.contains(tile) || rival(tile));
        let loaded =
            self.state.bombs.iter().filter(|bomb| bomb.owner == me.id).count() < me.bombs.into();
        if worthwhile && loaded && !self.bombs.contains(here) {
            let escape = route(
                here,
                |tile| self.open(tile),
                |tile| !self.danger.contains(tile) && !reach.contains(tile),
            );
            if let Some(next) = escape.filter(|&next| next != here) {
                return Plan { next: Some(next), bomb: true };
            }
        }
        // Sonst weiter zum nächsten Block oder Gegner, ohne durch Gefahr zu laufen.
        let near = |tile: Tile| {
            neighbours(tile).any(|beside| self.state.blocks.contains(beside) || rival(beside))
        };
        let next =
            route(here, |tile| self.safe(tile), |tile| tile != here && near(tile)).or_else(|| {
                // Nichts erreichbar: ein wenig herumlaufen statt wie angewurzelt zu stehen.
                let safe: Vec<_> = neighbours(here).filter(|&tile| self.safe(tile)).collect();
                safe.get(tick as usize / 7 % safe.len().max(1)).copied()
            });
        Plan { next, bomb: false }
    }

    fn rivals(&self, me: PlayerId) -> impl Iterator<Item = &PlayerState> {
        self.state.players.iter().filter(move |player| player.alive && player.id != me)
    }
}

fn neighbours(tile: Tile) -> impl Iterator<Item = Tile> {
    [(1, 0), (-1, 0), (0, 1), (0, -1)].into_iter().filter_map(move |(dx, dy)| tile.offset(dx, dy))
}

/// Kürzester Weg über begehbare Kacheln zur nächsten, die das Ziel erfüllt. Liefert
/// den ersten Schritt dorthin, oder den Start selbst, wenn er das Ziel schon erfüllt.
fn route(start: Tile, open: impl Fn(Tile) -> bool, goal: impl Fn(Tile) -> bool) -> Option<Tile> {
    let mut seen = TileSet::from_iter([start]);
    let mut queue = VecDeque::from([(start, start)]);
    while let Some((tile, first)) = queue.pop_front() {
        if goal(tile) {
            return Some(first);
        }
        for next in neighbours(tile).filter(|&next| open(next)) {
            if !seen.contains(next) {
                seen.insert(next);
                queue.push_back((next, if tile == start { next } else { first }));
            }
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use lancenter_arena::{InputQueue, Predictor, Snapshot, World};

    use super::*;

    /// Lässt so viele Testspieler gegeneinander antreten und liefert den Endstand.
    fn play(bots: usize, ticks: u32) -> State {
        let mut world = World::new(42);
        let ids: Vec<_> = (0..bots).filter_map(|_| world.spawn()).collect();
        let mut players: Vec<_> = ids
            .iter()
            .map(|&id| (id, Pilot::default(), Predictor::default(), InputQueue::default()))
            .collect();
        for tick in 1..=ticks {
            for (id, pilot, predictor, queue) in &mut players {
                let input = pilot.steer(*id, predictor.position(0.0), tick);
                queue.push(&predictor.advance(input, 0.0));
                queue.take_for_tick().for_each(|input| world.apply(*id, input));
            }
            world.advance();
            let state = Arc::new(world.state());
            for (id, pilot, predictor, queue) in &mut players {
                let acknowledged_input = queue.last_applied();
                predictor
                    .reconcile(*id, &Snapshot { tick, acknowledged_input, state: state.clone() });
                pilot.observe(state.clone());
            }
        }
        world.state()
    }

    #[test]
    fn alone_the_bot_clears_blocks() {
        let before = play(1, 1).blocks.len();
        let after = play(1, 3600);
        assert_eq!(after.round, 1, "noch dasselbe Feld");
        assert!(after.blocks.len() + 10 < before, "{} von {before}", after.blocks.len());
    }

    #[test]
    fn bots_finish_rounds_against_each_other() {
        // Zehn Minuten zu viert.
        let state = play(4, 36_000);
        let points: u32 = state.players.iter().map(|player| u32::from(player.score)).sum();
        assert!(state.round > 4 && points > 2, "Runde {}, {points} Punkte", state.round);
    }
}
