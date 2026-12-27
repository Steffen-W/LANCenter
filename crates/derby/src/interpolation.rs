//! Geglättete Darstellung.

use lancenter_realtime::{Body as _, Frame, Playback};

use crate::{Body, CarState, Position, Prop, Snapshot, Spot, State, TICKS_PER_SNAPSHOT};

/// Weiter bewegt sich nichts je Schritt (in Kacheln). Größere Abstände sind Sprünge und
/// sollen nicht durch die Arena gleiten.
const LEAP_PER_TICK: f32 = 0.6;
/// Höchstens so viele Schritte (0,1 s) werden fremde Autos vorausgezeichnet. Darüber hinaus
/// wäre es geraten, und jeder Richtungswechsel ergäbe einen Ruck.
const MAX_AHEAD: f32 = 6.0;

/// Zeigt die Welt flüssig an.
///
/// [`Self::state`] liefert den Stand der Runde, [`Self::cars`] und [`Self::props`] das
/// Bewegte dazu. Das eigene Auto zeichnet man stattdessen an der Stelle aus
/// [`crate::Predictor::position`], solange es dort eine gibt.
#[derive(Debug, Default)]
pub struct Interpolator {
    playback: Playback<State, TICKS_PER_SNAPSHOT>,
}

impl Interpolator {
    /// Nimmt einen Zustand auf. `false`, wenn er veraltet oder unmöglich ist.
    pub fn push(&mut self, snapshot: &Snapshot) -> bool {
        snapshot.state.is_plausible() && self.playback.push(snapshot)
    }

    /// Lässt die Darstellung um die vergangene Zeit weiterlaufen.
    pub fn advance(&mut self, seconds: f32) {
        self.playback.advance(seconds);
    }

    /// Zustand zum dargestellten Zeitpunkt; `None` vor dem ersten Zustand.
    ///
    /// Die Autos darin sind die ungeglätteten des ausrichtenden Rechners.
    pub fn state(&self) -> Option<&State> {
        self.playback.frame().map(|frame| frame.shown())
    }

    /// Alle Autos, aufsteigend nach Platznummer. `lead` ist der Vorsprung der eigenen
    /// Vorhersage aus [`crate::Predictor::lead`]: Um ihn werden Fahrende mit ihrem letzten
    /// Tempo vorausgezeichnet. Ohne das sähe man das eigene Auto schon im fremden stecken,
    /// bevor der Treffer zählt.
    pub fn cars(&self, lead: f32) -> Vec<CarState> {
        let ahead = (lead + self.playback.lag()).clamp(0.0, MAX_AHEAD);
        self.playback.frame().map(|frame| cars(&frame, ahead)).unwrap_or_default()
    }

    /// Hindernisse mit geglätteter Stelle, zugeordnet über ihre Nummer.
    pub fn props(&self) -> Vec<Prop> {
        self.playback.frame().map(|frame| props(&frame)).unwrap_or_default()
    }
}

/// Ob zwischen beiden Stellen gefahren und nicht gesprungen wurde.
fn is_glide(frame: &Frame<State>, from: Position, to: Position) -> bool {
    frame.from.round == frame.to.round && from.distance(to) <= LEAP_PER_TICK * frame.span
}

fn cars(frame: &Frame<State>, ahead: f32) -> Vec<CarState> {
    let smooth = |car: &CarState| {
        let target = frame
            .to
            .car(car.id)
            .filter(|to| car.present && is_glide(frame, car.body.position, to.body.position));
        let body = target.map_or(car.body, |to| car.body.lerp(to.body, frame.t));
        // Geradeaus ginge es sonst durch Rand und Pfeiler und beim nächsten Zustand zurück.
        let mass = car.class.tuning().mass;
        let ahead = if car.present { ahead } else { 0.0 };
        let there = body.foreseen(ahead, mass, frame.shown().layout);
        CarState { body: Body { velocity: body.velocity, spin: body.spin, ..there }, ..*car }
    };
    frame.shown().cars.iter().map(smooth).collect()
}

fn props(frame: &Frame<State>) -> Vec<Prop> {
    let smooth = |prop: &Prop| {
        let from = prop.spot.position();
        let target = frame.to.props.iter().find(|to| to.id == prop.id && to.kind == prop.kind);
        let target = target.filter(|to| is_glide(frame, from, to.spot.position()));
        let Some(to) = target else { return *prop };
        let spot = Spot::new(from.lerp(to.spot.position(), frame.t));
        let height = prop.height() + (to.height() - prop.height()) * frame.t;
        Prop::new(prop.id, prop.kind, spot, height)
    };
    frame.shown().props.iter().map(smooth).collect()
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use lancenter_realtime::World as _;

    use super::*;
    use crate::{World, contact::corners};

    #[test]
    fn cars_shown_ahead_stay_inside() {
        let mut world = World::new(5);
        world.spawn().unwrap();
        let mut state = world.state();
        let ways =
            [((30.5, 10.0), (12.0, 0.0)), ((9.0, 1.2), (0.0, -12.0)), ((3.0, 3.0), (-9.0, -9.0))];
        for ((x, y), velocity) in ways {
            let position = Position { x, y };
            state.cars[0].body = Body { velocity, ..Body::resting(position, 0.0) };
            let mut interpolator = Interpolator::default();
            let shown = Snapshot { tick: 2, acknowledged_input: 0, state: Arc::new(state.clone()) };
            assert!(interpolator.push(&shown));
            let body = interpolator.cars(6.0)[0].body;
            assert!(body.position.distance(position) > 0.05, "vorausgezeichnet: {body:?}");
            for corner in corners(&body) {
                assert!(corner.x < 32.01 && corner.x > -0.01 && corner.y > -0.01, "{corner:?}");
            }
        }
    }
}
