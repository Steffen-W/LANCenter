//! Zeichnet den Recyclinghof und alles, was darauf steht, aus den Körpern der Bühne.
//!
//! Es können achtzig Maschinen zugleich unterwegs sein. Jede besteht deshalb nur aus
//! drei vorbereiteten Körpern mit wenigen Ecken: Gehäuse, Beschlag und Leuchte.

use std::f32::consts::{FRAC_PI_2, FRAC_PI_4, PI, TAU};

use lancenter_scrapyard::{
    Enemy, EnemyKind, GRID_HEIGHT, GRID_WIDTH, Layout, MAX_PLAYERS, Phase, PlayerId, PlayerState,
    Position, Prop, PropKind, Spark, State, Tile, Weapon,
};
use macroquad::prelude::*;

use super::{
    effects::{Effects, GUN_HEIGHT, MUZZLE, TRACER_SECONDS, seat},
    layout::{self, BORDER, HALF},
};
use crate::{
    games::realtime::LEAP,
    scene::{
        Body, Paint, Ring, Shape, Stage, grain, overshoot,
        palette::{self, COAL, EMBER, FLAME, FLAME_CORE, GOOD, STONE, TABLE, TEXT, WARNING, WOOD},
        pose, pulse,
    },
};

const FLOOR_LIFT: f32 = 0.012;
const DECAL_LIFT: f32 = 0.02;
const WALL_HEIGHT: f32 = 0.85;

/// Festgefahrener Boden des Hofs.
const YARD: Color = Color::new(0.335, 0.350, 0.385, 1.0);
const YARD_DARK: Color = Color::new(0.310, 0.325, 0.360, 1.0);
const RUST: Color = Color::new(0.58, 0.33, 0.22, 1.0);
const PETROL: Color = Color::new(0.20, 0.42, 0.46, 1.0);
const STEEL: Color = Color::new(0.62, 0.66, 0.72, 1.0);
const MOSS: Color = Color::new(0.47, 0.50, 0.28, 1.0);
const SULPHUR: Color = Color::new(0.86, 0.70, 0.24, 1.0);
const PLUM: Color = Color::new(0.47, 0.24, 0.34, 1.0);
const ARC: Color = Color::new(0.45, 0.85, 1.0, 1.0);

/// Alles, was ein Bild ausmacht.
pub(super) struct Shot<'a> {
    pub state: &'a State,
    /// Figuren, Maschinen und Funkenkugeln mit geglätteter Position.
    pub players: &'a [PlayerState],
    pub enemies: &'a [Enemy],
    pub sparks: &'a [Spark],
    pub me: Option<PlayerId>,
    /// Vorhergesagte Stelle und Blickrichtung der eigenen Figur.
    pub own: Option<(Position, f32)>,
    pub effects: &'a Effects,
    pub seconds: f32,
    pub time: f64,
}

/// Was die Darstellung von etwas Fahrendem behält.
#[derive(Debug, Clone, Copy, Default)]
pub(super) struct Mover {
    pub place: Vec3,
    pub shown: bool,
    /// Fahrtrichtung als Drehung um die Hochachse.
    facing: f32,
    /// Zurückgelegter Weg in Kacheln.
    travelled: f32,
}

impl Mover {
    fn move_to(&mut self, place: Vec3, rate: f32, seconds: f32) {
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

/// Eine Maschinenart: Gehäuse, Beschlag und Leuchte, mit dem Fuß im Ursprung.
struct Machine {
    hull: Shape,
    trim: Shape,
    lamp: Shape,
    color: Color,
    shadow: f32,
}

pub(super) struct Scenery {
    figures: [Mover; MAX_PLAYERS],
    machines: Vec<Mover>,
    collector: Machine,
    runner: Machine,
    welder: Machine,
    press: Machine,
    /// Schweres Fallgewicht der Presse; hebt und senkt sich.
    ram: Shape,
    bale_straps: Shape,
    container_ribs: Shape,
    treads: Shape,
    ring: Shape,
}

impl Default for Scenery {
    fn default() -> Self {
        let up = vec2(0.0, 1.0);
        Self {
            figures: [Mover::default(); MAX_PLAYERS],
            machines: vec![Mover::default(); usize::from(u8::MAX) + 1],
            collector: collector(),
            runner: runner(),
            welder: welder(),
            press: press(),
            ram: boxes(&[(vec3(0.0, 0.0, 0.0), vec3(0.62, 0.34, 0.8))]),
            bale_straps: boxes(&[
                (vec3(-0.24, 0.0, 0.0), vec3(0.07, WALL_HEIGHT + 0.03, 1.01)),
                (vec3(0.24, 0.0, 0.0), vec3(0.07, WALL_HEIGHT + 0.03, 1.01)),
            ]),
            container_ribs: boxes(
                &[-0.375, -0.125, 0.125, 0.375]
                    .map(|x| (vec3(x, 0.0, 0.0), vec3(0.09, WALL_HEIGHT - 0.08, 1.02))),
            ),
            treads: boxes(
                &[-1.0, 1.0].map(|side| (vec3(side * 0.27, 0.13, 0.0), vec3(0.18, 0.26, 0.74))),
            ),
            ring: Shape::lathe(&[Ring::new(0.52, 0.0, up), Ring::new(0.62, 0.0, up)], 28),
        }
    }
}

impl Scenery {
    /// Die Figur auf diesem Platz, wie sie zuletzt gezeichnet wurde.
    pub(super) fn figure(&self, id: PlayerId) -> Option<&Mover> {
        self.figures.get(seat(id))
    }

    pub(super) fn draw(&mut self, stage: &mut Stage, shot: &Shot) {
        draw_ground(stage);
        draw_gates(stage, shot);
        self.draw_walls(stage, shot.state.layout);
        for prop in &shot.state.props {
            draw_prop(stage, *prop, shot.time);
        }
        for &tile in &shot.state.crates {
            draw_crate(stage, tile, shot.time);
        }
        self.draw_machines(stage, shot);
        self.draw_guards(stage, shot);
        draw_sparks(stage, shot);
        draw_effects(stage, shot.effects);
    }

    /// Mauern sind gepresste Schrottballen oder Frachtcontainer, je zwei Kacheln gleich.
    fn draw_walls(&self, stage: &mut Stage, yard: Layout) {
        for tile in Tile::all().filter(|&tile| yard.is_wall(tile)) {
            let place = layout::tile(tile);
            stage.shadow(place + vec3(0.16, 0.0, -0.14), Vec2::splat(0.7), 0.32);
            let middle = place + Vec3::Y * WALL_HEIGHT / 2.0;
            let pair = usize::from(tile.x() / 2) * 31 + usize::from(tile.y()) * 17;
            let style = grain(pair, 1);
            let tone = 0.88 + 0.2 * grain(tile.index(), 2);
            if style < 0.55 {
                let color = palette::shade(palette::mix(RUST, STONE, 0.5 + 0.4 * style), tone);
                stage.block(middle, vec3(0.97, WALL_HEIGHT, 0.97), 0.1, color);
                stage.shape(&self.bale_straps, Mat4::from_translation(middle), COAL);
            } else {
                let color = if style < 0.8 { PETROL } else { RUST };
                stage.block(middle, vec3(1.0, WALL_HEIGHT, 0.97), 0.03, color);
                let ribs = palette::shade(color, 1.2);
                stage.shape(&self.container_ribs, Mat4::from_translation(middle), ribs);
            }
        }
    }

    fn draw_machines(&mut self, stage: &mut Stage, shot: &Shot) {
        let mut seen = [false; 256];
        for enemy in shot.enemies {
            let index = usize::from(enemy.id);
            let (Some(mover), Some(seen)) = (self.machines.get_mut(index), seen.get_mut(index))
            else {
                continue;
            };
            *seen = true;
            let kind = enemy.kind();
            let place = layout::ground(enemy.position());
            mover.move_to(place, if kind == EnemyKind::Press { 5.0 } else { 12.0 }, shot.seconds);
            let mover = *mover;
            let machine = match kind {
                EnemyKind::Collector => &self.collector,
                EnemyKind::Runner => &self.runner,
                EnemyKind::Welder => &self.welder,
                EnemyKind::Press => &self.press,
            };
            stage.shadow(place, Vec2::splat(machine.shadow), 0.42);
            let sway = match kind {
                EnemyKind::Collector => 0.06 * (mover.travelled * 9.0).sin(),
                EnemyKind::Runner => 0.12 * (mover.travelled * 5.0).sin(),
                EnemyKind::Welder => 0.04 * (mover.travelled * 6.0).sin(),
                EnemyKind::Press => 0.0,
            };
            let stand = Mat4::from_translation(place)
                * Mat4::from_rotation_y(mover.facing)
                * Mat4::from_rotation_z(sway);
            // Beschädigte Maschinen werden rußig, ihre Leuchte wird rot.
            let damage = 1.0 - enemy.health();
            let hull = palette::mix(machine.color, COAL, 0.5 * damage);
            stage.shape(&machine.hull, stand, hull);
            stage.shape(&machine.trim, stand, palette::shade(STEEL, 0.75 - 0.25 * damage));
            let lamp = if kind == EnemyKind::Welder { ARC } else { WARNING };
            let lamp = palette::mix(lamp, EMBER, damage);
            stage.shape(&machine.lamp, stand, Paint::glowing(lamp, 1.0));
            if kind == EnemyKind::Press {
                let beat = (mover.travelled * 4.0).sin().abs();
                let ram = stand * Mat4::from_translation(vec3(0.0, 0.42 + 0.34 * beat, 0.0));
                stage.shape(&self.ram, ram, palette::shade(STEEL, 0.9));
            } else if kind == EnemyKind::Welder {
                let tip = place + Vec3::Y * 1.12;
                let flicker = 0.35 + 0.25 * (shot.time as f32 * 23.0 + index as f32).sin();
                stage.halo(tip, 0.5, ARC, flicker);
            }
        }
        for (mover, seen) in self.machines.iter_mut().zip(seen) {
            mover.shown = seen;
        }
    }

    fn draw_guards(&mut self, stage: &mut Stage, shot: &Shot) {
        let mut seen = [false; MAX_PLAYERS];
        for player in shot.players.iter().filter(|player| player.alive()) {
            let index = seat(player.id);
            let (Some(figure), Some(seen)) = (self.figures.get_mut(index), seen.get_mut(index))
            else {
                continue;
            };
            *seen = true;
            let own = Some(player.id) == shot.me;
            let (position, aim) =
                shot.own.filter(|_| own).unwrap_or((player.position, player.facing()));
            let place = layout::ground(position);
            figure.move_to(place, 14.0, shot.seconds);
            let color = palette::seat(index);
            stage.shadow(place, Vec2::splat(0.56), 0.45);
            if own {
                let beat = pulse(shot.time, 1.6);
                let mark = Paint::decal(palette::mix(color, WHITE, 0.6), 0.45 + 0.3 * beat);
                stage.shape(&self.ring, pose(place + Vec3::Y * DECAL_LIFT, Vec3::ONE), mark);
            }
            let grown = Vec3::splat(overshoot(shot.effects.entered_for(player.id) / 0.35));
            let chassis = Mat4::from_scale_rotation_translation(
                grown,
                Quat::from_rotation_y(figure.facing),
                place,
            );
            let turret = Mat4::from_scale_rotation_translation(
                grown,
                Quat::from_rotation_y(layout::turn(aim)),
                place,
            );
            stage.shape(&self.treads, chassis, palette::shade(COAL, 1.7));
            let belly = pose(Vec3::Y * 0.24, vec3(0.42, 0.2, 0.6));
            stage.body(Body::Cube, chassis * belly, palette::shade(color, 0.62));
            let recoil = shot.effects.muzzle_glow(player.id);
            draw_turret(stage, turret, player.weapon, color, recoil);
            if recoil > 0.0 && !player.weapon.places_prop() {
                let tip = place + Vec3::Y * GUN_HEIGHT + layout::direction(aim) * (MUZZLE + 0.1);
                stage.body(
                    Body::Sphere,
                    pose(tip, Vec3::splat(0.26 * recoil)),
                    Paint::glowing(FLAME_CORE, 1.0),
                );
                stage.halo(tip, 0.75, FLAME, 0.8 * recoil);
            }
        }
        for (figure, seen) in self.figures.iter_mut().zip(seen) {
            // Auch wenn jemand ausfällt, bleibt seine letzte Stelle bekannt.
            figure.shown = seen;
        }
    }
}

/// Drehbarer Oberbau eines Wachroboters: Trommel, Kuppel mit Sehschlitz, Rundumleuchte
/// und die Waffe rechts daneben. `stand` blickt nach +z.
fn draw_turret(stage: &mut Stage, stand: Mat4, weapon: Weapon, color: Color, recoil: f32) {
    let drum = pose(Vec3::Y * 0.42, vec3(0.5, 0.2, 0.5));
    stage.body(Body::Cylinder, stand * drum, color);
    let dome = pose(Vec3::Y * 0.52, vec3(0.44, 0.42, 0.44));
    stage.body(Body::Sphere, stand * dome, palette::mix(color, WHITE, 0.22));
    let slit = pose(vec3(0.0, 0.6, 0.17), vec3(0.27, 0.07, 0.1));
    stage.body(Body::Cube, stand * slit, Paint::glowing(TEXT, 0.9));
    let beacon = pose(vec3(-0.08, 0.75, -0.08), vec3(0.09, 0.1, 0.09));
    stage.body(Body::Cylinder, stand * beacon, Paint::glowing(color, 0.7));
    let gun = stand * Mat4::from_translation(vec3(0.0, 0.0, -0.08 * recoil));
    let steel = palette::shade(STEEL, 0.8);
    let mut barrel = |x: f32, width: f32, length: f32, tone: Color| {
        let middle = vec3(x, GUN_HEIGHT - 0.08, 0.18 + length / 2.0);
        stage.body(Body::Cube, gun * pose(middle, vec3(width, width, length)), tone);
    };
    match weapon {
        Weapon::Riveter => barrel(0.0, 0.12, 0.4, steel),
        Weapon::RapidRiveter => {
            barrel(-0.08, 0.09, 0.46, steel);
            barrel(0.08, 0.09, 0.46, steel);
        }
        Weapon::Scatter => {
            barrel(0.0, 0.16, 0.26, steel);
            barrel(0.0, 0.27, 0.12, COAL);
        }
        Weapon::Launcher => {
            barrel(0.0, 0.24, 0.42, palette::shade(MOSS, 0.9));
            barrel(0.0, 0.16, 0.47, COAL);
        }
        // Zwei Greifer halten, was gleich hingestellt wird.
        Weapon::Barrel | Weapon::Barricade | Weapon::Mine => {
            barrel(-0.2, 0.08, 0.36, steel);
            barrel(0.2, 0.08, 0.36, steel);
            let (tone, size) = match weapon {
                Weapon::Barrel => (EMBER, 0.26),
                Weapon::Mine => (COAL, 0.18),
                _ => (WOOD, 0.24),
            };
            let load = pose(vec3(0.0, GUN_HEIGHT - 0.06, 0.44), Vec3::splat(size));
            stage.body(Body::Cube, gun * load, tone);
        }
    }
}

/// Boden des Hofs und der Zaun ringsum.
fn draw_ground(stage: &mut Stage) {
    stage.floor(Vec3::ZERO, Vec2::splat(120.0), TABLE);
    stage.shadow(vec3(0.6, 0.0, -0.5), HALF * 1.3 + Vec2::splat(1.0), 0.2);
    // Große Betonplatten aus je vier Kacheln.
    let plates = (u16::from(GRID_WIDTH) / 2, u16::from(GRID_HEIGHT) / 2);
    stage.checker(Vec3::Y * FLOOR_LIFT, plates, 2.0, [YARD, YARD_DARK]);
    let reach = HALF + Vec2::splat(BORDER / 2.0);
    let fence = palette::shade(STONE, 0.7);
    for side in [-1.0, 1.0] {
        let long = vec3(2.0 * (HALF.x + BORDER), 0.4, BORDER);
        stage.block(vec3(0.0, 0.2, side * reach.y), long, 0.06, fence);
        let short = vec3(BORDER, 0.4, 2.0 * HALF.y);
        stage.block(vec3(side * reach.x, 0.2, 0.0), short, 0.06, fence);
    }
}

/// Tore: ein gelber Rahmen im Zaun und eine Bodenmarkierung. Vor einer Welle blinken sie.
fn draw_gates(stage: &mut Stage, shot: &Shot) {
    let alarm = match shot.state.phase {
        Phase::Break { .. } => pulse(shot.time, 0.7),
        Phase::Wave { .. } => 0.35,
        Phase::Over { .. } => 0.0,
    };
    for &(x, y) in shot.state.layout.gates() {
        let Some(tile) = Tile::new(x, y) else { continue };
        let place = layout::tile(tile);
        let out = if x == 0 {
            Vec3::NEG_X
        } else if x == GRID_WIDTH - 1 {
            Vec3::X
        } else if y == 0 {
            Vec3::NEG_Z
        } else {
            Vec3::Z
        };
        let mark = Paint::decal(WARNING, 0.12 + 0.3 * alarm);
        stage.floor(place + Vec3::Y * DECAL_LIFT, Vec2::splat(0.46), mark);
        let door = place + out * (0.5 + BORDER / 2.0);
        let across = vec3(out.z.abs(), 0.0, out.x.abs());
        let opening = across * 0.9 + out.abs() * (BORDER + 0.04) + Vec3::Y * 0.42;
        stage.block(door + Vec3::Y * 0.22, opening, 0.02, COAL);
        for side in [-1.0, 1.0] {
            let post = door + across * side * 0.5 + Vec3::Y * 0.36;
            stage.block(post, vec3(0.2, 0.72, 0.2), 0.03, SULPHUR);
            let lamp = post + Vec3::Y * 0.42;
            let glow = Paint::glowing(palette::mix(COAL, EMBER, 0.3 + 0.7 * alarm), alarm);
            stage.body(Body::Sphere, pose(lamp, Vec3::splat(0.16)), glow);
        }
    }
}

fn draw_prop(stage: &mut Stage, prop: Prop, time: f64) {
    let place = layout::tile(prop.tile);
    let worn = 1.0 - f32::from(prop.health) / 255.0;
    match prop.kind {
        PropKind::Barrel => {
            stage.shadow(place, Vec2::splat(0.5), 0.42);
            let red = palette::mix(EMBER, COAL, 0.5 * worn);
            stage.body(Body::Cylinder, pose(place + Vec3::Y * 0.4, vec3(0.62, 0.8, 0.62)), red);
            let band = pose(place + Vec3::Y * 0.4, vec3(0.66, 0.16, 0.66));
            stage.body(Body::Cylinder, band, SULPHUR);
            let valve = pose(place + Vec3::Y * 0.84, vec3(0.16, 0.12, 0.16));
            stage.body(Body::Cylinder, valve, STEEL);
        }
        PropKind::Barricade => {
            stage.shadow(place, Vec2::splat(0.6), 0.36);
            let tone = palette::mix(STEEL, RUST, 0.25 + 0.6 * worn);
            // Gekreuzte Träger wie eine Panzersperre, dahinter eine Platte.
            for side in [-1.0, 1.0] {
                let beam = Mat4::from_scale_rotation_translation(
                    vec3(0.17, 1.05, 0.17),
                    Quat::from_rotation_z(side * FRAC_PI_4),
                    place + Vec3::Y * 0.38,
                );
                stage.body(Body::Cube, beam, tone);
            }
            let size = vec3(0.92, 0.5 * (1.0 - 0.5 * worn), 0.3);
            let middle = place + Vec3::Y * size.y / 2.0;
            stage.block(middle, size, 0.04, palette::shade(tone, 0.7));
        }
        PropKind::Mine => {
            stage.shadow(place, Vec2::splat(0.34), 0.4);
            let base = pose(place + Vec3::Y * 0.06, vec3(0.5, 0.12, 0.5));
            stage.body(Body::Cylinder, base, SULPHUR);
            let lid = pose(place + Vec3::Y * 0.1, vec3(0.36, 0.1, 0.36));
            stage.body(Body::Cylinder, lid, palette::shade(COAL, 1.6));
            let blink = if (time * 1.6 + f64::from(prop.tile.x()) * 0.3).fract() < 0.25 {
                1.0
            } else {
                0.15
            };
            let lamp = pose(place + Vec3::Y * 0.17, Vec3::splat(0.15));
            stage.body(Body::Sphere, lamp, Paint::glowing(palette::mix(COAL, EMBER, blink), blink));
            stage.halo(place + Vec3::Y * 0.2, 0.35, EMBER, 0.4 * blink);
        }
    }
}

/// Munitionskiste: ein grüner Koffer, der sich langsam dreht.
fn draw_crate(stage: &mut Stage, tile: Tile, clock: f64) {
    let place = layout::tile(tile);
    let float = 0.08 * pulse(clock + f64::from(tile.x()), 1.8);
    stage.shadow(place, Vec2::splat(0.5), 0.36);
    let stand = Mat4::from_translation(place + Vec3::Y * (0.3 + float))
        * Mat4::from_rotation_y(clock as f32 * 0.9);
    stage.body(Body::Cube, stand * pose(Vec3::ZERO, vec3(0.66, 0.34, 0.44)), MOSS);
    let lid = pose(Vec3::Y * 0.18, vec3(0.7, 0.08, 0.48));
    stage.body(Body::Cube, stand * lid, palette::shade(MOSS, 1.35));
    let lock = pose(vec3(0.0, 0.06, 0.0), vec3(0.14, 0.12, 0.5));
    stage.body(Body::Cube, stand * lock, Paint::glowing(GOOD, 0.8));
    stage.halo(place + Vec3::Y * 0.4, 0.75, GOOD, 0.22);
}

fn draw_sparks(stage: &mut Stage, shot: &Shot) {
    for spark in shot.sparks {
        let place = layout::ground(spark.position());
        let flicker = (shot.time as f32 * 31.0 + f32::from(spark.id)).sin();
        let middle = place + Vec3::Y * 0.5;
        stage.shadow(place, Vec2::splat(0.25), 0.3);
        let ball = pose(middle, Vec3::splat(0.3 + 0.05 * flicker));
        stage.body(Body::Sphere, ball, Paint::glowing(palette::mix(ARC, WHITE, 0.5), 1.0));
        stage.halo(middle, 0.7, ARC, 0.7 + 0.2 * flicker);
    }
}

fn draw_effects(stage: &mut Stage, effects: &Effects) {
    for tracer in effects.tracers() {
        let rest = 1.0 - tracer.age / TRACER_SECONDS;
        let middle = tracer.from + layout::direction(tracer.angle) * tracer.length / 2.0;
        let width = tracer.thickness * rest;
        let line = Mat4::from_scale_rotation_translation(
            vec3(width, width, tracer.length),
            Quat::from_rotation_y(layout::turn(tracer.angle)),
            middle,
        );
        stage.body(Body::Cube, line, Paint::glowing(FLAME_CORE, 1.0));
    }
    effects.debris.draw(stage);
}

// ----- Maschinen, alle mit dem Gesicht nach +z -----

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
    Machine { hull, trim, lamp, color: MOSS, shadow: 0.5 }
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
    Machine { hull, trim, lamp, color: SULPHUR, shadow: 0.4 }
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
    Machine { hull, trim, lamp, color: PETROL, shadow: 0.52 }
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
    Machine { hull, trim, lamp, color: PLUM, shadow: 0.95 }
}

/// Ein Körper aus Quadern, je Mittelpunkt und Größe.
fn boxes(parts: &[(Vec3, Vec3)]) -> Shape {
    let mut shape = Shape::default();
    for &(middle, size) in parts {
        shape.append(&Shape::block(size, 0.03), Mat4::from_translation(middle));
    }
    shape
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn eighty_machines_stay_cheap_to_draw() {
        for machine in [collector(), runner(), welder(), press()] {
            let points = [&machine.hull, &machine.trim, &machine.lamp]
                .into_iter()
                .map(|shape| shape.points().len())
                .sum::<usize>();
            assert!(points < 450, "{points}");
        }
    }
}
