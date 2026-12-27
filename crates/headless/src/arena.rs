//! Der Testspieler in der Arena: derselbe Bot, der auch im Spiel Plätze füllt, nur
//! dass er hier wie ein Mensch über das Netz mitspielt.

use std::{
    sync::Arc,
    time::{SystemTime, UNIX_EPOCH},
};

use lancenter_arena::{Bot, Input, Level, Phase, PlayerId, Position, State};

/// Steuert die eigene Figur nach dem zuletzt empfangenen Zustand.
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

    /// Eingabe für diesen Schritt; `position` ist die vorhergesagte eigene.
    pub(crate) fn steer(&mut self, me: PlayerId, position: Option<Position>) -> Input {
        match (self.state.as_deref(), position) {
            (Some(state), Some(position)) => self.bot.step(state, me, position),
            _ => Input::default(),
        }
    }

    /// Kurzfassung für die Statuszeile.
    pub(crate) fn status(&self, me: Option<PlayerId>) -> String {
        let Some(state) = &self.state else { return "warte auf Zustand".into() };
        let phase = match state.phase {
            Phase::Free => "allein".into(),
            Phase::Waiting => "wartet auf alle".into(),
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

#[cfg(test)]
mod tests {
    use lancenter_arena::{InputQueue, Predictor, Snapshot, World};
    use lancenter_realtime::World as _;

    use super::*;

    /// Lässt so viele Testspieler gegeneinander antreten, jeden mit eigener Vorhersage
    /// wie über das Netz, und liefert den Endstand.
    fn play(bots: usize, ticks: u32) -> State {
        let mut world = World::new(42);
        let ids: Vec<_> = (0..bots).filter_map(|_| world.spawn()).collect();
        let mut players: Vec<_> = ids
            .iter()
            .map(|&id| (id, Pilot::new(id.0.into()), Predictor::default(), InputQueue::default()))
            .collect();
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
        }
        world.state()
    }

    #[test]
    fn alone_the_pilot_clears_blocks() {
        let before = play(1, 1).blocks.len();
        let after = play(1, 3600);
        assert_eq!(after.round, 1, "noch dasselbe Feld");
        assert!(after.blocks.len() + 10 < before, "{} von {before}", after.blocks.len());
    }

    #[test]
    fn pilots_finish_rounds_against_each_other() {
        // Zehn Minuten zu viert.
        let state = play(4, 36_000);
        let points: u32 = state.players.iter().map(|player| u32::from(player.score)).sum();
        assert!(state.round > 4 && points > 2, "Runde {}, {points} Punkte", state.round);
    }
}
