//! Vorhersage der eigenen Bewegung.

use lancenter_realtime::Motion;

use crate::{Input, Obstacles, PlayerId, Position, State, step};

/// Hindernisse und Tempo der eigenen Figur.
#[derive(Debug, Default)]
pub struct Course {
    obstacles: Obstacles,
    speed: f32,
}

pub type Predictor = lancenter_realtime::Predictor<Course>;

impl Motion for Course {
    type Body = Position;
    type State = State;
    type Input = Input;

    fn of(state: &State, me: PlayerId) -> Option<(Position, Self)> {
        let player = state.player(me).filter(|player| player.alive())?;
        let course = Self { obstacles: state.obstacles(), speed: player.upgrades.speed() };
        Some((player.position, course))
    }

    fn step(&self, position: Position, input: Input) -> Position {
        step(position, input, self.speed, &self.obstacles)
    }
}
