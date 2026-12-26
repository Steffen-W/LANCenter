//! Die Maschinen: ihre Körper und wie alles Fahrende auf dem Hof seinem Weg folgt.
//!
//! Es können sehr viele Maschinen zugleich unterwegs sein. Jede besteht deshalb nur aus
//! wenigen vorbereiteten Körpern mit wenigen Ecken: Gehäuse, Beschlag und Leuchte, dazu
//! bei manchen Arten ein bewegliches Teil.

use std::f32::consts::{FRAC_PI_2, FRAC_PI_3, FRAC_PI_4, PI, TAU};

use lancenter_scrapyard::{Enemy, EnemyKind};
use macroquad::prelude::*;

use super::layout;
use crate::{
    games::realtime::LEAP,
    scene::{
        Paint, Ring, Shape, Stage,
        palette::{self, COAL, EMBER, FLAME, WARNING},
    },
};

pub(super) const PETROL: Color = Color::new(0.20, 0.42, 0.46, 1.0);
pub(super) const STEEL: Color = Color::new(0.62, 0.66, 0.72, 1.0);
pub(super) const MOSS: Color = Color::new(0.47, 0.50, 0.28, 1.0);
pub(super) const SULPHUR: Color = Color::new(0.86, 0.70, 0.24, 1.0);
pub(super) const ARC: Color = Color::new(0.45, 0.85, 1.0, 1.0);
const PLUM: Color = Color::new(0.47, 0.24, 0.34, 1.0);
const OXBLOOD: Color = Color::new(0.45, 0.13, 0.12, 1.0);

/// Mitte des Schreddertrichters in Fahrtrichtung; davor sitzt der Rammbug.
const FUNNEL_MIDDLE: f32 = -0.12;
/// Umdrehung der Zahnwalzen im Bogenmaß pro Sekunde.
const ROLLER_SPEED: f32 = 3.2;

/// Was die Darstellung von etwas Fahrendem behält.
#[derive(Debug, Clone, Copy, Default)]
pub(super) struct Mover {
    pub place: Vec3,
    pub shown: bool,
    /// Fahrtrichtung als Drehung um die Hochachse.
    pub facing: f32,
    /// Zurückgelegter Weg in Kacheln.
    pub travelled: f32,
}

impl Mover {
    pub(super) fn move_to(&mut self, place: Vec3, rate: f32, seconds: f32) {
        let step = place - self.place;
        let distance = step.length();
        if !self.shown {
            *self = Self::default();
        } else if distance < LEAP && distance > 0.3 * seconds {
            let turn = (step.x.atan2(step.z) - self.facing + PI).rem_euclid(TAU) - PI;
            self.facing += turn * (1.0 - (-rate * seconds).exp());
            self.travelled += distance;
        }
        (self.place, self.shown) = (place, true);
    }
}

/// Eine Maschinenart, mit dem Fuß im Ursprung und dem Gesicht nach +z.
struct Machine {
    hull: Shape,
    trim: Shape,
    lamp: Shape,
    color: Color,
    light: Color,
    shadow: f32,
    /// Wie schnell sie sich in Fahrtrichtung dreht, siehe [`Mover::move_to`].
    agility: f32,
    /// Schwanken beim Fahren: Ausschlag und Bogenmaß je Kachel.
    sway: (f32, f32),
}

pub(super) struct Machines {
    /// Je Nummer einer Maschine.
    movers: Vec<Mover>,
    collector: Machine,
    runner: Machine,
    welder: Machine,
    press: Machine,
    shredder: Machine,
    /// Schweres Fallgewicht der Presse; hebt und senkt sich.
    ram: Shape,
    /// Eine der beiden Zahnwalzen des Schredders, um die x-Achse.
    roller: Shape,
}

impl Default for Machines {
    fn default() -> Self {
        Self {
            movers: vec![Mover::default(); usize::from(u8::MAX) + 1],
            collector: collector(),
            runner: runner(),
            welder: welder(),
            press: press(),
            shredder: shredder(),
            ram: boxes(&[(Vec3::ZERO, vec3(0.62, 0.34, 0.8))]),
            roller: roller(),
        }
    }
}

impl Machines {
    pub(super) fn draw(&mut self, stage: &mut Stage, enemies: &[Enemy], seconds: f32, time: f64) {
        let mut seen = [false; 256];
        for &enemy in enemies {
            let index = usize::from(enemy.id);
            let kind = enemy.kind();
            let agility = self.machine(kind).agility;
            let (Some(mover), Some(seen)) = (self.movers.get_mut(index), seen.get_mut(index))
            else {
                continue;
            };
            *seen = true;
            mover.move_to(layout::ground(enemy.position()), agility, seconds);
            let mover = *mover;
            self.draw_machine(stage, enemy, mover, time as f32);
        }
        for (mover, seen) in self.movers.iter_mut().zip(seen) {
            mover.shown = seen;
        }
    }

    fn machine(&self, kind: EnemyKind) -> &Machine {
        match kind {
            EnemyKind::Collector => &self.collector,
            EnemyKind::Runner => &self.runner,
            EnemyKind::Welder => &self.welder,
            EnemyKind::Press => &self.press,
            EnemyKind::Shredder => &self.shredder,
        }
    }

    fn draw_machine(&self, stage: &mut Stage, enemy: Enemy, mover: Mover, time: f32) {
        let machine = self.machine(enemy.kind());
        stage.shadow(mover.place, Vec2::splat(machine.shadow), 0.42);
        let (swing, pace) = machine.sway;
        let stand = Mat4::from_translation(mover.place)
            * Mat4::from_rotation_y(mover.facing)
            * Mat4::from_rotation_z(swing * (mover.travelled * pace).sin());
        // Beschädigte Maschinen werden rußig, ihre Leuchte wird rot.
        let damage = 1.0 - enemy.health();
        stage.shape(&machine.hull, stand, palette::mix(machine.color, COAL, 0.5 * damage));
        stage.shape(&machine.trim, stand, palette::shade(STEEL, 0.75 - 0.25 * damage));
        let lamp = palette::mix(machine.light, EMBER, damage);
        stage.shape(&machine.lamp, stand, Paint::glowing(lamp, 1.0));
        match enemy.kind() {
            EnemyKind::Collector | EnemyKind::Runner => {}
            EnemyKind::Welder => {
                let flicker = 0.35 + 0.25 * (time * 23.0 + f32::from(enemy.id)).sin();
                stage.halo(mover.place + Vec3::Y * 1.12, 0.5, ARC, flicker);
            }
            EnemyKind::Press => {
                let beat = (mover.travelled * 4.0).sin().abs();
                let ram = stand * Mat4::from_translation(vec3(0.0, 0.42 + 0.34 * beat, 0.0));
                stage.shape(&self.ram, ram, palette::shade(STEEL, 0.9));
            }
            EnemyKind::Shredder => {
                // Gegenläufig, sodass beide in den Spalt zwischen sich hineinziehen.
                for side in [-1.0, 1.0] {
                    let roller = stand
                        * Mat4::from_translation(vec3(0.0, 1.12, FUNNEL_MIDDLE + side * 0.29))
                        * Mat4::from_rotation_x(-side * time * ROLLER_SPEED);
                    stage.shape(&self.roller, roller, palette::shade(STEEL, 0.9));
                }
                let mouth = mover.place + Vec3::Y * 1.2;
                stage.halo(mouth, 1.3, lamp, 0.22 + 0.06 * (time * 7.0).sin());
            }
        }
    }
}

/// Sammler: offener Trichter auf Rollen mit zwei Greifbacken davor.
fn collector() -> Machine {
    let mut hull = boxes(&[(vec3(0.0, 0.3, -0.04), vec3(0.52, 0.3, 0.5))]);
    // Der Trichter weitet sich nach oben.
    let funnel = [
        Ring::new(0.24, 0.72, vec2(0.0, -1.0)),
        Ring::new(0.36, 0.72, vec2(0.0, 1.0)),
        Ring::new(0.36, 0.72, vec2(0.9, -0.4)),
        Ring::new(0.2, 0.42, vec2(0.9, -0.4)),
    ];
    hull.append(&Shape::lathe(&funnel, 8), Mat4::IDENTITY);
    let trim = boxes(&[
        (vec3(-0.24, 0.24, 0.38), vec3(0.1, 0.14, 0.34)),
        (vec3(0.24, 0.24, 0.38), vec3(0.1, 0.14, 0.34)),
        (vec3(-0.28, 0.1, 0.0), vec3(0.1, 0.2, 0.46)),
        (vec3(0.28, 0.1, 0.0), vec3(0.1, 0.2, 0.46)),
    ]);
    let lamp = boxes(&[(vec3(0.0, 0.36, 0.22), vec3(0.28, 0.08, 0.06))]);
    Machine {
        hull,
        trim,
        lamp,
        color: MOSS,
        light: WARNING,
        shadow: 0.5,
        agility: 12.0,
        sway: (0.06, 9.0),
    }
}

/// Flitzer: flacher Keil auf einem einzelnen großen Rad.
fn runner() -> Machine {
    let mut hull = Shape::default();
    let wedge = Shape::block(vec3(0.4, 0.16, 0.66), 0.03);
    hull.append(&wedge, Mat4::from_translation(Vec3::Y * 0.36) * Mat4::from_rotation_x(0.22));
    hull.append(
        &Shape::block(vec3(0.07, 0.26, 0.2), 0.02),
        Mat4::from_translation(vec3(0.0, 0.54, -0.24)),
    );
    let mut trim = Shape::default();
    let wheel = Mat4::from_translation(Vec3::Y * 0.2) * Mat4::from_rotation_z(FRAC_PI_2);
    trim.append(&Shape::cylinder(0.2, 0.16, 0.03, 12), wheel);
    let lamp = boxes(&[(vec3(0.0, 0.32, 0.32), vec3(0.16, 0.08, 0.06))]);
    Machine {
        hull,
        trim,
        lamp,
        color: SULPHUR,
        light: WARNING,
        shadow: 0.4,
        agility: 12.0,
        sway: (0.12, 5.0),
    }
}

/// Schweißer: hohe Gasflasche mit Ausleger, an dessen Spitze ein Lichtbogen brennt.
fn welder() -> Machine {
    let mut hull = Shape::default();
    let bottle = Mat4::from_translation(Vec3::Y * 0.52);
    hull.append(&Shape::cylinder(0.25, 0.72, 0.08, 12), bottle);
    let mut trim = boxes(&[
        (vec3(0.0, 0.1, 0.0), vec3(0.62, 0.12, 0.62)),
        (vec3(0.0, 0.98, 0.1), vec3(0.1, 0.1, 0.42)),
    ]);
    let neck = Mat4::from_translation(Vec3::Y * 0.94);
    trim.append(&Shape::cylinder(0.1, 0.18, 0.02, 8), neck);
    let mut lamp = boxes(&[(vec3(0.0, 0.66, 0.24), vec3(0.22, 0.07, 0.06))]);
    let tip = Mat4::from_translation(vec3(0.0, 1.0, 0.36));
    lamp.append(&Shape::sphere(0.08, 8), tip);
    Machine {
        hull,
        trim,
        lamp,
        color: PETROL,
        light: ARC,
        shadow: 0.52,
        agility: 12.0,
        sway: (0.04, 6.0),
    }
}

/// Presse: breites Portal auf zwei Schlitten; dazwischen stampft das Fallgewicht.
fn press() -> Machine {
    let hull = boxes(&[
        (vec3(-0.5, 0.55, 0.0), vec3(0.26, 1.0, 0.7)),
        (vec3(0.5, 0.55, 0.0), vec3(0.26, 1.0, 0.7)),
        (vec3(0.0, 1.16, 0.0), vec3(1.3, 0.26, 0.76)),
    ]);
    let trim = boxes(&[
        (vec3(-0.5, 0.09, 0.0), vec3(0.34, 0.18, 1.1)),
        (vec3(0.5, 0.09, 0.0), vec3(0.34, 0.18, 1.1)),
        (vec3(0.0, 1.36, 0.0), vec3(0.36, 0.16, 0.36)),
    ]);
    let lamp = boxes(&[
        (vec3(-0.38, 1.16, 0.38), vec3(0.22, 0.1, 0.06)),
        (vec3(0.38, 1.16, 0.38), vec3(0.22, 0.1, 0.06)),
    ]);
    Machine {
        hull,
        trim,
        lamp,
        color: PLUM,
        light: WARNING,
        shadow: 0.95,
        agility: 5.0,
        sway: (0.0, 0.0),
    }
}

/// Schredder: Kettenfahrwerk mit offenem Trichter, aus dem Glut leuchtet, davor ein
/// gezackter Rammbug mit schrägen Augen.
fn shredder() -> Machine {
    let mut hull = boxes(&[
        (vec3(0.0, 0.5, FUNNEL_MIDDLE), vec3(1.15, 0.6, 1.2)),
        (vec3(0.0, 0.46, 0.76), vec3(1.4, 0.36, 0.34)),
    ]);
    // Vier nach außen geneigte Wände.
    let wall = Shape::block(vec3(1.5, 0.8, 0.1), 0.03);
    for quarter in 0..4_u8 {
        let lean = Mat4::from_translation(vec3(0.0, 1.02, FUNNEL_MIDDLE))
            * Mat4::from_rotation_y(f32::from(quarter) * FRAC_PI_2)
            * Mat4::from_translation(Vec3::Z * 0.64)
            * Mat4::from_rotation_x(0.32);
        hull.append(&wall, lean);
    }
    let mut trim = boxes(&[-0.75, 0.75].map(|x| (vec3(x, 0.2, 0.0), vec3(0.34, 0.4, 1.7))));
    let tooth = Shape::block(vec3(0.2, 0.14, 0.2), 0.02);
    for place in -2..=2_i8 {
        let corner = Mat4::from_translation(vec3(f32::from(place) * 0.29, 0.42, 0.92))
            * Mat4::from_rotation_y(FRAC_PI_4);
        trim.append(&tooth, corner);
    }
    let stack = Shape::cylinder(0.1, 1.3, 0.03, 8);
    let mut lamp = boxes(&[(vec3(0.0, 0.83, FUNNEL_MIDDLE), vec3(1.05, 0.06, 1.05))]);
    let eye = Shape::block(vec3(0.38, 0.08, 0.12), 0.02);
    for side in [-1.0, 1.0] {
        trim.append(&stack, Mat4::from_translation(vec3(side * 0.82, 1.0, -0.6)));
        let slant = Mat4::from_translation(vec3(side * 0.36, 0.66, 0.78))
            * Mat4::from_rotation_y(side * 0.4);
        lamp.append(&eye, slant);
    }
    Machine {
        hull,
        trim,
        lamp,
        color: OXBLOOD,
        light: FLAME,
        shadow: 1.3,
        agility: 5.0,
        sway: (0.0, 0.0),
    }
}

/// Walze mit versetzten Zähnen; jeder Riegel ragt auf beiden Seiten heraus.
fn roller() -> Shape {
    let mut shape = Shape::default();
    shape.append(&Shape::cylinder(0.17, 1.14, 0.03, 10), Mat4::from_rotation_z(FRAC_PI_2));
    let bar = Shape::block(vec3(0.1, 0.56, 0.12), 0.02);
    for row in 0..6_u8 {
        let row = f32::from(row);
        let turned = Mat4::from_translation(Vec3::X * (row - 2.5) * 0.19)
            * Mat4::from_rotation_x(row * FRAC_PI_3);
        shape.append(&bar, turned);
    }
    shape
}

/// Ein Körper aus Quadern, je Mittelpunkt und Größe.
pub(super) fn boxes(parts: &[(Vec3, Vec3)]) -> Shape {
    let mut shape = Shape::default();
    for &(middle, size) in parts {
        shape.append(&Shape::block(size, 0.03), Mat4::from_translation(middle));
    }
    shape
}

#[cfg(test)]
mod tests {
    use super::*;

    fn points<'a>(shapes: impl IntoIterator<Item = &'a Shape>) -> usize {
        shapes.into_iter().map(|shape| shape.points().len()).sum()
    }

    fn body(machine: &Machine) -> [&Shape; 3] {
        [&machine.hull, &machine.trim, &machine.lamp]
    }

    #[test]
    fn machines_stay_cheap_to_draw() {
        let machines = Machines::default();
        let Machines { collector, runner, welder, press, shredder, ram, roller, .. } = &machines;
        for machine in [collector, runner, welder] {
            let points = points(body(machine));
            assert!(points < 450, "{points}");
        }
        let press = points(body(press).into_iter().chain([ram]));
        assert!(press < 450, "{press}");
        // Vom Endgegner gibt es immer nur wenige zugleich.
        let shredder = points(body(shredder).into_iter().chain([roller, roller]));
        assert!(shredder < 900, "{shredder}");
    }

    #[test]
    fn the_shredder_fits_its_hit_radius() {
        let machine = shredder();
        let widest = body(&machine)
            .into_iter()
            .flat_map(Shape::points)
            .map(|point| point.position.x.abs())
            .fold(0.0, f32::max);
        assert!((0.8..=0.95).contains(&widest), "{widest}");
    }
}
