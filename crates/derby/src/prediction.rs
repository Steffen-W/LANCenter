//! Vorhersage des eigenen Autos.

use lancenter_realtime::Motion;

use crate::{
    Body, Input, PlayerId, State,
    body::{Course, step},
};

pub type Predictor = lancenter_realtime::Predictor<Drive>;

/// Bedingungen der eigenen Fahrt aus dem letzten Zustand.
#[derive(Debug, Default)]
pub struct Drive(Course);

impl Motion for Drive {
    type Body = Body;
    type State = State;
    type Input = Input;

    fn of(state: &State, me: PlayerId) -> Option<(Body, Self)> {
        let car = state.car(me).filter(|car| car.drives())?;
        Some((car.body, Self(state.course(car))))
    }

    fn step(&self, body: Body, input: Input) -> Body {
        step(body, input, self.0)
    }
}
