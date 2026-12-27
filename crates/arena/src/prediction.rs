//! Vorhersage der eigenen Bewegung.

use crate::{Input, Obstacles, Phase, PlayerId, Position, State, step};

pub type Predictor = lancenter_realtime::Predictor<Motion>;

/// Eigene Geschwindigkeit und Hindernisse aus dem letzten Zustand.
#[derive(Debug, Default)]
pub struct Motion {
    speed: f32,
    obstacles: Obstacles,
}

impl lancenter_realtime::Motion for Motion {
    type Body = Position;
    type State = State;
    type Input = Input;

    fn of(state: &State, me: PlayerId) -> Option<(Position, Self)> {
        let player = state.player(me).filter(|player| player.alive)?;
        // Vor dem Start läuft niemand los.
        let speed = if state.phase == Phase::Waiting { 0.0 } else { player.speed() };
        Some((player.position, Self { speed, obstacles: state.obstacles() }))
    }

    fn step(&self, position: Position, input: Input) -> Position {
        step(position, input, self.speed, &self.obstacles)
    }
}

#[cfg(test)]
mod tests {
    use std::{collections::VecDeque, sync::Arc};

    use lancenter_realtime::World as _;

    use super::*;
    use crate::{InputQueue, Snapshot, World};

    #[test]
    fn nobody_is_predicted_to_leave_the_start() {
        let mut world = World::new(11);
        let me = world.spawn().unwrap();
        world.spawn().unwrap();
        let walked = |world: &World| {
            let mut predictor = Predictor::default();
            let state = Arc::new(world.state());
            predictor.reconcile(me, &Snapshot { tick: 1, acknowledged_input: 0, state });
            (0..5).for_each(|_| drop(predictor.advance(Input::towards(1.0, 0.0), 0.0)));
            predictor.position(0.0).unwrap().x - world.state().players[0].position.x
        };
        assert_eq!(walked(&world), 0.0);
        world.begin();
        assert!(walked(&world) > 0.0);
    }

    #[test]
    fn prediction_matches_host_despite_delay_and_loss() {
        let mut world = World::new(11);
        let me = world.spawn().unwrap();
        let before = world.state();
        let mut predictor = Predictor::default();
        let mut queue = InputQueue::default();
        let mut in_flight = VecDeque::new();
        let (mut deaths, mut alive) = (0, true);

        for tick in 1..=1500u32 {
            // Kreuz und quer durch Gänge und gegen Blöcke, ab und zu eine Bombe.
            let input = if tick < 1200 {
                let turn = tick / 23;
                Input::new(turn % 5 == 3, turn % 3 == 0, turn % 7 == 5, turn % 2 == 0)
                    .with_bomb(tick < 900 && tick % 97 == 0)
            } else {
                Input::default()
            };
            in_flight.push_back(predictor.advance(input, 0.5));
            // 6 Schritte Verzögerung, jedes vierte Paket geht verloren.
            if in_flight.len() > 6 {
                let packet = in_flight.pop_front().unwrap();
                if tick % 4 != 0 {
                    queue.push(&packet);
                }
            }
            for input in queue.take_for_tick() {
                world.apply(me, input);
            }
            world.advance();
            let state = Arc::new(world.state());
            let host = state.players[0];
            deaths += u32::from(alive && !host.alive);
            alive = host.alive;
            let acknowledged_input = queue.last_applied();
            predictor.reconcile(me, &Snapshot { tick, acknowledged_input, state });
            assert_eq!(predictor.position(0.0).is_some(), alive, "Tote werden nicht vorhergesagt");
        }

        let (host, shown) = (world.state().players[0].position, predictor.position(0.0).unwrap());
        assert!((shown.x - host.x).abs() < 1e-3 && (shown.y - host.y).abs() < 1e-3);
        // Der Lauf hat wirklich etwas erlebt.
        assert!(world.state().blocks.len() < before.blocks.len(), "Blöcke gesprengt");
        assert!(deaths > 0, "gestorben und zurückgekehrt");
        assert!(host != before.players[0].position, "unterwegs");
    }
}
