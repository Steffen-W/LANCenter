//! Körper der Autos samt Schäden.
//!
//! Ein Auto steht mit den Rädern auf y = 0 und blickt nach +z; seine linke Seite ist +x.
//! Seine Form wird nur neu gebaut, wenn sich an den Beulen etwas ändert.

use std::f32::consts::{FRAC_PI_2, TAU};

use lancenter_derby::{
    Body as Motion, CarClass, CarState, Dents, FULL_HEALTH, Layout, PlayerId, Position, Side,
};
use macroquad::prelude::*;

use super::{
    layout,
    render::{Model, STEEL, Shot, draw_marker},
};
use crate::scene::{
    Body, Burst, Noise, Paint, Ring, Shape, Spring, Stage, View, approach, grain,
    palette::{self, COAL, DUST, EMBER, FLAME, FLAME_CORE, IVORY, SHADOW, TEXT},
    pose,
};
use crate::ui::SURFACE;

/// So viele Stufen hat die Verformung einer Seite.
const DENT_LEVELS: u8 = 8;
/// Ab diesen Stufen hängt die Stoßstange schief, fehlt sie, steht die Haube offen, fehlt sie.
const LOOSE: u8 = 2;
const GONE: u8 = 4;
const AJAR: u8 = 5;
const BARE: u8 = 6;

/// So lange brennt ein frisches Wrack.
const BURN_SECONDS: f32 = 6.0;
/// So lange liegen abgefallene Teile herum.
const LITTER_SECONDS: f32 = 9.0;
const MAX_LITTER: usize = 14;
/// Größte Änderung des Tempos in einem Bild (Kacheln pro Sekunde), die noch vom Fahren kommt.
const JOLT: f32 = 1.6;

/// Anstrich eines Teils. Erst beim Zeichnen wird daraus eine Farbe, denn ein Wrack verkohlt.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Skin {
    Paint,
    /// Dieselbe Farbe dunkler, für Kanten und Anbauten.
    Trim,
    Stripe,
    Glass,
    Metal,
    Dark,
    Engine,
    /// Rundumleuchte und Zieltafel.
    Lit,
}

impl Skin {
    fn paint(self, seat: Color, char: f32) -> Paint {
        let (color, glow) = match self {
            Self::Paint => (seat, 0.0),
            Self::Trim => (palette::shade(seat, 0.6), 0.0),
            Self::Stripe => (palette::mix(IVORY, TEXT, 0.5), 0.0),
            Self::Glass => (Color::new(0.42, 0.56, 0.68, 1.0), 0.15),
            Self::Metal => (STEEL, 0.0),
            Self::Dark => (COAL, 0.0),
            Self::Engine => (palette::mix(EMBER, STEEL, 0.45), 0.0),
            Self::Lit => (palette::FLAME, 0.7),
        };
        // Etwas Farbe bleibt, damit man noch sieht, wessen Wrack da steht.
        Paint::glowing(
            palette::mix(color, palette::shade(COAL, 0.9), 0.78 * char),
            glow * (1.0 - char),
        )
    }
}

/// Querschnitt der Karosserie an einer Stelle der Länge: Stelle, halbe Breite, Unterkante
/// und Oberkante.
type Rib = (f32, f32, f32, f32);
/// Waagerechter Schnitt der Kabine: vorn, hinten, halbe Breite, Höhe.
type Deck = (f32, f32, f32, f32);

/// Höhe des Triebwerks beim Düsenrenner.
const JET_HEIGHT: f32 = 0.64;

/// Umriss einer Klasse. Die Maße passen zu [`CarClass::size`].
struct Design {
    /// Von vorn nach hinten. Über den Vorderrädern ist die Karosserie ausgeschnitten, damit
    /// man von oben und von hinten sieht, wohin sie zeigen.
    ribs: &'static [Rib],
    sill: Deck,
    roof: Deck,
    /// Halbmesser und Breite der Räder.
    wheel: (f32, f32),
    /// Vorderachse, vor der Mitte.
    axle: f32,
    /// Hinterachsen, hinter der Mitte.
    rears: &'static [f32],
    /// Seitlicher Abstand und Höhe der Scheinwerfer.
    lamps: (f32, f32),
    /// Bis hierher reicht die Haube; `None`, wo vorn keine zu öffnen ist.
    hood: Option<f32>,
}

const FLITZER: Design = Design {
    ribs: &[
        (0.87, 0.32, 0.18, 0.33),
        (0.79, 0.4, 0.15, 0.38),
        (0.74, 0.31, 0.14, 0.4),
        (0.37, 0.31, 0.14, 0.46),
        (0.31, 0.44, 0.14, 0.465),
        (0.0, 0.445, 0.14, 0.49),
        (-0.4, 0.445, 0.14, 0.51),
        (-0.72, 0.43, 0.15, 0.51),
        (-0.87, 0.38, 0.19, 0.46),
    ],
    sill: (0.46, -0.8, 0.385, 0.45),
    roof: (0.1, -0.62, 0.3, 0.83),
    wheel: (0.175, 0.14),
    axle: 0.55,
    rears: &[0.55],
    lamps: (0.25, 0.33),
    hood: Some(0.52),
};
const MUSCLE: Design = Design {
    ribs: &[
        (0.89, 0.42, 0.18, 0.41),
        (0.84, 0.45, 0.14, 0.44),
        (0.79, 0.31, 0.13, 0.455),
        (0.35, 0.31, 0.13, 0.48),
        (0.29, 0.465, 0.13, 0.48),
        (0.0, 0.46, 0.13, 0.49),
        (-0.4, 0.475, 0.13, 0.5),
        (-0.76, 0.48, 0.14, 0.5),
        (-0.89, 0.44, 0.2, 0.47),
    ],
    sill: (0.1, -0.78, 0.4, 0.46),
    roof: (-0.2, -0.5, 0.3, 0.71),
    wheel: (0.2, 0.17),
    axle: 0.57,
    rears: &[0.57],
    lamps: (0.31, 0.32),
    hood: Some(0.16),
};
const LIMOUSINE: Design = Design {
    ribs: &[
        (0.88, 0.45, 0.2, 0.57),
        (0.84, 0.48, 0.17, 0.61),
        (0.79, 0.32, 0.16, 0.615),
        (0.33, 0.32, 0.16, 0.63),
        (0.27, 0.49, 0.16, 0.63),
        (0.0, 0.49, 0.16, 0.64),
        (-0.4, 0.49, 0.16, 0.64),
        (-0.8, 0.48, 0.17, 0.63),
        (-0.89, 0.46, 0.2, 0.6),
    ],
    sill: (0.36, -0.62, 0.43, 0.6),
    roof: (0.2, -0.54, 0.38, 0.95),
    wheel: (0.21, 0.17),
    axle: 0.56,
    rears: &[0.56],
    lamps: (0.33, 0.43),
    hood: Some(0.42),
};
const JET: Design = Design {
    ribs: &[
        (0.88, 0.12, 0.17, 0.27),
        (0.7, 0.16, 0.14, 0.32),
        (0.35, 0.21, 0.13, 0.41),
        (0.12, 0.26, 0.13, 0.46),
        (-0.02, 0.41, 0.13, 0.46),
        (-0.26, 0.42, 0.13, 0.46),
        (-0.36, 0.28, 0.13, 0.47),
        (-0.7, 0.26, 0.15, 0.47),
        (-0.86, 0.22, 0.2, 0.44),
    ],
    sill: (0.24, -0.14, 0.18, 0.45),
    roof: (0.08, -0.08, 0.12, 0.64),
    wheel: (0.19, 0.18),
    axle: 0.56,
    rears: &[0.56],
    lamps: (0.18, 0.33),
    hood: None,
};

/// Zugmaschine auf dem Rahmen, der bis unter den Auflieger reicht.
const TRUCK: Design = Design {
    ribs: &[
        (1.29, 0.51, 0.2, 0.42),
        (1.18, 0.54, 0.16, 0.46),
        (1.13, 0.34, 0.16, 0.47),
        (0.54, 0.34, 0.16, 0.47),
        (0.5, 0.52, 0.16, 0.47),
        (0.42, 0.5, 0.17, 0.46),
        (0.4, 0.27, 0.2, 0.36),
        (-1.29, 0.27, 0.2, 0.36),
    ],
    sill: (1.26, 0.58, 0.52, 0.45),
    roof: (1.16, 0.6, 0.48, 1.04),
    wheel: (0.21, 0.18),
    axle: 0.84,
    rears: &[-0.2, 0.72, 1.12],
    lamps: (0.38, 0.32),
    hood: None,
};
const BUS: Design = Design {
    ribs: &[
        (1.24, 0.49, 0.2, 0.42),
        (1.14, 0.53, 0.15, 0.45),
        (1.08, 0.33, 0.14, 0.45),
        (0.54, 0.33, 0.14, 0.45),
        (0.49, 0.53, 0.14, 0.45),
        (-1.14, 0.53, 0.15, 0.45),
        (-1.24, 0.5, 0.2, 0.43),
    ],
    sill: (1.22, -1.22, 0.52, 0.42),
    roof: (1.17, -1.19, 0.48, 1.1),
    wheel: (0.2, 0.16),
    axle: 0.81,
    rears: &[0.8],
    lamps: (0.36, 0.31),
    hood: None,
};
const OFFROADER: Design = Design {
    ribs: &[
        (0.88, 0.42, 0.32, 0.6),
        (0.85, 0.32, 0.28, 0.63),
        (0.32, 0.32, 0.27, 0.65),
        (0.27, 0.48, 0.27, 0.65),
        (-0.24, 0.48, 0.27, 0.65),
        (-0.29, 0.34, 0.27, 0.65),
        (-0.84, 0.34, 0.28, 0.65),
        (-0.88, 0.45, 0.32, 0.63),
    ],
    sill: (0.24, -0.84, 0.43, 0.62),
    roof: (0.08, -0.8, 0.39, 1.02),
    wheel: (0.26, 0.19),
    axle: 0.58,
    rears: &[0.57],
    lamps: (0.29, 0.49),
    hood: Some(0.3),
};
/// Rahmen hinter der Walze; ihre Gabel lenkt mit und gehört nicht dazu.
const ROLLER: Design = Design {
    ribs: &[
        (0.3, 0.34, 0.3, 0.68),
        (0.24, 0.44, 0.28, 0.72),
        (-0.24, 0.44, 0.27, 0.72),
        (-0.3, 0.32, 0.27, 0.72),
        (-0.96, 0.32, 0.28, 0.68),
        (-1.04, 0.3, 0.34, 0.6),
    ],
    sill: (0.16, -0.5, 0.36, 0.7),
    roof: (0.1, -0.46, 0.33, 1.14),
    wheel: (0.33, 0.24),
    axle: DRUM_AXLE,
    rears: &[0.7],
    lamps: (0.24, 0.62),
    hood: None,
};
/// Die Walze: Stelle vor der Mitte, Halbmesser und Breite.
const DRUM_AXLE: f32 = 0.73;
const DRUM: (f32, f32) = (0.36, 1.08);
/// Drehpunkt des Aufliegers vor der Mitte, und so weit schwenkt er höchstens aus.
const HINGE: f32 = 0.3;
const MAX_SWING: f32 = 0.15;

fn design(class: CarClass) -> &'static Design {
    match class {
        CarClass::Light => &FLITZER,
        CarClass::Medium => &MUSCLE,
        CarClass::Heavy => &LIMOUSINE,
        CarClass::Jet => &JET,
        CarClass::Truck => &TRUCK,
        CarClass::Bus => &BUS,
        CarClass::Offroad => &OFFROADER,
        CarClass::Roller => &ROLLER,
    }
}

/// Stelle der vorderen Kante und der linken Seite.
fn halves(class: CarClass) -> (f32, f32) {
    let (length, width) = class.size();
    (length / 2.0, width / 2.0)
}

/// Um so viel sitzt die Karosserie höher als bei einem gewöhnlichen Auto.
fn lift(ribs: &[Rib]) -> f32 {
    (ribs.iter().fold(f32::MAX, |lowest, rib| lowest.min(rib.2)) - 0.17).max(0.0)
}

/// Vom Boden bis zum Dach, soweit es nicht nachgibt, wenn das Auto darauf liegt.
fn tallness(class: CarClass) -> f32 {
    match class {
        CarClass::Light | CarClass::Medium | CarClass::Heavy | CarClass::Jet => 0.66,
        CarClass::Offroad => 0.85,
        CarClass::Truck | CarClass::Bus | CarClass::Roller => 0.98,
    }
}

/// Beulen je Seite als Stufen von 0 bis [`DENT_LEVELS`] - 1.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
struct Damage {
    front: u8,
    back: u8,
    left: u8,
    right: u8,
}

impl Damage {
    fn of(dents: Dents) -> Self {
        let level = |side| dents.on(side) / (u8::MAX / DENT_LEVELS + 1);
        Self {
            front: level(Side::Front),
            back: level(Side::Back),
            left: level(Side::Left),
            right: level(Side::Right),
        }
    }

    /// Drückt eine Ecke ein: vorn und hinten staucht sich das Blech, an den Seiten gibt es
    /// nach. Ecken an derselben Stelle bewegen sich gleich, sonst risse die Hülle auf.
    ///
    /// `stretch` sagt, wie viel länger als ein gewöhnliches das Auto ist.
    fn bend(self, place: Vec3, normal: Vec3, stretch: f32) -> (Vec3, Vec3) {
        let along = place.z / stretch;
        let share = |level: u8| f32::from(level) / f32::from(DENT_LEVELS - 1);
        let reach = |distance: f32, from: f32, to: f32| {
            let part = ((distance - from) / (to - from)).clamp(0.0, 1.0);
            part * part
        };
        let front = share(self.front) * reach(along, 0.05, 0.9);
        let back = share(self.back) * reach(-along, 0.15, 0.9);
        // Die Mitte der Türen gibt am meisten nach, über dem Dach nichts mehr.
        let middle = (1.0 - 0.7 * along * along) * (1.2 - place.y).clamp(0.0, 1.0);
        let left = share(self.left) * reach(place.x, 0.1, 0.45) * middle;
        let right = share(self.right) * reach(-place.x, 0.1, 0.45) * middle;
        let key = [place.x, place.y, place.z].into_iter().fold(0, |key: usize, value| {
            key.wrapping_mul(257) ^ (value * 64.0).round() as i32 as usize
        });
        let lump = |salt| grain(key, salt) - 0.5;
        let crushed = front.max(back).max(left).max(right);
        let moved = vec3(
            place.x * (1.0 - 0.1 * (front + back)) - (left - right) * (0.13 + 0.12 * lump(1)),
            place.y * (1.0 + 0.16 * (front + back) * lump(2))
                + 0.05 * front * reach(place.y, 0.3, 0.5),
            place.z - (front - back) * (0.17 + 0.16 * lump(3)),
        );
        let bumpy = vec3(lump(4), lump(5), lump(6)) * 0.8 * crushed;
        (moved, normal + bumpy)
    }
}

/// Räder und Felgen um die x-Achse.
struct Wheels {
    tyre: Shape,
    rim: Shape,
    spokes: Shape,
    /// Walze mit Halbmesser und Breite 1 und ihre Schweißnähte.
    drum: Shape,
    seams: Shape,
}

pub(super) struct Fleet {
    rides: Vec<Ride>,
    litter: Vec<Litter>,
    wheels: Wheels,
    /// Schmaler Ring mit Halbmesser 1.
    ring: Shape,
    noise: Noise,
    /// Autos der Vorschau, sobald sie das erste Mal gezeigt wird.
    showroom: Vec<Ride>,
}

/// Ein Auto der Vorschau über den Knöpfen der Fahrzeugwahl.
pub(super) struct Exhibit {
    pub class: CarClass,
    /// Mitte auf der virtuellen Fläche.
    pub at: Vec2,
    /// So viele Punkte misst eine Kachel.
    pub scale: f32,
}

/// Blick auf die Vorschau. Weit über dem Boden, damit dessen Schattierung nicht greift.
const SHOWROOM: View = View {
    target: Vec3::new(0.0, 100.0, 0.0),
    distance: 30.0,
    pitch: 0.42,
    yaw: 0.0,
    fov: 0.42,
    fade: (1000.0, 1001.0),
    shift: Vec2::ZERO,
};

impl Default for Fleet {
    fn default() -> Self {
        let sideways = Mat4::from_rotation_z(FRAC_PI_2);
        let outline = [(0.55, 0.5), (0.9, 0.5), (1.0, 0.3), (1.0, -0.3), (0.9, -0.5), (0.55, -0.5)];
        let mut tyre = Shape::default();
        tyre.append(&Shape::turned(&outline.map(|(x, y)| vec2(x, y)), 14), sideways);
        let mut rim = Shape::default();
        rim.append(&Shape::cylinder(0.62, 0.9, 0.1, 10), sideways);
        let mut spokes = Shape::block(vec3(1.02, 1.0, 0.24), 0.0);
        spokes.append(&Shape::block(vec3(1.02, 0.24, 1.0), 0.0), Mat4::IDENTITY);
        let mut drum = Shape::default();
        drum.append(&Shape::cylinder(1.0, 1.0, 0.02, 32), sideways);
        let mut seams = Shape::default();
        for turn in [0.0, 1.0, 2.0] {
            let turn = Mat4::from_rotation_x(turn * TAU / 6.0);
            seams.append(&Shape::block(vec3(0.98, 2.03, 0.1), 0.0), turn);
            seams.append(&Shape::block(vec3(1.03, 1.3, 0.16), 0.0), turn);
        }
        let up = vec2(0.0, 1.0);
        Self {
            rides: Vec::new(),
            litter: Vec::new(),
            wheels: Wheels { tyre, rim, spokes, drum, seams },
            ring: Shape::lathe(&[Ring::new(0.92, 0.0, up), Ring::new(1.0, 0.0, up)], 32),
            noise: Noise::default(),
            showroom: Vec::new(),
        }
    }
}

impl Fleet {
    /// Zeichnet langsam drehende Autos in der Farbe von `seat` über die Oberfläche, als eigene
    /// Szene nach der des Spiels.
    pub(super) fn exhibit(
        &mut self,
        stage: &mut Stage,
        exhibits: &[Exhibit],
        seat: PlayerId,
        time: f64,
    ) {
        /// Anteil des Abstands zur Kamera, in dem die Autos stehen: kurz hinter der vorderen
        /// Grenze und damit vor allem, was die mitfahrende Kamera zeigt.
        const NEAR: f32 = 0.206;
        const TURN_SECONDS: f64 = 9.0;
        if self.showroom.first().is_none_or(|ride| ride.seat != seat.0) {
            let rest = Position { x: 0.0, y: 0.0 };
            let motion = Motion::resting(rest, 0.0);
            let fresh = |class| Ride::fresh(seat.0, class, Damage::default(), motion);
            self.showroom = CarClass::ALL.map(fresh).into();
        }
        stage.begin(&SHOWROOM);
        let (sin, cos) = SHOWROOM.pitch.sin_cos();
        let towards_eye = vec3(0.0, sin, cos);
        let depth = SHOWROOM.distance * NEAR;
        let plane = SHOWROOM.target + towards_eye * (SHOWROOM.distance - depth);
        // So viele Bildpunkte misst dort eine Einheit der Welt.
        let unit = SURFACE.y / (2.0 * depth * (SHOWROOM.fov / 2.0).tan());
        let turned = ((time / TURN_SECONDS).fract() as f32) * TAU;
        for (index, exhibit) in exhibits.iter().enumerate() {
            let Some(ride) = self.showroom.iter().find(|ride| ride.class == exhibit.class) else {
                continue;
            };
            let Some(middle) = stage.pick_plane(exhibit.at, plane, towards_eye) else { continue };
            // Versetzt, damit sich nie alle zugleich breit machen.
            let turn = Quat::from_rotation_y(turned + index as f32 * FRAC_PI_2);
            let size = Vec3::splat(exhibit.scale / unit);
            let frame = Mat4::from_scale_rotation_translation(size, turn, middle)
                * Mat4::from_translation(Vec3::NEG_Y * 0.42);
            ride.draw_body(stage, frame);
            ride.draw_wheels(stage, frame, frame, &self.wheels);
            ride.draw_lamps(stage, frame);
        }
        stage.end();
    }

    pub(super) fn draw(&mut self, stage: &mut Stage, shot: &Shot) {
        let seconds = shot.seconds.clamp(0.0, 0.05);
        self.rides.retain(|ride| shot.cars.iter().any(|car| car.present && car.id.0 == ride.seat));
        self.litter.iter_mut().for_each(|part| part.advance(seconds));
        self.litter.retain(|part| part.age < LITTER_SECONDS);
        for car in shot.cars.iter().filter(|car| car.present) {
            let index = self.rides.iter().position(|ride| ride.seat == car.id.0);
            let index = index.unwrap_or_else(|| {
                self.rides.push(Ride::new(car));
                self.rides.len() - 1
            });
            let Some(ride) = self.rides.get_mut(index) else { continue };
            for part in ride.update(car, seconds, &mut self.noise) {
                if self.litter.len() >= MAX_LITTER {
                    self.litter.remove(0);
                }
                self.litter.push(part);
            }
            if shot.me == Some(car.id) && car.drives() && shot.overview {
                let ring = ride.stand() * {
                    let (length, width) = car.class.size();
                    Mat4::from_scale(vec3(0.95 * width, 1.0, 0.71 * length))
                };
                draw_marker(stage, &self.ring, ring, ride.color, shot.time);
            }
            ride.draw(stage, car, &self.wheels, shot);
            ride.smoulder(stage, car, seconds);
        }
        for part in &self.litter {
            part.draw(stage);
        }
    }
}

/// Was die Darstellung von einem Auto behält.
struct Ride {
    seat: u8,
    color: Color,
    class: CarClass,
    damage: Damage,
    model: Model<Skin>,
    trailer: Option<Model<Skin>>,
    /// So weit schwenkt der Auflieger gerade aus, im Bogenmaß.
    swing: f32,
    motion: Motion,
    /// Umdrehung der Räder im Bogenmaß.
    rolled: f32,
    /// Geglättete Beschleunigung nach vorn und nach rechts.
    push: Vec2,
    /// Neigung der Karosserie: Bug nach oben, linke Seite nach unten, Höhe.
    pitch: Spring,
    roll: Spring,
    heave: Spring,
    /// Wie verkohlt, von 0 bis 1.
    char: f32,
    wrecked_for: f32,
    /// Stärke der Nitroflamme.
    boost: f32,
    /// Angefangener Anteil der nächsten Rauchwolke und der nächsten Flamme.
    smoke: f32,
    fire: f32,
}

impl Ride {
    fn new(car: &CarState) -> Self {
        let fresh = Self::fresh(car.id.0, car.class, Damage::of(car.dents), car.body);
        if car.health > 0 {
            return fresh;
        }
        Self { char: 1.0, wrecked_for: BURN_SECONDS, ..fresh }
    }

    fn fresh(seat: u8, class: CarClass, damage: Damage, motion: Motion) -> Self {
        Self {
            seat,
            color: palette::seat(usize::from(seat)),
            class,
            damage,
            model: build(class, damage),
            trailer: build_trailer(class, damage),
            swing: 0.0,
            motion,
            rolled: 0.0,
            push: Vec2::ZERO,
            pitch: Spring::default(),
            roll: Spring::default(),
            heave: Spring::default(),
            char: 0.0,
            wrecked_for: 0.0,
            boost: 0.0,
            smoke: 0.0,
            fire: 0.0,
        }
    }

    /// Übernimmt den neuen Stand und liefert, was dabei abgefallen ist.
    fn update(&mut self, car: &CarState, seconds: f32, noise: &mut Noise) -> Vec<Litter> {
        const LEAP: f32 = 3.0;
        let revived = car.health > 0 && self.char > 0.0;
        if car.body.position.distance(self.motion.position) > LEAP || revived {
            // Neuer Start statt einer Fahrt.
            *self = Self::new(car);
            return Vec::new();
        }
        let mut lost = Vec::new();
        let damage = Damage::of(car.dents);
        if (car.class, damage) != (self.class, self.damage) {
            let falls = |before: u8, after: u8, limit| before < limit && after >= limit;
            let mut drop = |place: Vec3, size: Vec3, color| {
                let place = self.stand().transform_point3(place);
                let speed = layout::along(car.body.velocity);
                lost.push(Litter {
                    ground: car.body.height,
                    ..Litter::new(place, size, color, speed, noise)
                });
            };
            let (end, half) = halves(car.class);
            let bar = vec3(1.72 * half, 0.11, 0.09);
            let bar_color = if car.class == CarClass::Heavy { STEEL } else { COAL };
            if falls(self.damage.front, damage.front, GONE) {
                drop(vec3(0.0, 0.3, end), bar, bar_color);
            }
            if falls(self.damage.back, damage.back, GONE) {
                drop(vec3(0.0, 0.3, -end), bar, bar_color);
            }
            if falls(self.damage.front, damage.front, BARE) {
                let width = if car.class == CarClass::Jet { 0.3 } else { 0.74 };
                drop(vec3(0.0, 0.7, end - 0.45), vec3(width, 0.04, 0.6), self.color);
            }
            (self.class, self.damage) = (car.class, damage);
            self.model = build(car.class, damage);
            self.trailer = build_trailer(car.class, damage);
        }
        self.swing(car.body, seconds);
        let wrecked = car.health == 0;
        self.wrecked_for = if wrecked { self.wrecked_for + seconds } else { 0.0 };
        self.char = if wrecked { approach(self.char, 1.0, 2.5, seconds).max(0.01) } else { 0.0 };
        let boosting = f32::from(car.boosting && car.drives());
        self.boost = approach(self.boost, boosting, 14.0, seconds);
        lost
    }

    /// Lässt Räder rollen und die Karosserie auf Beschleunigung und Stöße antworten.
    fn swing(&mut self, motion: Motion, seconds: f32) {
        let before = std::mem::replace(&mut self.motion, motion);
        if seconds <= 0.0 {
            return;
        }
        let change = (motion.velocity.0 - before.velocity.0, motion.velocity.1 - before.velocity.1);
        let (x, y) = motion.forward();
        let change = vec2(change.0 * x + change.1 * y, change.1 * x - change.0 * y);
        let jolt = change.length();
        if jolt > JOLT {
            // Ein Treffer: Die Karosserie springt und wippt nach.
            let kick = change.clamp_length_max(10.0);
            self.pitch.velocity += 0.16 * kick.x;
            self.roll.velocity += 0.2 * kick.y;
            self.heave.velocity += 0.13 * kick.length();
        } else {
            let share = 1.0 - (-10.0 * seconds).exp();
            self.push += ((change / seconds).clamp_length_max(40.0) - self.push) * share;
        }
        self.pitch.update((0.007 * self.push.x).clamp(-0.1, 0.1), 130.0, 9.0, seconds);
        self.roll.update((0.006 * self.push.y).clamp(-0.12, 0.12), 130.0, 9.0, seconds);
        self.heave.update(0.0, 220.0, 10.0, seconds);
        // Beim Aufkommen gehen die Federn in die Knie.
        let caught = motion.climb - before.climb;
        if before.climb < -1.5 && caught > 1.5 {
            self.heave.velocity -= (0.16 * caught).min(1.6);
        }
        let swing = (0.1 * motion.spin).clamp(-MAX_SWING, MAX_SWING);
        self.swing = approach(self.swing, swing, 5.0, seconds);
        let speed = motion.forward_speed();
        let (radius, _) = design(self.class).wheel;
        self.rolled = (self.rolled + speed * seconds / radius).rem_euclid(TAU);
    }

    /// Lage der Räder, ohne Federung: am Hang geneigt, in der Luft oder auf dem Dach.
    fn stand(&self) -> Mat4 {
        let Motion { heading, pitch, roll, .. } = self.motion;
        Mat4::from_translation(layout::place(&self.motion) + Vec3::Y * raised(self.class, roll))
            * Mat4::from_rotation_y(layout::turn(heading))
            * Mat4::from_rotation_x(-pitch)
            * Mat4::from_rotation_z(roll)
    }

    /// Schatten auf dem Boden darunter; je höher das Auto fliegt, desto blasser.
    fn draw_shadow(&self, stage: &mut Stage, layout: Layout) {
        let motion = &self.motion;
        let (x, y) = motion.forward();
        let floor = layout.floor(motion.position, motion.height);
        let (length, width) = self.class.size();
        let strength = 0.3 / (1.0 + 0.9 * (motion.height - floor.height).max(0.0));
        if is_bridge(layout, motion.position, floor.height) {
            let normal = (Vec3::Y - layout::along(floor.slope)).normalize();
            let turn = Quat::from_rotation_arc(Vec3::Y, normal)
                * Quat::from_rotation_y(layout::turn(motion.heading));
            let axes = [turn * Vec3::Z * 0.66 * length, turn * Vec3::X * 0.85 * width];
            let place = layout::ground(motion.position) + Vec3::Y * (floor.height + 0.05);
            stage.shadow_on_body(place, axes, 1.5 * strength);
            return;
        }
        for along in [-0.316, 0.0, 0.316].map(|share| share * length) {
            let Position { x: at_x, y: at_y } = motion.position;
            let at = Position { x: at_x + x * along, y: at_y + y * along };
            let place = layout::floor(layout, at, motion.height) + Vec3::Y * 0.02;
            stage.shadow(place, vec2(0.72, 0.72) * width.max(0.38 * length), strength);
        }
    }

    /// Lage der gefederten Karosserie.
    fn chassis(&self) -> Mat4 {
        let sunk = 0.07 * self.char;
        let slant = 0.09 * self.char;
        let (pitch, roll) = (self.pitch.value.clamp(-0.3, 0.3), self.roll.value.clamp(-0.35, 0.35));
        self.stand()
            * Mat4::from_translation(Vec3::Y * (self.heave.value.clamp(-0.09, 0.4) - sunk))
            * Mat4::from_rotation_x(-pitch + 0.5 * slant)
            * Mat4::from_rotation_z(-roll + slant)
    }

    fn draw(&self, stage: &mut Stage, car: &CarState, wheels: &Wheels, shot: &Shot) {
        let time = shot.time as f32;
        let (stand, chassis) = (self.stand(), self.chassis());
        self.draw_shadow(stage, shot.state.layout);
        self.draw_body(stage, chassis);
        self.draw_wheels(stage, stand, chassis, wheels);
        if car.drives() {
            self.draw_lamps(stage, chassis);
        }
        if self.class == CarClass::Jet && car.drives() {
            // Im Stand ist das Triebwerk aus, mit dem Tempo wächst die Flamme, mit Nitro noch mehr.
            let pace = (self.motion.speed() / 14.0).min(1.0);
            let jet = vec3(0.0, JET_HEIGHT, -0.93);
            let long = 0.55 * pace + 0.55 * self.boost;
            if long > 0.04 {
                draw_flame(stage, chassis, jet, (0.2 * (long / 0.25).min(1.0), long), time);
            }
        } else if self.boost > 0.05 {
            for side in [-1.0, 1.0] {
                let pipe = vec3(0.2 * side, 0.2, -halves(self.class).0);
                draw_flame(stage, chassis, pipe, (0.17, 0.62 * self.boost), time);
            }
        }
        if self.wrecked_for > 0.0 && self.wrecked_for < BURN_SECONDS {
            let rest = 1.0 - self.wrecked_for / BURN_SECONDS;
            let glow = rest * (0.22 + 0.05 * (time * 23.0).sin());
            let place = chassis.transform_point3(vec3(0.0, 0.7, 0.4));
            stage.halo(place, 0.75, FLAME, glow);
        }
    }

    fn draw_body(&self, stage: &mut Stage, chassis: Mat4) {
        self.model.draw(stage, chassis, |skin| skin.paint(self.color, self.char));
        if let Some(trailer) = &self.trailer {
            trailer.draw(stage, chassis * self.hitch(), |skin| skin.paint(self.color, self.char));
        }
    }

    /// Lage des Aufliegers gegenüber der Zugmaschine; sonst ohne Wirkung.
    fn hitch(&self) -> Mat4 {
        if self.trailer.is_none() {
            return Mat4::IDENTITY;
        }
        Mat4::from_translation(Vec3::Z * HINGE)
            * Mat4::from_rotation_y(self.swing)
            * Mat4::from_translation(Vec3::NEG_Z * HINGE)
    }

    /// Die Walze samt ihrer Gabel. Beide schwenken zum Lenken.
    fn draw_drum(&self, stage: &mut Stage, base: Mat4, wheels: &Wheels) {
        let (radius, width) = DRUM;
        let paint = |skin: Skin| skin.paint(self.color, self.char);
        let fork = base
            * Mat4::from_translation(vec3(0.0, radius, DRUM_AXLE))
            * Mat4::from_rotation_y(-0.6 * self.motion.steer);
        let turned = if self.char > 0.0 { 0.0 } else { self.rolled };
        let drum =
            fork * Mat4::from_rotation_x(turned) * Mat4::from_scale(vec3(width, radius, radius));
        stage.shape(&wheels.drum, drum, paint(Skin::Metal));
        stage.shape(&wheels.seams, drum, paint(Skin::Dark));
        let mut beam = |place: Vec3, size: Vec3| {
            stage.body(Body::Cube, fork * pose(place, size), paint(Skin::Paint));
        };
        for side in [-1.0, 1.0] {
            beam(vec3(side * 0.575, 0.12, 0.0), vec3(0.05, 0.5, 0.14));
        }
        beam(vec3(0.0, 0.4, 0.0), vec3(1.2, 0.08, 0.2));
    }

    fn draw_wheels(&self, stage: &mut Stage, stand: Mat4, chassis: Mat4, wheels: &Wheels) {
        let design = design(self.class);
        let (radius, width) = design.wheel;
        let paint = |color| Paint::solid(palette::mix(color, COAL, 0.8 * self.char));
        let (_, half) = halves(self.class);
        // Beim Springen heben die Räder etwas mit ab.
        let lift = Mat4::from_translation(Vec3::Y * 0.5 * self.heave.value.clamp(0.0, 0.4));
        let base = if self.char > 0.0 { chassis } else { stand * lift };
        let front = (self.class != CarClass::Roller).then_some((1.0, design.axle));
        if front.is_none() {
            self.draw_drum(stage, base, wheels);
        }
        let axles = front.into_iter().chain(design.rears.iter().map(|&rear| (-1.0, -rear)));
        let places = axles.flat_map(|(end, along)| [1.0, -1.0].map(|side| (side, end, along)));
        for (side, end, along) in places {
            let level = if end > 0.0 { self.damage.front } else { self.damage.back };
            // Ein Wrack verliert das linke Vorderrad.
            if self.char > 0.0 && side > 0.0 && end > 0.0 {
                continue;
            }
            // Eine verbogene Achse stellt das rechte Vorderrad schräg.
            let bent = level >= BARE && side < 0.0;
            let steer =
                if end > 0.0 { -self.motion.steer } else { 0.0 } + if bent { 0.22 } else { 0.0 };
            let camber = if bent { -0.2 } else { 0.0 };
            // Verkürzt sich das Auto, rücken die Räder mit.
            let crushed = 0.1 * f32::from(level) / f32::from(DENT_LEVELS - 1);
            let place = vec3(
                side * (half - width / 2.0),
                radius,
                along - end * if self.char > 0.0 { 0.0 } else { crushed },
            );
            // Die hintersten Achsen gehören zum Auflieger.
            let base = if along < 0.0 { base * self.hitch() } else { base };
            let wheel = base
                * Mat4::from_translation(place)
                * Mat4::from_rotation_y(steer)
                * Mat4::from_rotation_z(camber)
                * Mat4::from_rotation_x(self.rolled)
                * Mat4::from_scale(vec3(width, radius, radius));
            stage.shape(&wheels.tyre, wheel, paint(palette::shade(COAL, 1.25)));
            stage.shape(&wheels.rim, wheel, paint(palette::shade(STEEL, 0.55)));
            let spokes = wheel * Mat4::from_scale(vec3(0.95, 0.56, 0.56));
            stage.shape(&wheels.spokes, spokes, paint(STEEL));
        }
    }

    fn draw_lamps(&self, stage: &mut Stage, chassis: Mat4) {
        let design = design(self.class);
        let (across, height) = design.lamps;
        let (nose, _) = halves(self.class);
        let stretch = nose / halves(CarClass::Medium).0;
        let mut lamp = |place: Vec3, size: Vec3, color: Color, glow: f32, halo: f32| {
            let (place, _) = self.damage.bend(place, Vec3::Z, stretch);
            let paint = Paint::glowing(color, glow);
            // Beim Flitzer rund, sonst eckig.
            let shape = if self.class == CarClass::Light { Body::Sphere } else { Body::Cube };
            stage.body(shape, chassis * pose(place, size), paint);
            if halo > 0.0 {
                // In der Vorschau ist alles kleiner.
                let reach = 0.36 * chassis.x_axis.length();
                stage.halo(chassis.transform_point3(place), reach, color, halo);
            }
        };
        let braking = self.push.x < -7.0 && self.motion.forward_speed() > 0.5;
        for side in [1.0, -1.0] {
            // Erst zerbricht die rechte Seite, dann die linke.
            let limit = if side < 0.0 { LOOSE + 1 } else { AJAR };
            if self.damage.front < limit {
                let place = vec3(side * across, height, lamp_place(self.class));
                let size = if self.class == CarClass::Light {
                    vec3(0.19, 0.19, 0.12)
                } else {
                    vec3(0.17, 0.1, 0.08)
                };
                lamp(place, size, FLAME_CORE, 0.95, 0.18);
            }
            if self.damage.back < limit {
                let place = vec3(side * across.max(0.3), height + 0.05, 0.065 - nose);
                let color = if braking { palette::mix(EMBER, WHITE, 0.25) } else { EMBER };
                let halo = if braking { 0.7 } else { 0.0 };
                lamp(place, vec3(0.16, 0.09, 0.07), color, if braking { 1.0 } else { 0.4 }, halo);
            }
        }
    }

    /// Je schlechter der Zustand, desto dunkler der Rauch; zuletzt brennt es unter der Haube.
    fn smoulder(&mut self, stage: &mut Stage, car: &CarState, seconds: f32) {
        let hood = self.chassis().transform_point3(vec3(
            0.0,
            0.55,
            halves(self.class).0 - 0.45 - 0.3 * self.char,
        ));
        let trail = layout::along(car.body.velocity) * 0.02;
        let (smoke, tone, fire) = if car.health == 0 {
            let burning = self.wrecked_for < BURN_SECONDS;
            (if burning { 9.0 } else { 3.0 }, 0.95, if burning { 16.0 } else { 0.0 })
        } else {
            exhaust(car.condition())
        };
        self.smoke += smoke * seconds;
        while self.smoke >= 1.0 {
            self.smoke -= 1.0;
            let color = palette::mix(DUST, SHADOW, tone);
            let puff = Burst { count: 1, speed: 0.35, lift: 1.7, life: 1.5, ..Burst::dust(hood) };
            stage.burst(&Burst { color, size: 0.4 + 0.25 * tone, ..puff });
        }
        self.fire += fire * seconds;
        while self.fire >= 1.0 {
            self.fire -= 1.0;
            let flame = Burst::flame(hood - trail);
            stage.burst(&Burst { count: 1, speed: 0.4, size: 0.5, spread: 0.25, ..flame });
        }
    }
}

/// So weit hebt sich die Mitte der Räder, damit ein umgekipptes Auto auf Blech liegt und nicht im
/// Boden steckt. Am Hang ist es der Boden, der sich mit neigt.
fn raised(class: CarClass, roll: f32) -> f32 {
    let (_, half) = halves(class);
    let (sin, cos) = roll.sin_cos();
    let lowest = [0.0, tallness(class)]
        .map(|height| height * cos - half * sin.abs())
        .into_iter()
        .fold(0.0, f32::min);
    -lowest * ((roll.abs() - 0.5) / 0.6).clamp(0.0, 1.0)
}

/// Ob dieser Boden die Fahrbahn einer Brücke ist. Alles andere Erhöhte gehört zum Untergrund.
fn is_bridge(layout: Layout, at: Position, height: f32) -> bool {
    height > 0.0
        && layout.track().is_some_and(|track| track.heights.iter().any(|&height| height > 0.0))
        && layout.floor(at, f32::MAX).height <= height
        && layout.earth(at).height <= 0.0
}

/// Flamme aus einem Rohr bei `end` nach hinten, mit Durchmesser und Länge.
fn draw_flame(stage: &mut Stage, chassis: Mat4, end: Vec3, (wide, long): (f32, f32), time: f32) {
    let length = long * (0.85 + 0.15 * (time * 61.0 + 5.0 * end.x).sin());
    let jet = chassis * Mat4::from_translation(end - Vec3::Z * length / 2.0);
    let flame = Mat4::from_scale(vec3(wide, wide, length));
    stage.body(Body::Sphere, jet * flame, Paint::glowing(FLAME, 1.0));
    let core = vec3(0.6 * wide, 0.6 * wide, 0.7 * length);
    let core = pose(vec3(0.0, 0.0, 0.14 * length), core);
    stage.body(Body::Sphere, jet * core, Paint::glowing(FLAME_CORE, 1.0));
    // Knapp über dem Boden, in den er sonst sichtbar schnitte.
    let glow = jet.transform_point3(Vec3::ZERO) + Vec3::Y * 0.2;
    stage.halo(glow, 0.42, FLAME, (long / 0.62).min(1.0) * 0.6);
}

/// Rauchwolken je Sekunde, wie dunkel sie sind, und Flammen je Sekunde.
fn exhaust(condition: f32) -> (f32, f32, f32) {
    // Prozent eines unbeschädigten Autos.
    match (condition * f32::from(FULL_HEALTH)) as u8 {
        0..=15 => (8.0, 0.95, 11.0),
        16..=30 => (7.0, 0.85, 0.0),
        31..=50 => (4.0, 0.35, 0.0),
        _ => (0.0, 0.0, 0.0),
    }
}

/// Teil, das von einem Auto abgefallen ist.
struct Litter {
    place: Vec3,
    /// Höhe, auf der es liegen bleibt.
    ground: f32,
    velocity: Vec3,
    size: Vec3,
    color: Color,
    axis: Vec3,
    turn: f32,
    spin: f32,
    age: f32,
}

impl Litter {
    fn new(place: Vec3, size: Vec3, color: Color, speed: Vec3, noise: &mut Noise) -> Self {
        let mut swing = |reach: f32| (noise.unit() - 0.5) * 2.0 * reach;
        let velocity = speed * 0.5 + vec3(swing(1.5), 3.5 + swing(0.8), swing(1.5));
        let axis = vec3(swing(0.3), 1.0, swing(0.3)).normalize();
        Self {
            place,
            ground: 0.0,
            velocity,
            size,
            color,
            axis,
            turn: swing(3.0),
            spin: 5.0 + swing(3.0),
            age: 0.0,
        }
    }

    fn advance(&mut self, seconds: f32) {
        self.age += seconds;
        self.velocity.y -= 14.0 * seconds;
        self.place += self.velocity * seconds;
        self.turn += self.spin * seconds;
        let rest = self.ground + self.size.y / 2.0 + 0.01;
        if self.place.y < rest {
            self.place.y = rest;
            self.velocity.y *= -0.3;
            let grip = (-6.0 * seconds).exp();
            self.velocity *= vec3(grip, 1.0, grip);
            self.spin *= grip;
            // Am Ende liegt es flach.
            self.axis = self.axis.lerp(Vec3::Y, 1.0 - grip).normalize_or(Vec3::Y);
        }
    }

    fn draw(&self, stage: &mut Stage) {
        let scale = ((LITTER_SECONDS - self.age) / 0.4).clamp(0.0, 1.0);
        let turn = Quat::from_axis_angle(self.axis, self.turn);
        let pose = Mat4::from_scale_rotation_translation(self.size * scale, turn, self.place);
        let ground = vec3(self.place.x, self.ground + 0.02, self.place.z);
        stage.shadow(ground, Vec2::splat(0.45 * scale), 0.25);
        stage.body(Body::Cube, pose, self.color);
    }
}

// ----- Bau der Karosserien -----

/// Baut ein Auto mit diesen Beulen.
fn build(class: CarClass, damage: Damage) -> Model<Skin> {
    let design = design(class);
    let mut model = Model::default();
    let stand = Mat4::IDENTITY;
    model.add(Skin::Paint, &hull(design.ribs), stand);
    add_belly(&mut model, design.ribs);
    add_cabin(&mut model, design, damage);
    let (radius, width) = design.wheel;
    let (nose, half) = halves(class);
    let lying = |at: Vec3| Mat4::from_rotation_translation(Quat::from_rotation_z(FRAC_PI_2), at);
    let axles = design.rears.iter().map(|&rear| -rear).chain(Some(design.axle));
    for along in axles.filter(|&along| class != CarClass::Roller || along < 0.0) {
        let place = vec3(0.0, radius, along);
        let axle = Shape::cylinder(0.05, 2.0 * (half - width) + 0.1, 0.01, 10);
        model.add(Skin::Dark, &axle, lying(place));
    }
    if matches!(class, CarClass::Light | CarClass::Medium | CarClass::Heavy | CarClass::Bus) {
        // Hinten verdeckt die Karosserie die Räder; ein dunkler Bogen je Seite hebt sie ab.
        for side in [-1.0, 1.0] {
            let place = vec3(side * (half - 0.035), radius + 0.03, -design.axle);
            model.add(Skin::Dark, &Shape::cylinder(radius + 0.03, 0.04, 0.01, 14), lying(place));
        }
    }
    match class {
        CarClass::Light => dress_flitzer(&mut model, damage),
        CarClass::Medium => dress_muscle(&mut model, damage),
        CarClass::Heavy => dress_limousine(&mut model),
        CarClass::Jet => dress_jet(&mut model, damage),
        CarClass::Truck => dress_truck(&mut model),
        CarClass::Bus => dress_bus(&mut model),
        CarClass::Offroad => dress_offroader(&mut model, damage),
        CarClass::Roller => dress_roller(&mut model),
    }
    add_front(&mut model, class, damage.front);
    add_back(&mut model, class, damage.back);
    let stretch = nose / halves(CarClass::Medium).0;
    model.bent(|place, normal| damage.bend(place, normal, stretch))
}

/// Der Auflieger des Sattelschleppers, für sich, weil er in Kurven ausschwenkt.
fn build_trailer(class: CarClass, damage: Damage) -> Option<Model<Skin>> {
    if class != CarClass::Truck {
        return None;
    }
    let mut model = Model::default();
    let at = Mat4::IDENTITY;
    let (front, back) = (0.5, -1.3);
    let middle = f32::midpoint(front, back);
    let length = front - back;
    // In Stücken, damit sich Beulen darin abzeichnen.
    let piece = length / 4.0;
    for index in 0..4_u8 {
        let z = front - piece * (f32::from(index) + 0.5);
        model.block(Skin::Paint, at, vec3(0.0, 0.83, z), vec3(1.08, 0.78, piece + 0.01));
        for side in [-1.0, 1.0] {
            let rib = vec3(side * 0.545, 0.83, z - piece / 2.0 + 0.03);
            model.block(Skin::Trim, at, rib, vec3(0.03, 0.74, 0.035));
            model.block(Skin::Stripe, at, vec3(side * 0.543, 0.86, z), vec3(0.02, 0.2, piece));
        }
        model.block(Skin::Stripe, at, vec3(0.0, 1.225, z), vec3(0.34, 0.012, piece));
    }
    for side in [-1.0, 1.0] {
        // Türen am Heck, die nach einem Treffer schief hängen.
        let hangs = if damage.back >= AJAR { 0.35 * side } else { 0.0 };
        let hinge = Mat4::from_rotation_translation(
            Quat::from_rotation_y(hangs),
            vec3(side * 0.51, 0.83, back - 0.01),
        );
        let door = vec3(-side * 0.25, 0.0, 0.0);
        model.block(Skin::Stripe, hinge, door, vec3(0.47, 0.68, 0.025));
        model.block(Skin::Metal, hinge, door * 1.5, vec3(0.025, 0.6, 0.05));
    }
    model.block(Skin::Dark, at, vec3(0.0, 0.42, middle), vec3(1.0, 0.06, length - 0.04));
    let stretch = halves(class).0 / halves(CarClass::Medium).0;
    Some(model.bent(|place, normal| damage.bend(place, normal, stretch)))
}

/// Stelle der Scheinwerfer vor der Mitte. Die Straßenwalze trägt sie hinter der Walze.
fn lamp_place(class: CarClass) -> f32 {
    if class == CarClass::Roller { 0.33 } else { halves(class).0 - 0.075 }
}

/// Oberkante der Karosserie an einer Stelle der Länge.
fn top(ribs: &[Rib], z: f32) -> f32 {
    let between = |pair: &[Rib]| {
        let &[(from, _, _, high), (to, _, _, low)] = pair else { return None };
        (to..=from).contains(&z).then_some(low + (high - low) * (z - to) / (from - to))
    };
    ribs.windows(2).find_map(between).unwrap_or(0.4)
}

/// Ecken einer Rippe mit ihren Normalen: links hoch, über die Mitte und rechts hinunter.
fn rib_corners(&(z, half, low, high): &Rib) -> [(Vec3, Vec3); 9] {
    let shoulder = high - 0.07;
    let side = |x: f32| {
        [
            (vec3(x * half * 0.96, low, z), Vec3::X * x),
            (vec3(x * half, f32::midpoint(low, shoulder), z), Vec3::X * x),
            (vec3(x * half * 0.985, shoulder, z), Vec3::X * x),
            (vec3(x * (half - 0.07), high, z), Vec3::Y),
        ]
    };
    let mut corners = [(vec3(0.0, high + 0.012, z), Vec3::Y); 9];
    for (corner, place) in corners.iter_mut().zip(side(1.0)) {
        *corner = place;
    }
    for (corner, place) in corners.iter_mut().rev().zip(side(-1.0)) {
        *corner = place;
    }
    corners
}

/// Karosserie ohne Kabine: Rippe an Rippe mit Blech dazwischen, unten offen, siehe
/// [`add_belly`].
fn hull(ribs: &[Rib]) -> Shape {
    let mut shape = Shape::default();
    let rings: Vec<_> = ribs
        .iter()
        .map(|rib| rib_corners(rib).map(|(place, normal)| shape.point(place, normal)))
        .collect();
    for (front, back) in rings.iter().zip(rings.iter().skip(1)) {
        for (ahead, behind) in front.windows(2).zip(back.windows(2)) {
            if let (&[from, to], &[beside, below]) = (ahead, behind) {
                shape.quad(from, to, below, beside);
            }
        }
    }
    for (rib, normal) in [(ribs.first(), Vec3::Z), (ribs.last(), Vec3::NEG_Z)] {
        let Some(rib) = rib else { continue };
        let cap = rib_corners(rib).map(|(place, _)| shape.point(place, normal));
        // Von der Unterkante zur Mitte oben, links und rechts gleichzeitig.
        let pairs: Vec<_> = cap.iter().zip(cap.iter().rev()).take(5).collect();
        for pair in pairs.windows(2) {
            if let &[(&left, &right), (&above, &beside)] = pair {
                shape.quad(left, right, beside, above);
            }
        }
    }
    shape
}

/// Unterboden mit Motor, Kardanwelle und Auspuff. Zu sehen, sobald ein Auto umkippt.
fn add_belly(model: &mut Model<Skin>, ribs: &[Rib]) {
    let mut pan = Shape::default();
    let edges: Vec<_> = ribs
        .iter()
        .map(|&(z, half, low, _)| {
            [-1.0, 1.0].map(|side| pan.point(vec3(side * half * 0.96, low, z), Vec3::NEG_Y))
        })
        .collect();
    for pair in edges.windows(2) {
        if let &[[left, right], [behind, beside]] = pair {
            pan.quad(left, right, beside, behind);
        }
    }
    model.add(Skin::Dark, &pan, Mat4::IDENTITY);
    let at = Mat4::from_translation(Vec3::Y * lift(ribs));
    model.block(Skin::Metal, at, vec3(0.0, 0.14, 0.42), vec3(0.3, 0.07, 0.34));
    model.block(Skin::Metal, at, vec3(0.0, 0.135, -0.1), vec3(0.07, 0.05, 0.72));
    model.block(Skin::Metal, at, vec3(0.2, 0.135, -0.24), vec3(0.06, 0.05, 0.9));
    model.block(Skin::Metal, at, vec3(0.2, 0.13, -0.3), vec3(0.17, 0.07, 0.3));
}

/// Vier Ecken einer Fläche, der Reihe nach herum.
type Pane = [Vec3; 4];

/// Kabine in Wagenfarbe mit Scheiben darauf.
fn add_cabin(model: &mut Model<Skin>, design: &Design, damage: Damage) {
    let deck = |(front, back, half, height): Deck| {
        [(half, front), (-half, front), (-half, back), (half, back)]
            .map(|(x, z)| vec3(x, height, z))
    };
    let (sill, roof) = (deck(design.sill), deck(design.roof));
    let middle = sill.into_iter().chain(roof).sum::<Vec3>() / 8.0;
    let mut shell = Shape::default();
    face(&mut shell, roof, middle);
    let below = sill.into_iter().zip(sill.into_iter().cycle().skip(1));
    let above = roof.into_iter().zip(roof.into_iter().cycle().skip(1));
    // Rundherum in der Reihenfolge der Ecken.
    let levels = [damage.front, damage.right, damage.back, damage.left];
    for (((left, right), (top_left, top_right)), level) in below.zip(above).zip(levels) {
        let pane = [left, right, top_right, top_left];
        face(&mut shell, pane, middle);
        let mut glass = Shape::default();
        face(&mut glass, inset(pane, 0.84, 0.008, middle), middle);
        let broken = level >= GONE;
        model.add(if broken { Skin::Dark } else { Skin::Glass }, &glass, Mat4::IDENTITY);
        if broken {
            model.add(
                Skin::Glass,
                &shards(inset(pane, 0.84, 0.016, middle), middle),
                Mat4::IDENTITY,
            );
        }
    }
    model.add(Skin::Paint, &shell, Mat4::IDENTITY);
    // Eine flache Platte bricht die Kante des Dachs.
    let (front, back, half, height) = design.roof;
    let plate = vec3(2.0 * half + 0.03, 0.035, front - back + 0.04);
    let center = vec3(0.0, height, f32::midpoint(front, back));
    model.block(Skin::Paint, Mat4::IDENTITY, center, plate);
}

/// Reste einer zerbrochenen Scheibe in zwei ihrer Ecken.
fn shards(pane: Pane, middle: Vec3) -> Shape {
    let normal = outward(pane, middle);
    let [low, beside, high, above] = pane;
    let mut shape = Shape::default();
    for (corner, along, up) in [
        (low, low.lerp(beside, 0.34), low.lerp(above, 0.6)),
        (high, high.lerp(above, 0.45), high.lerp(beside, 0.35)),
    ] {
        let [corner, along, up] = [corner, along, up].map(|place| shape.point(place, normal));
        shape.triangle(corner, along, up);
    }
    shape
}

fn face(shape: &mut Shape, pane: Pane, middle: Vec3) {
    let normal = outward(pane, middle);
    let [a, b, c, d] = pane.map(|corner| shape.point(corner, normal));
    shape.quad(a, b, c, d);
}

/// Normale einer Fläche, von `middle` weg.
fn outward([a, b, c, _]: Pane, middle: Vec3) -> Vec3 {
    let normal = (b - a).cross(c - a).normalize_or_zero();
    if normal.dot(a - middle) < 0.0 { -normal } else { normal }
}

/// Dieselbe Fläche, um ihre Mitte verkleinert und ein wenig vorgesetzt.
fn inset(pane: Pane, scale: f32, lift: f32, middle: Vec3) -> Pane {
    let center = pane.into_iter().sum::<Vec3>() / 4.0;
    let normal = outward(pane, middle);
    pane.map(|corner| center + (corner - center) * scale + normal * lift)
}

/// Streifen, der der Oberkante von `from` bis `to` folgt.
fn add_stripe(model: &mut Model<Skin>, ribs: &[Rib], x: f32, width: f32, [from, to]: [f32; 2]) {
    const PIECES: u8 = 5;
    let mut shape = Shape::default();
    let edge = |shape: &mut Shape, step: u8| {
        let z = from + (to - from) * f32::from(step) / f32::from(PIECES);
        let y = top(ribs, z) + 0.022;
        [-0.5, 0.5].map(|side| shape.point(vec3(x + side * width, y, z), Vec3::Y))
    };
    let mut before = edge(&mut shape, 0);
    for step in 1..=PIECES {
        let next = edge(&mut shape, step);
        let ([left, right], [behind, beside]) = (before, next);
        shape.quad(left, right, beside, behind);
        before = next;
    }
    model.add(Skin::Stripe, &shape, Mat4::IDENTITY);
}

/// Klein und rundlich, mit Heckflügel am Dach und einem Streifen neben der Mitte.
fn dress_flitzer(model: &mut Model<Skin>, damage: Damage) {
    let at = Mat4::IDENTITY;
    if damage.front < AJAR {
        add_stripe(model, FLITZER.ribs, 0.16, 0.13, [0.8, 0.47]);
    }
    model.block(Skin::Stripe, at, vec3(0.16, 0.853, -0.26), vec3(0.13, 0.012, 0.7));
    if damage.back < GONE {
        for side in [-1.0, 1.0] {
            model.block(Skin::Dark, at, vec3(0.24 * side, 0.87, -0.7), vec3(0.04, 0.13, 0.1));
        }
        model.block(Skin::Trim, at, vec3(0.0, 0.95, -0.74), vec3(0.74, 0.035, 0.2));
    }
    for side in [-1.0, 1.0] {
        model.block(Skin::Trim, at, vec3(0.44 * side, 0.18, 0.0), vec3(0.06, 0.08, 0.66));
    }
}

/// Lang und flach: zwei Streifen, Lufthutze, kurzes Heck mit Abrisskante und dicke Rohre.
fn dress_muscle(model: &mut Model<Skin>, damage: Damage) {
    let at = Mat4::IDENTITY;
    for x in [-0.11, 0.11] {
        if damage.front < AJAR {
            add_stripe(model, MUSCLE.ribs, x, 0.1, [0.86, 0.1]);
        }
        model.block(Skin::Stripe, at, vec3(x, 0.733, -0.35), vec3(0.1, 0.012, 0.32));
    }
    if damage.front < AJAR {
        model.block(Skin::Dark, at, vec3(0.0, 0.53, 0.42), vec3(0.24, 0.1, 0.3));
    }
    if damage.back < GONE {
        model.block(Skin::Trim, at, vec3(0.0, 0.54, -0.84), vec3(0.88, 0.05, 0.13));
    }
    for side in [-1.0, 1.0] {
        let pipe = vec3(0.485 * side, 0.15, -0.02);
        model.block(Skin::Metal, at, pipe, vec3(0.05, 0.07, 0.62));
    }
}

/// Hoch und kantig, mit Panzerplatten an den Türen und einem Lichtbalken auf dem Dach.
fn dress_limousine(model: &mut Model<Skin>) {
    let at = Mat4::IDENTITY;
    for side in [-1.0, 1.0] {
        for z in [-0.14, 0.16] {
            let plate = vec3(0.487 * side, 0.4, z);
            model.block(Skin::Metal, at, plate, vec3(0.035, 0.24, 0.26));
        }
        model.block(Skin::Dark, at, vec3(0.27 * side, 0.99, -0.16), vec3(0.04, 0.05, 0.56));
    }
    model.block(Skin::Dark, at, vec3(0.0, 1.03, 0.08), vec3(0.62, 0.08, 0.1));
    model.block(Skin::Stripe, at, vec3(0.0, 1.03, 0.115), vec3(0.54, 0.05, 0.05));
    model.block(Skin::Trim, at, vec3(0.0, 0.99, -0.3), vec3(0.5, 0.06, 0.26));
}

/// Offener Rennwagen mit einem Triebwerk hinter der Kanzel und Flügeln vorn und hinten.
fn dress_jet(model: &mut Model<Skin>, damage: Damage) {
    let at = Mat4::IDENTITY;
    add_stripe(model, JET.ribs, 0.0, 0.1, [0.84, 0.3]);
    // Von vorn nach hinten: Einlass, Gehäuse, Düse und die Glut darin.
    for (skin, radius, from, to) in [
        (Skin::Paint, 0.19, -0.18, -0.3),
        (Skin::Dark, 0.155, -0.17, -0.2),
        (Skin::Metal, 0.17, -0.28, -0.74),
        (Skin::Trim, 0.18, -0.5, -0.56),
        (Skin::Dark, 0.14, -0.72, -0.92),
        (Skin::Engine, 0.1, -0.9, -0.93),
    ] {
        let place = vec3(0.0, JET_HEIGHT, f32::midpoint(from, to));
        let lying = Mat4::from_rotation_translation(Quat::from_rotation_x(FRAC_PI_2), place);
        model.add(skin, &Shape::cylinder(radius, from - to, 0.01, 18), lying);
    }
    for side in [-1.0, 1.0] {
        if damage.front < GONE {
            let plate = vec3(0.45 * side, 0.25, 0.86);
            model.block(Skin::Trim, at, plate, vec3(0.035, 0.16, 0.16));
        }
        if damage.back < GONE {
            let strut = vec3(0.23 * side, 0.67, -0.78);
            model.block(Skin::Dark, at, strut, vec3(0.035, 0.44, 0.14));
            let plate = vec3(0.46 * side, 0.9, -0.8);
            model.block(Skin::Trim, at, plate, vec3(0.03, 0.17, 0.26));
        }
    }
    if damage.back < GONE {
        model.block(Skin::Paint, at, vec3(0.0, 0.9, -0.8), vec3(0.9, 0.035, 0.2));
    }
}

/// Zugmaschine: Windabweiser, Tanks zwischen den Achsen und zwei Auspuffrohre hinter der Kabine.
fn dress_truck(model: &mut Model<Skin>) {
    let at = Mat4::IDENTITY;
    let tilt = Mat4::from_rotation_translation(Quat::from_rotation_x(0.4), vec3(0.0, 1.1, 0.84));
    model.block(Skin::Trim, tilt, Vec3::ZERO, vec3(0.8, 0.05, 0.42));
    model.block(Skin::Dark, at, vec3(0.0, 0.99, 1.2), vec3(0.94, 0.05, 0.1));
    for side in [-1.0, 1.0] {
        let pipe = Mat4::from_translation(vec3(0.53 * side, 0.86, 0.54));
        model.add(Skin::Metal, &Shape::cylinder(0.035, 0.84, 0.01, 10), pipe);
        let tank = Mat4::from_rotation_translation(
            Quat::from_rotation_x(FRAC_PI_2),
            vec3(0.42 * side, 0.24, -0.23),
        );
        model.add(Skin::Metal, &Shape::cylinder(0.1, 0.44, 0.02, 12), tank);
        model.block(Skin::Trim, at, vec3(0.56 * side, 0.72, 1.2), vec3(0.04, 0.16, 0.07));
        // Kotflügel über den Achsen des Aufliegers.
        model.block(Skin::Dark, at, vec3(0.47 * side, 0.45, -0.92), vec3(0.18, 0.03, 0.86));
    }
}

/// Fensterpfosten, Türen auf der rechten Seite, Zieltafel und Klimagerät auf dem Dach.
fn dress_bus(model: &mut Model<Skin>) {
    let at = Mat4::IDENTITY;
    for side in [-1.0, 1.0] {
        for z in [-0.98, -0.56, -0.14, 0.28, 0.7] {
            let post = Mat4::from_rotation_translation(
                Quat::from_rotation_z(0.06 * side),
                vec3(0.506 * side, 0.76, z),
            );
            model.block(Skin::Paint, post, Vec3::ZERO, vec3(0.03, 0.62, 0.07));
        }
        for z in [-0.92, -0.54, -0.16, 0.22] {
            model.block(Skin::Stripe, at, vec3(0.53 * side, 0.4, z), vec3(0.02, 0.07, 0.38));
        }
        model.block(Skin::Dark, at, vec3(0.545 * side, 0.82, 1.18), vec3(0.03, 0.16, 0.06));
    }
    for z in [0.44, 0.02 - 0.42] {
        model.block(Skin::Dark, at, vec3(-0.526, 0.52, z), vec3(0.03, 0.66, 0.24));
    }
    model.block(Skin::Dark, at, vec3(0.0, 1.03, 1.18), vec3(0.8, 0.13, 0.05));
    model.block(Skin::Lit, at, vec3(0.0, 1.03, 1.205), vec3(0.6, 0.07, 0.02));
    model.block(Skin::Stripe, at, vec3(0.0, 1.15, -0.5), vec3(0.6, 0.08, 0.7));
    model.block(Skin::Trim, at, vec3(0.0, 1.13, 0.45), vec3(0.34, 0.04, 0.34));
}

/// Hoch über den Rädern: Dachträger mit Scheinwerfern, Ansaugrohr, Trittbretter und Ersatzrad.
fn dress_offroader(model: &mut Model<Skin>, damage: Damage) {
    let at = Mat4::IDENTITY;
    for side in [-1.0, 1.0] {
        model.block(Skin::Dark, at, vec3(0.3 * side, 1.07, -0.36), vec3(0.04, 0.05, 0.76));
        model.block(Skin::Metal, at, vec3(0.49 * side, 0.27, 0.0), vec3(0.09, 0.05, 0.5));
        // Schmale Verbreiterungen, unter denen man die Räder noch sieht.
        for z in [0.58, -0.57] {
            model.block(Skin::Dark, at, vec3(0.38 * side, 0.6, z), vec3(0.14, 0.05, 0.46));
        }
    }
    for z in [-0.66, -0.36, -0.06] {
        model.block(Skin::Dark, at, vec3(0.0, 1.09, z), vec3(0.6, 0.03, 0.04));
    }
    model.block(Skin::Dark, at, vec3(0.0, 1.08, 0.03), vec3(0.62, 0.08, 0.06));
    for x in [-0.22, -0.075, 0.075, 0.22] {
        model.block(Skin::Lit, at, vec3(x, 1.08, 0.065), vec3(0.09, 0.05, 0.02));
    }
    model.block(Skin::Dark, at, vec3(0.45, 0.88, 0.16), vec3(0.05, 0.5, 0.06));
    if damage.back < GONE {
        let spare = Mat4::from_rotation_translation(
            Quat::from_rotation_x(FRAC_PI_2),
            vec3(0.0, 0.72, -0.9),
        );
        model.add(Skin::Dark, &Shape::cylinder(0.21, 0.13, 0.03, 16), spare);
        model.add(Skin::Metal, &Shape::cylinder(0.1, 0.15, 0.01, 12), spare);
    }
}

/// Träger über der Walze, breite Kotflügel, Sonnendach und Rundumleuchte.
fn dress_roller(model: &mut Model<Skin>) {
    let at = Mat4::IDENTITY;
    model.block(Skin::Paint, at, vec3(0.0, 0.79, 0.5), vec3(0.26, 0.1, 0.62));
    for side in [-1.0, 1.0] {
        let guard = vec3(0.47 * side, 0.7, -0.7);
        model.block(Skin::Trim, at, guard, vec3(0.26, 0.05, 0.66));
        model.block(Skin::Metal, at, vec3(0.5 * side, 0.3, 0.0), vec3(0.16, 0.04, 0.36));
        for z in [-0.8, -0.88, -0.96] {
            model.block(Skin::Dark, at, vec3(0.16 * side, 0.7, z), vec3(0.22, 0.05, 0.035));
        }
    }
    model.block(Skin::Trim, at, vec3(0.0, 1.17, -0.18), vec3(0.84, 0.045, 0.78));
    model.block(Skin::Lit, at, vec3(0.0, 1.24, -0.18), vec3(0.12, 0.11, 0.12));
    let pipe = Mat4::from_translation(vec3(0.2, 0.86, -0.68));
    model.add(Skin::Metal, &Shape::cylinder(0.035, 0.36, 0.01, 10), pipe);
}

/// Grill, Stoßstange und Haube nach dem Schaden an der Front.
fn add_front(model: &mut Model<Skin>, class: CarClass, level: u8) {
    let design = design(class);
    let at = Mat4::IDENTITY;
    let (across, height) = design.lamps;
    let (nose, half) = halves(class);
    let lamps = lamp_place(class);
    let grille = vec3(1.3 * across, 0.1, 0.04);
    model.block(Skin::Dark, at, vec3(0.0, height, lamps), grille);
    for side in [-1.0, 1.0] {
        // Fassungen, in denen nach einem Treffer nichts mehr leuchtet.
        let socket = vec3(side * across, height, lamps - 0.015);
        model.block(Skin::Dark, at, socket, vec3(0.2, 0.14, 0.05));
    }
    if class == CarClass::Roller {
        // Vorn ist nur die Walze.
        return;
    }
    if level < GONE {
        let hangs = if level >= LOOSE { -0.16 } else { 0.0 };
        let mount = Mat4::from_rotation_translation(
            Quat::from_rotation_z(hangs),
            vec3(0.0, 0.22 + lift(design.ribs) + 0.3 * hangs, nose - 0.05),
        );
        if matches!(class, CarClass::Heavy | CarClass::Offroad) {
            // Rammbügel.
            for (y, width) in [(0.0, 0.94), (0.22, 0.7)] {
                model.block(Skin::Metal, mount, vec3(0.0, y, 0.015), vec3(width, 0.08, 0.08));
            }
            for x in [-0.2, 0.2] {
                model.block(Skin::Metal, mount, vec3(x, 0.12, 0.0), vec3(0.07, 0.34, 0.07));
            }
        } else {
            let width = if class == CarClass::Light { 0.78 } else { 2.0 * half - 0.08 };
            let skin = match class {
                CarClass::Light | CarClass::Jet | CarClass::Bus => Skin::Trim,
                _ => Skin::Metal,
            };
            model.block(skin, mount, Vec3::ZERO, vec3(width, 0.11, 0.1));
        }
    }
    let Some(to) = design.hood else { return };
    let from = 0.76;
    let (middle, length) = (f32::midpoint(from, to), from - to);
    let deck = top(design.ribs, middle);
    if level >= AJAR {
        // Motorraum, der offen liegt.
        let bay = vec3(0.0, deck - 0.01, middle);
        model.block(Skin::Dark, at, bay, vec3(0.72, 0.06, length));
        let block = vec3(0.0, deck + 0.035, middle);
        model.block(Skin::Engine, at, block, vec3(0.34, 0.1, 0.62 * length));
        for side in [-1.0, 1.0] {
            let head = vec3(0.13 * side, deck + 0.09, middle);
            model.block(Skin::Metal, at, head, vec3(0.1, 0.06, 0.54 * length));
        }
    }
    if (AJAR..BARE).contains(&level) {
        // Die Haube steht offen und verdeckt halb die Scheibe.
        let hinge = Mat4::from_rotation_translation(
            Quat::from_rotation_x(-0.55),
            vec3(0.0, deck + 0.04, to),
        );
        let lid = vec3(0.74, 0.035, length);
        model.block(Skin::Paint, hinge, vec3(0.0, 0.0, length / 2.0), lid);
    }
}

/// Stoßstange, Auspuff und Kofferraum nach dem Schaden am Heck.
fn add_back(model: &mut Model<Skin>, class: CarClass, level: u8) {
    let design = design(class);
    let at = Mat4::IDENTITY;
    let (nose, half) = halves(class);
    let raised = lift(design.ribs);
    // Die übrigen haben Rohre, die nach oben führen.
    if !matches!(class, CarClass::Jet | CarClass::Truck | CarClass::Roller) {
        for side in [-1.0, 1.0] {
            model.block(
                Skin::Metal,
                at,
                vec3(0.2 * side, 0.19 + raised, 0.06 - nose),
                vec3(0.09, 0.09, 0.12),
            );
        }
    }
    if level < GONE {
        let hangs = if level >= LOOSE { 0.17 } else { 0.0 };
        let mount = Mat4::from_rotation_translation(
            Quat::from_rotation_z(hangs),
            vec3(0.0, 0.3 + 0.7 * raised - 0.3 * hangs, 0.05 - nose),
        );
        let skin = if class == CarClass::Light { Skin::Trim } else { Skin::Metal };
        let width = if class == CarClass::Light { 0.8 } else { 2.0 * half - 0.08 };
        model.block(skin, mount, Vec3::ZERO, vec3(width, 0.1, 0.09));
    }
    if level >= AJAR && matches!(class, CarClass::Light | CarClass::Medium | CarClass::Heavy) {
        // Der Deckel ist aufgesprungen.
        let (_, end, _, _) = design.sill;
        let deck = top(design.ribs, -0.84);
        let lid = Mat4::from_rotation_translation(
            Quat::from_rotation_x(0.5),
            vec3(0.05, deck + 0.02, end),
        );
        let hole = vec3(0.0, deck - 0.01, (end - 0.86) / 2.0);
        model.block(Skin::Dark, at, hole, vec3(0.7, 0.05, 0.86 + end));
        model.block(Skin::Paint, lid, vec3(0.0, 0.0, -0.12), vec3(0.72, 0.035, 0.26));
    }
}

#[cfg(test)]
mod tests {
    use lancenter_derby::{PlayerId, Position};

    use super::*;

    const HEALTHY: Dents = Dents { front: 0, back: 0, left: 0, right: 0 };
    const CRUSHED: Dents = Dents { front: 255, back: 255, left: 255, right: 255 };

    fn car(x: f32, velocity: (f32, f32), dents: Dents) -> CarState {
        CarState {
            id: PlayerId(2),
            class: CarClass::Medium,
            next_class: CarClass::Medium,
            ready: false,
            present: true,
            body: Motion { velocity, ..Motion::resting(Position { x, y: 9.0 }, 0.0) },
            health: 100,
            nitro: 0,
            boosting: false,
            dents,
            patience: 100,
            points: 0,
            wrecks: 0,
            gates: 0,
            place: 0,
            wins: 0,
        }
    }

    /// Kleinste und größte Ausdehnung über alle Teile.
    fn extent(model: &Model<Skin>) -> (Vec3, Vec3) {
        let (mut low, mut high) = (Vec3::MAX, Vec3::MIN);
        // `bent` reicht jede Ecke einmal durch.
        let corners = std::cell::RefCell::new(Vec::new());
        model.bent(|place, normal| {
            corners.borrow_mut().push(place);
            (place, normal)
        });
        for place in corners.into_inner() {
            (low, high) = (low.min(place), high.max(place));
        }
        (low, high)
    }

    #[test]
    fn every_class_looks_as_big_as_the_simulation_says() {
        for class in CarClass::ALL {
            let (low, mut high) = extent(&build(class, Damage::default()));
            if class == CarClass::Roller {
                high.z = high.z.max(DRUM_AXLE + DRUM.0);
            }
            let (size, (length, width)) = (high - low, class.size());
            assert!((size.z - length).abs() < 0.08, "{class:?}: {size}");
            assert!(size.x <= width + 0.03 && size.x > width - 0.08, "{class:?}: {size}");
        }
    }

    #[test]
    fn dents_push_every_side_inward() {
        for class in CarClass::ALL {
            let whole = extent(&build(class, Damage::default()));
            let crushed = extent(&build(class, Damage::of(CRUSHED)));
            assert!(crushed.0.is_finite() && crushed.1.is_finite());
            assert!(crushed.0.z > whole.0.z + 0.05 && crushed.1.z < whole.1.z - 0.05, "{class:?}");
            assert!(crushed.0.x > whole.0.x - 0.02 && crushed.1.x < whole.1.x + 0.02, "{class:?}");
        }
    }

    #[test]
    fn dents_have_as_many_levels_as_promised() {
        assert_eq!(Damage::of(HEALTHY), Damage::default());
        assert_eq!(Damage::of(CRUSHED).front, DENT_LEVELS - 1);
    }

    #[test]
    fn parts_fall_off_once() {
        let mut noise = Noise::default();
        let mut ride = Ride::new(&car(5.0, (0.0, 0.0), HEALTHY));
        let hit = car(5.0, (0.0, 0.0), Dents { front: 255, ..HEALTHY });
        assert_eq!(ride.update(&hit, 0.016, &mut noise).len(), 2, "Stoßstange und Haube");
        assert!(ride.update(&hit, 0.016, &mut noise).is_empty());
        // Ein neues Auto am Start verliert nichts und steht ruhig.
        assert!(ride.update(&car(20.0, (0.0, 0.0), HEALTHY), 0.016, &mut noise).is_empty());
        assert_eq!(ride.damage, Damage::default());
    }

    #[test]
    fn the_body_dips_when_braking_and_settles_again() {
        let mut noise = Noise::default();
        let mut ride = Ride::new(&car(5.0, (10.0, 0.0), HEALTHY));
        let mut lowest: f32 = 0.0;
        for step in 1..=40 {
            let speed = 10.0 - step as f32 * 0.25;
            ride.update(&car(5.0, (speed, 0.0), HEALTHY), 0.016, &mut noise);
            lowest = lowest.min(ride.pitch.value);
        }
        assert!(lowest < -0.03, "{lowest}");
        for _ in 0..200 {
            ride.update(&car(5.0, (0.0, 0.0), HEALTHY), 0.016, &mut noise);
        }
        assert!(ride.pitch.value.abs() < 0.005 && ride.chassis().is_finite());
    }

    #[test]
    fn a_car_is_closed_from_below() {
        for class in CarClass::ALL {
            let model = build(class, Damage::default());
            let pan = model.parts.iter().filter(|(skin, _)| *skin == Skin::Dark);
            let down =
                pan.flat_map(|(_, shape)| shape.points()).filter(|point| point.normal.y < -0.9);
            let (low, high) = down.fold((f32::MAX, f32::MIN), |(low, high), point| {
                (low.min(point.position.z), high.max(point.position.z))
            });
            let ribs = design(class).ribs;
            let (front, back) = (ribs[0].0 - 0.1, ribs[ribs.len() - 1].0 + 0.1);
            assert!(low < back && high > front, "{class:?}: {low} bis {high}");
        }
    }

    #[test]
    fn rear_wheels_are_two_and_not_a_drum() {
        // Unter der Karosserie ist zwischen den Hinterrädern nur die dünne Achse.
        for class in CarClass::ALL {
            let design = design(class);
            let model = build(class, Damage::default());
            let (radius, _) = design.wheel;
            let points = model.parts.iter().flat_map(|(_, shape)| shape.points());
            let lowest = points
                .map(|point| point.position)
                .filter(|at| {
                    at.x.abs() < 0.3 && design.rears.iter().any(|z| (at.z + z).abs() < 0.2)
                })
                .fold(f32::MAX, |lowest, at| lowest.min(at.y));
            assert!(lowest > (radius - 0.06).min(0.08), "{class:?}: {lowest}");
        }
    }

    #[test]
    fn the_trailer_swings_out_in_a_curve_and_comes_back() {
        let mut noise = Noise::default();
        let turning = |class, spin| {
            let still = car(9.0, (4.0, 0.0), HEALTHY);
            CarState { class, body: Motion { spin, ..still.body }, ..still }
        };
        for (class, swings) in [(CarClass::Truck, true), (CarClass::Bus, false)] {
            let mut ride = Ride::new(&turning(class, 0.0));
            for _ in 0..60 {
                ride.update(&turning(class, 2.0), 0.016, &mut noise);
            }
            let end = ride.hitch().transform_point3(vec3(0.0, 0.5, -1.3));
            assert_eq!(end.x.abs() > 0.1, swings, "{class:?}: {end}");
            assert!(end.x.abs() < 0.3, "bleibt beim Rechteck der Simulation");
            for _ in 0..120 {
                ride.update(&turning(class, 0.0), 0.016, &mut noise);
            }
            assert!(ride.swing.abs() < 0.01);
        }
    }

    #[test]
    fn a_tipped_car_lies_on_the_ground_and_not_in_it() {
        for step in 0..=20 {
            let roll = f32::from(step as i16 - 10) / 10.0 * std::f32::consts::PI;
            let ride = Ride::new(&CarState {
                body: Motion { roll, ..Motion::resting(Position { x: 9.0, y: 9.0 }, 0.7) },
                ..car(9.0, (0.0, 0.0), HEALTHY)
            });
            let corners = [(-0.5, 0.0), (0.5, 0.0), (-0.5, 0.66), (0.5, 0.66)];
            let lowest = corners
                .map(|(x, y)| ride.stand().transform_point3(vec3(x, y, 0.0)).y)
                .into_iter()
                .fold(f32::MAX, f32::min);
            assert!(lowest < 0.01, "schwebt nicht: {roll} {lowest}");
            assert!(roll.abs() < 1.1 || lowest > -0.01, "steckt nicht: {roll} {lowest}");
        }
    }

    #[test]
    fn a_car_leans_the_way_the_simulation_says() {
        let lean = |pitch, roll| {
            let body = Motion { pitch, roll, ..Motion::resting(Position { x: 9.0, y: 9.0 }, 0.0) };
            Ride::new(&CarState { body, ..car(9.0, (0.0, 0.0), HEALTHY) }).stand()
        };
        // Blick nach +x; rechts ist dann +z.
        assert!(lean(0.3, 0.0).transform_vector3(Vec3::Z).y > 0.2, "Bug nach oben");
        let up = lean(0.0, 0.3).transform_vector3(Vec3::Y);
        assert!(up.z > 0.2, "nach rechts geneigt: {up}");
    }

    #[test]
    fn smoke_gets_worse_with_the_condition() {
        let [good, worn, bad, burning] = [0.9, 0.45, 0.25, 0.1].map(exhaust);
        assert!(good.0 <= 0.0 && worn.0 > 0.0 && worn.1 < bad.1);
        assert!(bad.2 <= 0.0 && burning.2 > 0.0);
    }
}
