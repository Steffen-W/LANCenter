//! Arena, Hindernisse und Schatten als Körper.

use std::{
    collections::{BTreeMap, HashMap},
    f32::consts::{FRAC_PI_2, TAU},
};

use lancenter_derby::{
    CarState, DECK, Layout, Mound, PlayerId, Position, Prop, PropKind, Ramp, State, Track,
};
use macroquad::prelude::*;

use super::{
    cars::{Exhibit, Fleet},
    effects::Effects,
    lake::{self, Lake},
    layout,
    town::{self, Fixtures, Torches},
    track,
};
use crate::{
    games::realtime::LEAP,
    scene::{
        Body, Layer, Paint, Shape, Spring, Stage, approach, grain,
        palette::{
            self, COAL, DUST, EMBER, FLAME, FLAME_CORE, FLOOR, IVORY, STONE, TABLE, WARNING, WOOD,
        },
        pose, pulse,
    },
};

const FLOOR_LIFT: f32 = 0.012;
const DECAL_LIFT: f32 = 0.02;
/// Bis hierhin um die Arena herum bleibt alles niedrig: Dort schwebt die mitfahrende Kamera
/// und sähe sonst nur die Rückseite einer Tribüne.
const CLEARING: f32 = 8.0;
/// Tiefe der Tribünen dahinter.
const STANDS: f32 = 4.4;

const GRAVEL: Color = Color::new(0.43, 0.385, 0.35, 1.0);
const EARTH: Color = Color::new(0.34, 0.29, 0.265, 1.0);
const CONCRETE: Color = Color::new(0.375, 0.39, 0.425, 1.0);
const ASPHALT: Color = Color::new(0.285, 0.305, 0.355, 1.0);
const PAVING: Color = Color::new(0.40, 0.41, 0.44, 1.0);
const MOSS: Color = Color::new(0.36, 0.47, 0.30, 1.0);
const RUBBER: Color = Color::new(0.155, 0.16, 0.19, 1.0);
const SIGNAL_RED: Color = Color::new(0.76, 0.26, 0.22, 1.0);
const RUST: Color = Color::new(0.58, 0.33, 0.22, 1.0);
pub(super) const STEEL: Color = Color::new(0.62, 0.66, 0.72, 1.0);

/// Alles, was für ein Bild der Arena nötig ist.
pub(super) struct Shot<'a> {
    pub state: &'a State,
    /// Autos, wie sie zu zeichnen sind, das eigene vorhergesagt.
    pub cars: &'a [CarState],
    pub props: &'a [Prop],
    pub me: Option<PlayerId>,
    pub effects: &'a Effects,
    /// Ort der Kamera.
    pub eye: Vec3,
    /// Wohin sie blickt, und ab welchem Abstand davon nichts mehr zu sehen ist.
    pub target: Vec3,
    pub far: f32,
    /// Ob nur die Arena von oben zu sehen ist und nicht, was weiter draußen steht.
    pub overview: bool,
    pub seconds: f32,
    pub time: f64,
}

/// Unbewegtes aus vielen Teilen. Was gleich angestrichen ist, bildet einen Körper; so kostet
/// auch eine Reifenmauer aus hundert Stapeln nur wenige Aufrufe.
#[derive(Debug, Clone)]
pub(super) struct Model<Skin> {
    pub(super) parts: Vec<(Skin, Shape)>,
}

impl<Skin> Default for Model<Skin> {
    fn default() -> Self {
        Self { parts: Vec::new() }
    }
}

impl<Skin: Copy + PartialEq> Model<Skin> {
    /// Mehr Ecken bekommt kein einzelner Körper, siehe [`Stage::shape`].
    const FULL: usize = 7000;

    pub(super) fn add(&mut self, skin: Skin, shape: &Shape, pose: Mat4) {
        let fits = |(other, body): &&mut (Skin, Shape)| {
            *other == skin && body.points().len() + shape.points().len() <= Self::FULL
        };
        if let Some((_, body)) = self.parts.iter_mut().find(fits) {
            body.append(shape, pose);
        } else {
            let mut body = Shape::default();
            body.append(shape, pose);
            self.parts.push((skin, body));
        }
    }

    /// Hängt einen Quader an, dessen Mitte in `pose` bei `center` liegt.
    pub(super) fn block(&mut self, skin: Skin, pose: Mat4, center: Vec3, size: Vec3) {
        let bevel = (size.min_element() * 0.2).min(0.05);
        self.add(skin, &Shape::block(size, bevel), pose * Mat4::from_translation(center));
    }

    pub(super) fn draw(&self, stage: &mut Stage, pose: Mat4, paint: impl Fn(Skin) -> Paint) {
        for (skin, shape) in &self.parts {
            stage.shape(shape, pose, paint(*skin));
        }
    }

    /// Dasselbe mit verschobenen Ecken; `bend` bekommt Stelle und Normale jeder Ecke.
    pub(super) fn bent(&self, bend: impl Fn(Vec3, Vec3) -> (Vec3, Vec3)) -> Self {
        let moved = |shape: &Shape| {
            let mut result = Shape::default();
            for point in shape.points() {
                let (position, normal) = bend(point.position, point.normal);
                result.point(position, normal);
            }
            for &[a, b, c] in shape.indices().as_chunks::<3>().0 {
                result.triangle(a, b, c);
            }
            result
        };
        Self { parts: self.parts.iter().map(|(skin, shape)| (*skin, moved(shape))).collect() }
    }
}

/// Anstrich von Unbewegtem.
type Coat = (Color, Layer);

/// Eine Arena samt Umgebung, einmal je Runde gebaut.
struct Ground {
    layout: Layout,
    /// Boden, Rand und Pfeiler.
    arena: Model<Coat>,
    /// Brücken in Abschnitten und danach jedes Haus, damit sie einzeln durchscheinen können, siehe
    /// [`Self::hides`].
    bridges: Vec<Model<Coat>>,
    /// Stützen der Brücken und Wald, auch in der Übersicht zu sehen.
    built: Model<Coat>,
    /// Kleine Lichter an Brücken.
    studs: Vec<Vec3>,
    lanterns: Vec<Vec3>,
    lake: Option<Lake>,
    /// Was sich kaputt fahren lässt.
    fixtures: Option<Fixtures>,
    torches: Torches,
    flame: Shape,
    /// Was so weit draußen steht, dass es die feste Übersicht nicht zeigt.
    beyond: Model<Coat>,
    /// Lampen auf den Flutlichtmasten.
    lamps: Vec<Vec3>,
}

/// Was die Darstellung von einem Hindernis behält.
#[derive(Debug, Clone, Copy)]
struct Shove {
    id: u8,
    place: Vec3,
    /// Richtung, in die es zuletzt geschoben wurde.
    towards: Vec3,
    travelled: f32,
    tilt: Spring,
    /// Fässer fallen um, sobald jemand sie kräftig anstößt, und rollen dann.
    lying: Spring,
    toppled: bool,
}

#[derive(Default)]
pub(super) struct Scenery {
    ground: Option<Ground>,
    round: u16,
    shoves: Vec<Shove>,
    pieces: Pieces,
    fleet: Fleet,
    /// Wie weit jeder Abschnitt der Brücken gerade durchscheint, von 0 bis 1.
    glassy: Vec<f32>,
}

/// Die beweglichen Hindernisse, mit dem Fuß im Ursprung.
struct Pieces {
    tyres: Model<Color>,
    crates: Model<Color>,
    /// Um die Mitte statt auf dem Boden, denn Fässer rollen.
    barrel: Model<Color>,
}

impl Default for Pieces {
    fn default() -> Self {
        let mut tyres = Model::default();
        for (level, tone) in [RUBBER, IVORY, RUBBER].into_iter().enumerate() {
            let lift = Mat4::from_translation(Vec3::Y * (0.13 + 0.25 * level as f32));
            tyres.add(palette::shade(tone, 0.9), &tyre(0.49, 0.25, 16), lift);
        }
        let mut crates = Model::default();
        let middle = Mat4::from_translation(Vec3::Y * 0.36);
        crates.block(palette::shade(WOOD, 0.82), middle, Vec3::ZERO, Vec3::splat(0.66));
        for (x, z) in [(-1.0, -1.0), (1.0, -1.0), (-1.0, 1.0), (1.0, 1.0)] {
            let post = vec3(0.31 * x, 0.0, 0.31 * z);
            crates.block(WOOD, middle, post, vec3(0.12, 0.72, 0.12));
        }
        for side in [-1.0, 1.0] {
            crates.block(WOOD, middle, vec3(0.31 * side, 0.31, 0.0), vec3(0.11, 0.11, 0.7));
            crates.block(WOOD, middle, vec3(0.0, 0.31, 0.31 * side), vec3(0.7, 0.11, 0.11));
        }
        let mut barrel = Model::default();
        let red = palette::mix(EMBER, SIGNAL_RED, 0.35);
        barrel.add(red, &Shape::cylinder(0.33, 0.82, 0.04, 16), Mat4::IDENTITY);
        barrel.add(WARNING, &Shape::cylinder(0.35, 0.2, 0.02, 16), Mat4::IDENTITY);
        for side in [-1.0, 1.0] {
            let hoop = Mat4::from_translation(Vec3::Y * 0.36 * side);
            barrel.add(palette::shade(red, 0.75), &Shape::cylinder(0.35, 0.06, 0.02, 16), hoop);
        }
        barrel.block(STEEL, Mat4::IDENTITY, vec3(0.14, 0.42, 0.0), vec3(0.12, 0.06, 0.12));
        Self { tyres, crates, barrel }
    }
}

impl Scenery {
    /// Vorschau der Fahrzeugwahl, siehe [`Fleet::exhibit`].
    pub(super) fn exhibit(
        &mut self,
        stage: &mut Stage,
        exhibits: &[Exhibit],
        seat: PlayerId,
        time: f64,
    ) {
        self.fleet.exhibit(stage, exhibits, seat, time);
    }

    pub(super) fn draw(&mut self, stage: &mut Stage, shot: &Shot) {
        let chosen = shot.state.layout;
        if self.ground.as_ref().is_none_or(|ground| ground.layout != chosen) {
            self.ground = Some(Ground::new(chosen));
        }
        if std::mem::replace(&mut self.round, shot.state.round) != shot.state.round {
            self.shoves.clear();
            self.fleet = Fleet::default();
        }
        // Ein See liegt tiefer als der Tisch und wäre sonst zugedeckt.
        let sunk = if chosen.basins().is_empty() { 0.0 } else { 3.0 };
        let table = layout::middle(chosen) - Vec3::Y * sunk;
        stage.floor(table, Vec2::splat(140.0), TABLE);
        if let Some(ground) = &mut self.ground {
            let own = shot.me.and_then(|me| shot.cars.iter().find(|car| car.id == me));
            let place = own.map(|own| layout::place(&own.body));
            let hidden = place.map_or(vec![], |place| ground.hides(shot.eye, place));
            self.glassy.resize(ground.bridges.len(), 0.0);
            for (number, glassy) in self.glassy.iter_mut().enumerate() {
                let wanted = f32::from(hidden.contains(&number));
                *glassy = approach(*glassy, wanted, 12.0, shot.seconds);
            }
            ground.draw(stage, shot, &self.glassy);
        }
        shot.effects.draw_tracks(stage);
        let own = shot.me.and_then(|me| shot.state.car(me));
        if let Some((track, own)) = chosen.track().zip(own) {
            track::draw_gates(stage, track, own, shot.time);
        }
        self.draw_props(stage, shot);
        self.fleet.draw(stage, shot);
        shot.effects.draw_debris(stage, shot.eye);
    }

    fn draw_props(&mut self, stage: &mut Stage, shot: &Shot) {
        self.shoves.retain(|shove| shot.props.iter().any(|prop| prop.id == shove.id));
        for prop in shot.props {
            let place = layout::ground(prop.spot.position()) + Vec3::Y * prop.height();
            let known = self.shoves.iter_mut().find(|shove| shove.id == prop.id);
            let shove = if let Some(shove) = known {
                shove.push(place, shot.seconds);
                *shove
            } else {
                let shove = Shove::resting(prop.id, place);
                self.shoves.push(shove);
                shove
            };
            let radius = prop.kind.radius();
            stage.shadow(place + DECAL_LIFT * Vec3::Y, Vec2::splat(radius * 1.35), 0.42);
            let (model, stand) = match prop.kind {
                PropKind::Tyres => (&self.pieces.tyres, shove.leaning()),
                PropKind::Crate => (&self.pieces.crates, shove.leaning()),
                PropKind::Barrel => (&self.pieces.barrel, shove.rolling()),
            };
            model.draw(stage, stand, Paint::solid);
        }
    }
}

impl Shove {
    fn resting(id: u8, place: Vec3) -> Self {
        // Jedes steht etwas anders da.
        let (sin, cos) = (grain(usize::from(id), 3) * TAU).sin_cos();
        let towards = vec3(sin, 0.0, cos);
        let (tilt, lying) = (Spring::default(), Spring::default());
        Self { id, place, towards, travelled: 0.0, tilt, lying, toppled: false }
    }

    fn push(&mut self, place: Vec3, seconds: f32) {
        let step = place - self.place;
        let distance = step.length();
        self.place = place;
        let speed = if distance < LEAP { distance / seconds.max(0.004) } else { 0.0 };
        if speed > 0.4 {
            self.towards = step / distance;
            self.travelled += distance;
        }
        self.toppled |= speed > 2.0;
        self.tilt.update((speed * 0.05).min(0.3), 160.0, 11.0, seconds);
        self.lying.update(f32::from(self.toppled), 90.0, 13.0, seconds);
    }

    /// Senkrecht auf der Richtung des Schubs, waagerecht.
    fn axle(&self) -> Vec3 {
        Vec3::Y.cross(self.towards).normalize_or(Vec3::X)
    }

    /// Stehend, mit der Oberkante vom Schub weg nach hinten geneigt.
    fn leaning(&self) -> Mat4 {
        let yaw = self.towards.x.atan2(self.towards.z);
        let turn = Quat::from_axis_angle(self.axle(), -self.tilt.value);
        // Geneigt stünde eine Kante im Boden.
        let lift = Vec3::Y * 0.4 * self.tilt.value.abs();
        Mat4::from_rotation_translation(turn * Quat::from_rotation_y(yaw), self.place + lift)
    }

    fn rolling(&self) -> Mat4 {
        let lying = self.lying.value.clamp(0.0, 1.1);
        let roll = Quat::from_axis_angle(self.axle(), self.travelled / 0.35);
        // Die Achse des Fasses kippt von der Senkrechten auf die Achse, um die es rollt.
        let tip = Quat::from_axis_angle(self.towards, FRAC_PI_2 * lying);
        let turn = if self.toppled { roll * tip } else { tip };
        let height = 0.41 + (0.35 - 0.41) * lying;
        Mat4::from_rotation_translation(turn, self.place + Vec3::Y * height)
    }
}

impl Ground {
    fn new(chosen: Layout) -> Self {
        let mut ground = Self {
            layout: chosen,
            arena: Model::default(),
            bridges: Vec::new(),
            built: Model::default(),
            studs: Vec::new(),
            lanterns: Vec::new(),
            lake: Lake::new(chosen),
            fixtures: Fixtures::new(chosen),
            torches: Vec::new(),
            flame: flame(),
            beyond: Model::default(),
            lamps: Vec::new(),
        };
        let (floor, verge) = match chosen {
            Layout::Pit | Layout::Hills => (GRAVEL, EARTH),
            Layout::Pillars | Layout::Oncoming => (CONCRETE, palette::mix(TABLE, EARTH, 0.4)),
            Layout::Ring => (ASPHALT, palette::mix(TABLE, MOSS, 0.45)),
            Layout::Dirt => (palette::shade(MOSS, 0.72), EARTH),
            Layout::Eight | Layout::Flyover => {
                (palette::shade(MOSS, 0.6), palette::mix(TABLE, MOSS, 0.45))
            }
            Layout::Lake => (palette::shade(MOSS, 0.7), palette::shade(MOSS, 0.52)),
            Layout::Needle => (EARTH, palette::mix(TABLE, EARTH, 0.6)),
            Layout::Station => (ASPHALT, palette::mix(TABLE, MOSS, 0.4)),
            Layout::Market => (PAVING, palette::shade(PAVING, 0.8)),
            Layout::City => (PAVING, palette::shade(ASPHALT, 0.8)),
            Layout::Refinery => (palette::shade(CONCRETE, 1.05), palette::mix(TABLE, EARTH, 0.5)),
        };
        if let Some(lake) = &ground.lake {
            lake.add_shore(&mut ground.arena, floor, FLOOR_LIFT);
            for (from, to, tone) in [(-0.05, 3.0, verge), (3.0, 60.0, palette::shade(verge, 0.85))]
            {
                let border = border(layout::rim(chosen, from), layout::rim(chosen, to));
                ground.arena.add((tone, Layer::Ground), &border, lifted(0.005));
            }
        } else {
            let (inner, outer) = (layout::rim(chosen, 0.05), layout::rim(chosen, 3.0));
            ground.arena.add((verge, Layer::Ground), &plate(&outer), lifted(0.005));
            ground.arena.add((floor, Layer::Ground), &plate(&inner), lifted(FLOOR_LIFT));
        }
        match chosen {
            Layout::Pit | Layout::Hills => ground.furnish_pit(),
            Layout::Pillars => ground.furnish_site(),
            Layout::Ring => ground.furnish_roundabout(),
            Layout::Dirt
            | Layout::Eight
            | Layout::Oncoming
            | Layout::Needle
            | Layout::Flyover
            | Layout::Lake
            | Layout::City
            | Layout::Refinery => ground.furnish_track(),
            Layout::Station | Layout::Market => ground.furnish_square(),
        }
        for mound in chosen.mounds() {
            ground.add_mound(mound, floor);
        }
        for ramp in chosen.ramps() {
            ground.add_ramp(ramp);
        }
        // Am See sind es Bäume und der Leuchtturm.
        let pillars = if ground.lake.is_some() { &[] } else { chosen.pillars() };
        for pillar in pillars {
            let place = layout::ground(pillar.position);
            match chosen {
                Layout::Ring => ground.add_island(place, pillar.radius),
                Layout::Market => town::add_fountain(&mut ground.arena, place, pillar.radius),
                _ => ground.add_pillar(place, pillar.radius),
            }
        }
        ground.add_town();
        ground.add_masts();
        if ground.is_vast() {
            for model in [&mut ground.arena, &mut ground.built, &mut ground.beyond] {
                *model = divided(std::mem::take(model));
            }
        }
        ground
    }

    /// Ob der Schauplatz zu groß ist, um ihn in der mitfahrenden Kamera immer ganz zu zeichnen.
    fn is_vast(&self) -> bool {
        self.lake.is_some() || self.fixtures.is_some() && self.layout.track().is_some()
    }

    fn draw(&mut self, stage: &mut Stage, shot: &Shot, glassy: &[f32]) {
        let paint = |(color, layer): Coat| Paint {
            color,
            glow: if layer == Layer::Decal { 1.0 } else { 0.0 },
            layer,
        };
        let sees_all = shot.overview || !self.is_vast();
        let far = if sees_all { f32::MAX } else { shot.far };
        let is_near = |shape: &Shape| sees_all || is_in_sight(shape, (shot.eye, shot.target), far);
        if let Some(lake) = &self.lake {
            lake.draw(stage, shot.time);
        }
        let mut draw = |model: &Model<Coat>| {
            for (coat, shape) in model.parts.iter().filter(|(_, shape)| is_near(shape)) {
                stage.shape(shape, Mat4::IDENTITY, paint(*coat));
            }
        };
        draw(&self.arena);
        draw(&self.built);
        if !shot.overview {
            draw(&self.beyond);
        }
        for (bridge, &glassy) in self.bridges.iter().zip(glassy) {
            for ((color, layer), shape) in bridge.parts.iter().filter(|(_, shape)| is_near(shape)) {
                let clear = Paint::ghost(*color, 1.0 - 0.75 * glassy);
                let paint = if glassy < 0.02 { paint((*color, *layer)) } else { clear };
                stage.shape(shape, Mat4::IDENTITY, paint);
            }
        }
        for pillar in self.layout.pillars() {
            let reach = Vec2::splat(pillar.radius * 1.35);
            let place = layout::ground(pillar.position);
            if place.distance(shot.target) < far {
                stage.shadow(place + vec3(0.12, 0.02, -0.1), reach, 0.4);
            }
        }
        if let Some(fixtures) = &mut self.fixtures {
            fixtures.draw(stage, shot.effects.ruins(), (shot.target, far), paint);
        }
        self.draw_lights(stage, shot, far);
    }

    /// Lichter an den Brücken und die Flutlichter.
    fn draw_lights(&self, stage: &mut Stage, shot: &Shot, far: f32) {
        /// Weiter weg sind die kleinen Lichter nicht mehr zu erkennen.
        const VISIBLE: f32 = 46.0;
        let is_near = |place: &&Vec3| place.distance(shot.target) < far.min(VISIBLE);
        for &stud in self.studs.iter().filter(is_near) {
            let size = vec3(0.16, 0.1, 0.16);
            stage.body(Body::Cube, pose(stud, size), Paint::glowing(WARNING, 1.0));
            stage.halo(stud, 0.42, WARNING, 0.32);
        }
        for &foot in self.lanterns.iter().filter(is_near) {
            let pole = pose(foot + Vec3::Y * 0.6, vec3(0.09, 1.2, 0.09));
            stage.body(Body::Cube, pole, palette::shade(STEEL, 0.5));
            let lamp = foot + Vec3::Y * 1.25;
            stage.body(Body::Sphere, pose(lamp, Vec3::splat(0.3)), Paint::glowing(FLAME_CORE, 1.0));
            stage.halo(lamp, 1.5, FLAME_CORE, 0.34);
        }
        let near = |&(place, size): &(Vec3, f32)| size > 0.02 && place.distance(shot.target) < far;
        for (number, (place, size)) in shot.effects.fires().filter(near).enumerate() {
            draw_fire(stage, &self.flame, place, size, shot.time + 0.37 * number as f64);
        }
        if shot.overview {
            return;
        }
        for (number, &torch) in self.torches.iter().enumerate() {
            draw_fire(stage, &self.flame, torch, 0.9, shot.time + number as f64);
            stage.halo(torch + Vec3::Y * 0.5, 3.4, FLAME, 0.4);
        }
        for &lamp in &self.lamps {
            stage.body(
                Body::Cube,
                pose(lamp, vec3(1.3, 0.5, 1.3)),
                Paint::glowing(FLAME_CORE, 1.0),
            );
            stage.halo(lamp, 3.2, FLAME_CORE, 0.35);
        }
    }

    /// Abschnitte der Brücken, die zwischen der Kamera und einem Auto liegen.
    fn hides(&self, eye: Vec3, car: Vec3) -> Vec<usize> {
        const LOOKS: u8 = 24;
        let blocks = self.layout.site().map_or(&[][..], |site| &site.blocks);
        let sections = self.bridges.len() - blocks.len();
        let houses = (sections..).zip(blocks);
        let mut hidden: Vec<_> = houses
            .filter(|(_, block)| town::stands_between(block, car + Vec3::Y * 0.5, eye))
            .map(|(number, _)| number)
            .collect();
        let Some(track) = self.layout.track().filter(|_| sections > 0) else { return hidden };
        // Knapp über dem Auto beginnen, sonst zählte die Fahrbahn unter ihm.
        let look = |step: u8| (car + Vec3::Y * 0.5).lerp(eye, f32::from(step) / f32::from(LOOKS));
        hidden.extend(
            (1..=LOOKS)
                .filter_map(|step| {
                    let (before, at) = (look(step - 1), look(step));
                    let heights = (before.y.min(at.y), before.y.max(at.y));
                    track.hiding(layout::position(at), heights, car.y)
                })
                .map(|index| track::section(track, index)),
        );
        hidden.dedup();
        hidden
    }

    /// Punkt auf dem Achteck mit Abstand `outset` vom Rand, `share` seines Umfangs weit.
    fn around(&self, share: f32, outset: f32) -> Vec3 {
        let around = || layout::walls(self.layout, outset);
        let mut rest = share.rem_euclid(1.0) * around().map(|wall| wall.length).sum::<f32>();
        for wall in around() {
            if rest <= wall.length {
                return wall.frame.transform_point3(vec3(rest - wall.length / 2.0, 0.0, 0.0));
            }
            rest -= wall.length;
        }
        Vec3::ZERO
    }

    fn solid(&mut self, color: Color, frame: Mat4, center: Vec3, size: Vec3) {
        self.arena.block((color, Layer::Solid), frame, center, size);
    }

    fn decal(&mut self, color: Color, opacity: f32, shape: &Shape, pose: Mat4) {
        self.arena.add((palette::with_alpha(color, opacity), Layer::Decal), shape, pose);
    }

    /// Blasse Flecken in zwei Tönen, dazu Steinchen und Krümel. Ohne sie wirkte die Fläche
    /// leer, und aus der Nähe wäre das eigene Tempo kaum zu sehen.
    fn add_blots(&mut self, tones: [Color; 2], count: usize) {
        let [light, dark] = tones;
        let (half, middle) = (layout::half(self.layout), layout::middle(self.layout));
        let place = |number: usize, salt: u32| {
            let [x, z] = [salt, salt + 1].map(|salt| 2.0 * grain(number, salt) - 1.0);
            // Innerhalb der Schrägen.
            let reach = 0.93 - 0.17 * x.abs() * z.abs();
            vec3(x * half.x * reach, DECAL_LIFT, z * half.y * reach)
        };
        for number in 0..count {
            let size = vec3(1.0 + 1.6 * grain(number, 4), 1.0, 0.7 + grain(number, 5));
            let turn = Quat::from_rotation_y(grain(number, 6) * TAU);
            let tone = if number.is_multiple_of(2) { light } else { dark };
            let place = place(number, 1) * vec3(0.88, 1.0, 0.86) + middle;
            let pose = Mat4::from_scale_rotation_translation(size, turn, place);
            self.blot(tone, 0.045, &blot(number, 18), pose);
        }
        for number in 0..count.max(17) * 7 {
            let size = 0.05 + 0.09 * grain(number, 14);
            let turn = Quat::from_rotation_y(grain(number, 15) * TAU);
            let size = vec3(1.4 * size, 1.0, size);
            let tone = if number % 3 == 0 { light } else { dark };
            let place = place(number, 16) + middle;
            let pose = Mat4::from_scale_rotation_translation(size, turn, place);
            self.blot(tone, 0.24, &blot(number, 6), pose);
        }
    }

    /// Ein Fleck auf dem Boden, außer auf den Schanzen und dort, wo eine Brücke aufsitzt.
    fn blot(&mut self, color: Color, opacity: f32, shape: &Shape, pose: Mat4) {
        let at = layout::position(pose.w_axis.truncate());
        let reach = pose.x_axis.length();
        let (from, to) = (at.x - reach, at.x + reach);
        let around =
            [(from, at.y), (to, at.y), (at.x, at.y - reach), (at.x, at.y + reach), (at.x, at.y)];
        let is_built = |(x, y): (f32, f32)| {
            let at = Position { x, y };
            self.layout.floor(at, f32::MAX).height > 0.0 && self.layout.earth(at).height <= 0.0
        };
        if !around.into_iter().any(is_built) {
            self.decal(color, opacity, &self.drape(shape, pose), Mat4::IDENTITY);
        }
    }

    /// Ein Erdwall. Er zählt zum Untergrund, damit Schatten und Reifenspuren auf ihm liegen. Unter
    /// der Fahrbahn bleibt er offen, denn sie läuft über ihn hinweg, siehe [`Self::drape`].
    fn add_mound(&mut self, mound: &Mound, tone: Color) {
        const CELL: f32 = 0.26;
        let reach = Vec2::splat(mound.reach);
        let ends = [mound.from, mound.to].map(|end| vec2(end.x, end.y));
        let low = ends[0].min(ends[1]) - reach;
        let size = ends[0].max(ends[1]) + reach - low;
        let (columns, rows) = ((size.x / CELL).ceil() as u16, (size.y / CELL).ceil() as u16);
        let at = |column: u16, row: u16| Position {
            x: low.x + f32::from(column) * CELL,
            y: low.y + f32::from(row) * CELL,
        };
        let track = self.layout.track();
        let on_road =
            |at: Position| track.is_some_and(|track| track.distance(at) < track.width / 2.0 - 0.15);
        let mut shape = Shape::default();
        for (row, column) in
            (0..=rows).flat_map(|row| (0..=columns).map(move |column| (row, column)))
        {
            let (place, normal) = self.lie(layout::ground(at(column, row)) + Vec3::Y * 0.01);
            shape.point(place, normal);
        }
        let number = |column: u16, row: u16| row * (columns + 1) + column;
        for (row, column) in (0..rows).flat_map(|row| (0..columns).map(move |column| (row, column)))
        {
            let cell = [(0, 0), (1, 0), (1, 1), (0, 1)].map(|(x, y)| (column + x, row + y));
            let places = cell.map(|(column, row)| at(column, row));
            let is_flat = places.iter().all(|&at| self.layout.earth(at).height <= 0.0);
            if !is_flat && !places.into_iter().all(on_road) {
                let [a, b, c, d] = cell.map(|(column, row)| number(column, row));
                shape.quad(a, b, c, d);
            }
        }
        self.arena.add((tone, Layer::Ground), &shape, Mat4::IDENTITY);
    }

    /// Hebt einen Punkt vom ebenen Boden auf die Erdwälle, samt ihrer Normalen dort.
    fn lie(&self, place: Vec3) -> (Vec3, Vec3) {
        let ground = self.layout.earth(layout::position(place));
        let normal = vec3(-ground.slope.0, 1.0, -ground.slope.1).normalize();
        (place + Vec3::Y * ground.height, normal)
    }

    /// Legt eine flache Form über die Erdwälle. Große Dreiecke zerfallen dabei in kleine.
    fn drape(&self, shape: &Shape, pose: Mat4) -> Shape {
        const FINE: f32 = 0.5;
        let mut draped = Shape::default();
        let mut known = HashMap::new();
        let corner = |index: &u16| {
            let point = shape.points().get(usize::from(*index));
            point.map_or(Vec3::ZERO, |point| pose.transform_point3(point.position))
        };
        let (triangles, _) = shape.indices().as_chunks::<3>();
        let mut open: Vec<_> =
            triangles.iter().map(|triangle| triangle.each_ref().map(corner)).collect();
        while let Some([a, b, c]) = open.pop() {
            // Die längste Seite nach vorn drehen und dort teilen.
            let [ab, bc, ca] = [a.distance(b), b.distance(c), c.distance(a)];
            let [a, b, c] = if ab >= bc && ab >= ca {
                [a, b, c]
            } else if bc >= ca {
                [b, c, a]
            } else {
                [c, a, b]
            };
            let longest = ab.max(bc).max(ca);
            let near = |mound: &Mound| {
                let [from, to] = [mound.from, mound.to].map(layout::ground);
                let middle = (a + b + c) / 3.0;
                let along = (middle - from).dot(to - from) / (to - from).length_squared().max(0.01);
                let nearest = from.lerp(to, along.clamp(0.0, 1.0));
                nearest.distance(middle) < mound.reach + longest
            };
            if longest > FINE && self.layout.mounds().iter().any(near) {
                let half = a.midpoint(b);
                open.extend([[a, half, c], [half, b, c]]);
                continue;
            }
            // Ecken, die sich Dreiecke teilen, gibt es nur einmal.
            let [a, b, c] = [a, b, c].map(|place| {
                *known.entry(place.to_array().map(f32::to_bits)).or_insert_with(|| {
                    let (place, normal) = self.lie(place);
                    draped.point(place, normal)
                })
            });
            draped.triangle(a, b, c);
        }
        draped
    }

    /// Eine Schanze aus Bohlen mit einer Kante in Warnfarben, ebenfalls Teil des Untergrunds.
    fn add_ramp(&mut self, ramp: &Ramp) {
        const PLANKS: u8 = 9;
        let half = ramp.width / 2.0;
        let up = |along: f32| ramp.height * along / ramp.length;
        let at = |along: f32, aside: f32, height: f32| {
            layout::ground(ramp.place(along, aside)) + Vec3::Y * height
        };
        let forward = layout::along(ramp.direction);
        let normal = (Vec3::Y * ramp.length - forward * ramp.height).normalize();
        let mut top = |from: f32, to: f32, [left, right]: [f32; 2], lift: f32, tone: Color| {
            let corners = [(from, left), (from, right), (to, right), (to, left)]
                .map(|(along, aside)| at(along, aside, up(along) + lift));
            let mut shape = Shape::default();
            track::face(&mut shape, corners, normal);
            self.arena.add((tone, Layer::Ground), &shape, Mat4::IDENTITY);
        };
        let board = ramp.length / f32::from(PLANKS);
        for plank in 0..PLANKS {
            let from = f32::from(plank) * board;
            let tone = palette::shade(WOOD, if plank.is_multiple_of(2) { 0.92 } else { 0.8 });
            top(from, from + board, [-half, half], 0.026, tone);
        }
        for number in 0..8_u8 {
            let [left, right] =
                [number, number + 1].map(|edge| ramp.width * f32::from(edge) / 8.0 - half);
            let tone = if number.is_multiple_of(2) { WARNING } else { COAL };
            top(ramp.length - 0.35, ramp.length, [left, right], 0.034, tone);
        }
        let mut frame = Shape::default();
        for side in [-1.0, 1.0] {
            let edge = side * half;
            let out = -forward.cross(Vec3::NEG_Y) * side;
            let corners = [
                at(0.0, edge, 0.0),
                at(ramp.length, edge, 0.0),
                at(ramp.length, edge, ramp.height),
            ];
            let [a, b, c] = corners;
            track::face(&mut frame, [a, b, c, a + Vec3::Y * 0.026], out);
        }
        let end = ramp.length;
        let back = [(-half, 0.0), (half, 0.0), (half, ramp.height), (-half, ramp.height)];
        track::face(&mut frame, back.map(|(aside, height)| at(end, aside, height)), forward);
        self.arena.add((palette::shade(RUST, 0.85), Layer::Ground), &frame, Mat4::IDENTITY);
    }

    /// Dämme, Brücken und ihre Stützen.
    fn add_bridges(&mut self, track: &Track) {
        for bridge in track::bridges(track) {
            let mut model = Model::default();
            let mut add = |color: Color, shape: &Shape, height: f32| {
                if !shape.points().is_empty() {
                    model.add((color, Layer::Solid), shape, lifted(height));
                }
            };
            add(palette::shade(ASPHALT, 1.1), &bridge.road, 0.028);
            for line in &bridge.lines {
                add(palette::mix(ASPHALT, IVORY, 0.6), line, 0.036);
            }
            add(palette::shade(STONE, 0.85), &bridge.walls, 0.0);
            for (rail, tone) in bridge.rails.iter().zip([SIGNAL_RED, IVORY]) {
                add(palette::shade(tone, 0.85), rail, 0.0);
            }
            for (stripe, tone) in bridge.stripes.iter().zip([WARNING, COAL]) {
                add(tone, stripe, 0.028);
            }
            self.bridges.push(model);
            self.studs.extend(bridge.studs);
            self.lanterns.extend(bridge.lamps);
        }
        for &(at, height) in &track.posts {
            let foot = self.layout.earth(at).height - 0.2;
            let tall = height - DECK - foot;
            let shaft = lifted(foot + tall / 2.0) * Mat4::from_translation(layout::ground(at));
            let tone = palette::shade(STONE, 0.72);
            self.built.add((tone, Layer::Solid), &Shape::cylinder(0.3, tall, 0.0, 10), shaft);
            let cap = layout::ground(at) + Vec3::Y * (height - DECK - 0.12);
            let cap = pose(cap, vec3(1.0, 0.24, 1.0));
            self.built.add((tone, Layer::Solid), &Shape::cylinder(0.5, 1.0, 0.0, 10), cap);
        }
    }

    /// Belag der Strecke.
    fn surface(&self) -> Color {
        match self.layout {
            Layout::Dirt => GRAVEL,
            Layout::Needle => palette::shade(GRAVEL, 1.12),
            _ => ASPHALT,
        }
    }

    /// Kiesgrube: ein Wall aus Reifen vor aufgeschütteter Erde.
    fn furnish_pit(&mut self) {
        self.add_blots([DUST, COAL], 22);
        let stack = stack();
        for wall in layout::walls(self.layout, 0.31) {
            for (number, along) in spaced(wall.length, 0.63) {
                let tone = match number % 6 {
                    0 => palette::shade(IVORY, 0.8),
                    3 => SIGNAL_RED,
                    _ => RUBBER,
                };
                let tone = palette::shade(tone, 0.92 + 0.16 * grain(number, 1));
                let place = wall.frame * Mat4::from_translation(vec3(along, 0.0, 0.0));
                self.arena.add((tone, Layer::Solid), &stack, place);
            }
        }
        for wall in layout::walls(self.layout, 1.0) {
            let bank = vec3(wall.length + 0.3, 0.36, 0.75);
            self.solid(palette::shade(EARTH, 1.15), wall.frame, Vec3::Y * 0.1, bank);
        }
        self.strew(palette::shade(GRAVEL, 0.95), 40);
        for number in 0..14 {
            let size = 1.4 + 2.2 * grain(number, 11);
            let place = self.around(number as f32 / 14.0 + 0.03, CLEARING + STANDS + size);
            let heap = pose(place, vec3(2.0 * size, 1.5 * size, 2.0 * size));
            let tone = palette::shade(GRAVEL, 0.7 + 0.25 * grain(number, 12));
            self.beyond.add((tone, Layer::Solid), &cone(10), heap);
        }
    }

    /// Rohbau: Betonplatten mit Fugen, Betonleitwände mit Warnstreifen.
    fn furnish_site(&mut self) {
        self.add_blots([DUST, COAL], 14);
        let joint = Shape::block(Vec3::ONE, 0.0);
        let mut line = |x: f32, z: f32, size: Vec3| {
            let place = pose(vec3(x, DECAL_LIFT - 0.004, z), size);
            self.decal(COAL, 0.16, &joint, place);
        };
        // Fugen enden an der Schräge.
        for step in -3..=3_i8 {
            let x = f32::from(step) * 4.0;
            line(x, 0.0, vec3(0.06, 0.002, 2.0 * layout::HALF.y));
        }
        for step in -2..=2_i8 {
            let z = f32::from(step) * 4.0;
            let reach = (layout::HALF.x + layout::HALF.y - 3.5 - z.abs()).min(layout::HALF.x);
            line(0.0, z, vec3(2.0 * reach, 0.002, 0.06));
        }
        for wall in layout::walls(self.layout, 0.0) {
            for (number, along) in spaced(wall.length, 2.0) {
                let gap = wall.length / (wall.length / 2.0).round().max(1.0) - 0.07;
                let tone = palette::shade(STONE, 0.86 + 0.14 * grain(number, 7));
                self.solid(tone, wall.frame, vec3(along, 0.09, 0.3), vec3(gap, 0.18, 0.6));
                self.solid(tone, wall.frame, vec3(along, 0.32, 0.3), vec3(gap, 0.44, 0.28));
                if number.is_multiple_of(2) {
                    for (place, color) in [(-0.3, WARNING), (0.0, COAL), (0.3, WARNING)] {
                        let stripe = vec3(along + place, 0.4, 0.3);
                        let color = palette::shade(color, 0.85);
                        self.solid(color, wall.frame, stripe, vec3(0.3, 0.16, 0.3));
                    }
                }
            }
        }
        self.strew(palette::shade(STONE, 0.8), 26);
        for number in 0..10 {
            let place = self.around(number as f32 / 10.0 + 0.07, CLEARING + STANDS + 2.8);
            let turn = Quat::from_rotation_y((grain(number, 21) * 4.0).floor() * FRAC_PI_2);
            let frame = Mat4::from_rotation_translation(turn, place);
            let tone = [RUST, palette::shade(palette::BOARD, 0.6), palette::shade(MOSS, 0.8)];
            // Gestapelte Container.
            for level in 0..=usize::from(grain(number, 22) > 0.4) {
                let tone = tone.get((number + level) % 3).copied().unwrap_or(RUST);
                let middle = vec3(0.4 * level as f32, 1.1 + 2.2 * level as f32, 0.0);
                self.beyond.block((tone, Layer::Solid), frame, middle, vec3(5.0, 2.15, 2.2));
            }
        }
    }

    /// Kreisel: Asphalt mit Fahrbahnmarkierung und Leitplanken.
    fn furnish_roundabout(&mut self) {
        self.add_blots([DUST, COAL], 14);
        let dash = Shape::block(vec3(0.8, 0.002, 0.13), 0.0);
        for number in 0..28_u8 {
            // Eine gestrichelte Ellipse, die der Form der Arena folgt.
            let (sin, cos) = (f32::from(number) / 28.0 * TAU).sin_cos();
            let place = vec3(9.6 * cos, DECAL_LIFT, 6.2 * sin);
            let turn = Quat::from_rotation_y((-6.2 * cos).atan2(-9.6 * sin));
            self.decal(DUST, 0.3, &dash, Mat4::from_rotation_translation(turn, place));
        }
        self.add_guard_rail();
        self.add_bushes();
        self.add_trees();
    }

    /// Leitplanken ringsum, auf Pfosten mit rot-weißen Kappen.
    fn add_guard_rail(&mut self) {
        for wall in layout::walls(self.layout, 0.0) {
            let steel = palette::shade(STEEL, 0.85);
            // Zwei Wülste übereinander wie bei einer echten Leitplanke.
            for height in [0.3, 0.45] {
                let rail = vec3(wall.length + 0.08, 0.13, 0.12);
                self.solid(steel, wall.frame, vec3(0.0, height, 0.06), rail);
            }
            let core = vec3(wall.length, 0.1, 0.05);
            self.solid(palette::shade(STEEL, 0.55), wall.frame, vec3(0.0, 0.375, 0.08), core);
            for (number, along) in spaced(wall.length, 1.55) {
                let post = vec3(along, 0.26, 0.18);
                self.solid(palette::shade(STONE, 0.7), wall.frame, post, vec3(0.12, 0.52, 0.14));
                let tone = if number.is_multiple_of(2) { SIGNAL_RED } else { IVORY };
                let cap = vec3(along, 0.56, 0.16);
                self.solid(tone, wall.frame, cap, vec3(0.2, 0.12, 0.2));
            }
        }
    }

    fn add_bushes(&mut self) {
        for number in 0..34 {
            let place = self.around(grain(number, 31), 1.0 + 1.7 * grain(number, 32));
            let size = 0.3 + 0.4 * grain(number, 33);
            let bush = pose(place + Vec3::Y * 0.12, vec3(size, 0.7 * size, size));
            let tone = palette::shade(MOSS, 0.75 + 0.3 * grain(number, 34));
            self.arena.add((tone, Layer::Solid), &Shape::sphere(0.5, 8), bush);
        }
    }

    fn add_trees(&mut self) {
        for number in 0..22 {
            let place = self.around(
                number as f32 / 22.0 + 0.02,
                CLEARING + STANDS + 2.0 + 3.0 * grain(number, 35),
            );
            let size = 1.6 + 1.4 * grain(number, 36);
            let trunk = vec3(0.2 * size, 0.8 * size, 0.2 * size);
            let frame = Mat4::from_translation(place);
            self.beyond.block((RUST, Layer::Solid), frame, Vec3::Y * 0.4 * size, trunk);
            let tone = palette::shade(MOSS, 0.6 + 0.3 * grain(number, 37));
            for (foot, width) in [(0.6, 1.3), (1.2, 0.95)] {
                let crown = pose(place + Vec3::Y * foot * size, Vec3::splat(width * size));
                self.beyond.add((tone, Layer::Solid), &cone(9), crown);
            }
        }
    }

    /// Rennstrecke: Fahrbahn mit Randlinien, Pfeilen und Ziellinie, dazu ihre Leitplanken.
    fn furnish_track(&mut self) {
        let Some(track) = self.layout.track() else { return };
        self.add_blots([DUST, COAL], 60);
        let road = self.drape(&track::road(track), lifted(0.022));
        self.arena.add((self.surface(), Layer::Ground), &road, Mat4::IDENTITY);
        for edge in track::edges(track) {
            self.decal(IVORY, 0.5, &self.drape(&edge, lifted(0.026)), Mat4::IDENTITY);
        }
        for (arrow, stand) in track::arrows(track) {
            self.decal(IVORY, 0.32, &self.drape(&arrow, stand * lifted(0.026)), Mat4::IDENTITY);
        }
        for (bright, frame, size) in track::finish_line(track) {
            let tone = if bright { IVORY } else { COAL };
            self.decal(tone, 0.85, &Shape::block(size, 0.0), frame * lifted(0.028));
        }
        for (number, (frame, length)) in track::rails(track).enumerate() {
            // Je zwei Stücke eine Farbe, sonst flimmert es in der Kurve.
            let tone = if number / 2 % 2 == 0 { SIGNAL_RED } else { IVORY };
            let foot = vec3(length, 0.3, track::RAIL);
            self.solid(palette::shade(STONE, 0.75), frame, Vec3::Y * 0.15, foot);
            let top = vec3(length, 0.16, 0.7 * track::RAIL);
            self.solid(palette::shade(tone, 0.85), frame, Vec3::Y * 0.38, top);
        }
        self.add_bridges(track);
        self.add_guard_rail();
        if let Some(lake) = &self.lake {
            lake.add_tower(&mut self.built);
            lake::add_woods(&mut self.built, self.layout);
            lake::add_houses(&mut self.built, self.layout);
            lake::add_fields(&mut self.arena, self.layout);
            let mut mountains = Model::default();
            lake::add_mountains(&mut mountains, |share, outset| self.around(share, outset));
            lake::add_farms(&mut mountains, |share, outset| self.around(share, outset));
            self.beyond = mountains;
        }
        if self.layout == Layout::City {
            self.add_crossings(track);
        }
        if !self.layout.track().is_some_and(Track::is_paved) {
            self.add_trees();
        }
    }

    /// Tankstelle und Marktplatz.
    fn furnish_square(&mut self) {
        self.add_blots([DUST, COAL], 16);
        let joint = Shape::block(Vec3::ONE, 0.0);
        if self.layout == Layout::Market {
            // Ringe aus hellerem Pflaster um den Brunnen.
            for (radius, count) in [(3.0, 24_u8), (6.6, 48)] {
                for number in 0..count {
                    let turn = f32::from(number) / f32::from(count) * TAU;
                    let stone = vec3(TAU * radius / f32::from(count) * 0.86, 0.002, 0.34);
                    let frame =
                        Mat4::from_rotation_y(turn) * pose(vec3(0.0, DECAL_LIFT, radius), stone);
                    self.decal(IVORY, 0.2, &joint, frame);
                }
            }
        } else {
            // Haltebuchten vor den Zapfsäulen.
            for (x, z) in [(-1.0, -1.0), (1.0, -1.0), (-1.0, 1.0), (1.0, 1.0)] {
                for side in [-1.5, 1.5] {
                    let line = vec3(2.4 * x + side, DECAL_LIFT, 3.2 * z);
                    self.decal(WARNING, 0.5, &joint, pose(line, vec3(0.1, 0.002, 2.2)));
                }
            }
            town::add_canopy(&mut self.built, self.layout);
        }
        self.add_guard_rail();
        self.add_bushes();
    }

    /// Häuser am Schauplatz und was dahinter steht.
    fn add_town(&mut self) {
        self.bridges.extend(town::blocks(self.layout));
        let mut beyond = std::mem::take(&mut self.beyond);
        let around = |share: f32, outset: f32| self.around(share, outset);
        match self.layout {
            Layout::City => town::add_skyline(&mut beyond, around, CLEARING),
            Layout::Station | Layout::Market => {
                town::add_skyline(&mut beyond, around, CLEARING + STANDS + 3.0);
            }
            Layout::Refinery => self.torches = town::add_plant(&mut beyond, around),
            _ => {}
        }
        self.beyond = beyond;
        if self.layout == Layout::City {
            town::add_arcade(&mut self.built, self.layout);
        }
        if self.lake.is_none() && !self.is_vast() {
            self.add_stands();
        }
    }

    /// Zebrastreifen quer über die Fahrbahn, hinter jedem dritten Punkt des Wegs.
    fn add_crossings(&mut self, track: &Track) {
        let bar = Shape::block(vec3(0.42, 0.002, 1.7), 0.0);
        for gate in track.marks.iter().skip(2).step_by(3) {
            let along = layout::along(gate.direction);
            let turn = Quat::from_rotation_y(along.x.atan2(along.z));
            let place = layout::ground(gate.position) + along * 2.4 + Vec3::Y * 0.026;
            let frame = Mat4::from_rotation_translation(turn, place);
            let count = (track.width / 0.85) as u8;
            for number in 0..count {
                let x = (f32::from(number) + 0.5) * track.width / f32::from(count);
                let shift = Mat4::from_translation(Vec3::X * (x - track.width / 2.0));
                self.decal(IVORY, 0.4, &bar, frame * shift);
            }
        }
    }

    /// Kleine Brocken auf dem Streifen gleich hinter dem Rand.
    fn strew(&mut self, color: Color, count: usize) {
        for number in 0..count {
            let place = self.around(grain(number, 41), 1.7 + 1.1 * grain(number, 42));
            let size = 0.12 + 0.3 * grain(number, 43);
            let turn = Quat::from_rotation_y(grain(number, 44) * TAU);
            let frame = Mat4::from_rotation_translation(turn, place);
            let tone = palette::shade(color, 0.7 + 0.4 * grain(number, 45));
            self.solid(tone, frame, Vec3::Y * 0.3 * size, vec3(1.3 * size, 0.7 * size, size));
        }
    }

    /// Betonpfeiler eines unfertigen Hauses. Er bleibt so niedrig, dass die Kamera über ihn
    /// hinweg auf das Auto davor sieht.
    fn add_pillar(&mut self, place: Vec3, radius: f32) {
        const PLATES: u8 = 12;
        let shaft = Mat4::from_translation(place + Vec3::Y * 0.5);
        self.arena.add(
            (STONE, Layer::Solid),
            &Shape::cylinder(radius - 0.05, 1.0, 0.04, 12),
            shaft,
        );
        // Unten ringsum ein Anfahrschutz in Warnfarben.
        let chord = TAU * radius / f32::from(PLATES);
        for number in 0..PLATES {
            let turn = Quat::from_rotation_y(f32::from(number) / f32::from(PLATES) * TAU);
            let frame = Mat4::from_rotation_translation(turn, place);
            let tone = if number.is_multiple_of(2) { WARNING } else { COAL };
            let middle = vec3(0.0, 0.26, radius - 0.07);
            self.solid(palette::shade(tone, 0.88), frame, middle, vec3(chord * 0.97, 0.5, 0.1));
        }
        // Bewehrung im Quadrat, mit einem Bügel zusammengehalten.
        let frame = Mat4::from_rotation_translation(Quat::from_rotation_y(0.4), place);
        let iron = palette::shade(RUST, 0.7);
        let reach = 0.42 * radius;
        for (x, z) in [(-1.0, -1.0), (0.0, -1.0), (1.0, -1.0), (1.0, 0.0), (1.0, 1.0)]
            .into_iter()
            .flat_map(|(x, z)| [(x, z), (-x, -z)])
        {
            let bar = vec3(x * reach, 1.18, z * reach);
            self.solid(iron, frame, bar, vec3(0.045, 0.42, 0.045));
        }
        for side in [-1.0, 1.0] {
            let along = vec3(2.0 * reach + 0.08, 0.035, 0.035);
            let across = vec3(0.035, 0.035, 2.0 * reach + 0.08);
            self.solid(iron, frame, vec3(0.0, 1.24, side * (reach + 0.03)), along);
            self.solid(iron, frame, vec3(side * (reach + 0.03), 1.24, 0.0), across);
        }
    }

    /// Verkehrsinsel mit rot-weißem Bordstein, flachem Hügel und ein paar Büschen.
    fn add_island(&mut self, place: Vec3, radius: f32) {
        const STONES: u8 = 20;
        let chord = TAU * radius / f32::from(STONES);
        for number in 0..STONES {
            let turn = f32::from(number) / f32::from(STONES) * TAU;
            let frame = Mat4::from_rotation_translation(Quat::from_rotation_y(turn), place);
            let tone = if number.is_multiple_of(2) { SIGNAL_RED } else { IVORY };
            let tone = palette::shade(tone, 0.88);
            let middle = vec3(0.0, 0.2, radius - 0.17);
            self.solid(tone, frame, middle, vec3(chord * 0.98, 0.4, 0.34));
        }
        let mound = pose(place + Vec3::Y * 0.3, vec3(1.0, 0.24, 1.0));
        self.arena.add((MOSS, Layer::Solid), &Shape::sphere(radius - 0.2, 20), mound);
        for (number, reach) in [0.0, 1.0, 1.15, 0.95, 1.2].into_iter().enumerate() {
            let (sin, cos) = (number as f32 * 1.45).sin_cos();
            let size = if number == 0 { 0.95 } else { 0.5 + 0.25 * grain(number, 61) };
            let foot = place + vec3(cos * reach, 0.86 - 0.16 * reach, sin * reach);
            let bush = pose(foot, vec3(size, 0.8 * size, size));
            let tone = palette::shade(MOSS, 0.72 + 0.2 * grain(number, 62));
            self.arena.add((tone, Layer::Solid), &Shape::sphere(0.5, 10), bush);
        }
    }

    /// Tribünen mit Zuschauern hinter den vier langen und kurzen Seiten.
    fn add_stands(&mut self) {
        let figure = pawn();
        for (side, wall) in
            layout::walls(self.layout, CLEARING).enumerate().filter(|(side, _)| side % 2 == 0)
        {
            let width = (wall.length * 0.55).min(16.0);
            for row in 0..4_u8 {
                let (depth, rise) = (f32::from(row) * 1.1, 0.8 + 0.6 * f32::from(row));
                let bench = vec3(width, rise, 1.1);
                let middle = vec3(0.0, rise / 2.0, 0.55 + depth);
                let tone = palette::shade(STONE, 0.42 + 0.05 * f32::from(row));
                self.beyond.block((tone, Layer::Solid), wall.frame, middle, bench);
                for (place, along) in spaced(width, 1.0) {
                    let key = place + 40 * usize::from(row) + 200 * side;
                    if grain(key, 71) < 0.35 {
                        continue;
                    }
                    // Wenige Töne, damit die Menge ruhig bleibt.
                    let shirt = palette::seat((grain(key, 72) * 4.0) as usize);
                    let shirt = palette::mix(palette::shade(shirt, 0.75), STONE, 0.45);
                    let foot = vec3(along + 0.3 * grain(key, 73), rise, 0.6 + depth);
                    let stand = wall.frame * Mat4::from_translation(foot);
                    self.beyond.add((shirt, Layer::Solid), &figure, stand);
                }
            }
        }
    }

    /// Flutlicht an den vier Ecken.
    fn add_masts(&mut self) {
        for wall in layout::walls(self.layout, CLEARING).skip(1).step_by(2) {
            let mast = vec3(0.35, 9.0, 0.35);
            let tone = palette::shade(FLOOR, 0.7);
            self.beyond.block((tone, Layer::Solid), wall.frame, Vec3::Y * 4.5, mast);
            self.lamps.push(wall.frame.transform_point3(Vec3::Y * 9.2));
        }
    }
}

/// Eine Flammenzunge der Höhe 1: unten bauchig, oben spitz.
fn flame() -> Shape {
    let outline = [(0.0, 1.0), (0.07, 0.72), (0.17, 0.42), (0.21, 0.2), (0.14, 0.0)];
    Shape::turned(&outline.map(|(x, y)| vec2(x, y)), 7)
}

/// Züngelnde Flammen über einer Stelle.
fn draw_fire(stage: &mut Stage, tongues: &Shape, foot: Vec3, size: f32, time: f64) {
    const TONGUES: u8 = 6;
    for tongue in 0..TONGUES {
        let number = f32::from(tongue);
        let beat = pulse(time + 0.23 * f64::from(tongue), 0.27 + 0.05 * f64::from(tongue));
        // Die mittlere ist die höchste und hellste.
        let (away, tall, tone) =
            if tongue == 0 { (0.0, 1.7, FLAME_CORE) } else { (0.42, 1.0, FLAME) };
        let (sin, cos) = (number * 2.4).sin_cos();
        let place = foot + vec3(cos, 0.0, sin) * away * size;
        let tall = tall * size * (0.7 + 0.5 * beat);
        let lean = Quat::from_euler(EulerRot::XYZ, 0.25 * (beat - 0.5), number, 0.2 * sin);
        let scale = vec3(1.1 * size, tall, 1.1 * size);
        let pose = Mat4::from_scale_rotation_translation(scale, lean, place);
        stage.shape(tongues, pose, Paint::glowing(tone, 1.0));
    }
    // So hoch, dass ihn der Boden nicht abschneidet.
    stage.halo(foot + Vec3::Y * 1.3 * size, 1.5 * size, FLAME, 0.4);
}

/// Ring unter dem eigenen Auto, damit man es in der Übersicht nie aus den Augen verliert.
pub(super) fn draw_marker(stage: &mut Stage, ring: &Shape, stand: Mat4, color: Color, time: f64) {
    let beat = pulse(time, 1.6);
    let paint = Paint::decal(palette::mix(color, WHITE, 0.6), 0.4 + 0.3 * beat);
    stage.shape(ring, stand * Mat4::from_translation(Vec3::Y * DECAL_LIFT), paint);
}

fn lifted(height: f32) -> Mat4 {
    Mat4::from_translation(Vec3::Y * height)
}

/// Mitten gleich langer Abschnitte von ungefähr `gap`, die eine Strecke der Länge `length` um
/// null genau füllen, samt ihrer Nummer.
fn spaced(length: f32, gap: f32) -> impl Iterator<Item = (usize, f32)> {
    let count = (length / gap).round().max(1.0);
    let step = length / count;
    (0..count as usize).map(move |number| (number, (number as f32 + 0.5) * step - length / 2.0))
}

/// Liegende Fläche aus Ecken, die der Reihe nach um den Ursprung laufen.
fn plate(corners: &[Vec3]) -> Shape {
    let mut shape = Shape::default();
    let middle = shape.point(Vec3::ZERO, Vec3::Y);
    let around: Vec<_> = corners.iter().map(|&corner| shape.point(corner, Vec3::Y)).collect();
    for (&from, &to) in around.iter().zip(around.iter().cycle().skip(1)) {
        shape.triangle(middle, from, to);
    }
    shape
}

/// Liegender Streifen zwischen zwei Achtecken.
fn border(inner: [Vec3; 8], outer: [Vec3; 8]) -> Shape {
    let mut shape = Shape::default();
    let ends = inner.into_iter().zip(outer);
    for ((a, b), (d, c)) in ends.clone().zip(ends.cycle().skip(1)) {
        track::face(&mut shape, [a, b, c, d], Vec3::Y);
    }
    shape
}

/// Zerlegt große Körper in Stücke, die je in einem Feld dieser Größe liegen, damit nur gezeichnet
/// werden muss, was in Sicht ist.
fn divided(model: Model<Coat>) -> Model<Coat> {
    const FIELD: f32 = 16.0;
    let mut parts = Vec::new();
    for (coat, shape) in model.parts {
        let mut fields: BTreeMap<(i32, i32), (Shape, HashMap<u16, u16>)> = BTreeMap::new();
        for corners in shape.indices().as_chunks::<3>().0 {
            let points = corners.map(|index| shape.points().get(usize::from(index)));
            let [Some(a), Some(b), Some(c)] = points else { continue };
            let middle = (a.position + b.position + c.position) / (3.0 * FIELD);
            let field = (middle.x.floor() as i32, middle.z.floor() as i32);
            let (part, known) = fields.entry(field).or_default();
            let mut take = |index: u16, position: Vec3, normal: Vec3| {
                *known.entry(index).or_insert_with(|| part.point(position, normal))
            };
            let &[first, second, third] = corners;
            let a = take(first, a.position, a.normal);
            let b = take(second, b.position, b.normal);
            let c = take(third, c.position, c.normal);
            part.triangle(a, b, c);
        }
        parts.extend(fields.into_values().map(|(shape, _)| (coat, shape)));
    }
    Model { parts }
}

/// Ob ein Körper in Sichtweite und nicht ganz hinter der Kamera liegt.
fn is_in_sight(shape: &Shape, (eye, target): (Vec3, Vec3), far: f32) -> bool {
    let Some(first) = shape.points().first() else { return false };
    let ends = (first.position, first.position);
    let (low, high) = shape
        .points()
        .iter()
        .fold(ends, |(low, high), point| (low.min(point.position), high.max(point.position)));
    let (middle, reach) = ((low + high) / 2.0, low.distance(high) / 2.0);
    let forward = (target - eye).normalize_or(Vec3::Z);
    middle.distance(target) < far + reach && (middle - eye).dot(forward) > -reach
}

/// Unregelmäßiger Fleck mit Halbmesser um 1.
fn blot(number: usize, corners: usize) -> Shape {
    let corner = |step: usize| {
        let turn = step as f32 / corners as f32 * TAU;
        // Zwei Wellen um den Rand ergeben eine weiche Form, für jede Nummer eine andere.
        let waves = (2.0 * turn + TAU * grain(number, 9)).sin() * 0.16
            + (3.0 * turn + TAU * grain(number, 10)).sin() * 0.12;
        vec3(turn.cos(), 0.0, turn.sin()) * (0.9 + waves)
    };
    plate(&(0..corners).map(corner).collect::<Vec<_>>())
}

/// Liegender Reifen um den Ursprung, von oben mit Loch.
fn tyre(radius: f32, height: f32, segments: u16) -> Shape {
    let half = height / 2.0;
    let outline = [
        vec2(radius * 0.42, half * 0.2),
        vec2(radius * 0.52, half),
        vec2(radius * 0.86, half),
        vec2(radius, half * 0.45),
        vec2(radius, -half * 0.45),
        vec2(radius * 0.86, -half),
    ];
    let mut shape = Shape::turned(&outline, segments);
    // Der Boden des Lochs.
    let bottom = Mat4::from_translation(Vec3::Y * half * 0.2);
    shape.append(&Shape::disc(radius * 0.42, segments), bottom);
    shape
}

/// Zwei Reifen übereinander mit wenigen Ecken, für den Rand.
fn stack() -> Shape {
    let outline = [
        vec2(0.12, 0.42),
        vec2(0.2, 0.52),
        vec2(0.3, 0.44),
        vec2(0.3, 0.32),
        vec2(0.25, 0.26),
        vec2(0.31, 0.2),
        vec2(0.3, 0.0),
    ];
    Shape::turned(&outline, 9)
}

/// Zuschauer als Spielfigur mit wenigen Ecken.
fn pawn() -> Shape {
    let outline =
        [vec2(0.0, 0.9), vec2(0.16, 0.78), vec2(0.09, 0.6), vec2(0.23, 0.48), vec2(0.25, 0.0)];
    Shape::turned(&outline, 7)
}

/// Kegel mit Durchmesser und Höhe 1, der auf dem Boden steht.
fn cone(segments: u16) -> Shape {
    Shape::turned(&[vec2(0.0, 1.0), vec2(0.08, 0.96), vec2(0.5, 0.0)], segments)
}

#[cfg(test)]
mod tests {
    use lancenter_derby::Body as Pose;

    use super::*;
    use crate::games::derby::camera;
    use crate::scene::{DRAW_CALL_INDICES, DRAW_CALL_VERTICES};

    #[test]
    fn the_bridge_hides_only_cars_below_it() {
        let layout = Layout::Flyover;
        let (ground, track) = (Ground::new(layout), layout.track().expect("eine Strecke"));
        let count = track.path.len();
        let mut camera = camera::Camera::default();
        let mut hidden = 0;
        for step in 0..3 * count {
            let (index, seconds) = (step % count, 0.05);
            let [at, next] = [index, index + 1].map(|index| track.path[index % count]);
            let (x, y) = (next.x - at.x, next.y - at.y);
            let length = x.hypot(y);
            let body = Pose {
                velocity: (x / length * 11.0, y / length * 11.0),
                height: track.height(index),
                ..Pose::resting(at, y.atan2(x))
            };
            let view = camera.view(Some(&body), true, (1, layout), seconds);
            let hides = !ground.hides(camera::eye(&view), layout::place(&body)).is_empty();
            if step >= count && hides {
                hidden += 1;
                let above = layout.floor(at, f32::MAX).height;
                assert!(track.height(index) <= 0.0, "{index}: {} unter {above}", body.height);
            }
        }
        assert!(hidden > 0, "darunter ist das Auto verdeckt");
    }

    #[test]
    fn every_arena_fits_into_single_draw_calls() {
        for layout in Layout::ARENAS.into_iter().chain(Layout::TRACKS) {
            let ground = Ground::new(layout);
            let mut corners = 0;
            for (_, shape) in ground
                .arena
                .parts
                .iter()
                .chain(&ground.beyond.parts)
                .chain(&ground.built.parts)
                .chain(ground.bridges.iter().flat_map(|bridge| &bridge.parts))
                .chain(ground.fixtures.iter().flat_map(Fixtures::parts))
            {
                assert!(shape.points().len() < DRAW_CALL_VERTICES, "{layout:?}");
                assert!(shape.indices().len() < DRAW_CALL_INDICES, "{layout:?}");
                corners += shape.points().len();
            }
            // Strecken sind größer und haben ihre Leitplanken.
            let most = match layout {
                // Davon ist nur in der Übersicht alles zu sehen.
                Layout::Lake => 70_000,
                Layout::City | Layout::Refinery => 50_000,
                _ if layout.track().is_some() => 33_000,
                // Ringsum steht eine Stadt.
                Layout::Station | Layout::Market => 30_000,
                _ => 24_000,
            };
            assert!(corners < most, "{layout:?} ist mit {corners} Ecken zu aufwendig");
        }
    }

    #[test]
    fn only_a_part_of_a_vast_track_is_drawn_while_driving() {
        for layout in [Layout::Lake, Layout::City, Layout::Refinery] {
            let (ground, track) = (Ground::new(layout), layout.track().unwrap());
            let mut most = 0;
            for (index, pair) in track.path.windows(2).enumerate().step_by(4) {
                let place = |at: Position| layout::ground(at) + Vec3::Y * track.height(index);
                let (at, next) = (place(pair[0]), place(pair[1]));
                let eye = at - (next - at).normalize() * 8.0 + Vec3::Y * 3.5;
                let models = [&ground.arena, &ground.built, &ground.beyond];
                let parts =
                    models.into_iter().chain(&ground.bridges).flat_map(|model| &model.parts);
                let parts = parts.chain(ground.fixtures.iter().flat_map(Fixtures::parts));
                let corners = parts
                    .filter(|(_, shape)| is_in_sight(shape, (eye, at), 62.0))
                    .map(|(_, shape)| shape.points().len())
                    .sum::<usize>();
                most = most.max(corners);
            }
            assert!(most < 50_000, "{layout:?}: {most} Ecken in einem Bild");
        }
    }

    #[test]
    fn only_what_stops_cars_reaches_into_the_arena() {
        for chosen in Layout::ARENAS.into_iter().chain(Layout::TRACKS) {
            let ground = Ground::new(chosen);
            let solid = ground.arena.parts.iter().filter(|((_, layer), _)| *layer == Layer::Solid);
            for point in solid.flat_map(|(_, shape)| shape.points()) {
                let inside = layout::walls(chosen, 0.0)
                    .map(|wall| {
                        let out = wall.frame.z_axis.truncate();
                        out.dot(wall.frame.w_axis.truncate() - point.position)
                    })
                    .fold(f32::MAX, f32::min);
                let in_pillar = chosen.pillars().iter().any(|pillar| {
                    let gap = layout::ground(pillar.position) - point.position;
                    vec2(gap.x, gap.z).length() < pillar.radius + 0.06
                });
                let in_barrier = chosen.track().is_some_and(|track| {
                    track::rails(track).any(|(frame, length)| {
                        let at = frame.inverse().transform_point3(point.position);
                        at.x.abs() < length / 2.0 + 0.01 && at.z.abs() < track::RAIL / 2.0 + 0.01
                    })
                });
                let solid = in_pillar || in_barrier;
                assert!(inside < 0.02 || solid, "{chosen:?}: {}", point.position);
            }
        }
    }

    #[test]
    fn only_low_things_stand_where_the_camera_hovers() {
        for chosen in Layout::ARENAS.into_iter().chain(Layout::TRACKS) {
            let ground = Ground::new(chosen);
            for (_, shape) in &ground.arena.parts {
                assert!(shape.points().iter().all(|point| point.position.y < 1.5), "{chosen:?}");
            }
        }
    }

    #[test]
    fn sections_fill_a_wall_exactly() {
        let places: Vec<_> = spaced(10.0, 0.63).collect();
        assert_eq!(places.len(), 16);
        let (_, first) = places[0];
        let (_, last) = places[15];
        assert!((first + last).abs() < 1e-5 && (first + 5.0 - 0.3125).abs() < 1e-5);
    }

    #[test]
    fn a_barrel_topples_only_when_hit_hard() {
        let mut shove = Shove::resting(1, Vec3::ZERO);
        for step in 1..60 {
            shove.push(vec3(step as f32 * 0.01, 0.0, 0.0), 0.016);
        }
        assert!(!shove.toppled);
        for step in 1..60 {
            shove.push(vec3(0.6 + step as f32 * 0.08, 0.0, 0.0), 0.016);
        }
        assert!(shove.toppled && shove.lying.value > 0.9);
        let axis = shove.rolling().transform_vector3(Vec3::Y);
        assert!(axis.y.abs() < 0.2 && axis.x.abs() < 0.2, "liegt quer zur Fahrt: {axis}");
    }
}
