//! Die Figuren: ein eigener Satz, gedrechselt aus Umrissen, der Springer von Hand
//! geformt. Jede Figur steht mit dem Fuß im Ursprung; ein Feld ist eine Einheit breit.
//!
//! Die Kamera blickt schräg von oben, also muss jede Figur an ihrem Kopf zu erkennen
//! sein: Kugel, Zinnen, Mitra mit Kerbe, Perlenkranz, Kreuz und Pferdekopf.

use std::f32::consts::{FRAC_PI_2, TAU};

use lancenter_games::chess::PieceKind;
use macroquad::prelude::*;

use crate::scene::{Ring, Shape};

/// Ecken je Breitenkreis der gedrechselten Teile.
const SEGMENTS: u16 = 20;
/// Um so viel sind die Figuren größer als ihre Umrisse unten: Sie sollen ihr Feld
/// gut füllen, ohne dass jede Zahl darin krumm wird.
const SCALE: f32 = 1.08;
/// Ecken je Querschnitt von Hals und Kopf des Springers.
const LIMB_SEGMENTS: u16 = 12;

/// In so viele Scheiben ist eine Figur der Höhe nach geteilt, um zu prüfen, ob der
/// Zeiger sie trifft.
const SLICES: usize = 16;
/// Um so viel darf der Zeiger danebenliegen.
const SLACK: f32 = 0.03;

/// Eine Figur aus zwei Körpern für zwei Farbtöne.
pub(super) struct Model {
    pub body: Shape,
    /// Zierrat im zweiten Ton: Kragen und was die Figur krönt.
    pub trim: Shape,
    pub height: f32,
    /// Halbmesser des Fußes.
    pub radius: f32,
    /// Größter Abstand von der Achse je Scheibe, von unten nach oben.
    girth: [f32; SLICES],
}

impl Model {
    fn new(body: &Shape, trim: &Shape, height: f32, radius: f32) -> Self {
        let grown = |part: &Shape| {
            let mut shape = Shape::default();
            shape.append(part, Mat4::from_scale(Vec3::splat(SCALE)));
            shape
        };
        let (body, trim, height) = (grown(body), grown(trim), height * SCALE);
        let mut girth = [0.0_f32; SLICES];
        for point in body.points().iter().chain(trim.points()) {
            let slice = (point.position.y / height * SLICES as f32) as usize;
            if let Some(girth) = girth.get_mut(slice.min(SLICES - 1)) {
                *girth = girth.max(point.position.xz().length());
            }
        }
        // Ein glattes Stück hat in seiner Mitte keine Ecken: Dort gilt, was zwischen
        // den Scheiben darunter und darüber liegt.
        let known: Vec<_> = (0..).zip(girth).filter(|&(_, girth)| girth > 0.0).collect();
        for (slice, girth) in (0..).zip(&mut girth) {
            let below = known.iter().rev().find(|&&(known, _)| known <= slice);
            let above = known.iter().find(|&&(known, _)| known >= slice);
            if let (Some(&(low, narrow)), Some(&(high, wide))) = (below, above)
                && low < high
            {
                let between = (slice - low) as f32 / (high - low) as f32;
                *girth = narrow + (wide - narrow) * between;
            }
        }
        Self { body, trim, height, radius: radius * SCALE, girth }
    }

    /// In welcher Höhe ein Strahl die Figur trifft, die mit dem Fuß im Ursprung steht.
    /// `start` ist der Punkt des Strahls in Höhe des Fußes, `slope` sein Versatz je
    /// Einheit Höhe, beide von oben gesehen. Je höher, desto näher am Auge.
    pub(super) fn struck(&self, start: Vec2, slope: Vec2) -> Option<f32> {
        (0..SLICES).zip(self.girth).rev().find_map(|(slice, girth)| {
            let height = (slice as f32 + 0.5) / SLICES as f32 * self.height;
            ((start + slope * height).length() <= girth + SLACK).then_some(height)
        })
    }
}

pub(super) struct Set {
    pawn: Model,
    knight: Model,
    bishop: Model,
    rook: Model,
    queen: Model,
    king: Model,
}

impl Set {
    pub(super) fn new() -> Self {
        Self {
            pawn: pawn(),
            knight: knight(),
            bishop: bishop(),
            rook: rook(),
            queen: queen(),
            king: king(),
        }
    }

    pub(super) fn model(&self, kind: PieceKind) -> &Model {
        match kind {
            PieceKind::Pawn => &self.pawn,
            PieceKind::Knight => &self.knight,
            PieceKind::Bishop => &self.bishop,
            PieceKind::Rook => &self.rook,
            PieceKind::Queen => &self.queen,
            PieceKind::King => &self.king,
        }
    }
}

/// Umriss eines Drehkörpers von oben nach unten, als (Abstand von der Achse, Höhe).
/// Die Normalen ergeben sich aus dem Verlauf: weich, außer an einer [`Self::edge`].
#[derive(Default)]
struct Profile(Vec<Vec2>);

impl Profile {
    fn to(mut self, radius: f32, height: f32) -> Self {
        self.0.push(vec2(radius, height));
        self
    }

    /// Scharfe Kante am letzten Punkt: Die Flächen davor und danach behalten je ihre
    /// eigene Richtung.
    fn edge(mut self) -> Self {
        self.0.extend(self.0.last().copied());
        self
    }

    /// Bogen einer Kugel um `middle` auf der Achse, zwischen zwei Winkeln in Grad ab
    /// dem obersten Punkt.
    fn ball(mut self, middle: f32, radius: f32, (from, to): (f32, f32)) -> Self {
        const STEPS: u8 = 6;
        self.0.extend((0..=STEPS).map(|step| {
            let angle = from + (to - from) * f32::from(step) / f32::from(STEPS);
            let (sin, cos) = angle.to_radians().sin_cos();
            // Genau auf der Achse, damit dort eine Spitze statt eines Lochs entsteht.
            vec2(if angle <= 0.0 { 0.0 } else { radius * sin }, middle + radius * cos)
        }));
        self
    }

    /// Der Fuß, den alle Figuren teilen: eine Stufe und ein runder Wulst.
    fn foot(self, radius: f32) -> Self {
        self.to(0.68 * radius, 0.165)
            .edge()
            .to(0.84 * radius, 0.145)
            .edge()
            .to(0.96 * radius, 0.125)
            .to(radius, 0.09)
            .to(radius, 0.035)
            .to(radius - 0.03, 0.0)
    }

    fn turn(&self) -> Shape {
        let points = &self.0;
        // Nach außen zeigt, was beim Weg nach unten links liegt.
        let facing = |from: Vec2, to: Vec2| (to - from).perp().normalize_or_zero();
        let rings: Vec<_> = points
            .iter()
            .enumerate()
            .map(|(index, &point)| {
                let before = index.checked_sub(1).and_then(|before| points.get(before));
                let after = points.get(index + 1);
                let normal = if point.x <= 0.0 {
                    vec2(0.0, if index == 0 { 1.0 } else { -1.0 })
                } else {
                    let before = before.map_or(Vec2::ZERO, |&before| facing(before, point));
                    let after = after.map_or(Vec2::ZERO, |&after| facing(point, after));
                    (before + after).normalize_or_zero()
                };
                Ring::new(point.x, point.y, normal)
            })
            .collect();
        Shape::lathe(&rings, SEGMENTS)
    }
}

/// Schmaler Wulst um den Hals einer Figur.
fn collar(radius: f32, height: f32) -> Shape {
    const HALF: f32 = 0.024;
    Profile::default()
        .to(radius * 0.5, height + HALF)
        .to(radius - 0.014, height + HALF)
        .to(radius, height + 0.008)
        .to(radius, height - 0.008)
        .to(radius - 0.014, height - HALF)
        .to(radius * 0.5, height - HALF)
        .turn()
}

fn at(x: f32, y: f32, z: f32) -> Mat4 {
    Mat4::from_translation(vec3(x, y, z))
}

fn pawn() -> Model {
    let radius = 0.27;
    let body = Profile::default()
        .ball(0.6, 0.155, (0.0, 140.0))
        .to(0.085, 0.465)
        .to(0.09, 0.38)
        .to(0.115, 0.28)
        .to(0.15, 0.21)
        .foot(radius)
        .turn();
    Model::new(&body, &collar(0.17, 0.46), 0.755, radius)
}

fn rook() -> Model {
    let radius = 0.31;
    let (wall, top) = (0.235, 0.8);
    let mut body = Profile::default()
        .to(0.0, top - 0.05)
        .to(0.15, top - 0.05)
        .edge()
        .to(0.15, top)
        .edge()
        .to(wall, top)
        .edge()
        .to(wall, 0.655)
        .edge()
        .to(0.18, 0.59)
        .to(0.165, 0.5)
        .to(0.172, 0.34)
        .to(0.195, 0.23)
        .foot(radius)
        .turn();
    // Zinnen: Sie machen den Turm von oben unverwechselbar.
    let merlon = Shape::block(vec3(0.095, 0.1, 0.1), 0.014);
    for step in 0..6u8 {
        let turn = Mat4::from_rotation_y(TAU * f32::from(step) / 6.0);
        body.append(&merlon, turn * at(wall - 0.0475, top + 0.04, 0.0));
    }
    // Der Boden zwischen den Zinnen im zweiten Ton: So erkennt man auch den dunklen Turm.
    let mut trim = collar(0.205, 0.6);
    trim.append(&Shape::cylinder(0.152, 0.02, 0.004, SEGMENTS), at(0.0, top - 0.045, 0.0));
    Model::new(&body, &trim, 0.89, radius)
}

fn bishop() -> Model {
    let radius = 0.3;
    let body = Profile::default()
        .ball(1.065, 0.045, (0.0, 140.0))
        .to(0.04, 1.02)
        .to(0.09, 0.95)
        .to(0.125, 0.87)
        .to(0.137, 0.8)
        .to(0.125, 0.735)
        .to(0.09, 0.69)
        .to(0.078, 0.66)
        .to(0.085, 0.52)
        .to(0.108, 0.36)
        .to(0.145, 0.23)
        .foot(radius)
        .turn();
    let mut trim = collar(0.16, 0.675);
    // Die Kerbe der Mitra als schräges Band.
    let band = Shape::cylinder(0.139, 0.03, 0.006, SEGMENTS);
    let slant = Mat4::from_rotation_z(-0.62) * Mat4::from_scale(vec3(1.08, 1.0, 0.99));
    trim.append(&band, at(0.012, 0.855, 0.0) * slant);
    Model::new(&body, &trim, 1.11, radius)
}

fn queen() -> Model {
    let radius = 0.33;
    let rim = 1.12;
    let body = Profile::default()
        .ball(1.215, 0.05, (0.0, 140.0))
        .to(0.055, 1.165)
        .to(0.11, 1.135)
        .to(0.15, 1.095)
        .edge()
        .to(0.168, rim)
        .edge()
        .to(0.2, rim)
        .edge()
        .to(0.195, rim - 0.03)
        .to(0.145, 0.99)
        .to(0.105, 0.915)
        .to(0.09, 0.87)
        .to(0.085, 0.78)
        .to(0.092, 0.62)
        .to(0.115, 0.42)
        .to(0.155, 0.25)
        .foot(radius)
        .turn();
    let mut trim = collar(0.17, 0.865);
    // Perlen auf den Zacken der Krone.
    let pearl = Shape::sphere(0.036, 8);
    for step in 0..8u8 {
        let turn = Mat4::from_rotation_y(TAU * f32::from(step) / 8.0);
        trim.append(&pearl, turn * at(0.186, rim + 0.022, 0.0));
    }
    Model::new(&body, &trim, 1.265, radius)
}

fn king() -> Model {
    let radius = 0.34;
    let body = Profile::default()
        .to(0.0, 1.2)
        .to(0.09, 1.19)
        .to(0.16, 1.155)
        .edge()
        .to(0.205, 1.145)
        .to(0.205, 1.1)
        .edge()
        .to(0.155, 1.01)
        .to(0.115, 0.94)
        .to(0.1, 0.895)
        .to(0.095, 0.8)
        .to(0.102, 0.64)
        .to(0.125, 0.43)
        .to(0.165, 0.26)
        .foot(radius)
        .turn();
    let mut trim = collar(0.18, 0.89);
    // Das Kreuz steht quer zum Blick, damit es als Kreuz zu sehen ist.
    trim.append(&Shape::block(vec3(0.06, 0.25, 0.06), 0.012), at(0.0, 1.305, 0.0));
    trim.append(&Shape::block(vec3(0.19, 0.06, 0.06), 0.012), at(0.0, 1.335, 0.0));
    Model::new(&body, &trim, 1.43, radius)
}

/// Der Springer blickt nach +x. Hals und Kopf sind zwei Glieder mit ovalem
/// Querschnitt, die im Genick einen deutlichen Winkel bilden: An ihm, an der Schnauze
/// und an den Ohren erkennt man das Pferd auch schräg von oben.
fn knight() -> Model {
    let radius = 0.31;
    let mut body = Profile::default()
        .to(0.0, 0.3)
        .to(0.19, 0.29)
        .to(0.215, 0.25)
        .to(0.2, 0.21)
        .foot(radius)
        .turn();
    let neck = [
        (vec2(-0.03, 0.2), 0.215, 0.185),
        (vec2(-0.055, 0.36), 0.2, 0.17),
        (vec2(-0.06, 0.5), 0.175, 0.15),
        (vec2(-0.035, 0.63), 0.16, 0.14),
        (vec2(0.01, 0.74), 0.15, 0.135),
        (vec2(0.045, 0.83), 0.12, 0.12),
        (vec2(0.055, 0.875), 0.06, 0.07),
    ];
    let head = [
        (vec2(-0.035, 0.88), 0.07, 0.08),
        (vec2(0.025, 0.85), 0.14, 0.13),
        (vec2(0.115, 0.78), 0.16, 0.135),
        (vec2(0.21, 0.695), 0.125, 0.11),
        (vec2(0.3, 0.615), 0.095, 0.09),
        (vec2(0.365, 0.557), 0.092, 0.092),
        (vec2(0.405, 0.522), 0.055, 0.065),
    ];
    body.append(&limb(&neck), Mat4::IDENTITY);
    body.append(&limb(&head), Mat4::IDENTITY);
    let ear = Profile::default().to(0.0, 0.17).to(0.036, 0.08).to(0.056, 0.0).turn();
    for side in [-1.0, 1.0] {
        let tilt = Quat::from_rotation_x(side * 0.34) * Quat::from_rotation_z(-0.25);
        let place = vec3(0.005, 0.88, side * 0.078);
        body.append(&ear, Mat4::from_rotation_translation(tilt, place));
    }

    let mut trim = collar(0.225, 0.25);
    // Die Mähne läuft als Kamm vom Schopf den Nacken hinab.
    let mane = [
        (vec2(0.015, 0.97), 0.03, 0.03),
        (vec2(-0.075, 0.915), 0.06, 0.042),
        (vec2(-0.155, 0.79), 0.065, 0.045),
        (vec2(-0.2, 0.64), 0.065, 0.045),
        (vec2(-0.215, 0.49), 0.06, 0.042),
        (vec2(-0.2, 0.36), 0.045, 0.036),
        (vec2(-0.18, 0.3), 0.02, 0.02),
    ];
    trim.append(&limb(&mane), Mat4::IDENTITY);
    let eye = Shape::sphere(0.026, 8);
    for side in [-1.0, 1.0] {
        trim.append(&eye, at(0.145, 0.805, side * 0.118));
    }
    Model::new(&body, &trim, 1.04, radius)
}

/// Glied mit ovalem Querschnitt entlang einer Linie in der Ebene z = 0. Je Stelle:
/// Mitte, halbe Ausdehnung quer zur Linie in der Ebene und halbe Dicke nach z.
fn limb(spine: &[(Vec2, f32, f32)]) -> Shape {
    let mut shape = Shape::default();
    let middle = |index: usize| spine.get(index).map(|&(middle, ..)| middle);
    let mut rows = Vec::with_capacity(spine.len());
    let mut ends = Vec::with_capacity(spine.len());
    for (index, &(center, depth, width)) in spine.iter().enumerate() {
        let before = index.checked_sub(1).and_then(middle).unwrap_or(center);
        let after = middle(index + 1).unwrap_or(center);
        let along = (after - before).normalize_or_zero();
        let across = along.perp().extend(0.0);
        rows.push(shape.points().len() as u16);
        ends.push(along.extend(0.0));
        for segment in 0..LIMB_SEGMENTS {
            let angle = TAU * f32::from(segment) / f32::from(LIMB_SEGMENTS);
            let (sin, cos) = (angle + FRAC_PI_2).sin_cos();
            let offset = across * (cos * depth) + Vec3::Z * (sin * width);
            // Bei einem Oval zeigt die Normale stärker zur flachen Seite.
            let normal = across * (cos / depth) + Vec3::Z * (sin / width);
            shape.point(center.extend(0.0) + offset, normal);
        }
    }
    for pair in rows.windows(2) {
        let &[lower, upper] = pair else { continue };
        for segment in 0..LIMB_SEGMENTS {
            let next = (segment + 1) % LIMB_SEGMENTS;
            shape.quad(lower + segment, lower + next, upper + next, upper + segment);
        }
    }
    // Beide Enden schließt je eine Kappe.
    let caps = [(0, -1.0), (spine.len().saturating_sub(1), 1.0)];
    for (index, direction) in caps {
        let (Some(center), Some(&row), Some(&along)) =
            (middle(index), rows.get(index), ends.get(index))
        else {
            continue;
        };
        let tip = shape.point(center.extend(0.0), along * direction);
        for segment in 0..LIMB_SEGMENTS {
            shape.triangle(tip, row + segment, row + (segment + 1) % LIMB_SEGMENTS);
        }
    }
    shape
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::scene::DRAW_CALL_VERTICES;

    #[test]
    fn every_piece_stands_on_its_square_and_can_be_drawn() {
        let set = Set::new();
        let mut heights = Vec::new();
        for kind in PieceKind::ALL {
            let model = set.model(kind);
            let points = || model.body.points().iter().chain(model.trim.points());
            assert!(points().count() < DRAW_CALL_VERTICES / 4, "{kind:?}");
            assert!(points().all(|point| (point.normal.length() - 1.0).abs() < 1e-3), "{kind:?}");
            let reach = points().fold(Vec3::ZERO, |reach, point| reach.max(point.position.abs()));
            assert!(reach.x < 0.5 && reach.z < 0.5, "{kind:?} ragt über sein Feld");
            let low = points().map(|point| point.position.y).fold(f32::MAX, f32::min);
            let high = points().map(|point| point.position.y).fold(f32::MIN, f32::max);
            assert!(low.abs() < 1e-5, "{kind:?} steht nicht auf dem Brett");
            assert!((high - model.height).abs() < 0.025, "{kind:?}: {high}");
            assert!(reach.x.max(reach.z) > model.radius - 1e-3, "{kind:?}");
            heights.push(model.height);
            // Der Zeiger trifft die Figur von oben auf dem Kopf und von der Seite am Fuß,
            // aber nicht neben ihrem schlanken Hals.
            assert!(model.struck(Vec2::ZERO, Vec2::ZERO).is_some(), "{kind:?}");
            assert!(model.struck(vec2(model.radius - 0.02, 0.0), Vec2::ZERO).is_some(), "{kind:?}");
            assert!(model.struck(vec2(0.6, 0.0), Vec2::ZERO).is_none(), "{kind:?}");
            let beside_neck = vec2(model.radius * 0.8, -model.height * 0.6);
            let missed = model.struck(beside_neck, vec2(0.0, 1.0)).is_none();
            assert!(missed || kind == PieceKind::Knight, "{kind:?}");
        }
        // Bauer, Turm, Springer, Läufer, Dame, König: jede Figur höher als die vorige.
        heights.swap(1, 3);
        heights.swap(2, 3);
        assert!(heights.is_sorted(), "{heights:?}");
    }
}
