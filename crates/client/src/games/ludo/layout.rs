//! Wo das Brett in der Welt liegt, wie die Kamera darauf blickt und wo Felder, Höfe
//! und der Würfel ihren Ort haben.
//!
//! Ein Feld ist eine Einheit groß, das Brett liegt flach auf dem Tisch mit seiner
//! Mitte im Ursprung. Der Rundweg bildet ein Kreuz aus elf mal elf Feldern, in den
//! vier Ecken liegen die Höfe. Wer unten sitzt, bestimmt allein die Umrechnung
//! zwischen Feldern und Welt: Kamera und Licht bleiben für alle dieselben.

use lancenter_games::ludo::{HOME, Place, RING, Seat};
use macroquad::prelude::*;

use crate::scene::{Stage, View};

/// Halbe Kantenlänge der Fläche mit den Feldern.
pub(super) const HALF: f32 = 5.95;
/// Breite des Rahmens rings um die Fläche.
pub(super) const FRAME: f32 = 0.4;
/// Höhe der Felder über dem Tisch.
pub(super) const TOP: f32 = 0.2;
/// Felder des Rundwegs je Ecke: von einem Startfeld bis vor das nächste.
const QUARTER: u8 = RING / 4;

/// Steil genug, dass keine Figur das Feld hinter ihr verdeckt, und flach genug, dass
/// man Figuren und Würfel als Körper erkennt.
pub(super) const VIEW: View = View {
    target: Vec3::new(0.0, 0.0, 0.25),
    distance: 52.0,
    pitch: 1.0,
    yaw: 0.0,
    // Schmal, damit die Figuren am Rand nicht nach außen kippen.
    fov: 0.266,
    fade: (13.5, 20.0),
    shift: Vec2::ZERO,
};

/// Die ersten Felder des Rundwegs ab dem Startfeld der Ecke unten links, als Spalte
/// und Reihe von der Brettmitte aus: den unteren Arm hinauf, den linken hinaus und um
/// dessen Spitze. Die anderen drei Viertel sind dasselbe, gedreht.
const ARM: [(i8, i8); QUARTER as usize] =
    [(-1, 5), (-1, 4), (-1, 3), (-1, 2), (-1, 1), (-2, 1), (-3, 1), (-4, 1), (-5, 1), (-5, 0)];

/// Mitte des Hofs in der Ecke unten links.
const YARD: Vec2 = Vec2::new(-3.5, 3.5);
/// Abstand der vier Plätze im Hof von dessen Mitte, je Achse.
const YARD_SPREAD: f32 = 0.56;

/// Wo der Würfel neben dem Brett liegt, wenn der Platz in der Ecke unten links ihn
/// hat, und wo für die Ecke oben links: je bei der Tafel des Spielers. Rechts liegt er
/// gespiegelt.
const DIE_BELOW: Vec2 = Vec2::new(-8.75, 1.75);
const DIE_ABOVE: Vec2 = Vec2::new(-8.75, -0.95);

/// Ecke des Bretts, in der ein Platz seinen Hof hat: 0 unten links, dann im
/// Uhrzeigersinn 1 oben links, 2 oben rechts, 3 unten rechts. Der Platz `bottom` sitzt
/// unten links, mit seinem Startfeld am unteren Rand.
pub(super) fn corner(seat: Seat, bottom: Seat) -> usize {
    (seat.index() + Seat::ALL.len() - bottom.index()) % Seat::ALL.len()
}

/// Dreht einen Punkt der Ecke unten links in eine andere Ecke.
pub(super) fn turned(point: Vec2, corner: usize) -> Vec2 {
    (0..corner % Seat::ALL.len()).fold(point, |point, _| vec2(-point.y, point.x))
}

fn on_board(point: Vec2) -> Vec3 {
    vec3(point.x, TOP, point.y)
}

/// Mitte eines Felds des Rundwegs, gezählt ab dem Startfeld der Ecke unten links.
pub(super) fn ring_from_corner(index: u8) -> Vec3 {
    let index = index % RING;
    let (column, row) = ARM.get(usize::from(index % QUARTER)).copied().unwrap_or_default();
    on_board(turned(vec2(f32::from(column), f32::from(row)), usize::from(index / QUARTER)))
}

/// Mitte eines Felds der Zielreihe einer Ecke, 0 außen bis 3 innen.
pub(super) fn home_in_corner(corner: usize, index: u8) -> Vec3 {
    on_board(turned(vec2(0.0, 4.0 - f32::from(index.min(HOME - 1))), corner))
}

/// Mitte eines Platzes im Hof einer Ecke.
pub(super) fn yard_in_corner(corner: usize, token: u8) -> Vec3 {
    let side = |bit: u8| if token & bit == 0 { -YARD_SPREAD } else { YARD_SPREAD };
    on_board(turned(YARD + vec2(side(1), side(2)), corner))
}

/// Mitte des Hofs einer Ecke.
pub(super) fn yard_center(corner: usize) -> Vec3 {
    on_board(turned(YARD, corner))
}

/// Wo eine Figur steht, gesehen von dem Platz, der unten sitzt.
pub(super) fn spot(seat: Seat, token: u8, place: Place, bottom: Seat) -> Vec3 {
    let corner = corner(seat, bottom);
    match place {
        Place::Yard => yard_in_corner(corner, token),
        Place::Ring(field) => {
            let shift = QUARTER * bottom.index() as u8;
            ring_from_corner((field % RING + RING - shift) % RING)
        }
        Place::Home(index) => home_in_corner(corner, index),
    }
}

/// Wo der Würfel auf dem Tisch liegt, wenn dieser Platz ihn hat.
pub(super) fn die_spot(seat: Seat, bottom: Seat) -> Vec3 {
    let corner = corner(seat, bottom);
    let left = if matches!(corner, 0 | 3) { DIE_BELOW } else { DIE_ABOVE };
    let side = if corner < 2 { 1.0 } else { -1.0 };
    vec3(left.x * side, 0.0, left.y)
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
}

/// Rechteck der virtuellen Fläche um Punkte der Welt.
fn area(stage: &Stage, points: impl IntoIterator<Item = Vec3>) -> Rect {
    let (mut low, mut high) = (Vec2::splat(f32::MAX), Vec2::splat(f32::MIN));
    for point in points.into_iter().filter_map(|point| stage.project(point)) {
        (low, high) = (low.min(point), high.max(point));
    }
    if low.x > high.x {
        return Rect::default();
    }
    Rect::new(low.x, low.y, high.x - low.x, high.y - low.y)
}

/// Rechteck der virtuellen Fläche, das das Brett samt Rahmen einnimmt.
pub(super) fn board_area(stage: &Stage) -> Rect {
    let reach = HALF + FRAME;
    let corners = [(-1.0, -1.0), (1.0, -1.0), (-1.0, 1.0), (1.0, 1.0)];
    area(stage, corners.map(|(x, z)| vec3(x * reach, TOP, z * reach)))
}

/// Rechteck der virtuellen Fläche, das ein Würfel der Kantenlänge `size` einnimmt, der
/// mit seiner Unterseite auf `at` liegt.
pub(super) fn die_area(stage: &Stage, at: Vec3, size: f32) -> Rect {
    let half = size / 2.0;
    let corners = (0..8u8).map(|corner| {
        let offset = |bit: u8| if corner & bit == 0 { -half } else { half };
        at + vec3(offset(1), half + offset(2), offset(4))
    });
    area(stage, corners)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn near(a: Vec3, b: Vec3) -> bool {
        a.distance(b) < 1e-4
    }

    #[test]
    fn the_course_is_a_closed_loop_of_neighbouring_fields() {
        let fields: Vec<_> = (0..RING).map(ring_from_corner).collect();
        for (index, &field) in fields.iter().enumerate() {
            let next = fields[(index + 1) % fields.len()];
            assert!((field.distance(next) - 1.0).abs() < 1e-4, "Feld {index}");
            assert_eq!(fields.iter().filter(|&&other| near(other, field)).count(), 1);
        }
    }

    #[test]
    fn every_seat_sees_its_own_corner_at_the_bottom_left() {
        for bottom in Seat::ALL {
            assert_eq!(corner(bottom, bottom), 0);
            assert_eq!(corner(bottom.next(), bottom), 1);
            let start = spot(bottom, 0, Place::Ring(bottom.start_field()), bottom);
            assert!(near(start, vec3(-1.0, TOP, 5.0)), "{bottom:?}");
            // Vom letzten Feld des Rundwegs geht es geradeaus in die Zielreihe.
            let entry = spot(bottom, 0, Place::Ring(bottom.home_entry()), bottom);
            assert!(near(entry, vec3(0.0, TOP, 5.0)));
            for index in 0..HOME {
                let home = spot(bottom, 0, Place::Home(index), bottom);
                assert!(near(home, vec3(0.0, TOP, 4.0 - f32::from(index))));
            }
            let yard = spot(bottom, 0, Place::Yard, bottom);
            assert!(yard.x < -2.0 && yard.z > 2.0);
            assert!(
                die_spot(bottom, bottom).x < -HALF && die_spot(bottom.opposite(), bottom).x > HALF
            );
        }
        // Für alle liegt dasselbe Feld an derselben Stelle des Bretts, nur gedreht.
        let seen_by_one = spot(Seat::Two, 0, Place::Ring(Seat::Two.start_field()), Seat::One);
        assert!(near(seen_by_one, vec3(-5.0, TOP, -1.0)));
    }

    #[test]
    fn no_two_places_of_a_board_coincide() {
        let mut places = Vec::new();
        places.extend((0..RING).map(ring_from_corner));
        for corner in 0..4 {
            places.extend((0..HOME).map(|index| home_in_corner(corner, index)));
            places.extend((0..4).map(|token| yard_in_corner(corner, token)));
        }
        for (index, &place) in places.iter().enumerate() {
            assert!(places[index + 1..].iter().all(|&other| place.distance(other) > 0.9));
            assert!(place.x.abs() < HALF && place.z.abs() < HALF);
        }
    }
}
