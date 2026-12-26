//! Wo das Spielfeld in der Welt liegt und wie die Kamera darauf blickt.
//!
//! Nur hier wird zwischen den Kacheln der Simulation und der Welt der Bühne
//! umgerechnet: Eine Kachel ist eine Einheit groß, das Feld liegt flach auf dem Tisch
//! mit seiner Mitte im Ursprung. Aus x der Simulation wird x der Welt, aus y (nach
//! unten) wird z (zum Betrachter).

use lancenter_arena::{GRID_HEIGHT, GRID_WIDTH, Position, Tile};
use macroquad::prelude::*;

use crate::{
    games::realtime::FIELD_MIDDLE,
    scene::{Stage, View},
};

/// Halbe Größe des Felds in Einheiten der Welt.
pub(super) const HALF: Vec2 = Vec2::new(GRID_WIDTH as f32 / 2.0, GRID_HEIGHT as f32 / 2.0);
/// Breite der Leiste rings um das Feld.
pub(super) const BORDER: f32 = 0.42;

/// Blick schräg von vorn oben auf die Mitte des Felds.
pub(super) const VIEW: View = View {
    target: Vec3::new(0.0, 0.0, 0.3),
    distance: 50.4,
    pitch: 1.05,
    yaw: 0.0,
    // Schmaler als sonst: Auf dem flachen Feld fielen stürzende Linien sofort auf.
    fov: 0.26,
    fade: (10.6, 16.0),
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

/// Laufende Nummer einer Kachel, für Tabellen mit [`Tile::COUNT`] Einträgen.
pub(super) fn slot(tile: Tile) -> usize {
    usize::from(tile.y()) * usize::from(GRID_WIDTH) + usize::from(tile.x())
}

/// Rechteck der virtuellen Fläche, das das Feld samt Leiste einnimmt.
pub(super) fn field_area(stage: &Stage) -> Rect {
    stage.field_area(HALF + Vec2::splat(BORDER))
}
