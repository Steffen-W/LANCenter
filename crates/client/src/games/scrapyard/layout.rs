//! Wo der Recyclinghof in der Welt liegt und wie die Kamera darauf blickt.
//!
//! Wie bei der Bombenarena wird nur hier zwischen Kacheln und Welt umgerechnet: Eine
//! Kachel ist eine Einheit groß, das Feld liegt mit seiner Mitte im Ursprung.

use std::f32::consts::FRAC_PI_2;

use lancenter_scrapyard::{GRID_HEIGHT, GRID_WIDTH, Position, Tile};
use macroquad::prelude::*;

use crate::{
    games::realtime::FIELD_MIDDLE,
    scene::{Stage, View},
};

/// Halbe Größe des Felds in Einheiten der Welt.
pub(super) const HALF: Vec2 = Vec2::new(GRID_WIDTH as f32 / 2.0, GRID_HEIGHT as f32 / 2.0);
/// Breite des Zauns rings um das Feld.
pub(super) const BORDER: f32 = 0.4;

pub(super) const VIEW: View = View {
    target: Vec3::new(0.0, 0.0, 0.3),
    distance: 100.0,
    pitch: 1.08,
    yaw: 0.0,
    fov: 0.26,
    fade: (22.0, 34.0),
    shift: Vec2::new(FIELD_MIDDLE - 640.0, 0.0),
};

/// Punkt auf dem Tisch unter einer Stelle des Felds.
pub(super) fn ground(position: Position) -> Vec3 {
    vec3(position.x - HALF.x, 0.0, position.y - HALF.y)
}

/// Mitte einer Kachel auf dem Tisch.
pub(super) fn tile(tile: Tile) -> Vec3 {
    ground(tile.center())
}

/// Stelle des Felds über einem Punkt des Tischs; die Umkehrung von [`ground`].
pub(super) fn position(point: Vec3) -> Position {
    Position { x: point.x + HALF.x, y: point.z + HALF.y }
}

/// Drehung um die Hochachse für einen Körper, der nach +z blickt, aus einem Winkel der
/// Simulation (0 nach rechts, ein Viertelkreis nach unten).
pub(super) fn turn(angle: f32) -> f32 {
    FRAC_PI_2 - angle
}

/// Richtung auf dem Tisch zu einem Winkel der Simulation.
pub(super) fn direction(angle: f32) -> Vec3 {
    vec3(angle.cos(), 0.0, angle.sin())
}

/// Richtung von der Mitte des Felds zur Kamera.
pub(super) fn to_camera() -> Vec3 {
    vec3(0.0, VIEW.pitch.sin(), VIEW.pitch.cos())
}

/// Rechteck der virtuellen Fläche, das das Feld samt Zaun einnimmt.
pub(super) fn field_area(stage: &Stage) -> Rect {
    stage.field_area(HALF + Vec2::splat(BORDER))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bodies_turn_to_where_the_simulation_points() {
        for step in 0..16 {
            let angle = step as f32 * 0.4;
            let forward = Quat::from_rotation_y(turn(angle)) * Vec3::Z;
            assert!(forward.distance(direction(angle)) < 1e-5);
        }
        let place = Position { x: 3.25, y: 17.5 };
        assert_eq!(position(ground(place)), place);
    }
}
