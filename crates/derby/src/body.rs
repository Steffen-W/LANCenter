//! Fahrphysik eines einzelnen Autos.
//!
//! Vorhersage und verbindliche Simulation benutzen denselben [`step`]. Er kennt nur, was sich
//! nicht durch andere ändert: Boden, Rand und Pfeiler.

use std::f32::consts::{PI, TAU};

use serde::{Deserialize, Serialize};

use crate::{
    CarClass, Input, Layout, Position, TICK_SECONDS,
    contact::{Crash, Ease, confine},
};

/// Maße aller Autos in Kacheln. Die Klassen unterscheiden sich nur im Aussehen, damit jeder
/// einem Treffer ansieht, ob er sitzt.
pub const CAR_LENGTH: f32 = 1.9;
pub const CAR_WIDTH: f32 = 1.0;
/// Abstand beider Achsen von der Mitte.
pub const AXLE: f32 = 0.56;
/// Weiter lassen sich die Vorderräder nicht einschlagen (rund 40°).
pub const MAX_STEER: f32 = 0.7;

/// Schneller wird nichts, auch nicht durch Explosionen (Kacheln pro Sekunde und Bogenmaß
/// pro Sekunde).
const MAX_SPEED: f32 = 25.0;
const MAX_SPIN: f32 = 20.0;

/// Ein Auto in Bewegung. Auf dem Weg durchs Netz belegt es dreizehn Bytes und ist danach in
/// jedem Fall gültig.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(from = "Packed", into = "Packed")]
pub struct Body {
    pub position: Position,
    /// Blickrichtung im Bogenmaß.
    pub heading: f32,
    /// Kacheln pro Sekunde.
    pub velocity: (f32, f32),
    /// Drehung im Bogenmaß pro Sekunde.
    pub spin: f32,
    /// Einschlag der Vorderräder im Bogenmaß, nach rechts positiv.
    pub steer: f32,
}

/// Ein [`Body`] in Festkommazahlen aus je zwei Bytes; für den Einschlag reicht eines.
#[derive(Debug, Clone, Copy, Serialize, Deserialize)]
struct Packed {
    x: [u8; 2],
    y: [u8; 2],
    heading: [u8; 2],
    velocity_x: [u8; 2],
    velocity_y: [u8; 2],
    spin: [u8; 2],
    steer: i8,
}

const PLACE_STEP: f32 = 1.0 / 1024.0;
const TURN_STEP: f32 = TAU / 65536.0;
const SPEED_STEP: f32 = MAX_SPEED / 32767.0;
const SPIN_STEP: f32 = MAX_SPIN / 32767.0;
const STEER_STEP: f32 = MAX_STEER / 127.0;

impl From<Body> for Packed {
    fn from(body: Body) -> Self {
        let body = body.limited();
        // Die volle Umdrehung läuft über und wird zu 0.
        let unsigned = |value: f32, step: f32| ((value / step).round() as u32 as u16).to_le_bytes();
        let signed = |value: f32, step: f32| ((value / step).round() as i16).to_le_bytes();
        Self {
            x: unsigned(body.position.x, PLACE_STEP),
            y: unsigned(body.position.y, PLACE_STEP),
            heading: unsigned(body.heading, TURN_STEP),
            velocity_x: signed(body.velocity.0, SPEED_STEP),
            velocity_y: signed(body.velocity.1, SPEED_STEP),
            spin: signed(body.spin, SPIN_STEP),
            steer: (body.steer / STEER_STEP).round() as i8,
        }
    }
}

impl From<Packed> for Body {
    fn from(packed: Packed) -> Self {
        let unsigned = |bytes, step| f32::from(u16::from_le_bytes(bytes)) * step;
        let signed = |bytes, step| f32::from(i16::from_le_bytes(bytes)) * step;
        Self {
            position: Position {
                x: unsigned(packed.x, PLACE_STEP),
                y: unsigned(packed.y, PLACE_STEP),
            },
            heading: unsigned(packed.heading, TURN_STEP),
            velocity: (
                signed(packed.velocity_x, SPEED_STEP),
                signed(packed.velocity_y, SPEED_STEP),
            ),
            spin: signed(packed.spin, SPIN_STEP),
            steer: f32::from(packed.steer) * STEER_STEP,
        }
        .limited()
    }
}

impl Body {
    pub(crate) fn resting(position: Position, heading: f32) -> Self {
        Self { position, heading, velocity: (0.0, 0.0), spin: 0.0, steer: 0.0 }
    }

    /// Richtung nach vorn, Länge 1.
    pub fn forward(&self) -> (f32, f32) {
        (self.heading.cos(), self.heading.sin())
    }

    pub fn speed(&self) -> f32 {
        self.velocity.0.hypot(self.velocity.1)
    }

    /// Tempo in Blickrichtung; rückwärts negativ.
    pub fn forward_speed(&self) -> f32 {
        let (x, y) = self.forward();
        self.velocity.0 * x + self.velocity.1 * y
    }

    /// Wie schnell die Hinterräder quer rutschen, nach rechts positiv. Daran erkennt man
    /// einen Drift; in einer sauberen Kurve laufen sie fast ohne Rutschen nach.
    pub fn slip(&self) -> f32 {
        let (x, y) = self.forward();
        self.velocity.1 * x - self.velocity.0 * y - self.spin * AXLE
    }

    /// Wo das Auto nach so vielen Schritten wäre, wenn niemand etwas ändert.
    pub(crate) fn coasting(self, ticks: f32) -> Self {
        let seconds = ticks * TICK_SECONDS;
        let position = Position {
            x: self.position.x + self.velocity.0 * seconds,
            y: self.position.y + self.velocity.1 * seconds,
        };
        Self { position, heading: self.heading + self.spin * seconds, ..self }.limited()
    }

    /// Hält jeden Wert im Erlaubten; NaN wird zu etwas Harmlosem.
    pub(crate) fn limited(self) -> Self {
        let finite = |value: f32| if value.is_finite() { value } else { 0.0 };
        let (x, y) = (finite(self.velocity.0), finite(self.velocity.1));
        let slower = (MAX_SPEED / x.hypot(y).max(f32::MIN_POSITIVE)).min(1.0);
        Self {
            position: self.position.clamped(),
            heading: finite(self.heading).rem_euclid(TAU),
            velocity: (x * slower, y * slower),
            spin: finite(self.spin).clamp(-MAX_SPIN, MAX_SPIN),
            steer: finite(self.steer).clamp(-MAX_STEER, MAX_STEER),
        }
    }
}

/// Kürzester Weg von einem Winkel zum anderen.
pub fn turn_between(from: f32, to: f32) -> f32 {
    (to - from + PI).rem_euclid(TAU) - PI
}

/// Sichtbarer Abstand: entlang beider Achsen und in der Richtung.
impl lancenter_realtime::Body for Body {
    type Offset = (f32, f32, f32);

    fn clamped(self) -> Self {
        self.limited()
    }

    fn lerp(self, other: Self, t: f32) -> Self {
        let mix = |a: f32, b: f32| a + (b - a) * t;
        Self {
            position: self.position.lerp(other.position, t),
            heading: self.heading + turn_between(self.heading, other.heading) * t,
            velocity: (
                mix(self.velocity.0, other.velocity.0),
                mix(self.velocity.1, other.velocity.1),
            ),
            spin: mix(self.spin, other.spin),
            steer: mix(self.steer, other.steer),
        }
    }

    fn offset(self, other: Self) -> (f32, f32, f32) {
        (
            self.position.x - other.position.x,
            self.position.y - other.position.y,
            turn_between(other.heading, self.heading),
        )
    }

    fn shifted(self, (dx, dy, turn): (f32, f32, f32)) -> Self {
        let position = Position { x: self.position.x + dx, y: self.position.y + dy };
        Self { position, heading: self.heading + turn, ..self }
    }

    fn sum(a: (f32, f32, f32), b: (f32, f32, f32)) -> (f32, f32, f32) {
        (a.0 + b.0, a.1 + b.1, a.2 + b.2)
    }

    fn scaled((dx, dy, turn): (f32, f32, f32), factor: f32) -> (f32, f32, f32) {
        (dx * factor, dy * factor, turn * factor)
    }

    fn is_leap((dx, dy, _): (f32, f32, f32)) -> bool {
        const LEAP: f32 = 3.0;
        dx.hypot(dy) > LEAP
    }
}

/// Alles, wovon die Fahrt außer der Eingabe abhängt.
#[derive(Debug, Clone, Copy, Default)]
pub(crate) struct Course {
    pub layout: Layout,
    pub class: CarClass,
    /// Leistung von 0 bis 1; Schaden mindert sie.
    pub power: f32,
    /// Ob noch Nitro im Tank ist.
    pub fuelled: bool,
    /// Vor dem Start steht das Auto fest.
    pub locked: bool,
}

/// Bremsen, Handbremse und Ausrollen in Kacheln pro Sekunde².
const BRAKE: f32 = 24.0;
const HANDBRAKE: f32 = 9.0;
const ROLLING: f32 = 1.5;
/// Luftwiderstand ohne Gas, als Anteil je Sekunde im Exponenten.
const DRAG: f32 = 0.5;
/// Was vom Höchsttempo neben der Strecke bleibt.
const ROUGH_SPEED: f32 = 0.5;
/// Nitro vervielfacht Schub und Höchsttempo.
const BOOST_THRUST: f32 = 1.7;
const BOOST_SPEED: f32 = 1.4;
/// Rückwärts geht es langsamer.
const REVERSE_THRUST: f32 = 0.7;
const REVERSE_SPEED: f32 = 0.45;
/// Was von der seitlichen Haftung bei gezogener Handbremse bleibt, und wie viel weiter das
/// Auto dann eindreht.
const LOOSE: f32 = 0.3;
const LOOSE_TURN: f32 = 1.3;
/// So schnell schlagen die Vorderräder ein (Bogenmaß pro Sekunde).
const STEER_RATE: f32 = 5.0;
/// So viel Drehung geht bei Höchsttempo verloren.
const FAST_TURN_LOSS: f32 = 0.2;
/// Wie schnell die Drehung zum Einschlag findet: als Anteil je Sekunde, höchstens aber so viel
/// (Bogenmaß pro Sekunde²).
const TURN_RATE: f32 = 14.0;
const TURN_FORCE: f32 = 32.0;
/// Reibung eines Wracks: Kacheln pro Sekunde² und Drehung als Anteil je Sekunde.
const WRECK_FRICTION: f32 = 7.0;
const WRECK_TURN_LOSS: f32 = 3.0;

/// Nähert einen Wert um höchstens so viel der Null.
fn towards_zero(value: f32, by: f32) -> f32 {
    value.signum() * (value.abs() - by).max(0.0)
}

/// Ob in diesem Schritt Nitro brennt. Ohne Gas wäre es verschwendet.
pub(crate) fn boosts(input: Input, course: Course) -> bool {
    input.nitro && course.fuelled && !course.locked && input.throttle() > 0.0
}

/// Tempo nach vorn einen Schritt später.
fn propelled(along: f32, input: Input, course: Course, rough: bool) -> f32 {
    let tuning = course.class.tuning();
    let (thrust, speed) =
        if boosts(input, course) { (BOOST_THRUST, BOOST_SPEED) } else { (1.0, 1.0) };
    // Ein kaputter Motor zieht schlecht; das Höchsttempo leidet nur halb so stark, sonst
    // käme niemand mehr davon.
    let ground = if rough { ROUGH_SPEED } else { 1.0 };
    let speed = tuning.speed * speed * ground * (0.5 + 0.5 * course.power);
    let thrust = tuning.thrust * thrust * course.power;
    let throttle = input.throttle();
    let along = if input.handbrake {
        towards_zero(along + thrust * 0.5 * throttle * TICK_SECONDS, HANDBRAKE * TICK_SECONDS)
    } else if throttle == 0.0 {
        towards_zero(along, ROLLING * TICK_SECONDS)
    } else if throttle * along < 0.0 && along.abs() > BRAKE * TICK_SECONDS {
        // Darunter fährt es schon an: Beim Rutschen ergibt die Rundung immer wieder ein
        // winziges Tempo gegen das Gas, und das Auto käme nie von der Stelle.
        towards_zero(along, BRAKE * throttle.abs() * TICK_SECONDS)
    } else if throttle > 0.0 {
        along + thrust * (throttle - along / speed) * TICK_SECONDS
    } else {
        let reverse = speed * REVERSE_SPEED;
        along + thrust * REVERSE_THRUST * (throttle - along / reverse) * TICK_SECONDS
    };
    if throttle == 0.0 { along * (-DRAG * TICK_SECONDS).exp() } else { along }
}

/// Einschlag einen Schritt später. Je schneller das Auto, desto weniger lassen sich die Räder
/// einschlagen, sonst drehte es sich bei jedem Antippen.
fn steered(body: Body, input: Input, class: CarClass) -> f32 {
    let tuning = class.tuning();
    let speed = body.forward_speed().abs();
    let turn = tuning.turn * (1.0 - FAST_TURN_LOSS * (speed / tuning.speed).min(1.0));
    let most = (2.0 * AXLE * turn).atan2(speed).min(MAX_STEER);
    let missing = input.steering() * most - body.steer;
    body.steer + missing.clamp(-STEER_RATE * TICK_SECONDS, STEER_RATE * TICK_SECONDS)
}

/// Fährt einen Simulationsschritt.
///
/// Das Ergebnis hängt nur von den Argumenten ab und liegt immer in der Arena, auch bei
/// ungültigen Werten.
pub(crate) fn step(body: Body, input: Input, course: Course) -> Body {
    drive(body, input, course).0
}

/// Wie [`step`], dazu der härteste Aufprall auf Rand oder Pfeiler.
///
/// Gelenkt wird über die Vorderachse: Ihr Einschlag gibt die Kurve vor, die Hinterachse läuft
/// nach. Das Auto schwenkt also um die Hinterräder und nicht um seine Mitte.
///
/// Reifen und Lenkung ändern Rutschen und Drehung je Schritt nur um ein begrenztes Maß. So
/// bricht das Heck aus, wenn die Haftung nicht reicht, und wer gerammt wird, fliegt und
/// dreht sich erst einmal, statt im nächsten Schritt schon wieder geradeaus zu fahren.
pub(crate) fn drive(body: Body, input: Input, course: Course) -> (Body, Option<Crash>) {
    let mut body = body.limited();
    body.steer = steered(body, input, course.class);
    if course.locked {
        return (Body { steer: body.steer, ..Body::resting(body.position, body.heading) }, None);
    }
    let tuning = course.class.tuning();
    let (x, y) = body.forward();
    let rough = course.layout.track().is_some_and(|track| track.is_rough(body.position));
    let along = propelled(body.forward_speed(), input, course, rough);

    let hold = if input.handbrake { LOOSE } else { 1.0 };
    let slip = body.slip();
    let caught = slip.abs() * (1.0 - (-tuning.grip * hold * TICK_SECONDS).exp());
    let slip = towards_zero(slip, caught.min(tuning.slide * hold * TICK_SECONDS));

    // Auf dem Kreis, den Einschlag und Radstand vorgeben. Rückwärts geht er andersherum.
    let extra = if input.handbrake { LOOSE_TURN } else { 1.0 };
    let missing = along * body.steer.tan() / (2.0 * AXLE) * extra - body.spin;
    let turned = missing * (1.0 - (-TURN_RATE * TICK_SECONDS).exp());
    body.spin += turned.clamp(-TURN_FORCE * TICK_SECONDS, TURN_FORCE * TICK_SECONDS);
    // Die Mitte schwenkt mit, denn gedreht wird um die Hinterachse.
    let across = slip + body.spin * AXLE;
    body.velocity = (x * along - y * across, y * along + x * across);

    settle(body, Ease::car(tuning.mass), course.layout)
}

/// Lässt ein Wrack einen Schritt ausrollen.
pub(crate) fn roll(mut body: Body, mass: f32, layout: Layout) -> (Body, Option<Crash>) {
    let speed = body.speed();
    let kept = towards_zero(speed, WRECK_FRICTION * TICK_SECONDS) / speed.max(f32::MIN_POSITIVE);
    body.velocity = (body.velocity.0 * kept, body.velocity.1 * kept);
    body.spin = towards_zero(body.spin * (-WRECK_TURN_LOSS * TICK_SECONDS).exp(), TICK_SECONDS);
    settle(body, Ease::car(mass), layout)
}

/// Bewegt das Auto und hält es in der Arena.
fn settle(body: Body, ease: Ease, layout: Layout) -> (Body, Option<Crash>) {
    let mut body = body.coasting(1.0);
    let crash = confine(&mut body, ease, layout);
    (body.limited(), crash)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        Side,
        contact::{clearance, corners},
    };

    #[test]
    fn a_body_survives_the_network_almost_unchanged() {
        let body = Body {
            position: Position { x: 31.2, y: 0.9 },
            heading: TAU - 1e-5,
            velocity: (-11.5, 3.25),
            spin: -4.5,
            steer: -0.31,
        };
        let back = Body::from(Packed::from(body));
        assert!(back.position.distance(body.position) < 1e-3);
        assert!(turn_between(back.heading, body.heading).abs() < 1e-3);
        assert!((back.velocity.0 - body.velocity.0).abs() < 1e-2);
        assert!((back.spin - body.spin).abs() < 1e-2);
        assert!((back.steer - body.steer).abs() < 5e-3);
    }

    #[test]
    fn hostile_bytes_become_a_valid_body() {
        for bytes in [[0xff; 2], [0x00, 0x80], [0xff, 0x7f]] {
            let body = Body::from(Packed {
                x: bytes,
                y: bytes,
                heading: bytes,
                velocity_x: bytes,
                velocity_y: bytes,
                spin: bytes,
                steer: i8::MIN,
            });
            assert_eq!(body, body.limited());
            assert!(body.speed() <= MAX_SPEED + 1e-3);
        }
    }

    #[test]
    fn turns_take_the_short_way() {
        assert!((turn_between(0.1, TAU - 0.1) + 0.2).abs() < 1e-5);
        assert!((turn_between(TAU - 0.1, 0.1) - 0.2).abs() < 1e-5);
        assert!((turn_between(-3.0 * TAU, 0.3) - 0.3).abs() < 1e-4);
    }

    const START: Position = Position { x: 4.0, y: 10.0 };

    fn course(class: CarClass) -> Course {
        Course { class, power: 1.0, ..Course::default() }
    }

    /// So viele Schritte mit derselben Eingabe.
    fn drive_on(body: Body, input: Input, course: Course, ticks: u32) -> Body {
        (0..ticks).fold(body, |body, _| step(body, input, course))
    }

    #[test]
    fn cars_reach_most_of_their_speed_within_about_a_second() {
        for class in CarClass::ALL {
            let mut body = Body::resting(START, 0.0);
            let mut ticks = 0;
            while body.speed() < 0.8 * class.tuning().speed {
                body = step(body, Input::new(1.0, 0.0), course(class));
                ticks += 1;
            }
            assert!((45..85).contains(&ticks), "{class:?}: {ticks} Schritte");
        }
    }

    #[test]
    fn nitro_needs_fuel_and_throttle_and_damage_costs_speed() {
        let base = course(CarClass::Medium);
        let after = |input: Input, course| drive_on(Body::resting(START, 0.0), input, course, 90);
        let gas = Input::new(1.0, 0.0);
        let normal = after(gas, base).speed();
        let fuelled = Course { fuelled: true, ..base };
        assert!(after(gas.with_nitro(true), fuelled).speed() > normal * 1.3);
        assert!((after(gas.with_nitro(true), base).speed() - normal).abs() < 1e-6);
        assert!(after(Input::default().with_nitro(true), fuelled).speed() < 1e-6);
        let broken = after(gas, Course { power: 0.6, ..base }).speed();
        assert!(broken < normal * 0.85 && broken > normal * 0.6, "{broken} statt {normal}");
        let locked = Course { locked: true, fuelled: true, ..base };
        assert_eq!(after(gas.with_nitro(true), locked), Body::resting(START, 0.0));
    }

    #[test]
    fn a_tiny_remaining_speed_never_holds_the_car() {
        let stuck = Body {
            position: Position { x: 8.828_526, y: 7.667_339 },
            heading: 5.564_145,
            velocity: (-0.001_075_9, -0.001_229_3),
            spin: -0.0053,
            steer: 0.0,
        };
        let course = Course { layout: Layout::Pillars, power: 0.7, ..course(CarClass::Medium) };
        let away = drive_on(stuck, Input::new(-1.0, -1.0), course, 20);
        assert!(away.forward_speed() < -1.0, "{}", away.forward_speed());
    }

    #[test]
    fn braking_stops_and_then_reverses() {
        let course = course(CarClass::Light);
        let fast = drive_on(Body::resting(START, 0.0), Input::new(1.0, 0.0), course, 60);
        let back = Input::new(-1.0, 0.0);
        assert!(drive_on(fast, back, course, 24).speed() < 1.0);
        let reversing = drive_on(fast, back, course, 120).forward_speed();
        assert!(reversing < -3.0 && reversing > -6.0, "{reversing}");
        // Ausrollen führt wirklich zum Stand.
        let rolling = drive_on(fast, Input::default(), course, 300);
        assert_eq!((rolling.speed(), rolling.spin), (0.0, 0.0));
    }

    #[test]
    fn steering_needs_speed_and_turns_around_in_reverse() {
        let course = course(CarClass::Medium);
        let right = |throttle| Input::new(throttle, 1.0);
        let still = drive_on(Body::resting(START, 0.0), right(0.0), course, 60);
        assert_eq!(still, Body { steer: MAX_STEER, ..Body::resting(START, 0.0) });
        assert!(drive_on(still, right(1.0), course, 20).spin > 1.0);
        let middle = Body::resting(Position { x: 16.0, y: 10.0 }, 0.0);
        assert!(drive_on(middle, right(-1.0), course, 20).spin < -0.5);
    }

    /// Gelenkt wird vorn: Die Hinterräder bleiben in ihrer Spur, die Nase schwenkt aus.
    #[test]
    fn the_front_axle_leads_and_the_rear_axle_follows() {
        for class in CarClass::ALL {
            let mut body = Body::resting(Position { x: 16.0, y: 10.0 }, 0.0);
            let axle = |body: &Body, end: f32| {
                let (x, y) = body.forward();
                (body.position.x + x * AXLE * end, body.position.y + y * AXLE * end)
            };
            // Anrollen, dann nur kurz einlenken: Noch zeigt das Auto fast geradeaus.
            body = drive_on(body, Input::new(0.4, 0.0), course(class), 30);
            let (front, rear) = (axle(&body, 1.0), axle(&body, -1.0));
            body = drive_on(body, Input::new(0.4, 1.0), course(class), 12);
            let front = axle(&body, 1.0).1 - front.1;
            let rear = axle(&body, -1.0).1 - rear.1;
            assert!(front > 0.1 && rear >= 0.0 && rear < 0.3 * front, "{class:?}: {front} {rear}");
        }
    }

    #[test]
    fn the_circle_follows_from_the_steering_angle() {
        for class in CarClass::ALL {
            let start = Body::resting(Position { x: 16.0, y: 10.0 }, 0.0);
            let body = drive_on(start, Input::new(0.3, 1.0), course(class), 120);
            let radius = body.forward_speed() / body.spin;
            let expected = 2.0 * AXLE / body.steer.tan();
            assert!((radius / expected - 1.0).abs() < 0.05, "{class:?}: {radius} {expected}");
        }
        let turning = |ticks| {
            let gas = Input::new(1.0, 0.0);
            let fast = drive_on(Body::resting(START, 0.0), gas, course(CarClass::Medium), 60);
            drive_on(fast, Input::new(1.0, 1.0), course(CarClass::Medium), ticks).steer
        };
        assert!(turning(1) < 0.1, "Räder springen nicht");
        assert!(turning(15) > 0.2 && turning(15) < 0.5 * MAX_STEER, "bei Tempo weniger");
    }

    #[test]
    fn the_medium_car_and_the_handbrake_drift() {
        let slip = |class, handbrake| {
            let straight = Input::new(1.0, 0.0);
            let fast = drive_on(Body::resting(START, 0.0), straight, course(class), 60);
            let turn = Input::new(1.0, 1.0).with_handbrake(handbrake);
            drive_on(fast, turn, course(class), 25).slip().abs()
        };
        assert!(slip(CarClass::Medium, false) > slip(CarClass::Light, false) * 1.3);
        assert!(slip(CarClass::Medium, false) > slip(CarClass::Heavy, false) * 1.3);
        for class in CarClass::ALL {
            assert!(slip(class, true) > slip(class, false) * 1.3, "{class:?}");
        }
    }

    #[test]
    fn a_hit_is_not_steered_away_at_once() {
        let hit = Body {
            velocity: (0.0, 8.0),
            spin: 6.0,
            ..Body::resting(Position { x: 16.0, y: 6.0 }, 0.0)
        };
        for class in CarClass::ALL {
            let next = step(hit, Input::new(1.0, -1.0), course(class));
            assert!(next.velocity.1 > 7.0 && next.spin > 5.0, "{class:?}: {next:?}");
            let later = drive_on(hit, Input::default(), course(class), 90);
            assert!(later.slip().abs() < 0.1 && later.spin.abs() < 0.1, "wieder gefangen");
        }
    }

    #[test]
    fn nobody_leaves_the_arena_whatever_they_do() {
        let mut rng = lancenter_realtime::Rng::new(5);
        for round in 0..60 {
            let layout = Layout::ARENAS[round % 3];
            let course = Course {
                layout,
                fuelled: true,
                ..course(CarClass::ALL[round / 3 % CarClass::ALL.len()])
            };
            let mut body = Body::resting(START, 0.0);
            let mut input = Input::default();
            for tick in 0..600 {
                if tick % 20 == 0 {
                    let mut any = || rng.draw() as f32 / u32::MAX as f32 * 3.0 - 1.0;
                    input = Input::new(any(), any()).with_nitro(true);
                }
                body = step(body, input, course);
                for corner in corners(&body) {
                    assert!(clearance(layout, corner) > -0.01, "{round}: {body:?}");
                }
            }
        }
    }

    #[test]
    fn crashes_report_speed_and_side() {
        let course = course(CarClass::Medium);
        let mut body = Body::resting(START, PI);
        let crash = (0..120)
            .find_map(|_| {
                let (next, crash) = drive(body, Input::new(1.0, 0.0), course);
                body = next;
                crash
            })
            .unwrap();
        assert!(crash.speed > 5.0 && crash.at.x.abs() < 0.2, "{crash:?}");
        assert_eq!(crash.side, Side::Front);
        // Wer rückwärts heraussetzt, kommt wieder frei.
        assert!(drive_on(body, Input::new(-1.0, 0.0), course, 60).position.x > 2.5);
    }

    #[test]
    fn wrecks_roll_to_a_stop() {
        let mut body = Body {
            velocity: (9.0, 2.0),
            spin: 5.0,
            ..Body::resting(Position { x: 12.0, y: 10.0 }, 1.0)
        };
        for _ in 0..180 {
            (body, _) = roll(body, 2.0, Layout::Pit);
        }
        assert_eq!((body.speed(), body.spin), (0.0, 0.0));
        assert!(body.position.x > 15.0, "schlittert erst noch");
    }
}
