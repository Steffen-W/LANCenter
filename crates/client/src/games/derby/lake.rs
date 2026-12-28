//! Landschaft am See: Ufer, Wasser, Leuchtturm, Boote, Wald, ein Dorf, Höfe und Berge.

use std::f32::consts::TAU;

use lancenter_derby::{Layout, Position, WATER_LEVEL};
use macroquad::prelude::*;

use super::{layout, render::Model};
use crate::scene::{
    Body, Layer, Paint, Shape, Stage, grain,
    palette::{self, COAL, FLAME_CORE, IVORY, STONE, WOOD},
    pose, pulse,
};

type Coat = (Color, Layer);

const SAND: Color = Color::new(0.60, 0.53, 0.40, 1.0);
const SHALLOW: Color = Color::new(0.13, 0.35, 0.42, 1.0);
const DEEP: Color = Color::new(0.075, 0.215, 0.33, 1.0);
const ROCK: Color = Color::new(0.36, 0.37, 0.42, 1.0);
const PINE: Color = Color::new(0.17, 0.33, 0.24, 1.0);
const SNOW: Color = Color::new(0.80, 0.84, 0.92, 1.0);
const WALL: Color = Color::new(0.80, 0.76, 0.68, 1.0);
const TILES: Color = Color::new(0.58, 0.27, 0.20, 1.0);
const WINDOW: Color = Color::new(1.0, 0.86, 0.52, 1.0);
const SOIL: Color = Color::new(0.33, 0.25, 0.19, 1.0);
const WHEAT: Color = Color::new(0.76, 0.62, 0.30, 1.0);
const RAPE: Color = Color::new(0.80, 0.74, 0.22, 1.0);
const TOWER_RED: Color = Color::new(0.76, 0.26, 0.22, 1.0);

/// Ab dieser Tiefe geht Gras in Sand über, und tiefer reicht das gezeichnete Ufer nicht.
const BEACH: f32 = -0.05;
const BED: f32 = -0.8;
/// Seitenlänge der Felder, aus denen ebene Wiese besteht. Sie teilt Breite und Höhe der Karte.
const COARSE: f32 = 4.0;
/// Tiefe, ab der das Wasser dunkel wird.
const DARK: f32 = -1.3;
/// Höhe des Lichts im Leuchtturm.
const LANTERN: f32 = 6.3;
/// Wo Boote ankern und wohin sie zeigen.
const BOATS: [(f32, f32, f32); 4] =
    [(43.5, 20.5, 0.5), (60.5, 20.8, 2.4), (52.0, 30.2, 3.6), (66.0, 30.6, 1.2)];

/// Schneidet von einem Vieleck ab, wo `value` negativ ist.
fn clipped(corners: &[Vec3], value: impl Fn(Vec3) -> f32) -> Vec<Vec3> {
    let mut kept = Vec::with_capacity(corners.len() + 1);
    let next = corners.iter().cycle().skip(1);
    for (&from, &to) in corners.iter().zip(next) {
        let (start, end) = (value(from), value(to));
        if start >= 0.0 {
            kept.push(from);
        }
        if (start >= 0.0) != (end >= 0.0) {
            kept.push(from.lerp(to, start / (start - end)));
        }
    }
    kept
}

/// Hängt ein nach oben zeigendes Vieleck an.
fn spread(shape: &mut Shape, corners: &[Vec3], normal: impl Fn(Vec3) -> Vec3) {
    let points: Vec<_> = corners.iter().map(|&at| shape.point(at, normal(at))).collect();
    let [first, rest @ ..] = &points[..] else { return };
    for pair in rest.windows(2) {
        if let &[a, b] = pair {
            shape.triangle(*first, a, b);
        }
    }
}

/// Unbewegtes am See.
pub(super) struct Lake {
    layout: Layout,
    /// Wasserfläche in flach und tief; ihre Wellen entstehen beim Zeichnen.
    water: [Shape; 2],
    light: Vec3,
}

impl Lake {
    /// `None`, wo es keinen See gibt.
    pub(super) fn new(layout: Layout) -> Option<Self> {
        if layout.basins().is_empty() {
            return None;
        }
        let mut water = [Shape::default(), Shape::default()];
        cells(layout, 1.5, |corners| {
            let depth = |at: Vec3| layout.earth(layout::position(at)).height;
            if corners.iter().all(|&at| depth(at) > WATER_LEVEL + 0.05) {
                return;
            }
            let level = corners.map(|at| vec3(at.x, WATER_LEVEL, at.z));
            let shallow = clipped(&level, |at| depth(at) - DARK);
            let deep = clipped(&level, |at| DARK - depth(at));
            for (shape, corners) in water.iter_mut().zip([shallow, deep]) {
                spread(shape, &corners, |_| Vec3::Y);
            }
        });
        let tower = layout.track().and_then(|track| track.tower);
        let light = tower.map_or(Vec3::ZERO, |tower| layout::ground(tower.position));
        Some(Self { layout, water, light: light + Vec3::Y * LANTERN })
    }

    /// Wasser, Boote und das Licht des Leuchtturms.
    pub(super) fn draw(&self, stage: &mut Stage, time: f64) {
        let seconds = (time % 3600.0) as f32;
        // Drei Wellen in verschiedene Richtungen; nur ihre Neigung ist zu sehen.
        let normal = |at: Vec3| {
            let wave = |x: f32, z: f32, pace: f32| (at.x * x + at.z * z + seconds * pace).cos();
            let (a, b, c) = (wave(0.9, 0.4, 1.1), wave(-0.5, 1.3, 1.5), wave(2.1, -1.7, 2.3));
            vec3(0.09 * a - 0.05 * b + 0.07 * c, 1.0, 0.04 * a + 0.10 * b - 0.06 * c).normalize()
        };
        for (shape, color) in self.water.iter().zip([SHALLOW, DEEP]) {
            let mut rippled = Shape::default();
            for point in shape.points() {
                rippled.point(point.position, normal(point.position));
            }
            for &[a, b, c] in shape.indices().as_chunks::<3>().0 {
                rippled.triangle(a, b, c);
            }
            let paint = Paint { color, glow: 0.0, layer: Layer::Ground };
            stage.shape(&rippled, Mat4::IDENTITY, paint);
        }
        for (number, (x, y, turn)) in BOATS.into_iter().enumerate() {
            let phase = seconds * 0.9 + 2.0 * number as f32;
            let place = layout::ground(Position { x, y });
            let sway = Quat::from_rotation_y(turn)
                * Quat::from_rotation_z(0.05 * phase.sin())
                * Quat::from_rotation_x(0.03 * (0.8 * phase).cos());
            let lift = Vec3::Y * (WATER_LEVEL + 0.03 * (1.3 * phase).sin());
            draw_boat(stage, Mat4::from_rotation_translation(sway, place + lift), number);
        }
        self.draw_light(stage, time);
    }

    fn draw_light(&self, stage: &mut Stage, time: f64) {
        let lamp = pose(self.light, vec3(0.7, 0.6, 0.7));
        stage.body(Body::Cylinder, lamp, Paint::glowing(FLAME_CORE, 1.0));
        stage.halo(self.light, 2.6 + 0.5 * pulse(time, 0.4), FLAME_CORE, 0.5);
        // Zwei Lichtkegel kreisen über dem Wasser.
        let turn = (time * 0.7).rem_euclid(f64::from(TAU)) as f32;
        for side in [0.0, TAU / 2.0] {
            let (sin, cos) = (turn + side).sin_cos();
            for step in 1..=7_u8 {
                let far = 1.6 * f32::from(step);
                let place = self.light + vec3(cos * far, -0.05 * far, sin * far);
                stage.halo(place, 0.7 + 0.16 * far, FLAME_CORE, 0.17 - 0.02 * f32::from(step));
            }
        }
    }

    /// Wiese bis ans Wasser und das Ufer darunter.
    pub(super) fn add_shore(&self, model: &mut Model<Coat>, grass: Color, lift: f32) {
        let layout = self.layout;
        let height = |at: Vec3| layout.earth(layout::position(at)).height.min(0.0);
        let normal = |at: Vec3| {
            let earth = layout.earth(layout::position(at));
            let (x, y) = if earth.height < 0.0 { earth.slope } else { (0.0, 0.0) };
            vec3(-x, 1.0, -y).normalize()
        };
        let mut flat = Shape::default();
        // Ebene Wiese kommt mit wenigen großen Feldern aus.
        let is_flat = |[a, b, c]: [Vec3; 3]| {
            let share = |step: u8| f32::from(step) / 4.0;
            let inside = |(i, j): (u8, u8)| a + (b - a) * share(i) + (c - b) * share(j);
            let steps = (0..=4).flat_map(|i| (0..=i).map(move |j| (i, j)));
            steps.map(inside).all(|at| height(at) >= 0.0)
        };
        cells(layout, COARSE, |corners| {
            if is_flat(corners) {
                spread(&mut flat, &corners.map(|at| at + Vec3::Y * lift), |_| Vec3::Y);
            }
        });
        let mut shapes = [flat, Shape::default()];
        cells(layout, COARSE / 4.0, |corners| {
            let coarse = coarse_cell(corners);
            if is_flat(coarse) || corners.iter().all(|&at| height(at) < BED) {
                return;
            }
            let ground = corners.map(|at| vec3(at.x, height(at) + lift, at.z));
            let meadow = clipped(&ground, |at| at.y - lift - BEACH);
            let sand = clipped(&ground, |at| BEACH - at.y + lift);
            for (shape, corners) in shapes.iter_mut().zip([meadow, sand]) {
                spread(shape, &corners, normal);
            }
        });
        for (shape, color) in shapes.iter().zip([grass, SAND]) {
            model.add((color, Layer::Ground), shape, Mat4::IDENTITY);
        }
    }

    /// Felseninsel mit Leuchtturm.
    pub(super) fn add_tower(&self, model: &mut Model<Coat>) {
        let foot = vec3(self.light.x, WATER_LEVEL, self.light.z);
        for number in 0..15_usize {
            let turn = number as f32 / 15.0 * TAU;
            let reach = if number.is_multiple_of(3) { 1.0 } else { 1.9 + 0.7 * grain(number, 81) };
            let size = 1.1 + 0.8 * grain(number, 82);
            let place = foot + vec3(turn.cos() * reach, 0.05, turn.sin() * reach);
            let spin = Quat::from_rotation_y(grain(number, 83) * TAU);
            let scale = vec3(size, 0.75 * size, 0.85 * size);
            let rock = Mat4::from_scale_rotation_translation(scale, spin, place);
            let tone = palette::shade(ROCK, 0.8 + 0.35 * grain(number, 84));
            model.add((tone, Layer::Solid), &Shape::sphere(0.6, 6), rock);
        }
        for ring in 0..5_u8 {
            let (low, high) = (f32::from(ring), f32::from(ring + 1));
            let width = |level: f32| 1.05 - 0.09 * level;
            let outline = [vec2(width(high), 1.12), vec2(width(low), 0.0)];
            let tone = if ring.is_multiple_of(2) { IVORY } else { TOWER_RED };
            let place = Mat4::from_translation(foot + Vec3::Y * (0.5 + 1.12 * low));
            model.add(
                (palette::shade(tone, 0.95), Layer::Solid),
                &Shape::turned(&outline, 14),
                place,
            );
        }
        let top = foot + Vec3::Y * 6.15;
        let gallery = Mat4::from_translation(top);
        model.add((COAL, Layer::Solid), &Shape::cylinder(0.95, 0.16, 0.03, 14), gallery);
        let roof = Shape::turned(&[vec2(0.0, 0.6), vec2(0.62, 0.0)], 12);
        let place = Mat4::from_translation(vec3(foot.x, LANTERN + 0.32, foot.z));
        model.add((TOWER_RED, Layer::Solid), &roof, place);
    }
}

/// Besucht alle Felder dieser Größe innerhalb des Rands als Dreiecke auf Höhe 0.
fn cells(layout: Layout, size: f32, mut visit: impl FnMut([Vec3; 3])) {
    let (width, height) = layout.size();
    let (columns, rows) = ((width / size).ceil() as u16, (height / size).ceil() as u16);
    let at = |column: u16, row: u16| {
        let (x, y) = (f32::from(column) * size, f32::from(row) * size);
        layout::ground(Position { x: x.min(width), y: y.min(height) })
    };
    for (row, column) in (0..rows).flat_map(|row| (0..columns).map(move |column| (row, column))) {
        let [a, b] = [at(column, row), at(column + 1, row)];
        let [c, d] = [at(column + 1, row + 1), at(column, row + 1)];
        visit([a, d, c]);
        visit([a, c, b]);
    }
}

/// Das Dreieck aus [`cells`] mit der Größe [`COARSE`], in dem ein kleineres liegt.
fn coarse_cell(corners: [Vec3; 3]) -> [Vec3; 3] {
    let [a, b, c] = corners;
    let middle = layout::position((a + b + c) / 3.0);
    let (left, top) = ((middle.x / COARSE).floor() * COARSE, (middle.y / COARSE).floor() * COARSE);
    let at = |x: f32, y: f32| layout::ground(Position { x: left + x, y: top + y });
    let corner = at(COARSE, COARSE);
    if middle.y - top > middle.x - left {
        [at(0.0, 0.0), at(0.0, COARSE), corner]
    } else {
        [at(0.0, 0.0), corner, at(COARSE, 0.0)]
    }
}

fn draw_boat(stage: &mut Stage, frame: Mat4, number: usize) {
    let hull = if number.is_multiple_of(2) { IVORY } else { palette::shade(TOWER_RED, 0.9) };
    let body = pose(vec3(0.0, 0.12, 0.0), vec3(0.75, 0.5, 2.1));
    stage.body(Body::Sphere, frame * body, palette::shade(hull, 0.9));
    let deck = pose(vec3(0.0, 0.3, -0.1), vec3(0.42, 0.16, 1.1));
    stage.body(Body::Cube, frame * deck, WOOD);
    let mast = pose(vec3(0.0, 1.35, 0.15), vec3(0.06, 2.2, 0.06));
    stage.body(Body::Cube, frame * mast, palette::shade(WOOD, 0.7));
    let mut sail = Shape::default();
    for side in [1.0, -1.0] {
        let normal = Vec3::X * side;
        for corners in [
            [vec3(0.0, 0.62, 0.08), vec3(0.0, 0.62, -0.95), vec3(0.0, 2.35, 0.08)],
            [vec3(0.0, 0.62, 0.95), vec3(0.0, 0.62, 0.24), vec3(0.0, 2.1, 0.24)],
        ] {
            let [a, b, c] = corners.map(|at| sail.point(at + normal * 0.01, normal));
            if side > 0.0 { sail.triangle(a, c, b) } else { sail.triangle(a, b, c) }
        }
    }
    stage.shape(&sail, frame, palette::mix(IVORY, WHITE, 0.4));
    stage.halo((frame * Vec4::new(0.0, 2.5, 0.15, 1.0)).truncate(), 0.35, FLAME_CORE, 0.6);
}

/// Bäume neben der Strecke. Ihre Stämme halten Autos auf.
pub(super) fn add_woods(model: &mut Model<Coat>, layout: Layout) {
    let trees = layout.track().map_or(&[][..], |track| &track.trees);
    for (number, tree) in trees.iter().enumerate() {
        let place = layout::ground(tree.position);
        let size = 1.5 + 1.0 * grain(number, 85);
        let trunk = pose(place + Vec3::Y * 0.5, vec3(0.5, 1.1, 0.5));
        let bark = palette::shade(WOOD, 0.45);
        model.add((bark, Layer::Solid), &Shape::cylinder(0.5, 1.0, 0.0, 6), trunk);
        let tone = palette::shade(PINE, 0.85 + 0.45 * grain(number, 86));
        let cone = Shape::turned(&[vec2(0.0, 1.0), vec2(0.5, 0.0)], 8);
        for (foot, width, tall) in [(0.55, 1.25, 1.0), (1.05, 1.0, 0.95), (1.55, 0.7, 0.9)] {
            let crown = pose(place + Vec3::Y * foot * size, vec3(width, tall, width) * size);
            model.add((palette::shade(tone, 0.8 + 0.2 * foot), Layer::Solid), &cone, crown);
        }
    }
}

/// Häuser im Dorf und auf den Höfen; das in der Mitte des Dorfs ist die Kirche.
pub(super) fn add_houses(model: &mut Model<Coat>, layout: Layout) {
    const CHURCH: usize = 4;
    let houses = layout.track().map_or(&[][..], |track| &track.houses);
    for (number, house) in houses.iter().enumerate() {
        let turn = Quat::from_rotation_y((grain(number, 101) - 0.5) * 0.9);
        let frame = Mat4::from_rotation_translation(turn, layout::ground(house.position));
        add_house(model, frame, number, 1.0);
        if number == CHURCH {
            let steeple = vec3(0.0, 1.7, -0.55);
            model.block((WALL, Layer::Solid), frame, steeple, vec3(0.75, 3.4, 0.75));
            let spire = Shape::turned(&[vec2(0.0, 1.5), vec2(0.62, 0.0)], 4);
            let top = frame * Mat4::from_translation(vec3(0.0, 3.4, -0.55));
            model.add((palette::shade(ROCK, 0.8), Layer::Solid), &spire, top);
        }
    }
}

/// Haus mit Satteldach, Tür, hellen Fenstern und Schornstein; `size` 1 ist rund zwei Kacheln lang.
fn add_house(model: &mut Model<Coat>, frame: Mat4, number: usize, size: f32) {
    let frame = frame * Mat4::from_scale(Vec3::splat(size));
    let walls = [WALL, palette::shade(IVORY, 0.8), palette::mix(WALL, TOWER_RED, 0.35)];
    let wall = walls.get(number % walls.len()).copied().unwrap_or(WALL);
    let tiles = palette::shade(if number.is_multiple_of(2) { TILES } else { ROCK }, 0.95);
    let (wide, high, long) = (0.72, 1.05, 0.88);
    let body = vec3(2.0 * wide, high, 2.0 * long);
    model.block((wall, Layer::Solid), frame, Vec3::Y * high / 2.0, body);
    let (eave, ridge, out) = (high - 0.08, high + 0.72, 0.16);
    let mut roof = Shape::default();
    let mut gable = Shape::default();
    for side in [-1.0, 1.0] {
        let edge = |z: f32| vec3(side * (wide + out), eave, z);
        let top = |z: f32| vec3(0.0, ridge, z);
        let reach = long + out;
        let normal = vec3(side * (ridge - eave), wide + out, 0.0).normalize();
        super::track::face(&mut roof, [edge(-reach), edge(reach), top(reach), top(-reach)], normal);
        let normal = Vec3::Z * side;
        let corners = [vec3(-wide, high, side * long), vec3(wide, high, side * long)];
        let peak = vec3(0.0, ridge - 0.1, side * long);
        super::track::face(&mut gable, [corners[0], corners[1], peak, peak], normal);
    }
    model.add((tiles, Layer::Solid), &roof, frame);
    model.add((wall, Layer::Solid), &gable, frame);
    let chimney = vec3(0.35, high + 0.62, 0.4);
    model.block((palette::shade(TILES, 0.7), Layer::Solid), frame, chimney, vec3(0.2, 0.5, 0.2));
    let door = vec3(0.0, 0.33, long + 0.01);
    model.block((palette::shade(WOOD, 0.5), Layer::Solid), frame, door, vec3(0.34, 0.66, 0.06));
    for (x, z) in [(1.0, -0.45), (1.0, 0.45), (-1.0, -0.45), (-1.0, 0.45)] {
        let window = vec3(x * (wide + 0.01), 0.58, z);
        model.block((WINDOW, Layer::Solid), frame, window, vec3(0.05, 0.34, 0.34));
    }
}

/// Ein Acker: Erde mit Reihen von Getreide, Kohl oder Raps.
fn add_field(model: &mut Model<Coat>, frame: Mat4, [wide, long]: [f32; 2], number: usize) {
    let crops = [WHEAT, palette::shade(PINE, 1.7), RAPE, palette::shade(WHEAT, 0.75)];
    let crop = crops.get(number % crops.len()).copied().unwrap_or(WHEAT);
    let mut plate = |size: Vec2, x: f32, lift: f32, color: Color| {
        let half = size / 2.0;
        let corners = [(-1.0, -1.0), (1.0, -1.0), (1.0, 1.0), (-1.0, 1.0)]
            .map(|(side, end)| vec3(x + side * half.x, lift, end * half.y));
        let mut shape = Shape::default();
        super::track::face(&mut shape, corners, Vec3::Y);
        model.add((color, Layer::Ground), &shape, frame);
    };
    plate(vec2(wide, long), 0.0, 0.022, SOIL);
    let rows = (wide / 0.62) as u8;
    let step = wide / f32::from(rows.max(1));
    for row in 0..rows {
        let x = (f32::from(row) + 0.5) * step - wide / 2.0;
        let tone = palette::shade(crop, if row.is_multiple_of(2) { 1.0 } else { 0.88 });
        plate(vec2(0.62 * step, long - 0.3), x, 0.03, tone);
    }
}

/// Äcker neben der Strecke.
pub(super) fn add_fields(model: &mut Model<Coat>, layout: Layout) {
    let fields = layout.track().map_or(&[][..], |track| track.fields);
    for (number, &(x, y, wide, long)) in fields.iter().enumerate() {
        let frame = Mat4::from_translation(layout::ground(Position { x, y }));
        add_field(model, frame, [wide, long], number);
    }
}

/// Höfe, Äcker und Windmühlen hinter dem Rand; `around` wie bei [`add_mountains`].
pub(super) fn add_farms(model: &mut Model<Coat>, around: impl Fn(f32, f32) -> Vec3) {
    const COUNT: usize = 22;
    for number in 0..COUNT {
        let share = (number as f32 + 0.3 * grain(number, 111)) / COUNT as f32;
        let (near, far) = (around(share, 3.0), around(share, 13.0));
        let out = (far - near).normalize_or(Vec3::Z);
        let turn = Quat::from_rotation_y(out.x.atan2(out.z));
        let at = |outset: f32| Mat4::from_rotation_translation(turn, around(share, outset));
        match number % 4 {
            0 => add_house(model, at(8.5) * Mat4::from_rotation_y(2.6), number, 1.7),
            2 if number % 8 == 2 => add_mill(model, at(8.0) * Mat4::from_rotation_y(3.0)),
            _ => {
                let size = [6.5 + 2.0 * grain(number, 112), 7.0];
                add_field(model, at(8.0), size, number);
            }
        }
    }
}

fn add_mill(model: &mut Model<Coat>, frame: Mat4) {
    let tower = Shape::turned(&[vec2(0.85, 4.2), vec2(1.35, 0.0)], 10);
    model.add((WALL, Layer::Solid), &tower, frame);
    let cap = Shape::turned(&[vec2(0.0, 1.0), vec2(1.0, 0.0)], 10);
    model.add((TILES, Layer::Solid), &cap, frame * Mat4::from_translation(Vec3::Y * 4.2));
    let hub = frame * Mat4::from_translation(vec3(0.0, 4.2, 1.15));
    for blade in 0..4_u8 {
        let turn = hub * Mat4::from_rotation_z(0.4 + f32::from(blade) * TAU / 4.0);
        let spar = vec3(0.0, 1.4, 0.0);
        model.block((palette::shade(WOOD, 0.6), Layer::Solid), turn, spar, vec3(0.1, 2.8, 0.08));
        let cloth = vec3(0.3, 1.65, 0.0);
        model.block((IVORY, Layer::Solid), turn, cloth, vec3(0.5, 2.1, 0.04));
    }
}

/// Berge mit Schnee ringsum; `around` liefert eine Stelle bei diesem Anteil des Umfangs und in
/// diesem Abstand vom Rand.
pub(super) fn add_mountains(model: &mut Model<Coat>, around: impl Fn(f32, f32) -> Vec3) {
    const COUNT: usize = 34;
    for number in 0..COUNT {
        let size = 10.0 + 9.0 * grain(number, 91);
        let share = (number as f32 + 0.6 * grain(number, 92)) / COUNT as f32;
        let place = around(share, 15.0 + 0.55 * size + 5.0 * grain(number, 93)) - Vec3::Y * 0.4;
        let spin = Quat::from_rotation_y(grain(number, 94) * TAU);
        let scale = vec3(1.5 * size, 0.85 * size, 1.3 * size);
        let frame = Mat4::from_scale_rotation_translation(scale, spin, place);
        let tone = palette::mix(ROCK, STONE, 0.4 * grain(number, 95));
        let slope = Shape::turned(&[vec2(0.17, 0.68), vec2(0.32, 0.4), vec2(0.5, 0.0)], 9);
        model.add((palette::shade(tone, 0.8), Layer::Solid), &slope, frame);
        let peak = Shape::turned(&[vec2(0.0, 1.0), vec2(0.172, 0.68)], 9);
        model.add((SNOW, Layer::Solid), &peak, frame);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn meadow_and_shore_leave_no_gap_above_the_water() {
        let layout = Layout::Lake;
        let lake = Lake::new(layout).unwrap();
        let mut shore = Model::default();
        lake.add_shore(&mut shore, PINE, 0.0);
        let area = |shape: &Shape| -> f32 {
            let at = |index: u16| shape.points()[usize::from(index)].position;
            let flat = |[a, b, c]: [u16; 3]| (at(b) - at(a)).cross(at(c) - at(a)).y / 2.0;
            shape.indices().as_chunks::<3>().0.iter().map(|&corners| flat(corners)).sum()
        };
        let land: f32 = shore.parts.iter().map(|(_, shape)| area(shape)).sum();
        let water: f32 = lake.water.iter().map(area).sum();
        let (width, height) = layout.size();
        // Unter dem Ufer reicht das Wasser etwas weiter; zusammen decken sie alles.
        assert!(land + water > width * height, "{land} + {water}");
        assert!(Lake::new(Layout::Dirt).is_none());
    }

    #[test]
    fn boats_float_beside_the_bridges() {
        let track = Layout::Lake.track().unwrap();
        for (x, y, _) in BOATS {
            let at = Position { x, y };
            assert!(Layout::Lake.earth(at).height < WATER_LEVEL - 0.3, "{at:?}");
            assert!(track.distance(at) > track.width / 2.0 + 1.0, "{at:?}");
        }
    }
}
