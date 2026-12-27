//! Fahrbahn, Leitplanken und Tore der Rennstrecken, dazu die kleine Karte.

use lancenter_derby::{BARRIER_RADIUS, CarState, Gate, PlayerId, Position, State, Track};
use macroquad::prelude::*;

use super::layout;
use crate::{
    scene::{
        Body, Paint, Shape, Stage,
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

/// Weg am Stück, mit der Richtung an jeder Stelle, geschlossen.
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

/// Band entlang des Wegs, von `from` bis `to` rechts seiner Mitte. `keep` sagt, wo es liegt.
fn band(track: &Track, [from, to]: [f32; 2], keep: impl Fn(Vec3) -> bool) -> Shape {
    let mut shape = Shape::default();
    let mut last: Option<[u16; 2]> = None;
    for (at, along) in way(track) {
        let right = along.cross(Vec3::Y);
        let middle = at + right * f32::midpoint(from, to);
        let edge = [from, to].map(|aside| shape.point(at + right * aside, Vec3::Y));
        if !keep(middle) {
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
    band(track, [-track.width / 2.0, track.width / 2.0], |_| true)
}

/// Helle Linien an beiden Rändern. An einer Kreuzung lassen sie die andere Fahrbahn frei.
pub(super) fn edges(track: &Track) -> [Shape; 2] {
    let half = track.width / 2.0;
    [[-half + 0.08, -half + 0.26], [half - 0.26, half - 0.08]].map(|ends| {
        band(track, ends, |at| {
            let at = Position { x: at.x + layout::HALF.x, y: at.z + layout::HALF.y };
            track.distance(at) > half - 0.4
        })
    })
}

/// Lage eines Tors auf dem Boden: x läuft quer nach rechts, z in Fahrtrichtung.
fn stand(gate: &Gate) -> Mat4 {
    let along = layout::along(gate.direction);
    let right = along.cross(Vec3::Y);
    Mat4::from_cols(
        (-right).extend(0.0),
        Vec4::Y,
        along.extend(0.0),
        layout::ground(gate.position).extend(1.0),
    )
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
    track.gates.iter().skip(1).step_by(2).flat_map(move |gate| {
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
    track.barriers.iter().map(|barrier| {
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
            stage.body(Body::Cube, frame * place, Paint::decal(color, opacity));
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
    for (&from, &to) in track.path.iter().zip(ends) {
        ui.line(place(from), place(to), 5.0, road);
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
                let at = Position {
                    x: point.position.x + layout::HALF.x,
                    y: point.position.z + layout::HALF.y,
                };
                track.distance(at) < track.width / 2.0 + 0.1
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
