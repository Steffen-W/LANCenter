//! Wo die Arena in der Welt liegt.
//!
//! Wie bei den anderen Echtzeitspielen wird nur hier zwischen Kacheln und Welt umgerechnet:
//! Eine Kachel ist eine Einheit groß, die Arena liegt mit ihrer Mitte im Ursprung.

use std::f32::consts::{FRAC_PI_2, SQRT_2};

use lancenter_derby::{CHAMFER, GRID_HEIGHT, GRID_WIDTH, Position};
use macroquad::prelude::*;

/// Halbe Größe der Arena in Einheiten der Welt.
pub(super) const HALF: Vec2 = Vec2::new(GRID_WIDTH as f32 / 2.0, GRID_HEIGHT as f32 / 2.0);

/// Teil der virtuellen Fläche, der dem Spiel gehört, unabhängig von der Kamera.
pub(super) const FIELD_AREA: Rect = Rect::new(0.0, 0.0, 984.0, 720.0);

/// Punkt auf dem Boden unter einer Stelle der Arena.
pub(super) fn ground(position: Position) -> Vec3 {
    vec3(position.x - HALF.x, 0.0, position.y - HALF.y)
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
pub(super) fn rim(outset: f32) -> [Vec3; 8] {
    let half = HALF + Vec2::splat(outset);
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
pub(super) fn walls(outset: f32) -> impl Iterator<Item = Wall> {
    let corners = rim(outset);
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
        let corners = rim(0.0);
        assert!(corners.contains(&ground(Position { x: CHAMFER, y: 0.0 })));
        assert!(corners.contains(&ground(Position { x: 0.0, y: CHAMFER })));
        assert!(corners.contains(&ground(Position { x: 32.0, y: 20.0 - CHAMFER })));
    }

    #[test]
    fn walls_face_outward_and_keep_their_distance() {
        for (inner, outer) in walls(0.0).zip(walls(2.0)) {
            let out = inner.frame.z_axis.truncate();
            let middle = inner.frame.w_axis.truncate();
            assert!(out.dot(middle) > 0.0);
            assert!((outer.frame.w_axis.truncate() - middle).dot(out) - 2.0 < 1e-4);
            assert!(inner.frame.determinant() > 0.99, "sonst zeigten die Flächen nach innen");
        }
    }
}
