//! Vorhersage der eigenen Bewegung.

use lancenter_realtime::Motion;

use crate::{
    GRID_HEIGHT, GRID_WIDTH, Input, Obstacles, PLAYER_SPEED, PlayerId, Position, State, step,
};

pub type Predictor = lancenter_realtime::Predictor<Obstacles, GRID_WIDTH, GRID_HEIGHT>;

impl Motion<GRID_WIDTH, GRID_HEIGHT> for Obstacles {
    type State = State;
    type Input = Input;

    fn of(state: &State, me: PlayerId) -> Option<(Position, Self)> {
        let player = state.player(me).filter(|player| player.alive())?;
        Some((player.position, state.obstacles()))
    }

    fn step(&self, position: Position, input: Input) -> Position {
        step(position, input, PLAYER_SPEED, self)
    }
}
