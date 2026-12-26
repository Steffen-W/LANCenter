//! Die Körper des Spiels: eine gedrechselte Figur und der Würfel mit seinen Augen.

use std::f32::consts::{FRAC_PI_2, PI};

use macroquad::prelude::*;

use crate::scene::Shape;

/// Ecken je Breitenkreis der Figur.
const SEGMENTS: u16 = 18;
/// Um so viel darf der Zeiger neben der Figur liegen.
const SLACK: f32 = 0.04;
/// In so vielen Höhen wird geprüft, ob der Zeiger die Figur trifft.
const SLICES: u8 = 14;

/// Kantenlänge des Würfels.
pub(super) const DIE_SIZE: f32 = 0.92;
/// Rundung seiner Kanten.
const DIE_BEVEL: f32 = 0.13;
/// Halbmesser eines Auges und Abstand der äußeren Augen von der Mitte ihrer Seite.
const PIP: f32 = 0.085;
const PIP_SPREAD: f32 = 0.235;
/// So weit liegen die Augen über der Seite, sonst flimmern beide ineinander.
const PIP_LIFT: f32 = 0.004;

/// Spielfigur: ein Kegel mit Kugelkopf, der mit dem Fuß im Ursprung steht.
pub(super) struct Pawn {
    pub body: Shape,
    /// Kragen unter dem Kopf, im zweiten Ton.
    pub trim: Shape,
    /// Umriss von oben nach unten als (Abstand von der Achse, Höhe).
    outline: Vec<Vec2>,
}

impl Pawn {
    pub(super) const HEIGHT: f32 = 1.14;
    /// Halbmesser des Fußes.
    pub(super) const RADIUS: f32 = 0.36;

    pub(super) fn new() -> Self {
        let (head, middle) = (0.21, Self::HEIGHT - 0.21);
        // Der Kopf: ein Kugelbogen vom Scheitel bis unter den Äquator.
        let mut outline: Vec<Vec2> = (0..=7u8)
            .map(|step| {
                let (sin, cos) = (f32::from(step) * 20.0).to_radians().sin_cos();
                vec2(if step == 0 { 0.0 } else { head * sin }, middle + head * cos)
            })
            .collect();
        outline.extend([
            vec2(0.1, 0.72),
            vec2(0.108, 0.6),
            vec2(0.15, 0.43),
            vec2(0.222, 0.265),
            vec2(0.306, 0.156),
            // Der Fuß: ein flacher Wulst mit scharfer Kante zum Kegel hin.
            vec2(0.306, 0.156),
            vec2(0.348, 0.126),
            vec2(Self::RADIUS, 0.084),
            vec2(Self::RADIUS, 0.036),
            vec2(Self::RADIUS - 0.036, 0.0),
        ]);
        let collar = [
            vec2(0.096, 0.72),
            vec2(0.18, 0.72),
            vec2(0.2, 0.694),
            vec2(0.2, 0.674),
            vec2(0.18, 0.648),
            vec2(0.096, 0.648),
        ];
        Self {
            body: Shape::turned(&outline, SEGMENTS),
            trim: Shape::turned(&collar, SEGMENTS),
            outline,
        }
    }

    /// Abstand des Umrisses von der Achse in dieser Höhe über dem Fuß.
    fn girth(&self, height: f32) -> f32 {
        let spans = self.outline.windows(2).filter_map(|pair| match pair {
            &[upper, lower] if (lower.y..=upper.y).contains(&height) => Some((upper, lower)),
            _ => None,
        });
        spans
            .map(|(upper, lower)| {
                let between = (upper.y - height) / (upper.y - lower.y).max(1e-6);
                upper.x + (lower.x - upper.x) * between
            })
            .fold(0.0, f32::max)
    }

    /// In welcher Höhe ein Strahl die Figur trifft, die mit dem Fuß im Ursprung steht.
    /// `start` ist der Punkt des Strahls in Höhe des Fußes, `slope` sein Versatz je
    /// Einheit Höhe, beide von oben gesehen. Je höher, desto näher am Auge.
    pub(super) fn struck(&self, start: Vec2, slope: Vec2) -> Option<f32> {
        (0..SLICES).rev().find_map(|slice| {
            let height = (f32::from(slice) + 0.5) / f32::from(SLICES) * Self::HEIGHT;
            ((start + slope * height).length() <= self.girth(height) + SLACK).then_some(height)
        })
    }
}

/// Der Würfel um den Ursprung: ein Körper für den Würfel, einer für alle Augen.
/// Gegenüberliegende Seiten ergeben zusammen sieben.
pub(super) struct Die {
    pub body: Shape,
    pub pips: Shape,
}

impl Die {
    pub(super) fn new() -> Self {
        let pip = Shape::disc(PIP, 14);
        let mut pips = Shape::default();
        for value in 1..=6 {
            let face =
                facing(value) * Mat4::from_translation(Vec3::Y * (DIE_SIZE / 2.0 + PIP_LIFT));
            for &(across, along) in pattern(value) {
                // Die Eins steht allein und fällt größer aus.
                let scale = if value == 1 { 1.5 } else { 1.0 };
                let place = vec3(f32::from(across), 0.0, f32::from(along)) * PIP_SPREAD;
                let pose = Mat4::from_translation(place) * Mat4::from_scale(Vec3::splat(scale));
                pips.append(&pip, face * pose);
            }
        }
        Self { body: Shape::block(Vec3::splat(DIE_SIZE), DIE_BEVEL), pips }
    }
}

/// Wo die Augen einer Seite liegen, in Schritten von der Mitte aus.
fn pattern(value: u8) -> &'static [(i8, i8)] {
    match value {
        1 => &[(0, 0)],
        2 => &[(-1, -1), (1, 1)],
        3 => &[(-1, -1), (0, 0), (1, 1)],
        4 => &[(-1, -1), (1, -1), (-1, 1), (1, 1)],
        5 => &[(-1, -1), (1, -1), (0, 0), (-1, 1), (1, 1)],
        _ => &[(-1, -1), (1, -1), (-1, 0), (1, 0), (-1, 1), (1, 1)],
    }
}

/// Dreht die Oberseite des Würfels dorthin, wo die Seite mit dieser Augenzahl liegt.
fn facing(value: u8) -> Mat4 {
    match value {
        1 => Mat4::IDENTITY,
        2 => Mat4::from_rotation_x(FRAC_PI_2),
        3 => Mat4::from_rotation_z(-FRAC_PI_2),
        4 => Mat4::from_rotation_z(FRAC_PI_2),
        5 => Mat4::from_rotation_x(-FRAC_PI_2),
        _ => Mat4::from_rotation_x(PI),
    }
}

/// Dreht den Würfel so, dass die Seite mit dieser Augenzahl oben liegt.
pub(super) fn showing(value: u8) -> Mat4 {
    facing(value).inverse()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_face_of_the_die_comes_up_with_its_own_pips() {
        let die = Die::new();
        let corners_per_pip = Shape::disc(PIP, 14).points().len();
        assert_eq!(die.pips.points().len(), 21 * corners_per_pip);
        for value in 1..=6u8 {
            let turned = showing(value);
            let top = die.pips.points().iter().filter(|point| {
                let lifted = turned.transform_point3(point.position).y > DIE_SIZE / 2.0;
                lifted && turned.transform_vector3(point.normal).y > 0.99
            });
            assert_eq!(top.count(), usize::from(value) * corners_per_pip, "Augenzahl {value}");
            // Die Seite gegenüber zeigt, was zu sieben fehlt.
            let bottom = die
                .pips
                .points()
                .iter()
                .filter(|point| turned.transform_point3(point.position).y < -DIE_SIZE / 2.0);
            assert_eq!(bottom.count(), usize::from(7 - value) * corners_per_pip);
        }
    }

    #[test]
    fn the_pawn_is_hit_where_it_is_drawn() {
        let pawn = Pawn::new();
        let reach = pawn.body.points().iter().map(|point| point.position.xz().length());
        assert!((reach.fold(0.0, f32::max) - Pawn::RADIUS).abs() < 1e-4);
        let top = pawn.body.points().iter().map(|point| point.position.y).fold(0.0, f32::max);
        assert!((top - Pawn::HEIGHT).abs() < 1e-4);
        // Senkrecht von oben: auf den Kopf und auf den Fuß, aber nicht daneben.
        let down = |x: f32| pawn.struck(vec2(x, 0.0), Vec2::ZERO);
        assert!(down(0.0).is_some_and(|height| height > 0.9));
        assert!(down(0.3).is_some_and(|height| height < 0.25));
        assert_eq!(down(Pawn::RADIUS + 2.0 * SLACK), None);
        // Schräg von vorn trifft der Strahl den Kopf, obwohl er hinter dem Fuß aufsetzt.
        assert!(pawn.struck(vec2(0.0, -0.6), vec2(0.0, 0.62)).is_some_and(|height| height > 0.7));
    }
}
