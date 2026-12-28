//! Gelände: Erdwälle, Schanzen und erhöhte Fahrbahn.
//!
//! Der Boden ist überall eben und liegt auf Höhe 0; was hier steht, ragt daraus hervor. Nur
//! Seen liegen tiefer, und wer in sie hineinfährt, versinkt. Unter
//! einer Brücke liegen zwei Böden übereinander, deshalb gehört zu jeder Frage nach dem Boden
//! auch die Höhe, aus der gefragt wird, siehe [`crate::Layout::floor`].

use crate::{
    BARRIER_RADIUS, Barrier, Position,
    contact::{between, dot},
    track::nearest_between,
};

/// Höhe eines Autos, für Durchfahrten und dafür, wer über wen hinweg fliegt.
pub const CAR_HEIGHT: f32 = 0.7;
/// So hohe Kanten überrollen die Räder noch.
pub(crate) const STEP: f32 = 0.35;

/// So hoch steht das Wasser in Seen.
pub const WATER_LEVEL: f32 = -0.35;

/// Nur wer tiefer fliegt, stößt an den Flanken einer Schanze an.
const FLANK: f32 = 0.3;

/// Boden an einer Stelle.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct Footing {
    pub height: f32,
    /// Anstieg je Kachel entlang x und y.
    pub slope: (f32, f32),
}

/// Erdwall mit weichen Flanken; er lässt sich überall überfahren. Mit negativer Höhe ist es ein
/// Becken für einen See.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Mound {
    /// Enden des Kamms. Fallen sie zusammen, ist es ein runder Hügel.
    pub from: Position,
    pub to: Position,
    /// Vom Kamm bis zum Fuß.
    pub reach: f32,
    pub height: f32,
}

impl Mound {
    pub(crate) const fn new(from: (f32, f32), to: (f32, f32), reach: f32, height: f32) -> Self {
        let from = Position { x: from.0, y: from.1 };
        Self { from, to: Position { x: to.0, y: to.1 }, reach, height }
    }

    pub(crate) fn footing(&self, at: Position) -> Footing {
        let on = Barrier::low(self.from, self.to).nearest(at);
        let distance = on.distance(at);
        if distance >= self.reach {
            return Footing::default();
        }
        let near = 1.0 - distance / self.reach;
        let steepness = -6.0 * self.height * near * (1.0 - near) / self.reach;
        let (dx, dy) = between(on, at);
        let share = steepness / distance.max(f32::MIN_POSITIVE);
        Footing {
            height: self.height * near * near * (3.0 - 2.0 * near),
            slope: (dx * share, dy * share),
        }
    }
}

/// Schanze: steigt gleichmäßig an und bricht dann ab.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Ramp {
    /// Mitte der unteren Kante.
    pub foot: Position,
    /// Fahrtrichtung, Länge 1.
    pub direction: (f32, f32),
    pub length: f32,
    pub width: f32,
    pub height: f32,
}

impl Ramp {
    pub(crate) const fn new(foot: (f32, f32), direction: (f32, f32), size: [f32; 3]) -> Self {
        let [length, width, height] = size;
        Self { foot: Position { x: foot.0, y: foot.1 }, direction, length, width, height }
    }

    /// Wie weit eine Stelle hinter der unteren Kante und rechts der Mitte liegt.
    fn seen_from(&self, at: Position) -> (f32, f32) {
        let ((dx, dy), (x, y)) = (between(self.foot, at), self.direction);
        (dx * x + dy * y, dy * x - dx * y)
    }

    /// Stelle so weit hinter der unteren Kante und rechts der Mitte.
    pub fn place(&self, along: f32, aside: f32) -> Position {
        let (x, y) = self.direction;
        Position { x: self.foot.x + x * along - y * aside, y: self.foot.y + y * along + x * aside }
    }

    pub(crate) fn footing(&self, at: Position) -> Option<Footing> {
        let (along, aside) = self.seen_from(at);
        let steepness = self.height / self.length;
        let (x, y) = self.direction;
        let is_on = (0.0..=self.length).contains(&along) && aside.abs() <= self.width / 2.0;
        let slope = (x * steepness, y * steepness);
        is_on.then_some(Footing { height: steepness * along, slope })
    }

    /// Ob hier Anlauf, Schanze oder Landung ist und deshalb nichts im Weg stehen soll.
    pub(crate) fn needs(&self, at: Position) -> bool {
        let (along, aside) = self.seen_from(at);
        (-4.0..self.length + 6.0).contains(&along) && aside.abs() < self.width / 2.0 + 0.8
    }

    /// Alles, woran man von hier aus anstößt. Wer auf der Schanze fährt, hat nichts vor sich;
    /// sein Bug ragt schon über Stellen, die höher liegen als er selbst.
    pub(crate) fn walls(&self, at: Position, height: f32) -> impl Iterator<Item = Barrier> {
        let is_on = self.footing(at).is_some_and(|here| here.height <= height + STEP);
        let walls = (!is_on).then(|| self.sides().into_iter().chain([self.back()]));
        walls.into_iter().flatten()
    }

    /// Feste Flanken. Ganz unten fehlen sie, dort kommt man auch von der Seite hinauf.
    pub(crate) fn sides(&self) -> [Barrier; 4] {
        let edge = self.width / 2.0 - BARRIER_RADIUS;
        let start = self.length * (STEP / self.height).min(1.0);
        let middle = f32::midpoint(start, self.length);
        let end = self.length - BARRIER_RADIUS;
        let side = |aside: f32, from: f32, to: f32| Barrier {
            from: self.place(from, aside),
            to: self.place(to, aside),
            low: 0.0,
            high: FLANK,
        };
        [
            side(-edge, start, middle),
            side(edge, start, middle),
            side(-edge, middle, end),
            side(edge, middle, end),
        ]
    }

    /// Die senkrechte Rückseite.
    pub(crate) fn back(&self) -> Barrier {
        let (end, edge) = (self.length - BARRIER_RADIUS, self.width / 2.0 - BARRIER_RADIUS);
        Barrier { from: self.place(end, -edge), to: self.place(end, edge), low: 0.0, high: FLANK }
    }
}

/// Gerades Stück erhöhter Fahrbahn.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct Rise {
    /// Nummer des Stücks auf dem Weg.
    pub index: usize,
    pub from: Position,
    pub to: Position,
    /// Höhe an beiden Enden.
    pub heights: (f32, f32),
    /// Halbe Breite.
    pub half: f32,
    /// Ob es an den Enden gerade abbricht. Sonst ist es dort rund, damit sich in Kurven kein
    /// Spalt auftut.
    pub cut: bool,
}

impl Rise {
    /// Weiter liegen die Nummern von Stücken nur auseinander, wenn die Fahrbahn inzwischen eine
    /// Schleife gemacht hat und hier über sich selbst hinwegführt.
    const LOOP: usize = 8;

    /// Die höchste Fahrbahn aus diesen Stücken, die nicht über `limit` liegt. Ihre Nummern steigen
    /// auf. In jeder Ebene zählt das nächste Stück, denn an den Enden und in Kurven überlappen
    /// sie sich.
    pub(crate) fn footing<'a>(
        rises: impl Iterator<Item = &'a Self>,
        at: Position,
        limit: f32,
    ) -> Option<Footing> {
        let mut best: Option<Footing> = None;
        let mut settle = |rise: &Self| {
            let footing = rise.under(at);
            if footing.height <= limit && best.is_none_or(|best| best.height < footing.height) {
                best = Some(footing);
            }
        };
        let mut level: Option<(f32, &Self)> = None;
        let mut last = 0;
        for rise in rises {
            if rise.reaches(at).is_none() {
                continue;
            }
            let distance = rise.nearest(at).distance(at);
            if let Some((_, nearest)) = level.filter(|_| rise.index > last + Self::LOOP) {
                settle(nearest);
                level = None;
            }
            last = rise.index;
            if level.is_none_or(|(least, _)| distance < least) {
                level = Some((distance, rise));
            }
        }
        if let Some((_, nearest)) = level {
            settle(nearest);
        }
        best
    }

    /// Höhe über dieser Stelle, falls das Stück dort liegt.
    pub(crate) fn reaches(&self, at: Position) -> Option<f32> {
        let is_on = self.nearest(at).distance(at) <= self.half && (!self.cut || self.spans(at));
        is_on.then(|| self.under(at).height)
    }

    fn nearest(&self, at: Position) -> Position {
        nearest_between(self.from, self.to, at)
    }

    /// Ob die Stelle neben dem Stück liegt und nicht vor oder hinter ihm.
    pub(crate) fn spans(&self, at: Position) -> bool {
        let (way, offset) = (between(self.from, self.to), between(self.from, at));
        let share = dot(way, offset) / dot(way, way).max(f32::MIN_POSITIVE);
        (-1e-3..=1.001).contains(&share)
    }

    fn under(&self, at: Position) -> Footing {
        let ((dx, dy), offset) = (between(self.from, self.to), between(self.from, at));
        let length = (dx * dx + dy * dy).max(f32::MIN_POSITIVE);
        let share = ((offset.0 * dx + offset.1 * dy) / length).clamp(0.0, 1.0);
        let (start, end) = self.heights;
        let steepness = (end - start) / length;
        let slope = (dx * steepness, dy * steepness);
        Footing { height: start + (end - start) * share, slope }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Layout;

    fn at(x: f32, y: f32) -> Position {
        Position { x, y }
    }

    #[test]
    fn the_slope_says_how_the_ground_really_rises() {
        for layout in Layout::ARENAS.into_iter().chain([Layout::Dirt, Layout::Lake]) {
            let (width, height) = layout.size();
            for step in 0..4000_u16 {
                let share = f32::from(step) / 4000.0;
                let place =
                    at(1.0 + share * (width - 2.0), 1.0 + (share * 61.0).fract() * (height - 2.0));
                let here = layout.floor(place, 9.0);
                for (dx, dy) in [(0.01, 0.0), (0.0, 0.01)] {
                    let there = layout.floor(at(place.x + dx, place.y + dy), 9.0);
                    let rise = here.slope.0 * dx + here.slope.1 * dy;
                    // An Kanten springt der Boden, dort gibt es keinen Anstieg.
                    let is_edge = (there.height - here.height).abs() > 0.02;
                    let is_bent = here.slope != there.slope;
                    let error = (there.height - here.height - rise).abs();
                    assert!(is_edge || is_bent || error < 1.5e-3, "{layout:?} {place:?}: {error}");
                }
            }
        }
    }

    #[test]
    fn a_bridge_rises_along_its_road_without_steps() {
        for layout in [Layout::Flyover, Layout::Lake] {
            let track = layout.track().unwrap();
            let count = track.path.len();
            for index in 0..count {
                let (from, to) = (track.path[index], track.path[(index + 1) % count]);
                let ends = (track.height(index), track.height(index + 1));
                if ends.0.max(ends.1) <= 0.0 {
                    continue;
                }
                for share in [0.0, 0.25, 0.5, 0.75, 1.0] {
                    // Aus der Höhe der Fahrbahn gefragt, denn eine andere führt darüber hinweg.
                    let road = ends.0 + (ends.1 - ends.0) * share;
                    let floor = layout.floor(from.lerp(to, share), road).height;
                    assert!((floor - road).abs() < 1e-3, "{index} {share}: {floor} statt {road}");
                }
            }
        }
    }

    #[test]
    fn a_ramp_is_climbed_from_the_foot_and_blocks_from_everywhere_else() {
        let ramp = Ramp::new((10.0, 5.0), (1.0, 0.0), [3.0, 2.4, 0.8]);
        assert_eq!(ramp.footing(at(9.9, 5.0)), None);
        assert!((ramp.footing(at(11.5, 5.0)).unwrap().height - 0.4).abs() < 1e-5);
        assert_eq!(ramp.footing(at(11.5, 6.3)), None);
        assert_eq!(ramp.footing(at(13.1, 5.0)), None);
        assert_eq!(ramp.walls(at(12.0, 7.0), 0.0).filter(|wall| wall.blocks(0.0)).count(), 5);
        assert_eq!(ramp.walls(at(12.0, 5.0), 0.5).count(), 0, "oben fährt man darüber");
    }
}
