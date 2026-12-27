//! Fahrbahn, Leitplanken und Tore der Rennstrecken, dazu die kleine Karte.

use lancenter_derby::{BARRIER_RADIUS, CarState, DECK, Gate, PlayerId, Position, State, Track};
use macroquad::prelude::*;

use super::layout;
use crate::{
    scene::{
        Body, Layer, Paint, Shape, Stage,
        palette::{self, ACCENT_HOVER, GOOD, IVORY, PANEL, TEXT},
        pose, pulse,
    },
    ui::Ui,
};

/// Höhe der leuchtenden Pfosten am nächsten Tor.
const POST: f32 = 1.5;
/// Die Karte liegt unten links über der Strecke; so viele Punkte misst dort eine Kachel.
const MAP: Rect = Rect::new(16.0, 584.0, 192.0, 122.0);
const MAP_SCALE: f32 = 3.2;

/// Weg am Stück, mit der Richtung an jeder Stelle, geschlossen. Alles liegt auf dem Boden.
fn way(track: &Track) -> Vec<(Vec3, Vec3)> {
    let path: Vec<_> = track.path.iter().map(|&at| layout::ground(at)).collect();
    let before = path.iter().cycle().skip(path.len().saturating_sub(1));
    let after = path.iter().cycle().skip(1);
    let mut way: Vec<_> = path
        .iter()
        .zip(before.zip(after))
        .map(|(&at, (&from, &to))| (at, (to - from).normalize_or(Vec3::X)))
        .collect();
    way.extend(way.first().copied());
    way
}

/// Band entlang des Wegs, von `from` bis `to` rechts seiner Mitte. `keep` sagt, wo es liegt,
/// und bekommt die Nummer der Stelle und die Mitte des Bandes. `raised` legt es auf die Brücke.
fn band(
    track: &Track,
    [from, to]: [f32; 2],
    raised: bool,
    keep: impl Fn(usize, Vec3) -> bool,
) -> Shape {
    let mut shape = Shape::default();
    let mut last: Option<[u16; 2]> = None;
    for (index, (at, along)) in way(track).into_iter().enumerate() {
        let right = along.cross(Vec3::Y);
        let middle = at + right * f32::midpoint(from, to);
        let height = if raised { track.height(index) } else { 0.0 };
        let mut normal = Vec3::Y;
        if raised && let Some(before) = index.checked_sub(1) {
            let step =
                track.path.get(before).map_or(1.0, |&before| layout::ground(before).distance(at));
            normal =
                (Vec3::Y * step - along * (height - track.height(before))).normalize_or(Vec3::Y);
        }
        let place = |aside: f32| at + right * aside + Vec3::Y * height;
        let edge = [from, to].map(|aside| shape.point(place(aside), normal));
        if !keep(index, middle) {
            last = None;
            continue;
        }
        if let Some([left, beside]) = last {
            let [next_left, next] = edge;
            shape.quad(left, beside, next, next_left);
        }
        last = Some(edge);
    }
    shape
}

pub(super) fn road(track: &Track) -> Shape {
    band(track, [-track.width / 2.0, track.width / 2.0], false, |_, _| true)
}

/// Abstand der hellen Linien von der Mitte, links und rechts.
fn lines(track: &Track) -> [[f32; 2]; 2] {
    let half = track.width / 2.0;
    [[-half + 0.08, -half + 0.26], [half - 0.26, half - 0.08]]
}

/// Helle Linien an beiden Rändern. An einer Kreuzung lassen sie die andere Fahrbahn frei.
pub(super) fn edges(track: &Track) -> [Shape; 2] {
    lines(track).map(|ends| {
        band(track, ends, false, |_, at| {
            track.distance(layout::position(at)) > track.width / 2.0 - 0.4
        })
    })
}

/// Teile einer Brücke.
pub(super) struct Bridge {
    pub road: Shape,
    pub lines: [Shape; 2],
    /// Geländer, abwechselnd in zwei Tönen.
    pub rails: [Shape; 2],
    /// Flanken des Damms, Kanten der Fahrbahn, ihre Unterseite und die Wände an der Durchfahrt.
    pub walls: Shape,
}

/// `None`, wenn die Strecke überall eben ist.
pub(super) fn bridge(track: &Track) -> Option<Bridge> {
    let is_raised = |index: usize| track.height(index) > 0.0;
    let count = track.path.len();
    let near =
        |index: usize, _| is_raised(index) || is_raised(index + 1) || is_raised(index + count - 1);
    if !(0..count).any(is_raised) {
        return None;
    }
    let half = track.width / 2.0;
    let mut rails = [Shape::default(), Shape::default()];
    let mut walls = Shape::default();
    for barrier in track.barriers.iter().filter(|barrier| barrier.is_abutment()) {
        let ends = [barrier.from, barrier.to].map(layout::ground);
        beam(&mut walls, ends, BARRIER_RADIUS, [(0.0, barrier.high); 2]);
    }
    let way = way(track);
    for (index, pair) in way.windows(2).enumerate() {
        let &[from, to] = pair else { continue };
        if !is_raised(index) && !is_raised(index + 1) {
            continue;
        }
        let heights = [index, index + 1].map(|index| track.height(index));
        let mut is_open = false;
        for side in [-1.0, 1.0] {
            let post = |(at, along): (Vec3, Vec3)| {
                at + along.cross(Vec3::Y) * side * (half + BARRIER_RADIUS)
            };
            let ends = [post(from), post(to)];
            let gap = track.barriers.iter().any(|barrier| {
                barrier.low > 0.0 && layout::ground(barrier.from).distance(ends[0]) < 0.01
            });
            is_open |= gap;
            let foot = |height: f32| if gap { height - DECK } else { 0.0 };
            beam(
                &mut walls,
                ends,
                BARRIER_RADIUS,
                heights.map(|height| (foot(height), height + 0.12)),
            );
            if let Some(rail) = rails.get_mut(index / 2 % 2) {
                let top = heights.map(|height| (height + 0.12, height + 0.46));
                beam(rail, ends, 0.6 * BARRIER_RADIUS, top);
            }
        }
        if is_open {
            let corner = |(at, along): (Vec3, Vec3), side: f32, height: f32| {
                at + along.cross(Vec3::Y) * side * half + Vec3::Y * (height - DECK)
            };
            let [start, end] = heights;
            let below = [
                corner(from, -1.0, start),
                corner(from, 1.0, start),
                corner(to, 1.0, end),
                corner(to, -1.0, end),
            ];
            face(&mut walls, below, Vec3::NEG_Y);
        }
    }
    Some(Bridge {
        road: band(track, [-half, half], true, near),
        lines: lines(track).map(|ends| band(track, ends, true, near)),
        rails,
        walls,
    })
}

/// Viereck, dessen Vorderseite in die Richtung `normal` zeigt.
pub(super) fn face(shape: &mut Shape, corners: [Vec3; 4], normal: Vec3) {
    let [a, b, c, d] = corners.map(|corner| shape.point(corner, normal));
    shape.quad(a, b, c, d);
}

/// Mauer zwischen zwei Stellen, an beiden Enden mit eigener Unter- und Oberkante.
fn beam(shape: &mut Shape, [from, to]: [Vec3; 2], half: f32, [start, end]: [(f32, f32); 2]) {
    let along = (to - from).normalize_or(Vec3::X);
    let right = along.cross(Vec3::Y);
    let up = |at: Vec3, height: f32| at + Vec3::Y * height;
    for side in [-1.0, 1.0] {
        let out = right * side;
        let (a, b) = (from + out * half, to + out * half);
        face(shape, [up(a, start.0), up(b, end.0), up(b, end.1), up(a, start.1)], out);
    }
    let (a, b) = (up(from, start.1), up(to, end.1));
    let normal = right.cross(b - a).normalize_or(Vec3::Y);
    let aside = right * half;
    let normal = if normal.y < 0.0 { -normal } else { normal };
    face(shape, [a - aside, a + aside, b + aside, b - aside], normal);
    for (at, (low, high), out) in [(from, start, -along), (to, end, along)] {
        let [left, right] = [at - aside, at + aside];
        face(shape, [up(left, low), up(right, low), up(right, high), up(left, high)], out);
    }
}

/// Lage eines Tors auf der Fahrbahn: x läuft quer nach rechts, z in Fahrtrichtung.
fn stand(gate: &Gate) -> Mat4 {
    let along = layout::along(gate.direction);
    let right = along.cross(Vec3::Y);
    let place = layout::ground(gate.position) + Vec3::Y * gate.height;
    Mat4::from_cols((-right).extend(0.0), Vec4::Y, along.extend(0.0), place.extend(1.0))
}

/// Pfeile auf der Fahrbahn kurz hinter jedem zweiten Tor.
pub(super) fn arrows(track: &Track) -> impl Iterator<Item = (Shape, Mat4)> {
    let shape = || {
        let mut shape = Shape::default();
        let corners = [(0.0, 0.9), (0.75, 0.0), (0.4, 0.0), (0.0, 0.45), (-0.4, 0.0), (-0.75, 0.0)];
        let [tip, right, inner_right, notch, inner_left, left] =
            corners.map(|(x, z)| shape.point(vec3(x, 0.0, z), Vec3::Y));
        for [a, b, c] in [
            [tip, right, inner_right],
            [tip, inner_right, notch],
            [tip, notch, inner_left],
            [tip, inner_left, left],
        ] {
            shape.triangle(a, c, b);
        }
        shape
    };
    let level = track.gates.iter().skip(1).step_by(2).filter(|gate| gate.height <= 0.0);
    level.flat_map(move |gate| {
        [0.0, 1.1].map(|further| (shape(), stand(gate) * Mat4::from_translation(Vec3::Z * further)))
    })
}

/// Felder der Ziellinie; `true` für die hellen.
pub(super) fn finish_line(track: &Track) -> impl Iterator<Item = (bool, Mat4, Vec3)> {
    const FIELD: f32 = 0.5;
    let count = (track.width / FIELD) as i16;
    let across = track.width / f32::from(count);
    let frame = track.gates.first().map(stand);
    frame.into_iter().flat_map(move |frame| {
        (0..count).flat_map(move |column| {
            (0..2_i16).map(move |row| {
                let x = (f32::from(column) + 0.5) * across - track.width / 2.0;
                let place = vec3(x, 0.0, (f32::from(row) - 0.5) * FIELD);
                let size = vec3(across, 0.002, FIELD);
                ((column + row) % 2 == 0, frame * Mat4::from_translation(place), size)
            })
        })
    })
}

/// Lage und Länge jeder Leitplanke, x läuft an ihr entlang.
pub(super) fn rails(track: &Track) -> impl Iterator<Item = (Mat4, f32)> {
    // Die an einer Brücke gehören zu ihr, siehe [`bridge`].
    let level = track.barriers.iter().filter(|_| track.is_walled());
    level.map(|barrier| {
        let (from, to) = (layout::ground(barrier.from), layout::ground(barrier.to));
        let way = to - from;
        let turn = Quat::from_rotation_y((-way.z).atan2(way.x));
        let place = Mat4::from_rotation_translation(turn, from.lerp(to, 0.5));
        (place, way.length())
    })
}

/// Dicke einer Leitplanke, wie Autos sie spüren.
pub(super) const RAIL: f32 = 2.0 * BARRIER_RADIUS;

/// Hebt das nächste Tor hervor und deutet das übernächste an.
pub(super) fn draw_gates(stage: &mut Stage, track: &Track, car: &CarState, time: f64) {
    if car.place > 0 {
        return;
    }
    let beat = pulse(time, 1.3);
    for (further, strength) in [(0, 1.0), (1, 0.3)] {
        let Some(gate) = track.next_gate(car.gates.saturating_add(further)) else { continue };
        let frame = stand(gate);
        let color = palette::mix(GOOD, TEXT, 0.15 * beat);
        let half = track.width / 2.0;
        // Ein Streifen auf dem Boden, der in Fahrtrichtung ausläuft.
        for (step, fade) in [(0.0, 0.34), (0.4, 0.2), (0.8, 0.1)] {
            let place = pose(vec3(0.0, 0.03, step), vec3(track.width, 0.002, 0.36));
            let opacity = strength * fade * (0.75 + 0.25 * beat);
            // Auf einer Brücke läge eine Markierung für den Untergrund unter der Fahrbahn.
            let layer = if gate.height > 0.0 { Layer::Ghost } else { Layer::Decal };
            let paint = Paint { layer, ..Paint::decal(color, opacity) };
            stage.body(Body::Cube, frame * place, paint);
        }
        for side in [-1.0, 1.0] {
            let foot = vec3(side * (half + BARRIER_RADIUS), 0.0, 0.0);
            let height = POST * (0.55 + 0.45 * strength);
            let post = pose(foot + Vec3::Y * height / 2.0, vec3(0.16, height, 0.16));
            let tone = palette::mix(palette::shade(PANEL, 1.4), color, strength);
            stage.body(Body::Cube, frame * post, Paint::glowing(tone, 0.9 * strength));
            if further == 0 {
                let top = frame.transform_point3(foot + Vec3::Y * height);
                stage.halo(top, 0.7, color, 0.35 + 0.2 * beat);
            }
        }
    }
}

/// Karte der Strecke mit allen Autos und dem nächsten eigenen Tor. Die mitfahrende Kamera
/// zeigt sonst nur ein kurzes Stück.
pub(super) fn draw_map(ui: &Ui, state: &State, cars: &[CarState], me: Option<PlayerId>) {
    let Some(track) = state.layout.track() else { return };
    ui.panel(MAP, palette::with_alpha(PANEL, 0.82));
    let place = |at: Position| MAP.point() + vec2(at.x, at.y) * MAP_SCALE + vec2(6.4, 5.0);
    let road = palette::with_alpha(IVORY, 0.38);
    let ends = track.path.iter().cycle().skip(1);
    let pieces: Vec<_> = track.path.iter().zip(ends).enumerate().collect();
    for &(_, (&from, &to)) in &pieces {
        ui.line(place(from), place(to), 5.0, road);
    }
    // Die Brücke liegt sichtbar über der anderen Fahrbahn.
    let high = |index: usize| track.height(index).min(track.height(index + 1)) > 1.0;
    for (width, color) in [(8.0, PANEL), (5.0, palette::mix(PANEL, IVORY, 0.6))] {
        for &(_, (&from, &to)) in pieces.iter().filter(|&&(index, _)| high(index)) {
            ui.line(place(from), place(to), width, color);
        }
    }
    let across = |gate: &Gate, color: Color| {
        let (x, y) = gate.direction;
        let aside = vec2(-y, x) * 5.5;
        ui.line(place(gate.position) - aside, place(gate.position) + aside, 2.5, color);
    };
    if let Some(gate) = track.gates.first() {
        across(gate, TEXT);
    }
    let own = me.and_then(|me| cars.iter().find(|car| car.id == me));
    let next = own.filter(|car| car.place == 0).and_then(|car| track.next_gate(car.gates));
    if let Some(gate) = next {
        across(gate, GOOD);
    }
    // Das eigene Auto zuletzt, damit es niemand verdeckt.
    let others = cars.iter().filter(|car| car.present && Some(car.id) != me);
    for car in others.chain(own) {
        let at = place(car.body.position);
        if Some(car.id) == me {
            ui.spot(at, 6.0, ACCENT_HOVER);
        }
        ui.spot(at, 4.0, palette::seat(usize::from(car.id.0)));
    }
}

#[cfg(test)]
mod tests {
    use lancenter_derby::Layout;

    use super::*;

    fn tracks() -> impl Iterator<Item = &'static Track> {
        Layout::TRACKS.into_iter().filter_map(Layout::track)
    }

    #[test]
    fn every_track_fits_on_the_map() {
        for at in tracks().flat_map(|track| &track.path) {
            let place = vec2(at.x, at.y) * MAP_SCALE + vec2(6.4, 5.0);
            assert!(place.x > 6.0 && place.y > 6.0, "{at:?}");
            assert!(place.x < MAP.w - 6.0 && place.y < MAP.h - 6.0, "{at:?}");
        }
    }

    #[test]
    fn the_road_is_as_wide_as_the_simulation_says_and_faces_up() {
        for track in tracks() {
            let road = road(track);
            assert!(road.points().iter().all(|point| {
                track.distance(layout::position(point.position)) < track.width / 2.0 + 0.1
            }));
            assert_eq!(road.points().len(), 2 * (track.path.len() + 1));
        }
    }

    #[test]
    fn rails_run_from_end_to_end() {
        for track in tracks().filter(|track| track.is_walled()) {
            for ((frame, length), barrier) in rails(track).zip(&track.barriers) {
                let ends =
                    [-0.5, 0.5].map(|end| frame.transform_point3(vec3(end * length, 0.0, 0.0)));
                let (from, to) = (layout::ground(barrier.from), layout::ground(barrier.to));
                assert!(ends[0].distance(from) + ends[1].distance(to) < 1e-3, "{barrier:?}");
            }
        }
    }
}
