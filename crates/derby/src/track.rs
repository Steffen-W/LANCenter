//! Rennstrecken: Verlauf, Tore und Leitplanken.
//!
//! Eine Strecke ist ein geschlossener Weg durch einige Punkte. An jedem steht ein Tor, und
//! alle müssen der Reihe nach durchfahren werden; so nützt keine Abkürzung etwas. Alles
//! andere, auch die Leitplanken, ergibt sich aus dem Weg.

use std::sync::LazyLock;

use crate::{Body, CAR_HEIGHT, Pillar, Position, terrain::Rise};

/// Eine von mehreren Strecken; siehe [`crate::Layout::track`].
#[derive(Debug)]
pub struct Track {
    pub laps: u8,
    /// Breite der Fahrbahn in Kacheln.
    pub width: f32,
    /// In Fahrtrichtung; das erste ist Start und Ziel.
    pub gates: Vec<Gate>,
    /// Mitte der Fahrbahn in kurzen Stücken, geschlossen; der erste Punkt steht am Ziel.
    pub path: Vec<Position>,
    /// Höhe der Fahrbahn an jeder Stelle von `path`.
    pub heights: Vec<f32>,
    /// Auf offenen Strecken nur an Brücken. Sonst bremst dort das Gelände daneben.
    pub barriers: Vec<Barrier>,
    pillars: Vec<Pillar>,
    rises: Vec<Rise>,
    walled: bool,
}

/// Tor quer über der Fahrbahn.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Gate {
    pub position: Position,
    /// Fahrtrichtung, Länge 1.
    pub direction: (f32, f32),
    /// So weit von der Mitte zählt eine Durchfahrt noch.
    pub reach: f32,
    /// Höhe der Fahrbahn.
    pub height: f32,
}

/// Ein gerades Stück Leitplanke mit runden Enden.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Barrier {
    pub from: Position,
    pub to: Position,
    /// Von dieser bis zu dieser Höhe hält sie auf. Unter dem Geländer einer Brücke ist Platz.
    pub low: f32,
    pub high: f32,
}

/// Halbe Dicke der Leitplanken.
pub const BARRIER_RADIUS: f32 = 0.3;
/// Stücke des Wegs zwischen zwei Toren.
const PIECES: usize = 8;
/// So weit neben der Fahrbahn zählt ein Tor noch.
const GATE_MARGIN: f32 = 1.0;
/// Startplätze: Abstand der Reihen, Versatz zur Mitte und Abstand der ersten zum Ziel.
const ROW: f32 = 3.8;
const LANE: f32 = 1.3;
const FIRST_ROW: f32 = 1.8;

impl Gate {
    /// Ob der Weg von `before` nach `now` in Fahrtrichtung durch das Tor führt.
    pub(crate) fn is_passed(&self, before: Position, now: Position) -> bool {
        let (ahead, aside) = self.seen_from(now);
        self.seen_from(before).0 < 0.0 && ahead >= 0.0 && aside.abs() <= self.reach
    }

    /// Wie weit eine Stelle schon hinter dem Tor liegt.
    pub(crate) fn depth(&self, at: Position) -> f32 {
        self.seen_from(at).0
    }

    /// Wie weit eine Stelle hinter dem Tor und rechts von seiner Mitte liegt.
    fn seen_from(&self, at: Position) -> (f32, f32) {
        let (dx, dy) = (at.x - self.position.x, at.y - self.position.y);
        let (x, y) = self.direction;
        (dx * x + dy * y, dy * x - dx * y)
    }

    /// Ob jemand in dieser Höhe hindurchfährt oder springt und nicht unter der Brücke oder
    /// über sie.
    pub(crate) fn is_level_with(&self, height: f32) -> bool {
        (-1.0..1.9).contains(&(height - self.height))
    }

    /// Stelle auf der Linie, so weit rechts von der Mitte, mit Blick nach vorn.
    pub(crate) fn place(&self, aside: f32) -> Body {
        let (x, y) = self.direction;
        let position = Position { x: self.position.x - y * aside, y: self.position.y + x * aside };
        Body { height: self.height, ..Body::resting(position, y.atan2(x)) }
    }
}

impl Barrier {
    /// Leitplanke auf ebenem Boden.
    pub(crate) const fn low(from: Position, to: Position) -> Self {
        Self { from, to, low: 0.0, high: RAIL_HEIGHT }
    }

    /// Ob es die Wand ist, die eine Brücke dort abschließt, wo man unter ihr hindurchfährt.
    pub fn is_abutment(&self) -> bool {
        (self.high - HEADROOM).abs() < f32::EPSILON
    }

    /// Ob ein Auto anstößt, dessen Räder in dieser Höhe sind.
    pub(crate) fn blocks(&self, height: f32) -> bool {
        height < self.high && height + CAR_HEIGHT > self.low
    }

    /// Stelle auf der Mittellinie, die diesem Punkt am nächsten liegt.
    pub(crate) fn nearest(&self, to: Position) -> Position {
        nearest_between(self.from, self.to, to)
    }
}

pub(crate) fn nearest_between(from: Position, end: Position, to: Position) -> Position {
    let (dx, dy) = (end.x - from.x, end.y - from.y);
    let length = (dx * dx + dy * dy).max(f32::MIN_POSITIVE);
    let share = ((to.x - from.x) * dx + (to.y - from.y) * dy) / length;
    from.lerp(end, share.clamp(0.0, 1.0))
}

impl Track {
    /// Das nächste Tor nach so vielen durchfahrenen.
    pub fn next_gate(&self, passed: u8) -> Option<&Gate> {
        self.gates.get(usize::from(passed) % self.gates.len())
    }

    /// Das zuletzt durchfahrene Tor; vor dem Start das erste.
    pub(crate) fn last_gate(&self, passed: u8) -> Option<&Gate> {
        self.gates.get(usize::from(passed.saturating_sub(1)) % self.gates.len())
    }

    /// So viele Tore hat durchfahren, wer im Ziel ist. Das erste zählt schon beim Start.
    pub fn goal(&self) -> u8 {
        self.laps * self.gates.len() as u8 + 1
    }

    /// Laufende Runde ab 1; nie mehr, als es gibt.
    pub fn lap(&self, passed: u8) -> u8 {
        (passed.saturating_sub(1) / self.gates.len() as u8 + 1).min(self.laps)
    }

    /// Ob Leitplanken die ganze Strecke säumen.
    pub fn is_walled(&self) -> bool {
        self.walled
    }

    pub(crate) fn rises(&self) -> &[Rise] {
        &self.rises
    }

    pub(crate) fn pillars(&self) -> &[Pillar] {
        &self.pillars
    }

    /// Stücke des Wegs mit ihrer Nummer.
    fn segments(&self) -> impl Iterator<Item = (usize, Position, Position)> {
        let ends = self.path.iter().cycle().skip(1);
        self.path.iter().zip(ends).enumerate().map(|(index, (&from, &to))| (index, from, to))
    }

    /// Abstand zur Mitte der Fahrbahn.
    pub fn distance(&self, at: Position) -> f32 {
        self.segments()
            .map(|(_, from, to)| nearest_between(from, to, at).distance(at))
            .fold(f32::INFINITY, f32::min)
    }

    /// Ob es hier abseits der Fahrbahn schwer vorangeht.
    pub(crate) fn is_rough(&self, at: Position) -> bool {
        !self.is_walled() && self.distance(at) > self.width / 2.0 + 0.3
    }

    /// Stelle `distance` Kacheln weiter auf dem Weg, von `at` aus, und die Richtung dort.
    ///
    /// Gesucht wird nur zwischen dem zuletzt durchfahrenen und dem nächsten Tor: Wo sich die
    /// Strecke kreuzt oder zwei Richtungen nebeneinander liegen, ginge es sonst falsch weiter.
    pub fn ahead(&self, passed: u8, at: Position, distance: f32) -> (Position, (f32, f32)) {
        let gates = self.gates.len();
        let leg = (usize::from(passed) + gates - 1) % gates * PIECES;
        let count = self.path.len();
        let piece = |step: usize| {
            let from = self.path.get((leg + step) % count).copied().unwrap_or(at);
            let to = self.path.get((leg + step + 1) % count).copied().unwrap_or(at);
            (from, to)
        };
        let nearest = (0..PIECES)
            .map(|step| {
                let (from, to) = piece(step);
                let on = nearest_between(from, to, at);
                (on.distance(at), step, on)
            })
            .min_by(|a, b| a.0.total_cmp(&b.0));
        let Some((_, first, mut on)) = nearest else { return (at, (1.0, 0.0)) };
        let mut left = distance;
        for step in first..first + count {
            let (from, to) = piece(step);
            let length = on.distance(to);
            if left <= length {
                let direction = direction(from, to);
                return (on.lerp(to, left / length.max(f32::MIN_POSITIVE)), direction);
            }
            left -= length;
            on = to;
        }
        (on, (1.0, 0.0))
    }

    /// Stelle neben dem Weg: bei diesem Anteil der Runde, etwas weiter und so weit rechts.
    pub(crate) fn beside(&self, share: f32, further: f32, aside: f32) -> Position {
        let index = (share * self.path.len() as f32) as usize % self.path.len();
        let at = |index: usize| self.path.get(index % self.path.len()).copied();
        let ends = at(index).zip(at(index + 1));
        let (from, to) = ends.unwrap_or((Position { x: 1.0, y: 1.0 }, Position { x: 2.0, y: 1.0 }));
        let direction = direction(from, to);
        let position =
            Position { x: from.x + direction.0 * further, y: from.y + direction.1 * further };
        Gate { position, direction, reach: 0.0, height: 0.0 }.place(aside).position
    }

    /// Ob jemand am nächsten Tor vorbeigefahren ist, ohne dass es zählte.
    pub fn has_missed(&self, passed: u8, at: Position) -> bool {
        let (on, _) = self.ahead(passed, at, 0.0);
        self.next_gate(passed)
            .is_some_and(|gate| gate.depth(at) > 0.0 && on.distance(gate.position) < 0.1)
    }

    /// Startplatz: immer zwei nebeneinander, leicht versetzt.
    pub(crate) fn start(&self, slot: usize) -> Body {
        let count = self.path.len();
        let mut left = FIRST_ROW + (slot / 2) as f32 * ROW + (slot % 2) as f32 * 0.6;
        let mut on = self.path.first().copied().unwrap_or(Position { x: 1.0, y: 1.0 });
        for step in 1..=count {
            let back = self.path.get(count - step).copied().unwrap_or(on);
            let length = on.distance(back);
            if left <= length {
                let position = on.lerp(back, left / length.max(f32::MIN_POSITIVE));
                let direction = direction(back, on);
                let gate = Gate { position, direction, reach: 0.0, height: 0.0 };
                return gate.place(if slot.is_multiple_of(2) { -LANE } else { LANE });
            }
            left -= length;
            on = back;
        }
        Body::resting(on, 0.0)
    }

    /// `narrow` nennt Stellen, an denen zwei Pfeiler nur diese Lücke lassen.
    fn new(plan: &Plan) -> Self {
        let nodes: Vec<Position> = plan.nodes.iter().map(|&(x, y)| Position { x, y }).collect();
        let node = |index: usize| {
            nodes.get(index % nodes.len()).copied().unwrap_or(Position { x: 1.0, y: 1.0 })
        };
        let mut path = Vec::with_capacity(nodes.len() * PIECES);
        for index in 0..nodes.len() {
            let around = [index + nodes.len() - 1, index, index + 1, index + 2].map(node);
            path.extend((0..PIECES).map(|step| bent(around, step as f32 / PIECES as f32)));
        }
        let along = |index: usize| {
            let at = |index: usize| path.get(index % path.len()).copied().unwrap_or(node(0));
            direction(at(index + path.len() - 1), at(index + 1))
        };
        let reach = plan.width / 2.0 + GATE_MARGIN;
        let heights: Vec<f32> = match plan.bridge {
            Some(node) => bridge(&path, node * PIECES),
            None => vec![0.0; path.len()],
        };
        let height = |index: usize| heights.get(index).copied().unwrap_or(0.0);
        let gates = (0..nodes.len())
            .map(|index| Gate {
                position: node(index),
                direction: along(index * PIECES),
                reach,
                height: height(index * PIECES),
            })
            .collect();
        let pillars = plan
            .narrow
            .iter()
            .flat_map(|&(piece, gap)| {
                let position = path.get(piece).copied().unwrap_or(node(0));
                let direction = along(piece);
                let middle = Gate { position, direction, reach: 0.0, height: 0.0 };
                [-1.0, 1.0].map(|side| Pillar {
                    position: middle.place(side * (gap / 2.0 + PILLAR)).position,
                    radius: PILLAR,
                })
            })
            .collect();
        let mut track = Self {
            laps: plan.laps,
            width: plan.width,
            gates,
            path,
            heights,
            barriers: vec![],
            pillars,
            rises: vec![],
            walled: plan.walled,
        };
        if plan.walled {
            track.barriers = [-1.0, 1.0].into_iter().flat_map(|side| track.fence(side)).collect();
        }
        track.raise();
        track
    }

    /// Höhe der Fahrbahn an einer Stelle des Wegs; die Nummern laufen im Kreis.
    pub fn height(&self, index: usize) -> f32 {
        self.heights.get(index % self.heights.len()).copied().unwrap_or(0.0)
    }

    /// Baut die Brücke: Fahrbahn, Geländer und was sie trägt.
    ///
    /// Sie ist ein Damm mit senkrechten Flanken. Nur wo eine andere Fahrbahn unter ihr
    /// hindurchführt, ist er offen, und dort schließt ihn an beiden Enden eine Wand ab.
    fn raise(&mut self) {
        let away = self.width / 2.0 + BARRIER_RADIUS;
        let raised = |index: usize| self.height(index) > 0.0 || self.height(index + 1) > 0.0;
        let at = |index: usize| self.path.get(index % self.path.len()).copied();
        let pieces: Vec<_> = self.segments().filter(|&(index, ..)| raised(index)).collect();
        let rises = pieces
            .iter()
            .map(|&(index, from, to)| {
                let heights = (self.height(index), self.height(index + 1));
                Rise { from, to, heights, half: away }
            })
            .collect();
        let below = |post: Position| {
            self.segments()
                .filter(|&(index, ..)| !raised(index))
                .map(|(_, from, to)| nearest_between(from, to, post).distance(post))
                .fold(f32::INFINITY, f32::min)
        };
        let mut rails = Vec::new();
        // Je Seite das erste und das letzte offene Stück.
        let mut gaps = Vec::new();
        for side in [-1.0, 1.0] {
            let post = |index: usize| {
                let before = at(index + self.path.len() - 1)?;
                let direction = direction(before, at(index + 1)?);
                let middle = Gate { position: at(index)?, direction, reach: 0.0, height: 0.0 };
                Some(middle.place(side * away).position)
            };
            let mut gap: Option<[Barrier; 2]> = None;
            for &(index, ..) in &pieces {
                let Some((from, to)) = post(index).zip(post(index + 1)) else { continue };
                let (start, end) = (self.height(index), self.height(index + 1));
                let is_open = start.min(end) > HEADROOM
                    && [from, to].into_iter().any(|post| below(post) < away + 0.4);
                let low = if is_open { start.min(end) - DECK } else { 0.0 };
                let rail = Barrier { from, to, low, high: start.max(end) + RAIL_HEIGHT };
                if is_open {
                    gap = Some([gap.map_or(rail, |[first, _]| first), rail]);
                }
                rails.push(rail);
            }
            gaps.extend(gap);
        }
        if let [[first_left, last_left], [first_right, last_right]] = gaps[..] {
            for (from, to) in [(first_left.from, first_right.from), (last_left.to, last_right.to)] {
                rails.push(Barrier { from, to, low: 0.0, high: HEADROOM });
            }
        }
        self.barriers.extend(rails);
        self.rises = rises;
    }

    /// Leitplanke entlang einer Seite. Wo dort schon ein anderes Stück Fahrbahn liegt, etwa an
    /// einer Kreuzung, bleibt sie offen.
    fn fence(&self, side: f32) -> Vec<Barrier> {
        /// Weiter klafft eine Lücke nicht, die nur von einer engen Kurve kommt.
        const FOLD: f32 = 2.6;
        let away = self.width / 2.0 + BARRIER_RADIUS;
        let count = self.path.len();
        let at = |index: usize| self.path.get(index % count).copied();
        let posts: Vec<Position> = (0..count)
            .filter_map(|index| {
                let direction = direction(at(index + count - 1)?, at(index + 1)?);
                let middle = Gate { position: at(index)?, direction, reach: 0.0, height: 0.0 };
                Some(middle.place(side * away).position)
            })
            .filter(|&post| self.distance(post) > away - 0.05)
            .collect();
        let next = posts.iter().cycle().skip(1);
        posts
            .iter()
            .zip(next)
            .filter(|(from, to)| from.distance(**to) < FOLD)
            .map(|(&from, &to)| Barrier::low(from, to))
            .collect()
    }
}

/// Halbmesser der Pfeiler an Engstellen.
const PILLAR: f32 = 0.6;

/// So hoch ragen Leitplanken und Geländer über die Fahrbahn.
pub(crate) const RAIL_HEIGHT: f32 = 0.46;
/// Brücke: Höhe, halbe Länge des ebenen Stücks, Länge jeder Auffahrt und Dicke der Fahrbahn.
const BRIDGE_HEIGHT: f32 = 2.2;
const BRIDGE_TOP: f32 = 5.2;
const BRIDGE_CLIMB: f32 = 9.0;
pub const DECK: f32 = 0.3;
/// Ab dieser Höhe der Fahrbahn passt ein Auto darunter hindurch.
const HEADROOM: f32 = CAR_HEIGHT + DECK + 0.3;

/// Höhe an jeder Stelle des Wegs mit einer Brücke um die Stelle `middle`.
fn bridge(path: &[Position], middle: usize) -> Vec<f32> {
    let count = path.len();
    let at = |index: usize| path.get(index % count).copied();
    let mut heights = vec![0.0; count];
    for backwards in [false, true] {
        let mut way = 0.0;
        for step in 0..count / 2 {
            let [here, next] = [step, step + 1]
                .map(|step| if backwards { middle + count - step } else { middle + step });
            let climbed = ((BRIDGE_TOP + BRIDGE_CLIMB - way) / BRIDGE_CLIMB).clamp(0.0, 1.0);
            if let Some(height) = heights.get_mut(here % count) {
                *height = BRIDGE_HEIGHT * climbed * climbed * (3.0 - 2.0 * climbed);
            }
            way += at(here).zip(at(next)).map_or(0.0, |(here, next)| here.distance(next));
        }
    }
    heights
}

fn direction(from: Position, to: Position) -> (f32, f32) {
    let (dx, dy) = (to.x - from.x, to.y - from.y);
    let length = dx.hypot(dy).max(f32::MIN_POSITIVE);
    (dx / length, dy / length)
}

/// Kurve durch die mittleren beiden von vier Punkten (Catmull-Rom).
fn bent([before, from, to, after]: [Position; 4], share: f32) -> Position {
    let mix = |before: f32, from: f32, to: f32, after: f32| {
        let bend = 2.0 * before - 5.0 * from + 4.0 * to - after;
        let twist = 3.0 * from - before - 3.0 * to + after;
        from + 0.5 * share * (to - before + (bend + twist * share) * share)
    };
    Position { x: mix(before.x, from.x, to.x, after.x), y: mix(before.y, from.y, to.y, after.y) }
}

/// Beschreibung einer Strecke, aus der alles andere entsteht.
struct Plan {
    laps: u8,
    width: f32,
    walled: bool,
    nodes: &'static [(f32, f32)],
    /// Engstellen: Stück des Wegs und Breite der Lücke.
    narrow: &'static [(usize, f32)],
    /// Der Punkt, an dem die Fahrbahn über eine andere hinwegführt.
    bridge: Option<usize>,
}

/// Schnell und breit, mit einem Knick in der Gegengeraden.
pub(crate) static DIRT: LazyLock<Track> = LazyLock::new(|| {
    Track::new(&Plan {
        laps: 4,
        width: 7.5,
        walled: false,
        nodes: &[
            (28.0, 5.5),
            (38.0, 5.5),
            (47.0, 7.5),
            (50.5, 15.0),
            (49.0, 24.0),
            (41.0, 29.0),
            (33.0, 25.5),
            (25.0, 22.5),
            (17.0, 27.0),
            (9.0, 28.0),
            (5.5, 20.0),
            (7.0, 11.0),
            (15.0, 6.0),
        ],
        narrow: &[],
        bridge: None,
    })
});

/// Acht: In der Mitte kreuzt sich das Feld auf einer Ebene.
pub(crate) static EIGHT: LazyLock<Track> = LazyLock::new(|| {
    Track::new(&Plan {
        laps: 4,
        width: 6.5,
        walled: true,
        nodes: &[
            (44.0, 6.0),
            (50.5, 10.5),
            (51.5, 17.5),
            (50.5, 24.5),
            (44.0, 29.0),
            (36.0, 25.5),
            (28.0, 17.5),
            (20.0, 9.5),
            (12.0, 6.0),
            (5.5, 10.5),
            (4.5, 17.5),
            (5.5, 24.5),
            (12.0, 29.0),
            (20.0, 25.5),
            (28.0, 17.5),
            (36.0, 9.5),
        ],
        narrow: &[],
        bridge: None,
    })
});

/// Zwei Wendeschleifen an einer gemeinsamen Geraden: Dort kommt einem das halbe Feld entgegen.
pub(crate) static ONCOMING: LazyLock<Track> = LazyLock::new(|| {
    Track::new(&Plan {
        laps: 4,
        width: 6.0,
        walled: true,
        nodes: &[
            (31.0, 19.2),
            (38.0, 20.0),
            (43.5, 26.5),
            (50.5, 25.0),
            (52.0, 17.5),
            (50.5, 10.0),
            (43.5, 8.5),
            (37.0, 15.5),
            (25.0, 15.8),
            (18.0, 15.0),
            (12.5, 8.5),
            (5.5, 10.0),
            (4.0, 17.5),
            (5.5, 25.0),
            (12.5, 26.5),
            (19.0, 19.5),
        ],
        narrow: &[],
        bridge: None,
    })
});

/// Viele Kurven und Pfeiler, zwischen denen kaum zwei Autos nebeneinander passen.
pub(crate) static NEEDLE: LazyLock<Track> = LazyLock::new(|| {
    Track::new(&Plan {
        laps: 3,
        width: 6.0,
        walled: false,
        nodes: &[
            (28.0, 30.5),
            (37.0, 30.5),
            (46.0, 29.5),
            (51.0, 23.0),
            (51.5, 14.0),
            (47.0, 6.5),
            (39.5, 7.0),
            (35.5, 14.0),
            (28.5, 20.0),
            (21.5, 14.0),
            (17.5, 7.0),
            (10.0, 5.5),
            (5.0, 13.0),
            (5.5, 22.0),
            (10.5, 29.0),
            (19.0, 30.5),
        ],
        narrow: &[(12, 3.0), (28, 3.4), (68, 3.4), (100, 3.0)],
        bridge: None,
    })
});

/// Acht mit Überführung. Auf der linken Geraden kürzt eine Schanze den Weg über einen Wall ab.
pub(crate) static FLYOVER: LazyLock<Track> = LazyLock::new(|| {
    Track::new(&Plan {
        laps: 4,
        width: 6.8,
        walled: false,
        nodes: &[
            (51.8, 11.5),
            (46.5, 5.7),
            (39.0, 9.0),
            (28.0, 17.5),
            (17.0, 26.0),
            (9.5, 29.3),
            (4.2, 23.5),
            (4.2, 17.5),
            (4.2, 11.5),
            (9.5, 5.7),
            (17.0, 9.0),
            (28.0, 17.5),
            (39.0, 26.0),
            (46.5, 29.3),
            (51.8, 23.5),
            (51.8, 17.5),
        ],
        narrow: &[],
        bridge: Some(11),
    })
});

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        CarClass, Layout, MAX_PLAYERS,
        contact::{Ease, cars_touch, confine},
    };

    fn tracks() -> impl Iterator<Item = (Layout, &'static Track)> {
        Layout::TRACKS.into_iter().map(|layout| (layout, layout.track().unwrap()))
    }

    #[test]
    fn every_track_lies_inside_and_can_be_counted() {
        for (layout, track) in tracks() {
            let (width, height) = layout.size();
            assert!(track.gates.len() * usize::from(track.laps) < 250, "{layout:?}");
            for at in &track.path {
                let room = at.x.min(at.y).min(width - at.x).min(height - at.y);
                assert!(room > track.width / 2.0 + 0.4, "{layout:?}: {at:?}");
            }
        }
    }

    #[test]
    fn a_car_in_the_middle_of_the_road_touches_nothing() {
        for (layout, track) in tracks() {
            for (index, from, to) in track.segments() {
                let gate = Gate {
                    position: from,
                    direction: direction(from, to),
                    reach: 0.0,
                    height: track.height(index),
                };
                for aside in [-0.8, 0.0, 0.8] {
                    let mut body = gate.place(aside);
                    if layout.ramps().iter().any(|ramp| ramp.needs(body.position)) {
                        continue;
                    }
                    let crash = confine(&mut body, Ease::car(1.0, CarClass::Medium), layout);
                    assert_eq!((body, crash), (gate.place(aside), None), "{layout:?} {index}");
                }
                assert!(!track.is_rough(from));
            }
        }
    }

    #[test]
    fn walls_close_the_road_except_where_roads_meet() {
        assert!(!DIRT.is_walled() && !NEEDLE.is_walled());
        for track in [&*EIGHT, &*ONCOMING] {
            // Alles neben der Fahrbahn liegt hinter einer Planke, außer an einer Kreuzung.
            let ends = |at: Position| {
                let touches = |barrier: &&Barrier| barrier.from == at || barrier.to == at;
                track.barriers.iter().filter(touches).count()
            };
            let loose = track.barriers.iter().filter(|barrier| ends(barrier.from) < 2).count();
            assert!(loose <= 4, "{loose} offene Enden");
            assert!(track.barriers.len() > 100);
        }
    }

    #[test]
    fn everyone_starts_behind_the_line_with_room() {
        for (layout, track) in tracks() {
            let starts: Vec<_> = (0..MAX_PLAYERS).map(|slot| track.start(slot)).collect();
            for (slot, body) in starts.iter().enumerate() {
                let (ahead, _) = track.gates[0].seen_from(body.position);
                assert!(ahead < -1.0, "{layout:?} {slot}: {ahead}");
                assert!(track.distance(body.position) < track.width / 2.0 - 1.0, "{layout:?}");
                let mut held = *body;
                assert_eq!(
                    confine(&mut held, Ease::car(1.0, CarClass::Medium), layout),
                    None,
                    "{layout:?} {slot}"
                );
                let near =
                    starts[..slot].iter().position(|other| cars_touch(body, other).is_some());
                assert_eq!(near, None, "{layout:?} {slot}");
            }
        }
    }

    #[test]
    fn a_gate_counts_only_forwards_and_between_its_posts() {
        let gate = Gate {
            position: Position { x: 10.0, y: 10.0 },
            direction: (1.0, 0.0),
            reach: 4.0,
            height: 0.0,
        };
        let at = |x, y| Position { x, y };
        assert!(gate.is_passed(at(9.9, 12.0), at(10.1, 12.0)));
        assert!(!gate.is_passed(at(10.1, 12.0), at(9.9, 12.0)), "rückwärts");
        assert!(!gate.is_passed(at(9.9, 14.5), at(10.1, 14.5)), "daneben");
        assert!(!gate.is_passed(at(9.7, 12.0), at(9.9, 12.0)), "noch davor");
    }

    #[test]
    fn the_way_ahead_follows_the_own_lane_at_the_crossing() {
        // Vor der Kreuzung der Acht geht es geradeaus weiter und nicht in den anderen Ast.
        let (at, _) = EIGHT.ahead(6, Position { x: 30.0, y: 19.5 }, 6.0);
        assert!(at.x < 27.0 && at.y < 17.0, "{at:?}");
        let (at, _) = EIGHT.ahead(14, Position { x: 26.0, y: 19.5 }, 6.0);
        assert!(at.x > 29.0 && at.y < 17.0, "{at:?}");
    }

    #[test]
    fn laps_are_counted_from_the_first_gate() {
        let gates = DIRT.gates.len() as u8;
        assert_eq!([0, 1, gates, gates + 1].map(|passed| DIRT.lap(passed)), [1, 1, 1, 2]);
        assert_eq!(DIRT.lap(DIRT.goal()), DIRT.laps);
    }
}
