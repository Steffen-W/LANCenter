//! Der Testspieler in Blechschaden: derselbe Bot, der auch im Spiel Plätze füllt, nur
//! dass er hier wie ein Mensch über das Netz mitspielt.

use std::{
    sync::Arc,
    time::{SystemTime, UNIX_EPOCH},
};

use lancenter_derby::{Body, Bot, Input, Level, Phase, PlayerId, State};

/// Steuert das eigene Auto nach dem zuletzt empfangenen Zustand.
pub(crate) struct Pilot {
    state: Option<Arc<State>>,
    bot: Bot,
}

impl Default for Pilot {
    /// Jeder Lauf spielt anders.
    fn default() -> Self {
        let now = SystemTime::now().duration_since(UNIX_EPOCH).unwrap_or_default();
        Self::new(u64::from(now.subsec_nanos()))
    }
}

impl Pilot {
    fn new(seed: u64) -> Self {
        Self { state: None, bot: Bot::new(Level::Medium, seed) }
    }

    pub(crate) fn observe(&mut self, state: Arc<State>) {
        self.state = Some(state);
    }

    /// Eingabe für diesen Schritt; `body` ist das vorhergesagte eigene Auto. Für ein Wrack
    /// gibt es keine Vorhersage, aber die Wahl des nächsten Autos zählt auch dann.
    pub(crate) fn steer(&mut self, me: PlayerId, body: Option<Body>) -> Input {
        let Some(state) = self.state.as_deref() else { return Input::default() };
        match body.or_else(|| state.car(me).map(|car| car.body)) {
            Some(body) => self.bot.step(state, me, body),
            None => Input::default(),
        }
    }

    /// Kurzfassung für die Statuszeile.
    pub(crate) fn status(&self, me: Option<PlayerId>) -> String {
        let Some(state) = &self.state else { return "warte auf Zustand".into() };
        let phase = match state.phase {
            Phase::Free => "allein".into(),
            Phase::Waiting => "wartet auf alle".into(),
            Phase::Countdown { .. } => "gleich geht es los".into(),
            Phase::Playing { .. } => {
                let seconds = state.phase.seconds_left().unwrap_or_default() as u32;
                format!("noch {}:{:02}", seconds / 60, seconds % 60)
            }
            Phase::Over { winner: Some(winner), .. } => format!("Platz {} gewinnt", winner.0),
            Phase::Over { winner: None, .. } => "unentschieden".into(),
        };
        let own = me.and_then(|me| state.car(me)).map_or_else(String::new, |me| {
            let score = match state.layout.track() {
                Some(track) => {
                    let rank = state.ranking().iter().position(|&id| id == me.id);
                    let rank = rank.map_or(0, |rank| rank + 1);
                    let lap = track.lap(me.gates);
                    // Allein bleibt es bei der ersten Fahrt, nur die Tore zählen weiter.
                    format!("Fahrt {lap}/{}, Tor {}, Rang {rank}", track.laps, me.gates)
                }
                None => format!("{} Punkte", me.points),
            };
            format!(", Zustand {} %, {score}, {} Siege", me.health, me.wins)
        });
        format!("Runde {}, {phase}{own}", state.round)
    }
}

#[cfg(test)]
mod tests {
    use lancenter_derby::{COUNTDOWN_TICKS, InputQueue, Predictor, Snapshot, World};
    use lancenter_realtime::World as _;

    use super::*;

    /// Lässt so viele Testspieler gegeneinander antreten, jeden mit eigener Vorhersage
    /// wie über das Netz, und liefert jeden Zustand.
    fn play(bots: usize, ticks: u32) -> Vec<Arc<State>> {
        let mut world = World::new(42);
        let ids: Vec<_> = (0..bots).filter_map(|_| world.spawn()).collect();
        let mut players: Vec<_> = ids
            .iter()
            .map(|&id| (id, Pilot::new(id.0.into()), Predictor::default(), InputQueue::default()))
            .collect();
        let mut states = Vec::new();
        for tick in 1..=ticks {
            for (id, pilot, predictor, queue) in &mut players {
                let input = pilot.steer(*id, predictor.position(0.0));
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
            states.push(state);
        }
        states
    }

    #[test]
    fn alone_the_pilot_drives_around() {
        let states = play(1, 1200);
        let place = |state: &State| state.car(PlayerId(0)).unwrap().body.position;
        let way: f32 =
            states.windows(2).map(|pair| place(&pair[0]).distance(place(&pair[1]))).sum();
        assert!(way > 60.0, "{way} Kacheln in 20 s");
        assert!(states.iter().all(|state| state.phase == Phase::Free && state.round == 1));
    }

    #[test]
    fn pilots_score_against_each_other() {
        // Eine halbe Minute zu viert.
        let states = play(4, u32::from(COUNTDOWN_TICKS) + 1800);
        let best = states.iter().flat_map(|state| &state.cars).map(|car| car.points).max();
        assert!(best.unwrap() > 20, "höchstens {best:?} Punkte");
    }
}
