//! Wo das Brett in der Welt liegt, wie die Kamera darauf blickt und welches Feld der
//! Zeiger trifft.
//!
//! Ein Feld ist eine Einheit groß, das Brett liegt flach auf dem Tisch mit seiner
//! Mitte im Ursprung. Wer unten sitzt, bestimmt allein die Umrechnung zwischen Feldern
//! und Welt: Kamera und Licht bleiben für beide Farben dieselben.

use lancenter_games::chess::{Color, SIZE, Square};
use macroquad::prelude::*;

use crate::scene::{Stage, View};

/// Halbe Kantenlänge der 64 Felder.
pub(super) const HALF: f32 = SIZE as f32 / 2.0;
/// Breite des Rahmens rings um die Felder.
pub(super) const FRAME: f32 = 0.52;
/// Höhe der Felder über dem Tisch.
pub(super) const TOP: f32 = 0.2;

/// Steil genug, dass jede Figur ihr Feld zeigt und keine die hinter ihr verdeckt, und
/// flach genug, dass man die Figuren an ihrem Umriss erkennt.
pub(super) const VIEW: View = View {
    target: Vec3::new(0.0, 0.0, 0.05),
    distance: 38.0,
    pitch: 0.96,
    yaw: 0.0,
    // Schmal, damit die Figuren am Rand nicht nach außen kippen.
    fov: 0.266,
    fade: (9.0, 14.5),
    shift: Vec2::ZERO,
};

/// Blick fast von der Seite auf einzelne Figuren, die über Tafeln der Oberfläche
/// liegen: So zeigt jede ihren Umriss. Weit über dem Tisch, damit dessen Schattierung
/// am Fuß nicht greift.
pub(super) const PORTRAIT: View = View {
    target: Vec3::new(0.0, 100.0, 0.0),
    distance: 30.0,
    pitch: 0.34,
    yaw: 0.0,
    fov: 0.42,
    fade: (1000.0, 1001.0),
    shift: Vec2::ZERO,
};

/// Mitte eines Felds auf dem Brett, gesehen von der Farbe, die unten sitzt.
pub(super) fn center(square: Square, bottom: Color) -> Vec3 {
    let (file, rank) = (f32::from(square.file()), f32::from(square.rank()));
    let offset = vec3(file + 0.5 - HALF, 0.0, HALF - rank - 0.5);
    Vec3::Y * TOP + if bottom == Color::White { offset } else { -offset }
}

/// Feld unter einem Punkt der Welt; die Umkehrung von [`center`].
pub(super) fn square_at(point: Vec3, bottom: Color) -> Option<Square> {
    let point = if bottom == Color::White { point } else { -point };
    let (file, rank) = ((point.x + HALF).floor(), (HALF - point.z).floor());
    let on_board = |value: f32| (0.0..f32::from(SIZE)).contains(&value);
    (on_board(file) && on_board(rank)).then(|| Square::new(file as u8, rank as u8)).flatten()
}

/// Feld um einige Schritte nach rechts und nach hinten, so wie man es sieht.
pub(super) fn step(square: Square, (right, back): (i8, i8), bottom: Color) -> Option<Square> {
    let (right, back) = if bottom == Color::White { (right, back) } else { (-right, -back) };
    Square::new(square.file().checked_add_signed(right)?, square.rank().checked_add_signed(back)?)
}

/// Strahl vom Auge durch den Zeiger: wo er die Ebene der Felder trifft und wie weit er
/// je Einheit Höhe darüber abweicht.
#[derive(Debug, Clone, Copy)]
pub(super) struct Ray {
    pub on_board: Vec3,
    pub per_height: Vec3,
}

impl Ray {
    pub(super) fn through(stage: &Stage, pointer: Vec2) -> Option<Self> {
        let at = |height: f32| stage.pick_plane(pointer, Vec3::Y * height, Vec3::Y);
        let on_board = at(TOP)?;
        Some(Self { on_board, per_height: at(TOP + 1.0)? - on_board })
    }

    /// Punkt des Strahls in dieser Höhe über den Feldern.
    pub(super) fn at(self, height: f32) -> Vec3 {
        self.on_board + self.per_height * height
    }
}

/// Rechteck der virtuellen Fläche, das das Brett samt Rahmen einnimmt.
pub(super) fn board_area(stage: &Stage) -> Rect {
    let reach = HALF + FRAME;
    let corners = [(-1.0, -1.0), (1.0, -1.0), (-1.0, 1.0), (1.0, 1.0)]
        .map(|(x, z)| stage.project(vec3(x * reach, TOP, z * reach)));
    let (mut low, mut high) = (Vec2::splat(f32::MAX), Vec2::splat(f32::MIN));
    for point in corners.into_iter().flatten() {
        (low, high) = (low.min(point), high.max(point));
    }
    if low.x > high.x {
        return Rect::default();
    }
    Rect::new(low.x, low.y, high.x - low.x, high.y - low.y)
}
