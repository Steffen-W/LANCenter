//! Eigene Rundenzeiten im Rennen und ob man noch auf dem richtigen Weg ist.

use lancenter_derby::{CarState, Layout, PlayerId, Snapshot, TICK_SECONDS};

/// Erst wer so lange falsch fährt, wird gewarnt. Ein Dreher nach einem Treffer zählt nicht.
const PATIENCE: f32 = 0.8;
/// So schnell gegen die Fahrtrichtung ist es kein Rangieren mehr.
const WRONG_SPEED: f32 = 2.5;

/// Zeiten aus der Uhr des ausrichtenden Rechners, damit sie überall gleich sind.
#[derive(Debug, Default)]
pub(super) struct Laps {
    round: u16,
    gates: u8,
    /// Schritt, in dem die laufende Runde begann.
    since: Option<u32>,
    pub last: Option<f32>,
    pub best: Option<f32>,
    /// Sekunden, die man schon falsch fährt.
    astray: f32,
}

/// Was dem Fahrer zu sagen ist.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Trouble {
    WrongWay,
    MissedGate,
    /// Von einer Brücke gefallen; die Fahrbahn liegt weit oben.
    Fallen,
}

impl Laps {
    /// Nimmt einen Zustand auf.
    pub(super) fn observe(&mut self, me: PlayerId, snapshot: &Snapshot) {
        let state = &snapshot.state;
        if state.round != self.round {
            *self = Self { round: state.round, ..Self::default() };
        }
        let Some((track, car)) = state.layout.track().zip(state.car(me)) else { return };
        // Nach dem Zieleinlauf zählt keine Runde mehr.
        let is_over = car.gates > track.goal();
        if std::mem::replace(&mut self.gates, car.gates) == car.gates || is_over {
            return;
        }
        if car.gates == 0 {
            // Zurück am Start, etwa mit einem neuen Auto.
            self.since = None;
        } else if usize::from(car.gates - 1).is_multiple_of(track.gates.len())
            && let Some(since) = self.since.replace(snapshot.tick)
        {
            let lap = snapshot.tick.wrapping_sub(since) as f32 * TICK_SECONDS;
            self.last = Some(lap);
            self.best = Some(self.best.map_or(lap, |best| best.min(lap)));
        }
    }

    /// Beobachtet, wohin das eigene Auto fährt. Liefert eine Warnung, sobald es sich lohnt.
    pub(super) fn guide(
        &mut self,
        layout: Layout,
        car: Option<&CarState>,
        seconds: f32,
    ) -> Option<Trouble> {
        let track = layout.track();
        let car = car.filter(|car| car.drives() && car.place == 0 && car.gates > 0);
        let trouble = track.zip(car).and_then(|(track, car)| {
            let (_, (x, y)) = track.ahead(car.gates, car.body.position, 0.0);
            let pace = car.body.velocity.0 * x + car.body.velocity.1 * y;
            if track.has_fallen(car.gates, &car.body) {
                Some(Trouble::Fallen)
            } else if track.has_missed(car.gates, car.body.position) {
                Some(Trouble::MissedGate)
            } else {
                (pace < -WRONG_SPEED).then_some(Trouble::WrongWay)
            }
        });
        self.astray = if trouble.is_some() { self.astray + seconds } else { 0.0 };
        trouble.filter(|_| self.astray > PATIENCE)
    }
}

/// Eine Rundenzeit in Sekunden, mit einer Nachkommastelle.
pub(super) fn time(seconds: f32) -> String {
    format!("{seconds:.1} s").replace('.', ",")
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use lancenter_derby::World;
    use lancenter_realtime::World as _;

    use super::*;

    const ME: PlayerId = PlayerId(0);

    fn snapshot(tick: u32, gates: u8) -> Snapshot {
        let mut world = World::race(1);
        world.spawn();
        let mut state = world.state();
        for car in &mut state.cars {
            car.gates = gates;
        }
        Snapshot { tick, acknowledged_input: 0, state: Arc::new(state) }
    }

    #[test]
    fn laps_are_timed_from_line_to_line() {
        let mut laps = Laps::default();
        let gates = snapshot(0, 0).state.layout.track().unwrap().gates.len() as u8;
        for (tick, gates) in [(10, 0), (60, 1), (90, 2), (660, gates + 1), (1140, 2 * gates + 1)] {
            laps.observe(ME, &snapshot(tick, gates));
        }
        let is = |lap: Option<f32>, seconds: f32| (lap.unwrap() - seconds).abs() < 1e-3;
        assert!(is(laps.last, 8.0) && is(laps.best, 8.0), "{laps:?}");
        // Allein springt der Zähler nach jeder Runde zurück auf 1.
        for (tick, gates) in [(1200, gates), (1740, 1)] {
            laps.observe(ME, &snapshot(tick, gates));
        }
        assert!(is(laps.last, 10.0) && is(laps.best, 8.0), "{laps:?}");
        assert_eq!(time(14.25), "14,2 s");
    }

    #[test]
    fn only_lasting_mistakes_are_pointed_out() {
        let mut laps = Laps::default();
        let state = snapshot(1, 1).state;
        let track = state.layout.track().unwrap();
        let mut car = state.cars[0];
        car.body.position = track.path[4];
        let (_, (x, y)) = track.ahead(1, car.body.position, 0.0);
        car.body.velocity = (-9.0 * x, -9.0 * y);
        assert_eq!(laps.guide(state.layout, Some(&car), 0.5), None);
        assert_eq!(laps.guide(state.layout, Some(&car), 0.5), Some(Trouble::WrongWay));
        car.body.velocity = (9.0 * x, 9.0 * y);
        assert_eq!(laps.guide(state.layout, Some(&car), 0.5), None);
    }
}
