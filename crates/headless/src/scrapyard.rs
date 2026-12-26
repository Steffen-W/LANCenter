//! Der Testspieler in Schrottwache: zielt auf die nächste Maschine, feuert, hält Abstand,
//! weicht Einschlägen aus und rettet Mitspieler. Misst nebenbei, was von den Zuständen ankommt.

use std::{collections::VecDeque, sync::Arc};

use lancenter_scrapyard::{
    Action, Input, Phase, PlayerId, Position, PropKind, Snapshot, State, TICKS_PER_SNAPSHOT, Tile,
    Weapon,
};

/// Näher lässt er Maschinen nicht heran, ohne zurückzuweichen.
const TOO_CLOSE: f32 = 4.0;
/// Bis hierhin trifft er zuverlässig; Entfernteren geht er entgegen.
const IN_RANGE: f32 = 8.0;

/// Steuert die eigene Figur.
#[derive(Default)]
pub(crate) struct Pilot {
    state: Option<Arc<State>>,
    traffic: Traffic,
}

/// Was seit der letzten Abfrage angekommen ist.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
struct Traffic {
    /// Schritt des neuesten Zustands.
    newest: Option<u32>,
    lost: u32,
    late: u32,
    most_enemies: usize,
}

impl Traffic {
    fn count(&mut self, snapshot: &Snapshot) {
        self.most_enemies = self.most_enemies.max(snapshot.state.enemies.len());
        match self.newest {
            Some(newest) if snapshot.tick <= newest => {
                // Er galt schon als verloren, kam aber nur zu spät.
                self.late += 1;
                self.lost = self.lost.saturating_sub(1);
                return;
            }
            Some(newest) => {
                self.lost += ((snapshot.tick - newest) / TICKS_PER_SNAPSHOT).saturating_sub(1);
            }
            None => {}
        }
        self.newest = Some(snapshot.tick);
    }
}

impl Pilot {
    pub(crate) fn observe(&mut self, snapshot: Snapshot) {
        self.traffic.count(&snapshot);
        self.state = Some(snapshot.state);
    }

    /// Eingabe für diesen Schritt; `position` ist die vorhergesagte eigene.
    pub(crate) fn steer(&self, me: PlayerId, position: Option<Position>, tick: u32) -> Input {
        let (Some(state), Some(position)) = (self.state.as_deref(), position) else {
            return Input::default();
        };
        let nearest = state
            .enemies
            .iter()
            .map(|enemy| (enemy.position(), enemy.position().distance(position)))
            .min_by(|(_, a), (_, b)| a.total_cmp(b));
        if !state.offer(me).is_empty() {
            return Input::default().acting(Action::Choose((tick / 60 % 3) as u8));
        }
        let danger = state
            .strikes
            .iter()
            .filter(|strike| strike.kind.is_hostile())
            .map(|strike| (strike.tile.center(), strike.kind.radius() + 0.5))
            .find(|(center, reach)| center.distance(position) < *reach);
        let fallen = state
            .players
            .iter()
            .filter(|player| !player.alive())
            .map(|player| player.position)
            .min_by(|a, b| a.distance(position).total_cmp(&b.distance(position)));
        // Durchwechseln, was frei ist: So wird jede Waffe einmal ausprobiert.
        let unlocked = state.player(me).map_or(Weapon::Riveter, |player| player.unlocked);
        let free: Vec<_> = Weapon::ALL.into_iter().filter(|&weapon| weapon <= unlocked).collect();
        let weapon = free.get(tick as usize / 120 % free.len().max(1)).copied();
        let weapon = weapon.unwrap_or(Weapon::Riveter);

        let Some((enemy, distance)) = nearest else {
            // Zwischen den Wellen Munition holen.
            let here = Tile::containing(position);
            let (x, y) = route(state, here, |tile| is_supply(state, tile))
                .map_or((0.0, 0.0), |next| towards(position, next.center()));
            return Input::towards(x, y).holding(weapon);
        };
        let (dx, dy) = (enemy.x - position.x, enemy.y - position.y);
        let (x, y) = if let Some((center, _)) = danger {
            (position.x - center.x + 0.01, position.y - center.y)
        } else if let Some(fallen) = fallen {
            let goal = Tile::containing(fallen);
            route(state, Tile::containing(position), |tile| tile == goal)
                .map_or((0.0, 0.0), |next| towards(position, next.center()))
        } else if distance < TOO_CLOSE {
            // Schräg zurück, damit er nicht in einer Ecke endet.
            (-dx - 0.6 * dy, -dy + 0.6 * dx)
        } else if distance > IN_RANGE {
            // Unterwegs zur nächsten Maschine nimmt er eine Superkiste mit.
            let goal = state.bonus.map_or(Tile::containing(enemy), |bonus| bonus.tile);
            route(state, Tile::containing(position), |tile| tile == goal)
                .map_or((dx, dy), |next| towards(position, next.center()))
        } else {
            (-dy, dx)
        };
        let action = match tick % 240 {
            0 if distance > 2.5 => Action::Throw,
            1..=6 => Action::Place,
            _ => Action::Fire,
        };
        Input::towards(x, y).aiming(dy.atan2(dx)).acting(action).holding(weapon)
    }

    /// Kurzfassung für die Statuszeile; die Zählung beginnt danach von vorn.
    pub(crate) fn report(&mut self, me: Option<PlayerId>) -> String {
        let Some(state) = &self.state else { return "warte auf Zustand".into() };
        let phase = match state.phase {
            Phase::Break { .. } => "Pause".into(),
            Phase::Wave { remaining } => format!("noch {remaining} Maschinen"),
            Phase::Over { .. } => "alle ausgefallen".into(),
        };
        let own = me.and_then(|me| state.player(me)).map_or_else(String::new, |me| {
            format!(", {} Leben, Serie {}, {} Punkte", me.health, me.streak, me.score)
        });
        let Traffic { newest, lost, late, most_enemies } = self.traffic;
        self.traffic = Traffic { newest, ..Traffic::default() };
        format!(
            "{}, Runde {}, Welle {}, {phase}{own}, bis {most_enemies} Maschinen zugleich, \
             {lost} verloren, {late} verspätet",
            state.layout.name(),
            state.round,
            state.wave
        )
    }
}

fn is_supply(state: &State, tile: Tile) -> bool {
    state.crates.contains(&tile) || state.bonus.is_some_and(|bonus| bonus.tile == tile)
}

fn towards(from: Position, to: Position) -> (f32, f32) {
    // Kurz vor dem Ziel langsamer, sonst zittert die Figur darum herum.
    ((to.x - from.x) * 8.0, (to.y - from.y) * 8.0)
}

/// Erster Schritt auf dem kürzesten Weg zur nächsten Kachel, die das Ziel erfüllt.
fn route(state: &State, start: Tile, goal: impl Fn(Tile) -> bool) -> Option<Tile> {
    let blocked = |tile: Tile| {
        state.layout.is_wall(tile)
            || state.props.iter().any(|prop| prop.tile == tile && prop.kind != PropKind::Mine)
    };
    let mut seen = vec![false; Tile::COUNT];
    let mut visit =
        |tile: Tile| seen.get_mut(tile.index()).is_some_and(|seen| !std::mem::replace(seen, true));
    visit(start);
    let mut queue = VecDeque::from([(start, start)]);
    while let Some((tile, first)) = queue.pop_front() {
        if goal(tile) {
            return Some(first);
        }
        for (dx, dy) in [(1, 0), (-1, 0), (0, 1), (0, -1)] {
            let next = tile.offset(dx, dy).filter(|&next| !blocked(next));
            if let Some(next) = next.filter(|&next| visit(next)) {
                queue.push_back((next, if tile == start { next } else { first }));
            }
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use lancenter_realtime::World as _;
    use lancenter_scrapyard::{InputQueue, Predictor, World};

    use super::*;

    #[test]
    fn bots_wreck_machines_together() {
        let mut world = World::new(42);
        let ids: Vec<_> = (0..4).filter_map(|_| world.spawn()).collect();
        assert_eq!(ids.len(), 4);
        let mut players: Vec<_> = ids
            .iter()
            .map(|&id| (id, Pilot::default(), Predictor::default(), InputQueue::default()))
            .collect();
        let (mut best, mut furthest) = (0, 0);
        // Fünf Minuten.
        for tick in 1..=18_000u32 {
            for (id, pilot, predictor, queue) in &mut players {
                let input = pilot.steer(*id, predictor.position(0.0), tick);
                queue.push(&predictor.advance(input, 0.0));
                queue.take_for_tick().for_each(|input| world.apply(*id, input));
            }
            world.advance();
            if !tick.is_multiple_of(TICKS_PER_SNAPSHOT) {
                continue;
            }
            let state = Arc::new(world.state());
            best = best.max(state.players.iter().map(|player| player.score).max().unwrap_or(0));
            furthest = furthest.max(state.wave);
            for (id, pilot, predictor, queue) in &mut players {
                let acknowledged_input = queue.last_applied();
                let snapshot = Snapshot { tick, acknowledged_input, state: state.clone() };
                predictor.reconcile(*id, &snapshot);
                pilot.observe(snapshot);
            }
        }
        assert!(best > 0 && furthest > 1, "{best} Punkte, Welle {furthest}");
        let traffic = players[0].1.traffic;
        assert_eq!((traffic.lost, traffic.late), (0, 0));
    }

    #[test]
    fn lost_and_late_states_are_told_apart() {
        let state = Arc::new(World::new(1).state());
        let mut traffic = Traffic::default();
        for number in [1, 2, 5, 4, 6] {
            let tick = number * TICKS_PER_SNAPSHOT;
            traffic.count(&Snapshot { tick, acknowledged_input: 0, state: state.clone() });
        }
        assert_eq!((traffic.lost, traffic.late), (1, 1));
    }
}
