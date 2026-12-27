//! Wo die Arena in der Welt liegt.
//!
//! Wie bei den anderen Echtzeitspielen wird nur hier zwischen Kacheln und Welt umgerechnet:
//! Eine Kachel ist eine Einheit groß. Arenen liegen mit ihrer Mitte im Ursprung; die größeren
//! Strecken beginnen an derselben Ecke und reichen weiter hinaus, siehe [`middle`].

use std::f32::consts::{FRAC_PI_2, SQRT_2};

use lancenter_derby::{ARENA_HEIGHT, ARENA_WIDTH, Body, CHAMFER, Layout, Position};
use macroquad::prelude::*;

/// Halbe Größe einer Arena in Einheiten der Welt.
pub(super) const HALF: Vec2 = Vec2::new(ARENA_WIDTH as f32 / 2.0, ARENA_HEIGHT as f32 / 2.0);

/// Halbe Größe dieses Schauplatzes.
pub(super) fn half(layout: Layout) -> Vec2 {
    Vec2::from(layout.size()) / 2.0
}

/// Seine Mitte in der Welt.
pub(super) fn middle(layout: Layout) -> Vec3 {
    let shift = half(layout) - HALF;
    vec3(shift.x, 0.0, shift.y)
}

/// Teil der virtuellen Fläche, der dem Spiel gehört, unabhängig von der Kamera.
pub(super) const FIELD_AREA: Rect = Rect::new(0.0, 0.0, 984.0, 720.0);

/// Punkt auf dem Boden unter einer Stelle der Arena.
pub(super) fn ground(position: Position) -> Vec3 {
    vec3(position.x - HALF.x, 0.0, position.y - HALF.y)
}

/// Wo die Räder eines Autos stehen oder fliegen.
pub(super) fn place(body: &Body) -> Vec3 {
    ground(body.position) + Vec3::Y * body.height
}

/// Stelle auf dem Boden, wie ihn sieht, wer sich in der Höhe `from` befindet.
pub(super) fn floor(layout: Layout, position: Position, from: f32) -> Vec3 {
    ground(position) + Vec3::Y * layout.floor(position, from).height
}

/// Umkehrung von [`ground`].
pub(super) fn position(place: Vec3) -> Position {
    Position { x: place.x + HALF.x, y: place.z + HALF.y }
}

/// Drehung um die Hochachse für einen Körper, der nach +z blickt, aus einem Winkel der
/// Simulation (0 nach rechts, ein Viertelkreis nach unten). Seine rechte Seite ist dann -x.
pub(super) fn turn(angle: f32) -> f32 {
    FRAC_PI_2 - angle
}

/// Richtung auf dem Boden aus einer der Simulation, etwa einem Tempo.
pub(super) fn along((x, y): (f32, f32)) -> Vec3 {
    vec3(x, 0.0, y)
}

/// Ecken eines Achtecks, das die Arena mit überall gleichem Abstand `outset` umgibt, der
/// Reihe nach um die Mitte. Mit 0 ist es der Rand, an dem Autos anstoßen.
pub(super) fn rim(layout: Layout, outset: f32) -> [Vec3; 8] {
    let half = half(layout) + Vec2::splat(outset);
    let cut = CHAMFER + outset * (2.0 - SQRT_2);
    let (x, z) = (half.x - cut, half.y - cut);
    [
        vec3(-x, 0.0, half.y),
        vec3(x, 0.0, half.y),
        vec3(half.x, 0.0, z),
        vec3(half.x, 0.0, -z),
        vec3(x, 0.0, -half.y),
        vec3(-x, 0.0, -half.y),
        vec3(-half.x, 0.0, -z),
        vec3(-half.x, 0.0, z),
    ]
    .map(|corner| corner + middle(layout))
}

/// Eine gerade Seite des Rands.
#[derive(Debug, Clone, Copy)]
pub(super) struct Wall {
    pub length: f32,
    /// Vom Rand aus gesehen: x läuft an ihm entlang, z zeigt aus der Arena hinaus, der
    /// Ursprung liegt in der Mitte der Seite.
    pub frame: Mat4,
}

/// Die acht Seiten des Achtecks aus [`rim`].
pub(super) fn walls(layout: Layout, outset: f32) -> impl Iterator<Item = Wall> {
    let corners = rim(layout, outset);
    let next = corners.into_iter().cycle().skip(1);
    corners.into_iter().zip(next).map(|(from, to)| {
        let across = (to - from).normalize_or_zero();
        let out = across.cross(Vec3::Y);
        let frame = Mat4::from_cols(
            across.extend(0.0),
            Vec4::Y,
            out.extend(0.0),
            ((from + to) / 2.0).extend(1.0),
        );
        Wall { length: from.distance(to), frame }
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bodies_turn_to_where_the_simulation_points() {
        for step in 0..16 {
            let angle = step as f32 * 0.4;
            let forward = Quat::from_rotation_y(turn(angle)) * Vec3::Z;
            assert!(forward.distance(along((angle.cos(), angle.sin()))) < 1e-5);
        }
    }

    #[test]
    fn the_rim_lies_where_the_simulation_stops_cars() {
        // Auf der Schräge ergeben beide Abstände von der Ecke zusammen die Abschrägung.
        let corners = rim(Layout::Pit, 0.0);
        assert!(corners.contains(&ground(Position { x: CHAMFER, y: 0.0 })));
        assert!(corners.contains(&ground(Position { x: 0.0, y: CHAMFER })));
        assert!(corners.contains(&ground(Position { x: 32.0, y: 20.0 - CHAMFER })));
        let corners = rim(Layout::Dirt, 0.0);
        assert!(corners.contains(&ground(Position { x: CHAMFER, y: 0.0 })));
        assert!(corners.contains(&ground(Position { x: 56.0, y: 35.0 - CHAMFER })));
    }

    #[test]
    fn walls_face_outward_and_keep_their_distance() {
        for (inner, outer) in walls(Layout::Dirt, 0.0).zip(walls(Layout::Dirt, 2.0)) {
            let out = inner.frame.z_axis.truncate();
            let place = inner.frame.w_axis.truncate();
            assert!(out.dot(place - middle(Layout::Dirt)) > 0.0);
            assert!((outer.frame.w_axis.truncate() - place).dot(out) - 2.0 < 1e-4);
            assert!(inner.frame.determinant() > 0.99, "sonst zeigten die Flächen nach innen");
        }
    }
}
