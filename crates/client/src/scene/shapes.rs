//! Körper aus Dreiecken mit Normalen. Sie entstehen einmal und werden dann beliebig
//! oft gezeichnet, siehe [`Stage::shape`](super::Stage::shape).
//!
//! Kanten sind gebrochen: Über die schmale Fase hinweg mischt die Grafikkarte die
//! Normalen der angrenzenden Flächen, dadurch wirken Kanten rund und fangen Licht,
//! ohne mehr Ecken zu kosten.

use std::f32::consts::{PI, TAU};

use macroquad::math::{Mat3, Mat4, Vec2, Vec3, vec2, vec3};

/// Ecke eines Körpers.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Point {
    pub position: Vec3,
    /// Zeigt aus dem Körper heraus; Länge 1.
    pub normal: Vec3,
}

/// Ein Breitenkreis eines Drehkörpers, siehe [`Shape::lathe`].
#[derive(Debug, Clone, Copy)]
pub(crate) struct Ring {
    /// Abstand von der Achse; 0 ergibt einen einzelnen Punkt auf der Achse.
    pub radius: f32,
    pub height: f32,
    /// Normale als (von der Achse weg, nach oben).
    pub normal: Vec2,
}

impl Ring {
    pub(crate) const fn new(radius: f32, height: f32, normal: Vec2) -> Self {
        Self { radius, height, normal }
    }
}

#[derive(Debug, Clone, Default)]
pub(crate) struct Shape {
    points: Vec<Point>,
    indices: Vec<u16>,
}

impl Shape {
    pub(crate) fn points(&self) -> &[Point] {
        &self.points
    }

    /// Je drei Einträge bilden ein Dreieck, von außen gesehen gegen den Uhrzeigersinn.
    pub(crate) fn indices(&self) -> &[u16] {
        &self.indices
    }

    /// Fügt eine Ecke hinzu und liefert ihre Nummer für [`Self::triangle`] und
    /// [`Self::quad`]. Ein Körper fasst höchstens 65 536 Ecken, zeichnen lässt er sich
    /// nur bis zur Grenze eines Zeichenaufrufs.
    pub(crate) fn point(&mut self, position: Vec3, normal: Vec3) -> u16 {
        self.points.push(Point { position, normal: normal.normalize_or_zero() });
        (self.points.len() - 1) as u16
    }

    /// Die Reihenfolge der Ecken ist egal: Welche Seite außen liegt, sagen die Normalen.
    pub(crate) fn triangle(&mut self, a: u16, b: u16, c: u16) {
        let corner = |index: u16| self.points.get(usize::from(index)).copied();
        let (Some(first), Some(second), Some(third)) = (corner(a), corner(b), corner(c)) else {
            return;
        };
        let facing = (second.position - first.position).cross(third.position - first.position);
        // Ohne Fläche gäbe es nichts zu sehen.
        if facing.length_squared() < 1e-12 {
            return;
        }
        let outward = first.normal + second.normal + third.normal;
        self.indices.extend(if facing.dot(outward) < 0.0 { [a, c, b] } else { [a, b, c] });
    }

    /// Viereck aus Ecken, die der Reihe nach um die Fläche laufen.
    pub(crate) fn quad(&mut self, a: u16, b: u16, c: u16, d: u16) {
        self.triangle(a, b, c);
        self.triangle(a, c, d);
    }

    /// Hängt einen anderen Körper verschoben, gedreht oder vergrößert an. So entsteht
    /// aus Einzelteilen ein Körper, der sich in einem Zug zeichnen lässt.
    pub(crate) fn append(&mut self, other: &Self, pose: Mat4) {
        let base = self.points.len() as u16;
        let turn = normal_matrix(pose);
        self.points.extend(other.points.iter().map(|point| Point {
            position: pose.transform_point3(point.position),
            normal: (turn * point.normal).normalize_or_zero(),
        }));
        self.indices.extend(other.indices.iter().map(|index| index + base));
    }

    /// Quader um den Ursprung mit gebrochenen Kanten der Breite `bevel`.
    pub(crate) fn block(size: Vec3, bevel: f32) -> Self {
        let mut shape = Self::default();
        let half = size / 2.0;
        let inner = (half - Vec3::splat(bevel)).max(Vec3::ZERO);
        let sign = |positive: bool| if positive { 1.0 } else { -1.0 };
        // Jede der acht Ecken dreimal: einmal für jede Fläche, die dort anliegt.
        let number = |corner: usize, axis: usize| (corner * 3 + axis) as u16;
        for corner in 0..8 {
            let signs = Vec3::from_array([0, 1, 2].map(|axis| sign(corner >> axis & 1 == 1)));
            for axis in 0..3 {
                let on_face = Vec3::from_array([0, 1, 2].map(|other| f32::from(other == axis)));
                let position = signs * (half * on_face + inner * (Vec3::ONE - on_face));
                shape.point(position, signs * on_face);
            }
        }
        for axis in 0..3 {
            let (next, last) = ((axis + 1) % 3, (axis + 2) % 3);
            for side in 0..2 {
                // Fläche: die vier Ecken auf dieser Seite, einmal herum.
                let around = [(0, 0), (1, 0), (1, 1), (0, 1)]
                    .map(|(u, v)| number(side << axis | u << next | v << last, axis));
                let [a, b, c, d] = around;
                shape.quad(a, b, c, d);
            }
            // Kanten entlang dieser Achse: Streifen zwischen den beiden Nachbarflächen.
            for (u, v) in [(0, 0), (1, 0), (1, 1), (0, 1)] {
                let [low, high] = [0, 1].map(|side| side << axis | u << next | v << last);
                shape.quad(
                    number(low, next),
                    number(high, next),
                    number(high, last),
                    number(low, last),
                );
            }
        }
        for corner in 0..8 {
            shape.triangle(number(corner, 0), number(corner, 1), number(corner, 2));
        }
        shape
    }

    /// Drehkörper um die y-Achse: Die Breitenkreise werden von oben nach unten mit
    /// Flächen verbunden. `segments` ist die Zahl der Ecken je Kreis.
    pub(crate) fn lathe(profile: &[Ring], segments: u16) -> Self {
        let mut shape = Self::default();
        let mut rows = Vec::with_capacity(profile.len());
        for ring in profile {
            let start = shape.points.len() as u16;
            if ring.radius <= 0.0 {
                shape.point(vec3(0.0, ring.height, 0.0), vec3(0.0, ring.normal.y, 0.0));
                rows.push((start, true));
                continue;
            }
            for segment in 0..segments {
                let (sin, cos) = (TAU * f32::from(segment) / f32::from(segments)).sin_cos();
                shape.point(
                    vec3(cos * ring.radius, ring.height, sin * ring.radius),
                    vec3(cos * ring.normal.x, ring.normal.y, sin * ring.normal.x),
                );
            }
            rows.push((start, false));
        }
        for pair in rows.windows(2) {
            let &[(upper, upper_is_tip), (lower, lower_is_tip)] = pair else { continue };
            for segment in 0..segments {
                let next = (segment + 1) % segments;
                match (upper_is_tip, lower_is_tip) {
                    (true, true) => {}
                    (true, false) => shape.triangle(upper, lower + segment, lower + next),
                    (false, true) => shape.triangle(upper + segment, upper + next, lower),
                    (false, false) => {
                        shape.quad(upper + segment, upper + next, lower + next, lower + segment);
                    }
                }
            }
        }
        shape
    }

    /// Drehkörper aus seinem Umriss von oben nach unten, als (Abstand von der Achse,
    /// Höhe). Die Normalen ergeben sich aus dem Verlauf: weich, außer wo ein Punkt
    /// zweimal hintereinander steht. Dort entsteht eine scharfe Kante, an der die
    /// Flächen davor und danach je ihre eigene Richtung behalten.
    pub(crate) fn turned(outline: &[Vec2], segments: u16) -> Self {
        // Nach außen zeigt, was beim Weg nach unten links liegt.
        let facing = |from: Vec2, to: Vec2| (to - from).perp().normalize_or_zero();
        let rings: Vec<_> = outline
            .iter()
            .enumerate()
            .map(|(index, &point)| {
                let before = index.checked_sub(1).and_then(|before| outline.get(before));
                let after = outline.get(index + 1);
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
        Self::lathe(&rings, segments)
    }

    /// Stehender Zylinder um den Ursprung mit gebrochenen Rändern; flach ergibt er
    /// einen Spielstein, hoch eine Säule.
    pub(crate) fn cylinder(radius: f32, height: f32, bevel: f32, segments: u16) -> Self {
        let top = height / 2.0;
        let (up, out) = (vec2(0.0, 1.0), vec2(1.0, 0.0));
        Self::lathe(
            &[
                Ring::new(0.0, top, up),
                Ring::new(radius - bevel, top, up),
                Ring::new(radius, top - bevel, out),
                Ring::new(radius, bevel - top, out),
                Ring::new(radius - bevel, -top, -up),
                Ring::new(0.0, -top, -up),
            ],
            segments,
        )
    }

    /// Kugel um den Ursprung.
    pub(crate) fn sphere(radius: f32, segments: u16) -> Self {
        Self::capsule(radius, 2.0 * radius, segments)
    }

    /// Stehende Kapsel um den Ursprung: ein Zylinder mit Halbkugeln an den Enden.
    /// `height` ist die ganze Höhe samt der Kappen.
    pub(crate) fn capsule(radius: f32, height: f32, segments: u16) -> Self {
        let half = (height / 2.0 - radius).max(0.0);
        // Gerade Zahl, damit ein Kreis genau am Äquator liegt.
        let rows = (segments / 4).max(1) * 2;
        let ring = |row: u16, lift: f32| {
            let (sin, cos) = (PI * f32::from(row) / f32::from(rows)).sin_cos();
            let on_axis = row == 0 || row == rows;
            let distance = if on_axis { 0.0 } else { radius * sin };
            Ring::new(distance, radius * cos + lift, vec2(sin, cos))
        };
        let upper = (0..=rows / 2).map(|row| ring(row, half));
        // Der Äquator ein zweites Mal, falls dazwischen ein gerades Stück liegt.
        let lower = (rows / 2..=rows).skip(usize::from(half <= 0.0)).map(|row| ring(row, -half));
        Self::lathe(&upper.chain(lower).collect::<Vec<_>>(), segments)
    }

    /// Flache Scheibe in der Ebene y = 0, nur von oben sichtbar.
    pub(crate) fn disc(radius: f32, segments: u16) -> Self {
        let up = vec2(0.0, 1.0);
        Self::lathe(&[Ring::new(0.0, 0.0, up), Ring::new(radius, 0.0, up)], segments)
    }
}

/// Dreht Normalen so, dass sie auch nach ungleichmäßigem Vergrößern senkrecht auf
/// ihrer Fläche stehen.
pub(crate) fn normal_matrix(pose: Mat4) -> Mat3 {
    let linear = Mat3::from_mat4(pose);
    // Auf null zusammengedrückt, gibt es keine Flächen mehr und damit nichts zu drehen.
    if linear.determinant().abs() < 1e-12 { Mat3::ZERO } else { linear.inverse().transpose() }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn triangles(shape: &Shape) -> impl Iterator<Item = [Point; 3]> + '_ {
        let (corners, _) = shape.indices().as_chunks::<3>();
        corners.iter().map(|corners| corners.map(|corner| shape.points()[usize::from(corner)]))
    }

    /// Bei gewölbten Körpern um den Ursprung zeigt jede Fläche vom Ursprung weg.
    fn faces_outward(shape: &Shape) -> bool {
        triangles(shape).all(|[a, b, c]| {
            let facing = (b.position - a.position).cross(c.position - a.position);
            facing.dot(a.position + b.position + c.position) > 0.0
        })
    }

    fn extent(shape: &Shape) -> Vec3 {
        shape.points().iter().fold(Vec3::ZERO, |extent, point| extent.max(point.position.abs()))
    }

    #[test]
    fn bodies_are_closed_and_face_outward() {
        let bodies = [
            ("Quader", Shape::block(vec3(1.0, 2.0, 3.0), 0.1), 44),
            ("Zylinder", Shape::cylinder(0.5, 1.0, 0.1, 12), 5 * 12 * 2 - 2 * 12),
            ("Kugel", Shape::sphere(0.5, 12), 12 * 2 * 6 - 2 * 12),
            ("Kapsel", Shape::capsule(0.5, 2.0, 12), 12 * 2 * 7 - 2 * 12),
        ];
        for (name, shape, expected) in bodies {
            assert_eq!(shape.indices().len(), expected * 3, "{name}");
            assert!(faces_outward(&shape), "{name}");
            // Geschlossen heißt: Jede Kante gehört zu genau zwei Flächen.
            let mut edges = std::collections::HashMap::new();
            for &[a, b, c] in shape.indices().as_chunks::<3>().0 {
                for edge in [(a, b), (b, c), (c, a)] {
                    *edges.entry(edge).or_insert(0) += 1;
                }
            }
            let closed = edges
                .iter()
                .all(|(&(from, to), &count)| count == 1 && edges.get(&(to, from)) == Some(&1));
            assert!(closed, "{name}");
        }
    }

    #[test]
    fn bodies_have_the_requested_size() {
        let near = |a: Vec3, b: Vec3| (a - b).abs().max_element() < 1e-5;
        assert!(near(extent(&Shape::block(vec3(1.0, 2.0, 3.0), 0.1)), vec3(0.5, 1.0, 1.5)));
        assert!(near(extent(&Shape::cylinder(0.5, 3.0, 0.1, 16)), vec3(0.5, 1.5, 0.5)));
        assert!(near(extent(&Shape::sphere(0.5, 16)), Vec3::splat(0.5)));
        assert!(near(extent(&Shape::capsule(0.5, 2.0, 16)), vec3(0.5, 1.0, 0.5)));
        assert_eq!(Shape::disc(1.0, 8).indices().len(), 8 * 3);
    }

    #[test]
    fn appended_parts_keep_their_shape() {
        let mut shape = Shape::block(Vec3::ONE, 0.1);
        let part = Shape::sphere(0.5, 8);
        let pose = Mat4::from_scale_rotation_translation(
            vec3(1.0, 2.0, 1.0),
            macroquad::math::Quat::from_rotation_z(1.0),
            vec3(5.0, 0.0, 0.0),
        );
        shape.append(&part, pose);
        assert_eq!(shape.points().len(), 24 + part.points().len());
        let appended = Shape { points: shape.points[24..].to_vec(), indices: Vec::new() };
        assert!(appended.points().iter().all(|point| (point.normal.length() - 1.0).abs() < 1e-4));
        assert!(shape.indices().iter().all(|&index| usize::from(index) < shape.points().len()));
    }
}
