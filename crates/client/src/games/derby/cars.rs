//! Körper der Autos samt Schäden.
//!
//! Ein Auto steht mit den Rädern auf y = 0 und blickt nach +z; seine linke Seite ist +x.
//! Seine Form wird nur neu gebaut, wenn sich an den Beulen etwas ändert.

use std::f32::consts::{FRAC_PI_2, TAU};

use lancenter_derby::{
    Body as Motion, CarClass, CarState, Dents, FULL_HEALTH, PlayerId, Position, Side,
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

/// Umriss einer Klasse. Die Maße passen zu `CAR_LENGTH` und `CAR_WIDTH`.
struct Design {
    /// Von vorn nach hinten. Über den Vorderrädern ist die Karosserie ausgeschnitten, damit
    /// man von oben und von hinten sieht, wohin sie zeigen.
    ribs: &'static [Rib],
    sill: Deck,
    roof: Deck,
    /// Halbmesser und Breite der Räder.
    wheel: (f32, f32),
    axle: f32,
    /// Seitlicher Abstand und Höhe der Scheinwerfer.
    lamps: (f32, f32),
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
    lamps: (0.25, 0.33),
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
    lamps: (0.31, 0.32),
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
    lamps: (0.33, 0.43),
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
    lamps: (0.18, 0.33),
};

fn design(class: CarClass) -> &'static Design {
    match class {
        CarClass::Light => &FLITZER,
        CarClass::Medium => &MUSCLE,
        CarClass::Heavy => &LIMOUSINE,
        CarClass::Jet => &JET,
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
    fn bend(self, place: Vec3, normal: Vec3) -> (Vec3, Vec3) {
        let share = |level: u8| f32::from(level) / f32::from(DENT_LEVELS - 1);
        let reach = |distance: f32, from: f32, to: f32| {
            let part = ((distance - from) / (to - from)).clamp(0.0, 1.0);
            part * part
        };
        let front = share(self.front) * reach(place.z, 0.05, 0.9);
        let back = share(self.back) * reach(-place.z, 0.15, 0.9);
        // Die Mitte der Türen gibt am meisten nach, über dem Dach nichts mehr.
        let middle = (1.0 - 0.7 * place.z * place.z) * (1.2 - place.y).clamp(0.0, 1.0);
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
        let up = vec2(0.0, 1.0);
        Self {
            rides: Vec::new(),
            litter: Vec::new(),
            wheels: Wheels { tyre, rim, spokes },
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
            let motion = Motion {
                position: rest,
                heading: 0.0,
                velocity: (0.0, 0.0),
                spin: 0.0,
                steer: 0.0,
            };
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
            ride.model.draw(stage, frame, |skin| skin.paint(ride.color, 0.0));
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
                let ring = ride.stand() * Mat4::from_scale(vec3(0.95, 1.0, 1.35));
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
                lost.push(Litter::new(place, size, color, layout::along(car.body.velocity), noise));
            };
            let bar = vec3(0.86, 0.11, 0.09);
            let bar_color = if car.class == CarClass::Heavy { STEEL } else { COAL };
            if falls(self.damage.front, damage.front, GONE) {
                drop(vec3(0.0, 0.3, 0.95), bar, bar_color);
            }
            if falls(self.damage.back, damage.back, GONE) {
                drop(vec3(0.0, 0.3, -0.95), bar, bar_color);
            }
            if falls(self.damage.front, damage.front, BARE) {
                let width = if car.class == CarClass::Jet { 0.3 } else { 0.74 };
                drop(vec3(0.0, 0.7, 0.5), vec3(width, 0.04, 0.6), self.color);
            }
            (self.class, self.damage) = (car.class, damage);
            self.model = build(car.class, damage);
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
        let speed = motion.forward_speed();
        let (radius, _) = design(self.class).wheel;
        self.rolled = (self.rolled + speed * seconds / radius).rem_euclid(TAU);
    }

    /// Lage auf dem Boden, ohne Federung.
    fn stand(&self) -> Mat4 {
        Mat4::from_rotation_translation(
            Quat::from_rotation_y(layout::turn(self.motion.heading)),
            layout::ground(self.motion.position),
        )
    }

    /// Lage der gefederten Karosserie.
    fn chassis(&self) -> Mat4 {
        let sunk = 0.07 * self.char;
        let slant = 0.09 * self.char;
        let (pitch, roll) = (self.pitch.value.clamp(-0.3, 0.3), self.roll.value.clamp(-0.35, 0.35));
        self.stand()
            * Mat4::from_translation(Vec3::Y * (self.heave.value.clamp(-0.05, 0.4) - sunk))
            * Mat4::from_rotation_x(-pitch + 0.5 * slant)
            * Mat4::from_rotation_z(-roll + slant)
    }

    fn draw(&self, stage: &mut Stage, car: &CarState, wheels: &Wheels, shot: &Shot) {
        let time = shot.time as f32;
        let (stand, chassis) = (self.stand(), self.chassis());
        for z in [-0.6, 0.0, 0.6] {
            let place = stand.transform_point3(vec3(0.0, 0.02, z));
            stage.shadow(place, Vec2::splat(0.72), 0.3);
        }
        self.model.draw(stage, chassis, |skin| skin.paint(self.color, self.char));
        self.draw_wheels(stage, stand, chassis, wheels);
        if car.drives() {
            self.draw_lamps(stage, chassis);
        }
        if self.class == CarClass::Jet && car.drives() {
            // Das Triebwerk brennt immer, mit Nitro doppelt so lang.
            let pace = (self.motion.speed() / 14.0).min(1.0);
            let jet = vec3(0.0, JET_HEIGHT, -0.93);
            draw_flame(stage, chassis, jet, (0.2, 0.25 + 0.3 * pace + 0.55 * self.boost), time);
        } else if self.boost > 0.05 {
            for side in [-1.0, 1.0] {
                let pipe = vec3(0.2 * side, 0.2, -0.95);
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

    fn draw_wheels(&self, stage: &mut Stage, stand: Mat4, chassis: Mat4, wheels: &Wheels) {
        let design = design(self.class);
        let (radius, width) = design.wheel;
        let paint = |color| Paint::solid(palette::mix(color, COAL, 0.8 * self.char));
        for (side, end) in [(1.0, 1.0), (-1.0, 1.0), (1.0, -1.0), (-1.0, -1.0)] {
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
                side * (0.5 - width / 2.0),
                radius,
                end * (design.axle - if self.char > 0.0 { 0.0 } else { crushed }),
            );
            // Beim Springen heben die Räder etwas mit ab.
            let lift = Mat4::from_translation(Vec3::Y * 0.5 * self.heave.value.clamp(0.0, 0.4));
            let base = if self.char > 0.0 { chassis } else { stand * lift };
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
        let mut lamp = |place: Vec3, size: Vec3, color: Color, glow: f32, halo: f32| {
            let (place, _) = self.damage.bend(place, Vec3::Z);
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
                let place = vec3(side * across, height, 0.875);
                let size = if self.class == CarClass::Light {
                    vec3(0.19, 0.19, 0.12)
                } else {
                    vec3(0.17, 0.1, 0.08)
                };
                lamp(place, size, FLAME_CORE, 0.95, 0.18);
            }
            if self.damage.back < limit {
                let place = vec3(side * across.max(0.3), height + 0.05, -0.885);
                let color = if braking { palette::mix(EMBER, WHITE, 0.25) } else { EMBER };
                let halo = if braking { 0.7 } else { 0.0 };
                lamp(place, vec3(0.16, 0.09, 0.07), color, if braking { 1.0 } else { 0.4 }, halo);
            }
        }
    }

    /// Je schlechter der Zustand, desto dunkler der Rauch; zuletzt brennt es unter der Haube.
    fn smoulder(&mut self, stage: &mut Stage, car: &CarState, seconds: f32) {
        let hood = self.chassis().transform_point3(vec3(0.0, 0.55, 0.5 - 0.3 * self.char));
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
        let rest = self.size.y / 2.0 + 0.01;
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
        let ground = vec3(self.place.x, 0.02, self.place.z);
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
    add_cabin(&mut model, design, damage);
    // Vorn eine sichtbare Achse, hinten dunkle Radkästen, ein wenig größer als die Räder. Beim
    // Düsenrenner stehen alle vier frei.
    let (radius, _) = design.wheel;
    let axle = (0.05, 0.8);
    let rear = if class == CarClass::Jet { axle } else { (radius + 0.035, 0.97) };
    for (end, (half, width)) in [(-1.0, rear), (1.0, axle)] {
        let place = vec3(0.0, radius, end * design.axle);
        let lying = Mat4::from_rotation_translation(Quat::from_rotation_z(FRAC_PI_2), place);
        model.add(Skin::Dark, &Shape::cylinder(half, width, 0.01, 14), lying);
    }
    match class {
        CarClass::Light => dress_flitzer(&mut model, damage),
        CarClass::Medium => dress_muscle(&mut model, damage),
        CarClass::Heavy => dress_limousine(&mut model),
        CarClass::Jet => dress_jet(&mut model, damage),
    }
    add_front(&mut model, class, damage.front);
    add_back(&mut model, class, damage.back);
    model.bent(|place, normal| damage.bend(place, normal))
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

/// Karosserie ohne Kabine: Rippe an Rippe mit Blech dazwischen. Unten bleibt sie offen, denn
/// dort sieht sie niemand.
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

/// Grill, Stoßstange und Haube nach dem Schaden an der Front.
fn add_front(model: &mut Model<Skin>, class: CarClass, level: u8) {
    let design = design(class);
    let at = Mat4::IDENTITY;
    let (across, height) = design.lamps;
    let grille = vec3(1.3 * across, 0.1, 0.04);
    model.block(Skin::Dark, at, vec3(0.0, height, 0.875), grille);
    for side in [-1.0, 1.0] {
        // Fassungen, in denen nach einem Treffer nichts mehr leuchtet.
        let socket = vec3(side * across, height, 0.86);
        model.block(Skin::Dark, at, socket, vec3(0.2, 0.14, 0.05));
    }
    if level < GONE {
        let hangs = if level >= LOOSE { -0.16 } else { 0.0 };
        let mount = Mat4::from_rotation_translation(
            Quat::from_rotation_z(hangs),
            vec3(0.0, 0.22 + 0.3 * hangs, 0.9),
        );
        if class == CarClass::Heavy {
            // Rammbügel.
            for (y, width) in [(0.0, 0.94), (0.22, 0.7)] {
                model.block(Skin::Metal, mount, vec3(0.0, y, 0.015), vec3(width, 0.08, 0.08));
            }
            for x in [-0.2, 0.2] {
                model.block(Skin::Metal, mount, vec3(x, 0.12, 0.0), vec3(0.07, 0.34, 0.07));
            }
        } else {
            let width = if class == CarClass::Light { 0.78 } else { 0.92 };
            let skin = match class {
                CarClass::Light | CarClass::Jet => Skin::Trim,
                CarClass::Medium | CarClass::Heavy => Skin::Metal,
            };
            model.block(skin, mount, Vec3::ZERO, vec3(width, 0.11, 0.1));
        }
    }
    if class == CarClass::Jet {
        // Der Motor sitzt hinten, vorn ist nichts zu öffnen.
        return;
    }
    let (sill, _, _, _) = design.sill;
    let (from, to) = (0.76, sill + 0.06);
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
    if class != CarClass::Jet {
        for side in [-1.0, 1.0] {
            model.block(Skin::Metal, at, vec3(0.2 * side, 0.19, -0.89), vec3(0.09, 0.09, 0.12));
        }
    }
    if level < GONE {
        let hangs = if level >= LOOSE { 0.17 } else { 0.0 };
        let mount = Mat4::from_rotation_translation(
            Quat::from_rotation_z(hangs),
            vec3(0.0, 0.3 - 0.3 * hangs, -0.9),
        );
        let skin = if class == CarClass::Light { Skin::Trim } else { Skin::Metal };
        let width = if class == CarClass::Light { 0.8 } else { 0.92 };
        model.block(skin, mount, Vec3::ZERO, vec3(width, 0.1, 0.09));
    }
    if level >= AJAR && class != CarClass::Jet {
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
    use lancenter_derby::{CAR_LENGTH, CAR_WIDTH, PlayerId, Position};

    use super::*;

    const HEALTHY: Dents = Dents { front: 0, back: 0, left: 0, right: 0 };
    const CRUSHED: Dents = Dents { front: 255, back: 255, left: 255, right: 255 };

    fn car(x: f32, velocity: (f32, f32), dents: Dents) -> CarState {
        CarState {
            id: PlayerId(2),
            class: CarClass::Medium,
            next_class: CarClass::Medium,
            present: true,
            body: Motion {
                position: Position { x, y: 9.0 },
                heading: 0.0,
                velocity,
                spin: 0.0,
                steer: 0.0,
            },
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
            let (low, high) = extent(&build(class, Damage::default()));
            let size = high - low;
            assert!((size.z - CAR_LENGTH).abs() < 0.08, "{class:?}: {size}");
            assert!(size.x <= CAR_WIDTH + 0.03 && size.x > CAR_WIDTH - 0.08, "{class:?}: {size}");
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
    fn smoke_gets_worse_with_the_condition() {
        let [good, worn, bad, burning] = [0.9, 0.45, 0.25, 0.1].map(exhaust);
        assert!(good.0 <= 0.0 && worn.0 > 0.0 && worn.1 < bad.1);
        assert!(bad.2 <= 0.0 && burning.2 > 0.0);
    }
}
