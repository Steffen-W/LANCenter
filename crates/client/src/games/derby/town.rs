//! Stadt, Tankstelle und Raffinerie: Häuser, Skyline und alles, was sich kaputt fahren lässt.

use std::f32::consts::{FRAC_PI_2, TAU};

use lancenter_derby::{Block, BlockKind, Fixture, FixtureKind, Layout, Ruins, Site};
use macroquad::prelude::*;

use super::{
    layout,
    render::{Model, STEEL},
    track::face,
};
use crate::scene::{
    Body, Layer, Paint, Shape, Stage, grain,
    palette::{self, COAL, FLAME_CORE, IVORY, STONE, WARNING, WOOD},
    pose,
};

type Coat = (Color, Layer);

pub(super) const BRICK: Color = Color::new(0.62, 0.32, 0.25, 1.0);
const PLASTER: Color = Color::new(0.72, 0.68, 0.60, 1.0);
const SLATE: Color = Color::new(0.30, 0.32, 0.38, 1.0);
const SIGNAL: Color = Color::new(0.80, 0.24, 0.20, 1.0);
const TEAL: Color = Color::new(0.20, 0.52, 0.55, 1.0);
const LIT: Color = Color::new(1.0, 0.85, 0.52, 1.0);
const UNLIT: Color = Color::new(0.16, 0.20, 0.29, 1.0);
pub(super) const GLASS: Color = Color::new(0.62, 0.86, 0.95, 1.0);
pub(super) const WATER: Color = Color::new(0.50, 0.74, 0.92, 1.0);

/// Höhe des Lichts einer Laterne und wie weit es über die Straße ragt.
const LAMP_HEIGHT: f32 = 2.75;
/// Was über die Fahrt ragt, hängt höher als die mitfahrende Kamera.
const OVERHEAD: f32 = 5.2;
/// Weiter weg sind Laternen nicht mehr als einzelne Lichter zu erkennen.
const VISIBLE: f32 = 40.0;

/// Lage von etwas Zerstörbarem auf dem Boden: x läuft von einem Ende zum anderen. Dazu seine Länge.
fn stand(fixture: &Fixture, number: usize) -> (Mat4, f32) {
    let [from, to] = [fixture.from, fixture.to].map(layout::ground);
    let way = to - from;
    let length = way.length();
    // Rundes steht jedes etwas anders da.
    let turn = if length > 0.01 { (-way.z).atan2(way.x) } else { (grain(number, 201) - 0.5) * 0.7 };
    (Mat4::from_rotation_translation(Quat::from_rotation_y(turn), from.lerp(to, 0.5)), length)
}

/// Körper aus vielen Teilen in einer gemeinsamen Lage.
struct Builder<'a> {
    model: &'a mut Model<Coat>,
    frame: Mat4,
}

impl Builder<'_> {
    fn block(&mut self, color: Color, center: Vec3, size: Vec3) {
        self.model.block((color, Layer::Solid), self.frame, center, size);
    }

    fn shape(&mut self, color: Color, shape: &Shape, pose: Mat4) {
        self.model.add((color, Layer::Solid), shape, self.frame * pose);
    }

    /// Stehender Zylinder mit dem Fuß in der Höhe `foot`.
    fn column(&mut self, color: Color, radius: f32, [foot, height]: [f32; 2], at: Vec2) {
        let place = Mat4::from_translation(vec3(at.x, foot + height / 2.0, at.y));
        let segments = if radius > 0.6 { 18 } else { 8 };
        let bevel = (0.15 * radius).min(0.08);
        self.shape(color, &Shape::cylinder(radius, height, bevel, segments), place);
    }

    /// Liegender Zylinder entlang x.
    fn tube(&mut self, color: Color, radius: f32, [from, to]: [f32; 2], height: f32) {
        let turn = Quat::from_rotation_z(FRAC_PI_2);
        let middle = vec3(f32::midpoint(from, to), height, 0.0);
        let tube = Shape::cylinder(radius, to - from, 0.02, 8);
        self.shape(color, &tube, Mat4::from_rotation_translation(turn, middle));
    }

    /// Mehrere kleine Brocken um die Mitte.
    fn rubble(&mut self, color: Color, (count, reach): (usize, Vec2), size: f32, seed: usize) {
        for number in 0..count {
            let key = seed * 31 + number;
            let [x, z, spin, part] = [211, 212, 213, 214].map(|salt| grain(key, salt));
            let size = size * (0.5 + 0.8 * part);
            let at = vec3((2.0 * x - 1.0) * reach.x, 0.35 * size, (2.0 * z - 1.0) * reach.y);
            let turn = Quat::from_euler(EulerRot::YXZ, spin * TAU, 0.5 * part, 0.4 * x);
            let piece = Shape::block(vec3(size, 0.55 * size, 0.7 * size), 0.1 * size);
            let tone = palette::shade(color, 0.75 + 0.4 * part);
            self.shape(tone, &piece, Mat4::from_rotation_translation(turn, at));
        }
    }
}

/// Alles Zerstörbare in dem Zustand, in dem es gerade ist. Neu gebaut wird nur, wenn sich daran
/// etwas ändert.
pub(super) struct Fixtures {
    site: &'static Site,
    shown: Ruins,
    /// Je Stück ein eigener Körper, damit nur gezeichnet wird, was in Sicht ist.
    models: Vec<Model<Coat>>,
    /// Durchscheinendes einzeln, denn es wird nach Entfernung sortiert.
    pane: Shape,
}

impl Fixtures {
    pub(super) fn new(layout: Layout) -> Option<Self> {
        let site = layout.site()?;
        let build = |(number, fixture)| model(fixture, number, false);
        let models = site.fixtures.iter().enumerate().map(build).collect();
        let pane = Shape::block(Vec3::ONE, 0.0);
        Some(Self { site, shown: Ruins::default(), models, pane })
    }

    /// Alle Körper, für Grenzen beim Zeichnen.
    #[cfg(test)]
    pub(super) fn parts(&self) -> impl Iterator<Item = &(Coat, Shape)> {
        self.models.iter().flat_map(|model| &model.parts)
    }

    pub(super) fn draw(
        &mut self,
        stage: &mut Stage,
        ruins: Ruins,
        (target, far): (Vec3, f32),
        paint: impl Fn(Coat) -> Paint,
    ) {
        for (number, (fixture, body)) in self.site.fixtures.iter().zip(&mut self.models).enumerate()
        {
            let ruined = ruins.contains(number);
            if ruined != self.shown.contains(number) {
                *body = model(fixture, number, ruined);
            }
            let (frame, length) = stand(fixture, number);
            let place = frame.w_axis.truncate();
            let distance = place.distance(target);
            if distance > far {
                continue;
            }
            body.draw(stage, Mat4::IDENTITY, &paint);
            let radius = fixture.kind.radius();
            if length < 0.01 && !ruined {
                stage.shadow(place + Vec3::Y * 0.02, Vec2::splat(1.3 * radius + 0.1), 0.42);
            }
            match fixture.kind {
                FixtureKind::Pane if !ruined => {
                    let size = vec3(length - 0.08, 1.4, 0.05);
                    let glass = frame * pose(Vec3::Y * 0.78, size);
                    stage.shape(&self.pane, glass, Paint::ghost(GLASS, 0.28));
                }
                FixtureKind::Lamp if !ruined && distance < far.min(VISIBLE) => {
                    let light = place + Vec3::Y * LAMP_HEIGHT;
                    let bulb = pose(light, vec3(0.34, 0.2, 0.34));
                    stage.body(Body::Sphere, bulb, Paint::glowing(FLAME_CORE, 1.0));
                    stage.halo(light, 1.7, FLAME_CORE, 0.34);
                }
                FixtureKind::Booth if !ruined && distance < far.min(VISIBLE) => {
                    stage.halo(place + Vec3::Y * 1.2, 1.0, FLAME_CORE, 0.16);
                }
                _ => {}
            }
        }
        self.shown = ruins;
    }
}

fn model(fixture: &Fixture, number: usize, ruined: bool) -> Model<Coat> {
    let mut model = Model::default();
    let (frame, length) = stand(fixture, number);
    let mut builder = Builder { model: &mut model, frame };
    if ruined {
        ruin(&mut builder, fixture.kind, length, number);
    } else {
        intact(&mut builder, fixture.kind, length, number);
    }
    model
}

fn intact(to: &mut Builder, kind: FixtureKind, length: f32, number: usize) {
    let half = length / 2.0;
    let steel = palette::shade(STEEL, 0.8);
    match kind {
        FixtureKind::Pane => {
            for side in [-1.0, 1.0] {
                to.block(steel, vec3(side * half, 0.76, 0.0), vec3(0.08, 1.52, 0.12));
            }
            for height in [0.05, 1.52] {
                to.block(steel, Vec3::Y * height, vec3(length, 0.09, 0.12));
            }
        }
        FixtureKind::Fence => {
            for side in [-1.0, 1.0] {
                to.block(steel, vec3(side * (half - 0.05), 0.48, 0.0), vec3(0.08, 0.96, 0.08));
                let foot = vec3(side * (half - 0.05), 0.05, 0.0);
                to.block(palette::shade(STONE, 0.8), foot, vec3(0.22, 0.1, 0.5));
            }
            for height in [0.2, 0.55, 0.9] {
                to.block(steel, Vec3::Y * height, vec3(length, 0.05, 0.05));
            }
            let bars = (length / 0.4) as u8;
            for bar in 1..bars {
                let x = length * f32::from(bar) / f32::from(bars) - half;
                to.block(palette::shade(STEEL, 0.65), vec3(x, 0.55, 0.0), vec3(0.03, 0.7, 0.03));
            }
            to.block(WARNING, Vec3::Y * 0.72, vec3(0.5, 0.26, 0.07));
        }
        FixtureKind::Wall => {
            for row in 0..4_u8 {
                let bricks = (length / 0.5).round().max(1.0);
                let wide = length / bricks;
                for brick in 0..bricks as u8 {
                    let key = number * 64 + usize::from(row) * 8 + usize::from(brick);
                    let shift = if row.is_multiple_of(2) { 0.25 } else { 0.75 };
                    let x = (f32::from(brick) + shift) * wide - half;
                    let tone = palette::shade(BRICK, 0.8 + 0.35 * grain(key, 221));
                    let size = vec3(wide - 0.03, 0.22, 0.4);
                    to.block(tone, vec3(x, 0.12 + 0.235 * f32::from(row), 0.0), size);
                }
            }
        }
        FixtureKind::Pipe => {
            to.tube(palette::shade(TEAL, 1.1), 0.2, [-half, half], 0.4);
            for x in [-half + 0.1, half - 0.1] {
                to.tube(WARNING, 0.25, [x - 0.06, x + 0.06], 0.4);
                to.block(palette::shade(STONE, 0.7), vec3(x, 0.12, 0.0), vec3(0.16, 0.24, 0.5));
            }
        }
        FixtureKind::Stall => stall(to, number),
        FixtureKind::Booth => {
            to.block(palette::shade(SIGNAL, 0.8), Vec3::Y * 0.08, vec3(0.78, 0.16, 0.78));
            for (x, z) in [(-1.0, -1.0), (1.0, -1.0), (-1.0, 1.0), (1.0, 1.0)] {
                to.block(SIGNAL, vec3(0.33 * x, 0.8, 0.33 * z), vec3(0.1, 1.4, 0.1));
            }
            to.block(palette::mix(LIT, GLASS, 0.35), Vec3::Y * 0.85, vec3(0.6, 1.15, 0.6));
            to.block(SIGNAL, Vec3::Y * 1.55, vec3(0.84, 0.2, 0.84));
        }
        FixtureKind::Lamp => {
            to.column(palette::shade(STEEL, 0.5), 0.13, [0.0, 0.3], Vec2::ZERO);
            to.column(palette::shade(STEEL, 0.55), 0.06, [0.3, LAMP_HEIGHT - 0.3], Vec2::ZERO);
            let cap = pose(Vec3::Y * (LAMP_HEIGHT + 0.12), vec3(0.46, 0.12, 0.46));
            to.shape(COAL, &Shape::cylinder(0.5, 1.0, 0.1, 8), cap);
        }
        FixtureKind::Hydrant => {
            to.column(SIGNAL, 0.17, [0.0, 0.45], Vec2::ZERO);
            to.column(palette::shade(SIGNAL, 0.8), 0.22, [0.0, 0.08], Vec2::ZERO);
            let cap = pose(Vec3::Y * 0.46, vec3(0.36, 0.3, 0.36));
            to.shape(palette::shade(SIGNAL, 1.15), &Shape::sphere(0.5, 8), cap);
            to.block(IVORY, Vec3::Y * 0.32, vec3(0.5, 0.12, 0.12));
        }
        FixtureKind::Pump => {
            to.block(palette::shade(STONE, 0.8), Vec3::Y * 0.06, vec3(0.86, 0.12, 0.7));
            to.block(SIGNAL, Vec3::Y * 0.6, vec3(0.6, 0.98, 0.42));
            to.block(IVORY, Vec3::Y * 1.14, vec3(0.66, 0.2, 0.48));
            for side in [-1.0, 1.0] {
                let screen = vec3(0.0, 0.8, side * 0.2);
                to.block(LIT, screen, vec3(0.4, 0.24, 0.06));
                to.block(COAL, vec3(side * 0.33, 0.6, 0.0), vec3(0.08, 0.5, 0.12));
            }
        }
        FixtureKind::Tank => tank(to),
    }
}

fn stall(to: &mut Builder, number: usize) {
    let cloth = palette::shade(palette::seat(number % 7), 0.85);
    for (x, z) in [(-0.55, -0.45), (0.55, -0.45), (-0.55, 0.45), (0.55, 0.45)] {
        let post = vec3(x, 0.7, z);
        to.block(palette::shade(WOOD, 0.6), post, vec3(0.07, 1.4, 0.07));
    }
    to.block(WOOD, Vec3::Y * 0.55, vec3(1.25, 0.1, 1.0));
    to.block(palette::shade(WOOD, 0.75), Vec3::Y * 0.27, vec3(1.1, 0.46, 0.85));
    // Ware in bunten Haufen.
    for (index, x) in [-0.4, 0.0, 0.4].into_iter().enumerate() {
        let tone = [SIGNAL, WARNING, palette::GOOD];
        let tone = tone.get((index + number) % 3).copied().unwrap_or(WARNING);
        let heap = pose(vec3(x, 0.63, 0.1), vec3(0.34, 0.26, 0.5));
        to.shape(tone, &Shape::sphere(0.5, 8), heap);
    }
    for stripe in 0..5_u8 {
        let x = (f32::from(stripe) - 2.0) * 0.28;
        let tone = if stripe.is_multiple_of(2) { cloth } else { IVORY };
        let tilt = Mat4::from_rotation_translation(Quat::from_rotation_x(0.22), vec3(x, 1.45, 0.0));
        to.shape(tone, &Shape::block(vec3(0.28, 0.06, 1.35), 0.01), tilt);
    }
}

fn tank(to: &mut Builder) {
    let steel = palette::shade(STEEL, 0.8);
    to.column(palette::shade(STONE, 0.7), 1.1, [0.0, 0.14], Vec2::ZERO);
    to.column(palette::shade(IVORY, 0.95), 1.02, [0.14, 1.5], Vec2::ZERO);
    to.column(SIGNAL, 1.05, [0.95, 0.26], Vec2::ZERO);
    let dome = pose(Vec3::Y * 1.62, vec3(2.0, 0.55, 2.0));
    to.shape(palette::shade(IVORY, 0.85), &Shape::sphere(0.5, 16), dome);
    to.column(COAL, 0.14, [1.8, 0.16], Vec2::ZERO);
    for rung in 0..6_u8 {
        let step = vec3(0.0, 0.3 + 0.23 * f32::from(rung), 1.05);
        to.block(palette::shade(STEEL, 0.6), step, vec3(0.34, 0.04, 0.06));
    }
    to.column(steel, 0.05, [0.0, 1.7], vec2(0.17, 1.05));
    to.column(steel, 0.05, [0.0, 1.7], vec2(-0.17, 1.05));
}

/// Was davon übrig bleibt. Es ist so flach, dass Autos darüber hinwegrollen.
fn ruin(to: &mut Builder, kind: FixtureKind, length: f32, number: usize) {
    let half = length / 2.0;
    let steel = palette::shade(STEEL, 0.6);
    let lean = grain(number, 231) - 0.5;
    match kind {
        FixtureKind::Pane => {
            for side in [-1.0, 1.0] {
                to.block(steel, vec3(side * half, 0.2, 0.0), vec3(0.08, 0.4, 0.12));
            }
            to.block(steel, Vec3::Y * 0.03, vec3(length, 0.06, 0.12));
            let shards = palette::mix(GLASS, WHITE, 0.3);
            to.rubble(shards, (12, vec2(half, 0.9)), 0.15, number);
        }
        FixtureKind::Fence => {
            let old = to.frame;
            let turn = Quat::from_rotation_y(0.3 * lean) * Quat::from_rotation_x(1.45);
            to.frame *= Mat4::from_rotation_translation(turn, vec3(0.0, 0.07, 0.2 * lean));
            intact(to, kind, length, number);
            to.frame = old;
        }
        FixtureKind::Wall => {
            to.block(palette::shade(BRICK, 0.7), Vec3::Y * 0.06, vec3(length, 0.12, 0.36));
            to.rubble(BRICK, (14, vec2(half, 1.1)), 0.26, number);
        }
        FixtureKind::Pipe => {
            let tone = palette::shade(TEAL, 0.8);
            to.tube(tone, 0.2, [-half, -0.4 * half], 0.2);
            to.tube(tone, 0.2, [0.45 * half, half], 0.2);
            to.rubble(TEAL, (5, vec2(0.6, 0.7)), 0.18, number);
        }
        FixtureKind::Stall => {
            let cloth = palette::shade(palette::seat(number % 7), 0.7);
            to.rubble(WOOD, (10, vec2(0.9, 0.9)), 0.3, number);
            to.block(cloth, vec3(0.2 * lean, 0.05, 0.0), vec3(1.2, 0.05, 0.9));
            to.rubble(WARNING, (6, vec2(1.1, 1.1)), 0.14, number + 500);
        }
        FixtureKind::Booth => {
            let tone = palette::shade(SIGNAL, 0.7);
            to.block(tone, Vec3::Y * 0.05, vec3(0.78, 0.1, 0.78));
            to.rubble(tone, (6, vec2(0.9, 0.9)), 0.26, number);
            to.rubble(GLASS, (7, vec2(1.0, 1.0)), 0.13, number + 500);
        }
        FixtureKind::Lamp => {
            let turn = Quat::from_rotation_y(lean * TAU);
            to.column(steel, 0.13, [0.0, 0.2], Vec2::ZERO);
            to.frame *= Mat4::from_quat(turn);
            to.tube(steel, 0.06, [0.15, 2.6], 0.08);
            to.block(COAL, vec3(2.7, 0.09, 0.0), vec3(0.2, 0.16, 0.36));
        }
        FixtureKind::Hydrant => {
            to.column(palette::shade(SIGNAL, 0.6), 0.2, [0.0, 0.1], Vec2::ZERO);
            to.block(SIGNAL, vec3(0.7, 0.12, 0.6 * lean), vec3(0.4, 0.22, 0.24));
        }
        FixtureKind::Pump => {
            to.block(palette::shade(STONE, 0.45), Vec3::Y * 0.06, vec3(0.86, 0.12, 0.7));
            to.block(palette::shade(COAL, 1.2), Vec3::Y * 0.2, vec3(0.5, 0.2, 0.36));
            to.rubble(palette::mix(SIGNAL, COAL, 0.6), (7, vec2(1.2, 1.2)), 0.22, number);
        }
        FixtureKind::Tank => {
            to.column(palette::shade(COAL, 1.1), 1.1, [0.0, 0.1], Vec2::ZERO);
            let shell = palette::mix(IVORY, COAL, 0.72);
            for piece in 0..9_u8 {
                let old = to.frame;
                to.frame *= Mat4::from_rotation_y(f32::from(piece) / 9.0 * TAU);
                let high = 0.12 + 0.2 * grain(number * 9 + usize::from(piece), 232);
                to.block(shell, vec3(0.0, high / 2.0, 1.0), vec3(0.66, high, 0.08));
                to.frame = old;
            }
            to.rubble(shell, (12, vec2(1.9, 1.9)), 0.34, number);
        }
    }
}

// ----- Häuser -----

/// Je Haus ein Körper, damit jedes einzeln durchscheinen kann, wenn es das Auto verdeckt.
pub(super) fn blocks(layout: Layout) -> Vec<Model<Coat>> {
    let blocks = layout.site().map_or(&[][..], |site| &site.blocks);
    blocks.iter().enumerate().map(|(number, block)| house(block, number)).collect()
}

/// Ob ein Haus zwischen zwei Stellen steht.
pub(super) fn stands_between(block: &Block, from: Vec3, to: Vec3) -> bool {
    let (low, high) = (layout::ground(block.low), layout::ground(block.high));
    let high = high + Vec3::Y * (block.height + 0.4);
    let (mut start, mut end) = (0.0_f32, 1.0_f32);
    for axis in 0..3 {
        let (at, way) = (from[axis], to[axis] - from[axis]);
        if way.abs() < 1e-5 {
            if at < low[axis] || at > high[axis] {
                return false;
            }
            continue;
        }
        let (a, b) = ((low[axis] - at) / way, (high[axis] - at) / way);
        (start, end) = (start.max(a.min(b)), end.min(a.max(b)));
    }
    start < end
}

fn house(block: &Block, number: usize) -> Model<Coat> {
    let mut model = Model::default();
    let [low, high] = [block.low, block.high].map(layout::ground);
    let size = (high - low) + Vec3::Y * block.height;
    let frame = Mat4::from_translation((low + high) / 2.0);
    let mut to = Builder { model: &mut model, frame };
    let middle = Vec3::Y * size.y / 2.0;
    match block.kind {
        BlockKind::House => {
            let tones = [BRICK, PLASTER, palette::shade(TEAL, 0.8), STONE];
            let tone = palette::shade(tones.get(number % 4).copied().unwrap_or(BRICK), 0.8);
            to.block(tone, middle, size);
            // Attika und Sims.
            let ledge = palette::shade(tone, 1.25);
            to.block(ledge, Vec3::Y * (size.y + 0.05), vec3(size.x + 0.02, 0.14, size.z + 0.02));
            to.block(SLATE, Vec3::Y * (size.y + 0.1), vec3(size.x - 0.4, 0.1, size.z - 0.4));
            windows(&mut to, size, (number, 0.55), [1.15, 0.9]);
            roof(&mut to, size, number);
        }
        BlockKind::Shop => {
            let tone = palette::shade(PLASTER, 0.9);
            to.block(tone, middle, size);
            let signs = [TEAL, SIGNAL, palette::shade(palette::ACCENT, 0.9)];
            let sign = signs.get(number % 3).copied().unwrap_or(TEAL);
            let band = vec3(size.x + 0.04, 0.34, size.z + 0.04);
            to.block(sign, Vec3::Y * (size.y - 0.2), band);
            to.block(SLATE, Vec3::Y * (size.y + 0.02), vec3(size.x - 0.3, 0.08, size.z - 0.3));
            if size.y > 2.0 {
                windows(&mut to, size - Vec3::Y * 0.5, (number, 0.85), [1.5, 1.2]);
            }
            if size.x > 3.0 {
                roof(&mut to, size, number);
            }
        }
        BlockKind::Hall => {
            let tone = palette::shade(STEEL, 0.62);
            to.block(tone, middle, size);
            ribs(&mut to, palette::shade(STEEL, 0.75), size, 0.8);
            let stripe = vec3(size.x + 0.1, 0.22, size.z + 0.1);
            to.block(WARNING, Vec3::Y * (size.y - 0.35), stripe);
            // Sheddach mit Oberlichtern.
            let teeth = (size.x / 2.4).round().max(1.0);
            let wide = size.x / teeth;
            for tooth in 0..teeth as u8 {
                let x = (f32::from(tooth) + 0.5) * wide - size.x / 2.0;
                let (left, right) = (x - wide / 2.0, x + wide / 2.0);
                let (z, y) = (size.z / 2.0, size.y);
                let mut slope = Shape::default();
                let top = y + 0.7;
                let corners = [
                    vec3(left, y, -z),
                    vec3(right, top, -z),
                    vec3(right, top, z),
                    vec3(left, y, z),
                ];
                face(&mut slope, corners, vec3(-0.7, wide, 0.0).normalize());
                for side in [-1.0, 1.0] {
                    let gable = [vec3(left, y, side * z), vec3(right, y, side * z)];
                    let peak = vec3(right, top, side * z);
                    face(&mut slope, [gable[0], gable[1], peak, peak], Vec3::Z * side);
                }
                to.shape(palette::shade(STEEL, 0.5), &slope, Mat4::IDENTITY);
                let mut light = Shape::default();
                let corners = [
                    vec3(right, y, -z),
                    vec3(right, y, z),
                    vec3(right, top, z),
                    vec3(right, top, -z),
                ];
                face(&mut light, corners, Vec3::X);
                to.shape(palette::shade(LIT, 0.9), &light, Mat4::IDENTITY);
            }
        }
        BlockKind::Container => {
            let tones = [BRICK, TEAL, palette::shade(palette::BOARD, 0.8), WARNING];
            for level in 0..(size.y / 1.25).round().max(1.0) as u8 {
                let tone = tones.get((number + usize::from(level)) % 4).copied().unwrap_or(BRICK);
                let tone = palette::shade(tone, 0.85);
                let tall = vec3(size.x, 1.26, size.z);
                let old = to.frame;
                to.frame *= Mat4::from_translation(Vec3::Y * 1.3 * f32::from(level));
                to.block(tone, Vec3::Y * 0.63, tall);
                ribs(&mut to, palette::shade(tone, 0.8), tall, 0.45);
                to.frame = old;
            }
        }
    }
    model
}

/// Senkrechte Rippen auf allen vier Seiten.
fn ribs(to: &mut Builder, tone: Color, size: Vec3, gap: f32) {
    let half = size / 2.0;
    let mut shape = Shape::default();
    let mut add = |along: Vec3, out: Vec3, (length, away): (f32, f32)| {
        let count = (length / gap).round().max(1.0);
        for rib in 0..count as u8 {
            let middle = along * ((f32::from(rib) + 0.5) * length / count - length / 2.0);
            let at = |side: f32, height: f32| {
                middle + along * side * 0.16 * gap + out * (away + 0.03) + Vec3::Y * height
            };
            let (low, high) = (0.12, size.y - 0.12);
            face(&mut shape, [at(-1.0, low), at(1.0, low), at(1.0, high), at(-1.0, high)], out);
        }
    };
    for side in [-1.0, 1.0] {
        add(Vec3::X, Vec3::Z * side, (size.x, half.z));
        add(Vec3::Z, Vec3::X * side, (size.z, half.x));
    }
    to.shape(tone, &shape, Mat4::IDENTITY);
}

/// Fenster in Reihen auf allen vier Seiten; `lit` ist der Anteil, in dem Licht brennt.
fn windows(to: &mut Builder, size: Vec3, (seed, lit): (usize, f32), [across, up]: [f32; 2]) {
    let (mut bright, mut dark) = (Shape::default(), Shape::default());
    let half = size / 2.0;
    let rows = (size.y / up) as u8;
    for (side, (along, out, length, away)) in [
        (Vec3::X, Vec3::Z, size.x, half.z),
        (Vec3::X, Vec3::NEG_Z, size.x, half.z),
        (Vec3::Z, Vec3::X, size.z, half.x),
        (Vec3::Z, Vec3::NEG_X, size.z, half.x),
    ]
    .into_iter()
    .enumerate()
    {
        let columns = (length / across).floor().max(1.0);
        for (row, column) in
            (0..rows).flat_map(|row| (0..columns as u8).map(move |column| (row, column)))
        {
            let key = seed * 997 + side * 211 + usize::from(row) * 37 + usize::from(column);
            let x = (f32::from(column) + 0.5) * length / columns - length / 2.0;
            let y = (f32::from(row) + 0.55) * size.y / f32::from(rows);
            let (wide, tall) = (0.29 * across, 0.27 * up);
            let at = |i: f32, j: f32| {
                along * (x + i * wide) + out * (away + 0.02) + Vec3::Y * (y + j * tall)
            };
            let shape = if grain(key, 241) > lit { &mut dark } else { &mut bright };
            face(shape, [at(-1.0, -1.0), at(1.0, -1.0), at(1.0, 1.0), at(-1.0, 1.0)], out);
        }
    }
    for (shape, tone) in [(&bright, LIT), (&dark, UNLIT)] {
        if !shape.points().is_empty() {
            to.shape(tone, shape, Mat4::IDENTITY);
        }
    }
}

/// Lüfter, Kisten und ein Schornstein auf einem Flachdach.
fn roof(to: &mut Builder, size: Vec3, number: usize) {
    for item in 0..4_usize {
        let key = number * 8 + item;
        let [x, z, part] = [251, 252, 253].map(|salt| grain(key, salt));
        let at = vec3((x - 0.5) * 0.7 * size.x, size.y + 0.3, (z - 0.5) * 0.6 * size.z);
        if item == 0 {
            to.column(palette::shade(BRICK, 0.8), 0.2, [size.y, 0.9], vec2(at.x, at.z));
        } else {
            let tone = palette::shade(STEEL, 0.6 + 0.2 * part);
            to.block(tone, at, vec3(0.6 + 0.7 * part, 0.45, 0.6 + 0.4 * x));
        }
    }
}

// ----- Umgebung -----

/// Hochhäuser ringsum; `around` liefert eine Stelle bei diesem Anteil des Umfangs und in diesem
/// Abstand vom Rand.
pub(super) fn add_skyline(model: &mut Model<Coat>, around: impl Fn(f32, f32) -> Vec3, near: f32) {
    const COUNT: usize = 52;
    for number in 0..COUNT {
        let share = (number as f32 + 0.5 * grain(number, 261)) / COUNT as f32;
        let row = (number % 2) as f32;
        let place = around(share, near + 7.0 * row + 3.0 * grain(number, 262));
        let out = (around(share, near + 5.0) - around(share, near)).normalize_or(Vec3::Z);
        let turn = Quat::from_rotation_y(out.x.atan2(out.z));
        let tall = 5.0 + 5.0 * row + 9.0 * grain(number, 263).powi(2);
        let size = vec3(3.4 + 2.2 * grain(number, 264), tall, 3.6);
        let tone = palette::shade(
            palette::mix(SLATE, STONE, 0.5 * grain(number, 265)),
            0.6 + 0.3 * grain(number, 266),
        );
        let mut to = Builder { model, frame: Mat4::from_rotation_translation(turn, place) };
        to.block(tone, Vec3::Y * tall / 2.0, size);
        // Fenster nur dort, wo man hinsieht.
        let mut lit = Shape::default();
        let columns = (size.x / 0.8) as u8;
        for (row, column) in
            (0..(tall / 1.15) as u8).flat_map(|row| (0..columns).map(move |column| (row, column)))
        {
            let key = number * 331 + usize::from(row) * 13 + usize::from(column);
            if grain(key, 267) > 0.42 {
                continue;
            }
            let x = size.x / 2.0 - (f32::from(column) + 0.5) * size.x / f32::from(columns);
            let y = 0.8 + 1.15 * f32::from(row);
            let at = |i: f32, j: f32| vec3(x + 0.22 * i, y + 0.3 * j, -size.z / 2.0 - 0.02);
            let corners = [at(-1.0, -1.0), at(1.0, -1.0), at(1.0, 1.0), at(-1.0, 1.0)];
            face(&mut lit, corners, Vec3::NEG_Z);
        }
        if !lit.points().is_empty() {
            to.shape(palette::shade(LIT, 0.8), &lit, Mat4::IDENTITY);
        }
        if number % 5 == 0 {
            to.block(SLATE, Vec3::Y * (tall + 0.9), vec3(0.12, 1.8, 0.12));
        }
    }
}

/// Fackeln, deren Flamme immer brennt.
pub(super) type Torches = Vec<Vec3>;

/// Schornsteine, Kugeltanks und Kolonnen einer Raffinerie. Liefert die Spitzen der Fackeln.
pub(super) fn add_plant(model: &mut Model<Coat>, around: impl Fn(f32, f32) -> Vec3) -> Torches {
    const COUNT: usize = 40;
    let mut torches = Vec::new();
    for number in 0..COUNT {
        let share = (number as f32 + 0.4 * grain(number, 271)) / COUNT as f32;
        let place = around(share, 10.0 + 9.0 * grain(number, 272));
        let mut to = Builder { model, frame: Mat4::from_translation(place) };
        let tone = palette::shade(STEEL, 0.5 + 0.25 * grain(number, 273));
        match number % 5 {
            0 => {
                // Schornstein mit roten Ringen.
                let tall = 11.0 + 6.0 * grain(number, 274);
                let outline = [vec2(0.55, tall), vec2(1.1, 0.0)];
                to.shape(tone, &Shape::turned(&outline, 12), Mat4::IDENTITY);
                to.column(SIGNAL, 0.72, [tall - 1.8, 0.7], Vec2::ZERO);
                to.column(IVORY, 0.76, [tall - 2.6, 0.7], Vec2::ZERO);
                if number % 10 == 0 {
                    torches.push(place + Vec3::Y * (tall + 0.3));
                }
            }
            1 => {
                // Kugeltank auf Stelzen.
                let ball = Mat4::from_translation(Vec3::Y * 3.4);
                to.shape(palette::shade(IVORY, 0.8), &Shape::sphere(2.4, 16), ball);
                for leg in 0..6_u8 {
                    let (sin, cos) = (f32::from(leg) / 6.0 * TAU).sin_cos();
                    to.column(tone, 0.14, [0.0, 3.2], vec2(2.1 * cos, 2.1 * sin));
                }
            }
            2 => {
                to.column(palette::shade(IVORY, 0.7), 2.6, [0.0, 3.6], Vec2::ZERO);
                to.column(TEAL, 2.66, [2.4, 0.5], Vec2::ZERO);
            }
            3 => {
                // Kolonnen mit Bühnen und Rohren dazwischen.
                for (x, tall) in [(-1.6, 7.0), (0.0, 9.0), (1.6, 6.0)] {
                    to.column(tone, 0.6, [0.0, tall], vec2(x, 0.0));
                    for level in [0.35, 0.7] {
                        to.column(WARNING, 0.82, [level * tall, 0.14], vec2(x, 0.0));
                    }
                }
                to.tube(TEAL, 0.18, [-1.6, 1.6], 4.6);
                to.tube(TEAL, 0.18, [-1.6, 1.6], 2.0);
            }
            _ => {
                let size = vec3(6.0, 3.4, 4.4);
                to.block(palette::shade(SLATE, 0.8), Vec3::Y * 1.7, size);
                windows(&mut to, size, (number, 0.5), [1.3, 1.6]);
            }
        }
    }
    torches
}

/// Rahmen des Dachs über den Zapfsäulen. In der Mitte ist er offen, sonst verdeckte er sie; und
/// er hängt höher, als die mitfahrende Kamera schwebt.
pub(super) fn add_canopy(model: &mut Model<Coat>, layout: Layout) {
    let middle = layout::middle(layout);
    let mut to = Builder { model, frame: Mat4::from_translation(middle) };
    for pillar in layout.pillars() {
        let at = layout::ground(pillar.position) - middle;
        to.column(palette::shade(STEEL, 0.8), 0.18, [0.9, OVERHEAD - 0.8], vec2(at.x, at.z));
    }
    let (wide, deep, high) = (4.0, 2.4, OVERHEAD);
    for side in [-1.0, 1.0] {
        to.block(SIGNAL, vec3(0.0, high, side * deep), vec3(2.0 * wide + 0.3, 0.36, 0.26));
        to.block(IVORY, vec3(0.0, high - 0.12, side * (deep + 0.14)), vec3(2.0 * wide, 0.1, 0.03));
        to.block(SIGNAL, vec3(side * wide, high, 0.0), vec3(0.26, 0.36, 2.0 * deep));
    }
    to.block(palette::shade(STEEL, 0.7), Vec3::Y * high, vec3(2.0 * wide, 0.16, 0.2));
    to.block(palette::shade(STEEL, 0.7), Vec3::Y * high, vec3(0.2, 0.16, 2.0 * deep));
}

/// Stahlbögen auf den Dächern über der Passage durch das Kaufhaus.
pub(super) fn add_arcade(model: &mut Model<Coat>, layout: Layout) {
    let site = layout.site();
    let Some([north, south, ..]) = site.map(|site| &site.blocks[..]) else { return };
    let (from, to) = (layout::ground(north.high), layout::ground(south.low));
    let start = layout::ground(north.low).x;
    let gap = to.z - from.z;
    for arch in 0..6_u8 {
        let x = start + 0.4 + (from.x - start - 0.8) * f32::from(arch) / 5.0;
        let frame = Mat4::from_translation(vec3(x, OVERHEAD, from.z + gap / 2.0));
        let mut to = Builder { model, frame };
        to.block(palette::shade(STEEL, 0.75), Vec3::ZERO, vec3(0.14, 0.18, gap + 0.8));
        let tall = OVERHEAD - north.height;
        for side in [-1.0, 1.0] {
            let foot = vec3(0.0, -tall / 2.0, side * (gap / 2.0 + 0.33));
            to.block(palette::shade(STEEL, 0.65), foot, vec3(0.14, tall, 0.14));
        }
        to.block(LIT, Vec3::Y * -0.12, vec3(0.08, 0.06, 0.7 * gap));
    }
}

/// Brunnen auf dem Marktplatz.
pub(super) fn add_fountain(model: &mut Model<Coat>, place: Vec3, radius: f32) {
    let mut to = Builder { model, frame: Mat4::from_translation(place) };
    to.column(STONE, radius, [0.0, 0.5], Vec2::ZERO);
    to.column(palette::shade(WATER, 0.7), radius - 0.24, [0.3, 0.22], Vec2::ZERO);
    to.column(palette::shade(STONE, 1.1), 0.3, [0.4, 0.7], Vec2::ZERO);
    to.column(palette::shade(STONE, 1.15), 0.7, [0.98, 0.14], Vec2::ZERO);
    to.column(WATER, 0.6, [1.08, 0.06], Vec2::ZERO);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ruins_are_flat_and_everything_else_stands_as_high_as_it_blocks() {
        for kind in FixtureKind::ALL {
            let at = lancenter_derby::Position { x: 10.0, y: 10.0 };
            let long = matches!(
                kind,
                FixtureKind::Pane | FixtureKind::Fence | FixtureKind::Wall | FixtureKind::Pipe
            );
            let to = if long { lancenter_derby::Position { x: 12.0, ..at } } else { at };
            let fixture = Fixture { kind, from: at, to };
            let top = |ruined: bool| {
                let model = model(&fixture, 3, ruined);
                let points = model.parts.iter().flat_map(|(_, shape)| shape.points());
                points.map(|point| point.position.y).fold(0.0, f32::max)
            };
            assert!(top(true) < 0.45, "{kind:?}: {}", top(true));
            assert!((top(false) - kind.height()).abs() < 0.35, "{kind:?}: {}", top(false));
        }
    }

    #[test]
    fn a_house_hides_only_what_lies_behind_it() {
        let site = Layout::City.site().unwrap();
        let block = &site.blocks[0];
        let middle = layout::ground(block.low.lerp(block.high, 0.5));
        let beside = |x: f32, y: f32| middle + vec3(x, y, 0.0);
        assert!(stands_between(block, beside(-12.0, 1.0), beside(12.0, 1.0)));
        assert!(!stands_between(block, beside(-12.0, 9.0), beside(12.0, 9.0)), "darüber");
        assert!(!stands_between(block, beside(-12.0, 1.0), beside(-9.0, 1.0)), "davor");
    }
}
