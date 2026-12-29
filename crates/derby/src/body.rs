//! Fahrphysik eines einzelnen Autos.
//!
//! Vorhersage und verbindliche Simulation benutzen denselben [`step`]. Er kennt nur, was sich
//! nicht durch andere ändert: Boden, Rand und Pfeiler.
//!
//! Gefahren und gestoßen wird in der Ebene. Dazu kommen Höhe und Lage ([`ride`]): Wo der Boden
//! schneller abfällt, als das Auto fällt, fliegt es. In der Luft greifen keine Reifen, und wer
//! dort zu weit kippt, landet auf der Seite oder dem Dach und rutscht, bis er wieder steht.

use std::f32::consts::{PI, TAU};

use serde::{Deserialize, Serialize};

use crate::{
    CarClass, Input, Layout, Position, TICK_SECONDS,
    contact::{Crash, Ease, Vector, confine, dot},
    terrain::{Footing, STEP, WATER_LEVEL},
};

/// Maße eines gewöhnlichen Autos in Kacheln; siehe [`CarClass::size`].
pub const CAR_LENGTH: f32 = 1.9;
pub const CAR_WIDTH: f32 = 1.0;
/// Abstand beider Achsen von der Mitte; siehe [`CarClass::axle`].
pub const AXLE: f32 = 0.56;
/// Weiter lassen sich die Vorderräder nicht einschlagen (rund 40°).
pub const MAX_STEER: f32 = 0.7;

/// Schneller wird nichts, auch nicht durch Explosionen (Kacheln pro Sekunde und Bogenmaß
/// pro Sekunde).
const MAX_SPEED: f32 = 25.0;
const MAX_SPIN: f32 = 20.0;
/// Höher fliegt nichts, und steiler richtet sich kein Bug auf (Bogenmaß).
const MAX_HEIGHT: f32 = 30.0;
/// Tiefer ist kein See.
const MIN_HEIGHT: f32 = -4.0;
const MAX_PITCH: f32 = 1.3;

/// Ein Auto in Bewegung. Auf dem Weg durchs Netz belegt es sechsundzwanzig Bytes und ist danach in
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
    /// Höhe der Räder über dem ebenen Boden in Kacheln, und wie schnell sie sich ändert.
    pub height: f32,
    pub climb: f32,
    /// Neigung im Bogenmaß: Bug nach oben und Drehung um die Längsachse, nach rechts positiv.
    /// Mit einem halben Kreis liegt das Auto auf dem Dach.
    pub pitch: f32,
    pub roll: f32,
    /// Wie schnell sich beide ändern (Bogenmaß pro Sekunde).
    pub tilting: (f32, f32),
    /// Bestimmt Länge, Breite und Radstand.
    pub class: CarClass,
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
    height: [u8; 2],
    climb: [u8; 2],
    pitch: [u8; 2],
    roll: [u8; 2],
    pitching: [u8; 2],
    rolling: [u8; 2],
    class: CarClass,
}

const PLACE_STEP: f32 = 1.0 / 512.0;
const RISE_STEP: f32 = 1.0 / 1024.0;
const TURN_STEP: f32 = TAU / 65536.0;
const SPEED_STEP: f32 = MAX_SPEED / 32767.0;
const SPIN_STEP: f32 = MAX_SPIN / 32767.0;
const STEER_STEP: f32 = MAX_STEER / 127.0;
const TILT_STEP: f32 = PI / 32767.0;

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
            height: signed(body.height, RISE_STEP),
            climb: signed(body.climb, SPEED_STEP),
            pitch: signed(body.pitch, TILT_STEP),
            roll: signed(body.roll, TILT_STEP),
            pitching: signed(body.tilting.0, SPIN_STEP),
            rolling: signed(body.tilting.1, SPIN_STEP),
            class: body.class,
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
            height: signed(packed.height, RISE_STEP),
            climb: signed(packed.climb, SPEED_STEP),
            pitch: signed(packed.pitch, TILT_STEP),
            roll: signed(packed.roll, TILT_STEP),
            tilting: (signed(packed.pitching, SPIN_STEP), signed(packed.rolling, SPIN_STEP)),
            class: packed.class,
        }
        .limited()
    }
}

impl Body {
    /// Steht ruhig und gerade auf ebenem Boden, als gewöhnliches Auto.
    pub const fn resting(position: Position, heading: f32) -> Self {
        Self {
            position,
            heading,
            velocity: (0.0, 0.0),
            spin: 0.0,
            steer: 0.0,
            height: 0.0,
            climb: 0.0,
            pitch: 0.0,
            roll: 0.0,
            tilting: (0.0, 0.0),
            class: CarClass::Medium,
        }
    }

    /// Dasselbe mit einem Auto dieser Klasse.
    pub(crate) const fn of(self, class: CarClass) -> Self {
        Self { class, ..self }
    }

    /// Ob kein Rad den Boden berührt.
    pub fn is_flying(&self, layout: Layout) -> bool {
        self.height > layout.floor(self.position, self.height).height + TRAVEL
    }

    /// Ob das Auto auf der Seite oder dem Dach liegt oder sich gerade überschlägt.
    pub fn is_tipped(&self) -> bool {
        self.roll.abs() > TIPPING
    }

    /// Wirft das Auto hoch und kippt es in die Richtung, in die es gestoßen wird.
    pub(crate) fn upset(&mut self, towards: Vector, force: f32) {
        let (x, y) = self.forward();
        let (ahead, aside) = (dot(towards, (x, y)), dot(towards, (-y, x)));
        let force = force * self.class.tuning().tilt;
        self.climb += force * UPSET_CLIMB;
        self.tilting.0 -= force * ahead * UPSET_PITCH;
        self.tilting.1 += force * aside * UPSET_ROLL;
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
        self.velocity.1 * x - self.velocity.0 * y - self.spin * self.class.axle()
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
            height: finite(self.height).clamp(MIN_HEIGHT, MAX_HEIGHT),
            climb: finite(self.climb).clamp(-MAX_SPEED, MAX_SPEED),
            pitch: finite(self.pitch).clamp(-MAX_PITCH, MAX_PITCH),
            roll: turn_between(0.0, finite(self.roll)),
            tilting: (
                finite(self.tilting.0).clamp(-MAX_SPIN, MAX_SPIN),
                finite(self.tilting.1).clamp(-MAX_SPIN, MAX_SPIN),
            ),
            class: self.class,
        }
    }

    /// Wie [`Self::coasting`], aber am Rand gehalten und mit dem Boden unter den Rädern.
    pub(crate) fn foreseen(self, ticks: f32, mass: f32, layout: Layout) -> Self {
        let seconds = ticks * TICK_SECONDS;
        let flies = self.is_flying(layout);
        let mut there = self.coasting(ticks);
        confine(&mut there, Ease::car(mass, self.class), layout);
        let falling = self.height + (self.climb - GRAVITY * seconds / 2.0) * seconds;
        let from = if flies { self.height } else { self.height + self.climb.max(0.0) * seconds };
        let ground = layout.floor(there.position, from).height;
        // Wer rollt, bleibt auch bergab am Boden.
        let height =
            if flies || ground < self.height - STEP { falling.max(ground) } else { ground };
        let roll = if flies { self.roll + self.tilting.1 * seconds } else { self.roll };
        Self { height, roll, ..there }.limited()
    }
}

/// Kürzester Weg von einem Winkel zum anderen.
pub fn turn_between(from: f32, to: f32) -> f32 {
    (to - from + PI).rem_euclid(TAU) - PI
}

/// Sichtbarer Abstand: entlang beider Achsen und in der Richtung.
impl lancenter_realtime::Body for Body {
    /// Entlang beider Achsen, Drehung, Höhe und beide Neigungen.
    type Offset = [f32; 6];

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
            height: mix(self.height, other.height),
            climb: mix(self.climb, other.climb),
            pitch: mix(self.pitch, other.pitch),
            roll: self.roll + turn_between(self.roll, other.roll) * t,
            tilting: (mix(self.tilting.0, other.tilting.0), mix(self.tilting.1, other.tilting.1)),
            class: other.class,
        }
    }

    fn offset(self, other: Self) -> [f32; 6] {
        [
            self.position.x - other.position.x,
            self.position.y - other.position.y,
            turn_between(other.heading, self.heading),
            self.height - other.height,
            self.pitch - other.pitch,
            turn_between(other.roll, self.roll),
        ]
    }

    fn shifted(self, [dx, dy, turn, rise, pitch, roll]: [f32; 6]) -> Self {
        Self {
            position: Position { x: self.position.x + dx, y: self.position.y + dy },
            heading: self.heading + turn,
            height: self.height + rise,
            pitch: self.pitch + pitch,
            roll: self.roll + roll,
            ..self
        }
    }

    fn sum(mut a: [f32; 6], b: [f32; 6]) -> [f32; 6] {
        a.iter_mut().zip(b).for_each(|(a, b)| *a += b);
        a
    }

    fn scaled(offset: [f32; 6], factor: f32) -> [f32; 6] {
        offset.map(|value| value * factor)
    }

    fn is_leap([dx, dy, ..]: [f32; 6]) -> bool {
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

/// Handbremse und Ausrollen in Kacheln pro Sekunde².
const HANDBRAKE: f32 = 9.0;
const ROLLING: f32 = 1.5;
/// Luftwiderstand ohne Gas, als Anteil je Sekunde im Exponenten.
const DRAG: f32 = 0.5;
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
/// Wer an einer Wand entlangschrammt, verliert so viel (Anteil je Sekunde im Exponenten) von
/// allem Tempo über diesem. Sonst führte die Leitplanke jeden mit Vollgas durch die Kurve; im
/// Rennen kostet es deshalb noch mehr.
const SCRAPING: (f32, f32) = (8.0, 6.0);
const RACE_SCRAPING: (f32, f32) = (40.0, 2.0);
/// Wasser bremst als Anteil je Sekunde im Exponenten, und schneller sinkt darin nichts.
const WADING: f32 = 3.0;
const SINKING: f32 = 1.6;
/// Reibung eines Wracks: Kacheln pro Sekunde² und Drehung als Anteil je Sekunde.
const WRECK_FRICTION: f32 = 7.0;
const WRECK_TURN_LOSS: f32 = 3.0;

/// Fallbeschleunigung in Kacheln pro Sekunde². Etwas mehr als in Wirklichkeit, damit Sprünge
/// kurz bleiben und niemand lange ohne Lenkung ist.
pub(crate) const GRAVITY: f32 = 16.0;
/// So weit federn die Räder aus, bevor sie den Boden verlieren.
const TRAVEL: f32 = 0.1;
/// Anteil der Schwerkraft, der bergab schiebt und bergauf bremst.
const DOWNHILL: f32 = 0.5;
/// Ab dieser Neigung kippt das Auto um, statt zurück auf die Räder zu fallen (rund 63°).
const TIPPING: f32 = 1.1;
/// Federung zum Boden: Steifigkeit und Dämpfung.
const SPRING: (f32, f32) = (240.0, 22.0);
/// In der Luft senkt sich der Bug langsam in die Flugrichtung.
const GLIDE: (f32, f32) = (12.0, 3.5);
/// Abstand der Räder von der Längsachse. So weit senkt sich der Bug und neigt sich die Seite, wenn
/// die Räder dort über einer Kante hängen.
const WHEEL: f32 = 0.42;
const DIVING: f32 = 0.6;
const LEANING: f32 = 0.35;
/// So tief unter dem erwarteten Boden hängt ein Rad in der Luft. Dann zieht keine Feder mehr,
/// sondern nur das Gewicht (Bogenmaß pro Sekunde²).
const HANGING: f32 = 0.2;
const WEIGHT: f32 = 14.0;
/// Wer schief über eine Kante fährt, richtet sich im Flug auf und dreht sich kaum weiter ein.
/// Nur wer schneller rollt (Bogenmaß pro Sekunde), also gerammt wurde, überschlägt sich.
const STEADY: (f32, f32) = (30.0, 9.0);
const TUMBLING: f32 = 3.5;
const AIR_TURN_LOSS: f32 = 4.0;
/// Wer umgekippt liegt: wie stark er auf Dach oder Räder fällt und wie schnell das Rollen endet.
const TOPPLE: f32 = 30.0;
const TOPPLE_LOSS: f32 = 2.5;
/// Sobald er fast steht, dreht er sich so kräftig und so schnell zurück auf die Räder.
const RIGHTING: f32 = 26.0;
const RIGHTING_SPEED: f32 = 5.0;
const SLOW: f32 = 1.6;
/// Was ein harter Stoß je Wucht an Steigtempo und Drehung bewirkt.
const UPSET_CLIMB: f32 = 0.34;
const UPSET_PITCH: f32 = 0.12;
const UPSET_ROLL: f32 = 0.62;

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
    let tuning = course.class.tuning_on(course.layout);
    let (thrust, speed) =
        if boosts(input, course) { (BOOST_THRUST, BOOST_SPEED) } else { (1.0, 1.0) };
    // Ein kaputter Motor zieht schlecht; das Höchsttempo leidet nur halb so stark, sonst
    // käme niemand mehr davon.
    let ground = if rough { tuning.rough } else { 1.0 };
    let speed = tuning.speed * speed * ground * (0.5 + 0.5 * course.power);
    let thrust = tuning.thrust * thrust * course.power;
    let throttle = input.throttle();
    let along = if input.handbrake {
        towards_zero(along + thrust * 0.5 * throttle * TICK_SECONDS, HANDBRAKE * TICK_SECONDS)
    } else if throttle == 0.0 {
        towards_zero(along, ROLLING * TICK_SECONDS)
    } else if throttle * along < 0.0 && along.abs() > tuning.brake * TICK_SECONDS {
        // Darunter fährt es schon an: Beim Rutschen ergibt die Rundung immer wieder ein
        // winziges Tempo gegen das Gas, und das Auto käme nie von der Stelle.
        towards_zero(along, tuning.brake * throttle.abs() * TICK_SECONDS)
    } else if throttle > 0.0 {
        along + thrust * (throttle - along / speed) * TICK_SECONDS
    } else {
        let reverse = speed * REVERSE_SPEED;
        along + thrust * REVERSE_THRUST * (throttle - along / reverse) * TICK_SECONDS
    };
    if throttle == 0.0 { along * (-DRAG * TICK_SECONDS).exp() } else { along }
}

/// Einschlag einen Schritt später. Je schneller das Auto, desto weniger lassen sich die Räder
/// einschlagen, sonst drehte es sich bei jedem Antippen. Die Handbremse hebt die Grenze auf, die
/// die Haftung setzt.
fn steered(body: Body, input: Input, course: Course) -> f32 {
    let (class, tuning) = (course.class, course.class.tuning_on(course.layout));
    let speed = body.forward_speed().abs();
    let turn = tuning.turn * (1.0 - FAST_TURN_LOSS * (speed / tuning.speed).min(1.0));
    let held = if input.handbrake { turn } else { tuning.bite * tuning.slide / speed.max(1.0) };
    let turn = turn.min(held);
    let most = (2.0 * class.axle() * turn).atan2(speed).min(MAX_STEER);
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
    let mut body = body.limited().of(course.class);
    body.steer = steered(body, input, course);
    if course.locked {
        let still = Body::resting(body.position, body.heading);
        let still = still.of(course.class);
        return (Body { steer: body.steer, height: body.height, ..still }, None);
    }
    let tuning = course.class.tuning_on(course.layout);
    let ease = Ease::car(tuning.mass, course.class);
    let axle = course.class.axle();
    let ground = course.layout.floor(body.position, body.height);
    if body.height > ground.height + TRAVEL {
        return settle(body, ease, course.layout, true);
    }
    if body.is_tipped() {
        return settle(slowed(body), ease, course.layout, true);
    }
    let (x, y) = body.forward();
    let rough = course.layout.track().is_some_and(|track| track.is_rough(body.position));
    let along = propelled(body.forward_speed(), input, course, rough)
        - GRAVITY * DOWNHILL * dot(ground.slope, (x, y)) * TICK_SECONDS;

    let hold = if input.handbrake { LOOSE } else { 1.0 };
    let slip = body.slip();
    let caught = slip.abs() * (1.0 - (-tuning.grip * hold * TICK_SECONDS).exp());
    let slip = towards_zero(slip, caught.min(tuning.slide * hold * TICK_SECONDS));

    // Auf dem Kreis, den Einschlag und Radstand vorgeben. Rückwärts geht er andersherum.
    let extra = if input.handbrake { LOOSE_TURN } else { 1.0 };
    let missing = along * body.steer.tan() / (2.0 * axle) * extra - body.spin;
    let turned = missing * (1.0 - (-TURN_RATE * TICK_SECONDS).exp());
    body.spin += turned.clamp(-TURN_FORCE * TICK_SECONDS, TURN_FORCE * TICK_SECONDS);
    // Die Mitte schwenkt mit, denn gedreht wird um die Hinterachse.
    let across = slip + body.spin * axle;
    body.velocity = (x * along - y * across, y * along + x * across);

    settle(body, ease, course.layout, true)
}

/// Lässt ein Wrack einen Schritt ausrollen. Es bleibt liegen, wie es liegt.
pub(crate) fn roll(body: Body, mass: f32, layout: Layout) -> (Body, Option<Crash>) {
    let body = if body.is_flying(layout) { body } else { slowed(body) };
    settle(body, Ease::car(mass, body.class), layout, false)
}

/// Blech reibt auf dem Boden.
fn slowed(mut body: Body) -> Body {
    let speed = body.speed();
    let kept = towards_zero(speed, WRECK_FRICTION * TICK_SECONDS) / speed.max(f32::MIN_POSITIVE);
    body.velocity = (body.velocity.0 * kept, body.velocity.1 * kept);
    body.spin = towards_zero(body.spin * (-WRECK_TURN_LOSS * TICK_SECONDS).exp(), TICK_SECONDS);
    body
}

/// Bewegt das Auto und hält es in der Arena und auf dem Boden.
fn settle(body: Body, ease: Ease, layout: Layout, rights: bool) -> (Body, Option<Crash>) {
    let mut body = body.coasting(1.0);
    let crash = confine(&mut body, ease, layout);
    if crash.is_some() {
        let speed = body.speed();
        let (rate, free) = if layout.track().is_some() { RACE_SCRAPING } else { SCRAPING };
        let excess = (speed - free).max(0.0) * (1.0 - (-rate * TICK_SECONDS).exp());
        let kept = 1.0 - excess / speed.max(1.0);
        body.velocity = (body.velocity.0 * kept, body.velocity.1 * kept);
    }
    ride(&mut body, layout, rights);
    if body.height < WATER_LEVEL {
        let kept = (-WADING * TICK_SECONDS).exp();
        body.velocity = (body.velocity.0 * kept, body.velocity.1 * kept);
        body.climb = body.climb.max(-SINKING);
    }
    (body.limited(), crash)
}

/// Lässt fallen oder folgt dem Boden, und neigt das Auto entsprechend. `rights` sagt, ob es
/// sich von selbst wieder aufrichtet.
pub(crate) fn ride(body: &mut Body, layout: Layout, rights: bool) {
    let ground = layout.floor(body.position, body.height);
    let climb = body.climb - GRAVITY * TICK_SECONDS;
    let height = body.height + climb * TICK_SECONDS;
    if height > ground.height {
        (body.height, body.climb) = (height, climb);
        let flight = climb.atan2(body.speed().max(5.0)) * 0.7;
        spring(&mut body.pitch, &mut body.tilting.0, flight, GLIDE);
        body.spin *= (-AIR_TURN_LOSS * TICK_SECONDS).exp();
        if body.is_tipped() || body.tilting.1.abs() > TUMBLING {
            body.roll += body.tilting.1 * TICK_SECONDS;
        } else {
            spring(&mut body.roll, &mut body.tilting.1, 0.0, STEADY);
        }
        return;
    }
    (body.height, body.climb) = (ground.height, dot(ground.slope, body.velocity));
    let (x, y) = body.forward();
    if !body.is_tipped() {
        let (pitch, dives) = stance(body, ground, layout, ((x, y), body.class.axle()));
        let (roll, leans) = stance(body, ground, layout, ((y, -x), WHEEL));
        let (pitch, roll) = (pitch.clamp(-DIVING, DIVING), roll.clamp(-LEANING, LEANING));
        let force = |hangs| if hangs { WEIGHT } else { f32::INFINITY };
        pull(&mut body.pitch, &mut body.tilting.0, pitch, SPRING, force(dives));
        pull(&mut body.roll, &mut body.tilting.1, roll, SPRING, force(leans));
        return;
    }
    spring(&mut body.pitch, &mut body.tilting.0, 0.0, SPRING);
    let rolling = &mut body.tilting.1;
    let is_slow = body.velocity.0.hypot(body.velocity.1) < SLOW;
    if rights && is_slow && rolling.abs() < RIGHTING_SPEED + 1.0 {
        let back = -body.roll.signum() * RIGHTING_SPEED;
        *rolling += (back - *rolling).clamp(-RIGHTING * TICK_SECONDS, RIGHTING * TICK_SECONDS);
    } else {
        *rolling -= TOPPLE * (2.0 * body.roll).sin() * TICK_SECONDS;
        *rolling *= (-TOPPLE_LOSS * TICK_SECONDS).exp();
    }
    body.roll += *rolling * TICK_SECONDS;
}

/// Neigung, die zwei Radreihen in diesem Abstand vor und hinter der Mitte vorgeben, und ob eine
/// davon über einer Kante hängt.
fn stance(
    body: &Body,
    ground: Footing,
    layout: Layout,
    (way, reach): (Vector, f32),
) -> (f32, bool) {
    let [ahead, behind] = [reach, -reach].map(|reach| {
        let Position { x, y } = body.position;
        let at = Position { x: x + way.0 * reach, y: y + way.1 * reach };
        let expected = ground.height + dot(ground.slope, way) * reach;
        let height = layout.floor(at, ground.height).height;
        (height, height < expected - HANGING)
    });
    (((ahead.0 - behind.0) / (2.0 * reach)).atan(), ahead.1 || behind.1)
}

/// Ein Schritt einer gedämpften Feder.
fn spring(value: &mut f32, speed: &mut f32, target: f32, spring: (f32, f32)) {
    pull(value, speed, target, spring, f32::INFINITY);
}

/// Wie [`spring`], aber höchstens mit dieser Kraft.
fn pull(
    value: &mut f32,
    speed: &mut f32,
    target: f32,
    (stiffness, damping): (f32, f32),
    force: f32,
) {
    let wanted = (target - *value) * stiffness - *speed * damping;
    *speed += wanted.clamp(-force, force) * TICK_SECONDS;
    *value += *speed * TICK_SECONDS;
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
            height: 2.2,
            climb: -3.5,
            pitch: 0.3,
            roll: -3.0,
            tilting: (1.5, -7.0),
            class: CarClass::Bus,
        };
        let back = Body::from(Packed::from(body));
        assert!(back.position.distance(body.position) < 1e-3);
        assert!(turn_between(back.heading, body.heading).abs() < 1e-3);
        assert!((back.velocity.0 - body.velocity.0).abs() < 1e-2);
        assert!((back.spin - body.spin).abs() < 1e-2);
        assert!((back.steer - body.steer).abs() < 5e-3);
        assert!((back.height - body.height).abs() + (back.climb - body.climb).abs() < 2e-3);
        assert!((back.pitch - body.pitch).abs() + (back.roll - body.roll).abs() < 1e-3);
        assert!((back.tilting.1 - body.tilting.1).abs() < 1e-3 && back.class == body.class);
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
                height: bytes,
                climb: bytes,
                pitch: bytes,
                roll: bytes,
                pitching: bytes,
                rolling: bytes,
                class: CarClass::Truck,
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
            ..Body::resting(START, 0.0)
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
                let axle = class.axle() * end;
                (body.position.x + x * axle, body.position.y + y * axle)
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
            let expected = 2.0 * class.axle() / body.steer.tan();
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

    fn on(layout: Layout, class: CarClass) -> Course {
        Course { layout, ..course(class) }
    }

    /// Fährt mit Vollgas los und meldet jeden Schritt.
    fn ride_on(start: Body, course: Course, ticks: u32) -> Vec<Body> {
        let mut body = start;
        let gas = Input::new(1.0, 0.0);
        (0..ticks)
            .map(|_| {
                body = step(body, gas, course);
                body
            })
            .collect()
    }

    fn fast(x: f32, y: f32, heading: f32, speed: f32) -> Body {
        let velocity = (heading.cos() * speed, heading.sin() * speed);
        Body { velocity, ..Body::resting(Position { x, y }, heading) }
    }

    #[test]
    fn a_ramp_throws_every_class_into_the_air_and_it_lands_on_its_wheels() {
        for class in CarClass::ALL {
            let way = ride_on(fast(7.0, 5.0, 0.0, 9.0), on(Layout::Hills, class), 90);
            let flying = way.iter().filter(|body| body.is_flying(Layout::Hills)).count();
            assert!((12..50).contains(&flying), "{class:?}: {flying} Schritte in der Luft");
            let highest = way.iter().map(|body| body.height).fold(0.0, f32::max);
            assert!((0.75..2.0).contains(&highest), "{class:?}: {highest} hoch");
            let last = way.last().unwrap();
            assert!(last.height <= 0.0 && !last.is_tipped() && last.roll.abs() < 0.05, "{last:?}");
        }
    }

    #[test]
    fn a_mound_tilts_slowly_and_launches_at_speed() {
        let across = |speed| {
            ride_on(fast(16.0, 6.4, PI / 2.0, speed), on(Layout::Hills, CarClass::Light), 45)
        };
        let steepest = across(2.0).iter().map(|body| body.pitch).fold(0.0, f32::max);
        assert!((0.2..0.7).contains(&steepest), "Bug nach oben: {steepest}");
        assert!(across(14.0).iter().any(|body| body.is_flying(Layout::Hills)));
        // Quer zum Hang neigt es sich zur Seite, hier nach links zum Tal.
        let along = ride_on(fast(14.0, 8.6, 0.0, 3.0), on(Layout::Hills, CarClass::Light), 20);
        assert!(along.iter().all(|body| body.roll < 0.01) && along[15].roll < -0.2, "{along:?}");
    }

    #[test]
    fn the_way_uphill_is_slower_than_downhill() {
        let course = on(Layout::Hills, CarClass::Heavy);
        let idle = |y, heading| {
            let start = Body {
                height: Layout::Hills.floor(Position { x: 16.0, y }, 9.0).height,
                ..fast(16.0, y, heading, 4.0)
            };
            drive_on(start, Input::default(), course, 12).speed()
        };
        assert!(idle(8.6, PI / 2.0) + 0.5 < idle(8.6, -PI / 2.0));
    }

    #[test]
    fn slowly_over_the_edge_the_nose_drops_and_at_speed_it_hardly_does() {
        let lowest = |speed: f32| {
            let start = fast(13.0, 5.0, 0.0, speed);
            let layout = Layout::Hills;
            let mut body = Body { height: layout.floor(start.position, 9.0).height, ..start };
            let mut lowest = 0.0_f32;
            for _ in 0..70 {
                body = step(body, Input::default(), on(layout, CarClass::Medium));
                lowest = lowest.min(body.pitch);
            }
            lowest
        };
        assert!(lowest(3.5) < -0.3, "{}", lowest(3.5));
        assert!(lowest(10.0) > -0.2, "{}", lowest(10.0));
    }

    #[test]
    fn half_on_a_ramp_the_car_leans_but_neither_rolls_over_nor_spins() {
        for class in CarClass::ALL {
            for steering in [-1.0, 0.0, 1.0] {
                let layout = Layout::Hills;
                let start = fast(12.0, 6.0, 0.0, 10.0);
                let mut body = Body { height: layout.floor(start.position, 9.0).height, ..start };
                let (mut most, mut turned) = (0.0_f32, 0.0);
                for _ in 0..90 {
                    let before = body.heading;
                    body = step(body, Input::new(1.0, steering), on(layout, class));
                    most = most.max(body.roll.abs());
                    // Nur dieser Sprung, nicht spätere Hüpfer am Wall.
                    if body.is_flying(layout) && body.position.x < 18.0 {
                        turned += turn_between(before, body.heading).abs();
                    }
                }
                assert!(most < 0.8, "{class:?} {steering}: rollt {most}");
                assert!(turned < 0.8, "{class:?} {steering}: dreht sich um {turned}");
            }
        }
    }

    #[test]
    fn whoever_lands_on_the_roof_slides_and_gets_up_again() {
        for roll in [PI, -2.0, 1.4, -3.1] {
            let start = Body { roll, ..fast(6.0, 10.0, 0.0, 9.0) };
            let way = ride_on(start, course(CarClass::Medium), 240);
            assert!(
                way[0].is_tipped() && way[20].speed() < 9.0,
                "Räder in der Luft treiben nicht an"
            );
            let up = way.iter().position(|body| !body.is_tipped()).unwrap();
            assert!((0..170).contains(&up), "{roll}: steht erst nach {up} Schritten");
            assert!(way.last().unwrap().roll.abs() < 0.02);
        }
    }

    #[test]
    fn a_blow_from_the_side_can_roll_a_car_over_but_a_soft_one_cannot() {
        let most = |force| {
            let mut body = Body::resting(Position { x: 16.0, y: 10.0 }, 0.0);
            body.upset((0.0, 1.0), force);
            let way = ride_on(body, course(CarClass::Medium), 60);
            way.iter().map(|body| body.roll.abs()).fold(0.0, f32::max)
        };
        assert!(most(2.0) < 0.5 && most(9.0) > TIPPING, "{} {}", most(2.0), most(9.0));
    }

    #[test]
    fn the_bridge_carries_whoever_is_on_it_and_lets_others_pass_below() {
        let track = Layout::Flyover.track().unwrap();
        for (gate, height) in [(3, 0.0), (11, 2.2)] {
            let gate = &track.marks[gate];
            assert!((gate.height - height).abs() < 1e-5);
            let start = gate.place(0.0);
            let (x, y) = gate.direction;
            let start = Body { velocity: (x * 8.0, y * 8.0), ..start };
            let way = ride_on(start, on(Layout::Flyover, CarClass::Medium), 25);
            assert!(way.iter().all(|body| (body.height - height).abs() < 0.15), "{way:?}");
            let last = way.last().unwrap();
            assert!(last.speed() > 7.5, "nichts hält auf: {last:?}");
        }
    }

    #[test]
    fn nobody_falls_off_or_through_the_bridge() {
        let track = Layout::Flyover.track().unwrap();
        for aside in [-2.0, 0.0, 2.0] {
            for turn in [-0.6, 0.6] {
                let mut start = track.marks[11].place(aside);
                start.heading += turn;
                let way = ride_on(start, on(Layout::Flyover, CarClass::Jet), 90);
                for body in &way {
                    let floor = Layout::Flyover.floor(body.position, f32::MAX).height;
                    assert!(body.height > floor - 0.05 && floor > 0.0, "{aside} {turn}: {body:?}");
                }
            }
        }
    }

    #[test]
    fn a_tap_on_the_wheel_never_spins_the_fast_jet() {
        let mut body = fast(5.0, 14.0, 0.0, 17.5);
        for tick in 0..60 {
            let steering = if tick < 10 { 1.0 } else { 0.0 };
            body = step(body, Input::new(0.0, steering), course(CarClass::Jet));
            let drift = body.slip().atan2(body.forward_speed()).abs();
            assert!(drift < 0.6 && body.heading.abs() < 0.8, "Schritt {tick}: {body:?}");
        }
        assert!(body.spin.abs() < 0.1 && body.slip().abs() < 0.5, "{body:?}");
        // Aus vollem Tempo steht er nach weniger als einer Sekunde.
        let stop =
            drive_on(fast(5.0, 14.0, 0.0, 18.0), Input::new(-1.0, 0.0), course(CarClass::Jet), 50);
        assert!(stop.forward_speed() < 1.0, "{stop:?}");
    }

    #[test]
    fn jumps_of_the_fast_jet_end_on_the_track() {
        for (layout, x, y, heading) in [
            (Layout::Flyover, 6.2, 24.5, -PI / 2.0),
            (Layout::Flyover, 4.2, 20.0, -PI / 2.0),
            (Layout::Dirt, 33.0, 25.5, 3.5),
        ] {
            let track = layout.track().unwrap();
            // Mit Nitro geht es weiter hinaus; das ist das Wagnis dabei.
            for speed in [12.0, 15.0, 17.5] {
                let start = fast(x, y, heading, speed);
                let mut air = 0;
                let mut body = start;
                loop {
                    body = step(body, Input::default(), on(layout, CarClass::Jet));
                    let flies = body.is_flying(layout);
                    air += u32::from(flies);
                    if air > 0 && !flies {
                        break;
                    }
                    assert!(air < 60 && body.position.distance(start.position) < 25.0, "{body:?}");
                }
                let beside = track.distance(body.position) - track.width / 2.0;
                assert!(beside < 1.0 && !body.is_tipped(), "{layout:?} {speed}: {body:?}");
            }
        }
    }

    #[test]
    fn the_offroader_hardly_minds_the_rough_and_the_bus_tips_first() {
        let share = |class: CarClass| {
            let start = Body::resting(Position { x: 20.0, y: 14.0 }, 0.0);
            let there = Layout::Dirt.track().unwrap();
            assert!(there.is_rough(start.position));
            drive_on(start, Input::new(1.0, 0.0), on(Layout::Dirt, class), 60).speed()
        };
        for class in CarClass::ALL.into_iter().filter(|&class| class != CarClass::Offroad) {
            assert!(share(CarClass::Offroad) > 1.1 * share(class), "{class:?}");
        }
        let tips = |class: CarClass, force| {
            let mut body = Body::resting(Position { x: 16.0, y: 10.0 }, 0.0).of(class);
            body.upset((0.0, 1.0), force);
            ride_on(body, course(class), 60).iter().any(Body::is_tipped)
        };
        assert!(tips(CarClass::Bus, 6.0) && !tips(CarClass::Medium, 6.0));
        assert!(tips(CarClass::Medium, 9.0) && !tips(CarClass::Roller, 9.0));
    }
}
