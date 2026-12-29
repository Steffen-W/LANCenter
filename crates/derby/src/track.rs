//! Rennstrecken: Verlauf, Tore und Leitplanken.
//!
//! Eine Strecke ist ein geschlossener Weg durch einige Punkte. An wenigen davon steht ein Tor,
//! und alle Tore müssen der Reihe nach durchfahren werden; so nützt keine Abkürzung etwas. Alles
//! andere, auch die Leitplanken, ergibt sich aus dem Weg.

use std::sync::LazyLock;

use crate::{
    Body, CAR_HEIGHT, Footing, Pillar, Position, cells::Cells, terrain::Rise, turn_between,
};

/// Eine von mehreren Strecken; siehe [`crate::Layout::track`].
#[derive(Debug)]
pub struct Track {
    pub laps: u8,
    /// Breite der Fahrbahn in Kacheln.
    pub width: f32,
    /// In Fahrtrichtung; das erste ist Start und Ziel.
    pub gates: Vec<Gate>,
    /// Quer über der Fahrbahn an jedem Punkt des Wegs, ob dort ein Tor steht oder nicht. Hierher
    /// kommt zurück, wer von der Strecke abkam.
    pub marks: Vec<Gate>,
    /// Mitte der Fahrbahn in kurzen Stücken, geschlossen; der erste Punkt steht am Ziel.
    pub path: Vec<Position>,
    /// Höhe der Fahrbahn an jeder Stelle von `path`.
    pub heights: Vec<f32>,
    /// Auf offenen Strecken nur an Brücken. Sonst bremst dort das Gelände daneben.
    pub barriers: Vec<Barrier>,
    /// Wände quer unter der Fahrbahn, wo ein Damm in eine Brücke übergeht.
    pub abutments: Vec<Barrier>,
    /// Stützen der Brücken: Fuß und Höhe der Fahrbahn.
    pub posts: Vec<(Position, f32)>,
    /// Abkürzungen neben dem Weg, siehe [`Detour`].
    pub detours: Vec<Detour>,
    /// Bäume, Häuser und ein Leuchtturm. Wie alle Pfeiler halten sie Autos auf.
    pub trees: Vec<Pillar>,
    pub houses: Vec<Pillar>,
    pub tower: Option<Pillar>,
    /// Äcker: Mitte, Breite und Tiefe. Man fährt einfach darüber.
    pub fields: &'static [(f32, f32, f32, f32)],
    /// Stelle von `path`, an der jedes Tor steht.
    stops: Vec<usize>,
    /// Bauweise jedes Stücks von `path`.
    builds: Vec<Build>,
    pillars: Vec<Pillar>,
    rises: Vec<Rise>,
    walled: bool,
    paved: bool,
    near: Near,
}

/// Bauweise eines erhöhten Stücks Fahrbahn.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Build {
    /// Brücke, unter der Platz ist, statt eines Damms.
    pub open: bool,
    /// Ohne Geländer.
    pub bare: bool,
}

/// Gerades Stück Fahrbahn neben dem Weg, das niemand nehmen muss: eine Bühne mit Absprung oder
/// Landung. Es hat kein Geländer.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Detour {
    pub from: Position,
    pub to: Position,
    /// Höhe an beiden Enden.
    pub heights: (f32, f32),
    pub width: f32,
}

/// Welche Teile einer Strecke in der Nähe einer Stelle liegen.
#[derive(Debug, Default)]
struct Near {
    rises: Cells,
    barriers: Cells,
    path: Cells,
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

    /// Stelle, an der weiterfährt, wer zurückgesetzt wird: der letzte Punkt des Wegs vor
    /// `reached`, frühestens das zuletzt durchfahrene Tor. `reached` ist ein Stück des Wegs.
    pub(crate) fn resume(&self, passed: u8, reached: Option<usize>) -> Option<&Gate> {
        let (leg, _) = self.leg(passed);
        let on = reached.filter(|&index| self.within_leg(passed, index).is_some()).unwrap_or(leg);
        self.marks.get(on / PIECES)
    }

    /// Wie viele Stücke hinter dem zuletzt durchfahrenen Tor dieses liegt, wenn es vor dem
    /// nächsten kommt.
    fn within_leg(&self, passed: u8, index: usize) -> Option<usize> {
        let ((leg, pieces), count) = (self.leg(passed), self.path.len());
        let steps = (index + count - leg) % count;
        (steps < pieces).then_some(steps)
    }

    /// Das Stück, bis zu dem jemand auf der Fahrbahn gekommen ist. Neben ihr oder unter einer
    /// Brücke bleibt es beim bisherigen, und zurück geht es nie.
    pub(crate) fn reached(&self, passed: u8, before: Option<usize>, body: &Body) -> Option<usize> {
        let index = self.piece(passed, body.position);
        let ends = self.path.get(index).zip(self.path.get((index + 1) % self.path.len()));
        let is_on = ends.is_some_and(|(&from, &to)| {
            nearest_between(from, to, body.position).distance(body.position) < self.width / 2.0
        }) && (body.height - self.height(index)).abs() < 1.0;
        let steps = |index: Option<usize>| index.and_then(|index| self.within_leg(passed, index));
        if is_on && steps(Some(index)) > steps(before) { Some(index) } else { before }
    }

    /// Weg auf der Fahrbahn bis zum nächsten Tor.
    pub(crate) fn left(&self, passed: u8, at: Position) -> f32 {
        let (leg, pieces) = self.leg(passed);
        let count = self.path.len();
        let index = self.piece(passed, at);
        let steps = self.within_leg(passed, index).unwrap_or(0);
        let place = |step: usize| self.path.get((leg + step) % count).copied().unwrap_or(at);
        let on = nearest_between(place(steps), place(steps + 1), at);
        let rest = (steps + 1..pieces).map(|step| place(step).distance(place(step + 1)));
        on.distance(place(steps + 1)) + rest.sum::<f32>()
    }

    /// Wie sich der Weg an diesem Anteil der Runde krümmt: Richtungsänderung auf den Stücken
    /// davor und dahinter im Bogenmaß, nach rechts positiv.
    pub(crate) fn bend(&self, share: f32) -> f32 {
        const AROUND: usize = PIECES / 2;
        let count = self.path.len();
        let index = (share * count as f32) as usize % count + count;
        let at = |index: usize| self.path.get(index % count).copied();
        let way = |from: usize| {
            let (x, y) = direction(at(from)?, at(from + 1)?);
            Some(y.atan2(x))
        };
        let ways = way(index - AROUND).zip(way(index + AROUND));
        ways.map_or(0.0, |(before, after)| turn_between(before, after))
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

    /// Ob es neben der Fahrbahn ebenso gut vorangeht wie auf ihr.
    pub fn is_paved(&self) -> bool {
        self.paved
    }

    /// Die höchste Fahrbahn über dem Boden, die hier nicht über `limit` liegt.
    pub(crate) fn footing(&self, at: Position, limit: f32) -> Option<Footing> {
        let near = self.near.rises.at(at).filter_map(|index| self.rises.get(index));
        Rise::footing(near, at, limit)
    }

    /// Ob sie in einer gestalteten Landschaft liegt statt in einem Stadion.
    pub fn is_scenic(&self) -> bool {
        self.tower.is_some()
    }

    /// Ob hier erhöhte Fahrbahn liegt.
    pub fn is_built(&self, at: Position) -> bool {
        self.footing(at, f32::MAX).is_some()
    }

    /// Nummer eines erhöhten Stücks, das an dieser Stelle den Blick zwischen zwei Höhen versperrt
    /// und deutlich über `car` liegt. Abkürzungen zählen hinter allen Stücken von `path`.
    pub fn hiding(&self, at: Position, (low, high): (f32, f32), car: f32) -> Option<usize> {
        let near = self.near.rises.at(at).filter_map(|index| self.rises.get(index));
        near.filter(|rise| rise.spans(at))
            .filter_map(|rise| Some((rise.index, rise.reaches(at)?)))
            .find(|&(index, height)| {
                let is_between = if rise_is_open(self, index) {
                    height - DECK < high && low < height
                } else {
                    // Ein Damm verdeckt alles, was tiefer liegt als er selbst.
                    high < height
                };
                height > car + 0.5 && is_between
            })
            .map(|(index, _)| index)
    }

    /// Leitplanken im Umkreis von [`Self::NEARBY`].
    pub(crate) fn barriers_near(&self, at: Position) -> impl Iterator<Item = Barrier> {
        self.near.barriers.at(at).filter_map(|index| self.barriers.get(index)).copied()
    }

    /// Bauweise eines Stücks; die Nummern laufen im Kreis.
    pub fn build(&self, index: usize) -> Build {
        self.builds.get(index % self.builds.len()).copied().unwrap_or_default()
    }

    /// Ob die Fahrbahn zwischen dieser Stelle und der nächsten erhöht ist.
    pub fn is_raised(&self, index: usize) -> bool {
        self.height(index) > 0.0 || self.height(index + 1) > 0.0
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
        let reach = self.width / 2.0 + ROUGH_MARGIN;
        let count = self.path.len();
        let is_near = |index: usize| {
            let ends = self.path.get(index).zip(self.path.get((index + 1) % count));
            ends.is_some_and(|(&from, &to)| nearest_between(from, to, at).distance(at) <= reach)
        };
        let is_smooth = self.is_walled() || self.paved;
        !is_smooth && !self.near.path.at(at).any(is_near) && self.footing(at, f32::MAX).is_none()
    }

    /// Stelle `distance` Kacheln weiter auf dem Weg, von `at` aus, und die Richtung dort.
    ///
    /// Gesucht wird nur zwischen dem zuletzt durchfahrenen und dem nächsten Tor: Wo sich die
    /// Strecke kreuzt oder zwei Richtungen nebeneinander liegen, ginge es sonst falsch weiter.
    pub fn ahead(&self, passed: u8, at: Position, distance: f32) -> (Position, (f32, f32)) {
        let (leg, pieces) = self.leg(passed);
        let count = self.path.len();
        let piece = |step: usize| {
            let from = self.path.get((leg + step) % count).copied().unwrap_or(at);
            let to = self.path.get((leg + step + 1) % count).copied().unwrap_or(at);
            (from, to)
        };
        let nearest = (0..pieces)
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

    /// Stelle von `path` am zuletzt durchfahrenen Tor und die Zahl der Stücke bis zum nächsten.
    fn leg(&self, passed: u8) -> (usize, usize) {
        let gates = self.gates.len();
        let next = usize::from(passed) % gates;
        let stop = |gate: usize| self.stops.get(gate % gates).copied().unwrap_or(0);
        let (from, to) = (stop(next + gates - 1), stop(next));
        (from, (to + self.path.len() - from - 1) % self.path.len() + 1)
    }

    /// Nummer des Stücks, auf dem jemand zwischen zwei Toren gerade ist.
    pub fn piece(&self, passed: u8, at: Position) -> usize {
        let ((leg, pieces), count) = (self.leg(passed), self.path.len());
        let distance = |index: usize| {
            let ends = self.path.get(index).zip(self.path.get((index + 1) % count));
            ends.map_or(f32::MAX, |(&from, &to)| nearest_between(from, to, at).distance(at))
        };
        let pieces = (leg..leg + pieces).map(|index| index % count);
        pieces.min_by(|&a, &b| distance(a).total_cmp(&distance(b))).unwrap_or(leg)
    }

    /// Ob jemand von der Brücke gefallen ist und die Fahrbahn weit über ihm liegt.
    pub fn has_fallen(&self, passed: u8, body: &Body) -> bool {
        const DEEP: f32 = 1.2;
        let index = self.piece(passed, body.position);
        self.height(index).min(self.height(index + 1)) > body.height + DEEP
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
            None => climbs(plan.heights, path.len()),
        };
        let height = |index: usize| heights.get(index).copied().unwrap_or(0.0);
        let marks: Vec<Gate> = (0..nodes.len())
            .map(|index| Gate {
                position: node(index),
                direction: along(index * PIECES),
                reach,
                height: height(index * PIECES),
            })
            .collect();
        let gates = plan.gates.iter().filter_map(|&index| marks.get(index).copied()).collect();
        let round = |radius: f32| {
            move |&(x, y): &(f32, f32)| Pillar { position: Position { x, y }, radius }
        };
        let trees: Vec<_> = plan.trees.iter().map(round(TRUNK)).collect();
        let houses: Vec<_> = plan.houses.iter().map(round(HOUSE)).collect();
        let tower = plan.tower.as_ref().map(round(TOWER));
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
            .chain(trees.iter().chain(&houses).copied())
            .chain(tower)
            .collect();
        let mut track = Self {
            laps: plan.laps,
            width: plan.width,
            gates,
            marks,
            path,
            heights,
            barriers: vec![],
            abutments: vec![],
            posts: vec![],
            detours: plan.detours.iter().map(Detour::new).collect(),
            trees,
            houses,
            tower,
            fields: plan.fields,
            stops: plan.gates.iter().map(|&index| index * PIECES).collect(),
            builds: vec![],
            pillars,
            rises: vec![],
            walled: plan.walled,
            paved: plan.paved,
            near: Near::default(),
        };
        if plan.walled {
            track.barriers = [-1.0, 1.0].into_iter().flat_map(|side| track.fence(side)).collect();
        }
        track.raise(plan);
        track.sort();
        track
    }

    /// Höhe der Fahrbahn an einer Stelle des Wegs; die Nummern laufen im Kreis.
    pub fn height(&self, index: usize) -> f32 {
        self.heights.get(index % self.heights.len()).copied().unwrap_or(0.0)
    }

    /// Merkt sich, was wo in der Nähe liegt.
    fn sort(&mut self) {
        let rises = self.rises.iter().map(|rise| (rise.from, rise.to, rise.half));
        let barriers = self.barriers.iter().map(|barrier| (barrier.from, barrier.to, NEARBY));
        let reach = self.width / 2.0 + ROUGH_MARGIN;
        self.near = Near {
            rises: Cells::sorted(rises),
            barriers: Cells::sorted(barriers),
            path: Cells::sorted(self.segments().map(|(_, from, to)| (from, to, reach))),
        };
    }

    /// Baut alles Erhöhte: Fahrbahn, Geländer und was sie trägt.
    ///
    /// Wo unter einer Brücke Platz ist, tragen sie Stützen. Sonst liegt sie auf einem Damm mit
    /// senkrechten Flanken, und dort, wo er beginnt, schließt eine Wand die Durchfahrt ab.
    fn raise(&mut self, plan: &Plan) {
        let away = self.width / 2.0 + BARRIER_RADIUS;
        let count = self.path.len();
        let at = |index: usize| self.path.get(index % count).copied();
        // Beide Ränder der Fahrbahn an einer Stelle.
        let edges = |index: usize| {
            let direction = direction(at(index + count - 1)?, at(index + 1)?);
            let middle = Gate { position: at(index)?, direction, reach: 0.0, height: 0.0 };
            Some([-away, away].map(|aside| middle.place(aside).position))
        };
        let crosses = |post: Position| {
            self.segments()
                .filter(|&(index, ..)| !self.is_raised(index))
                .any(|(_, from, to)| nearest_between(from, to, post).distance(post) < away + 0.4)
        };
        let within = |nodes: &[(usize, usize)], index: usize| {
            nodes.iter().any(|&(from, to)| (from * PIECES..to * PIECES).contains(&index))
        };
        let builds: Vec<Build> = (0..count)
            .map(|index| {
                let high = self.height(index).min(self.height(index + 1)) > HEADROOM;
                let bridges = || {
                    let posts = [index, index + 1].into_iter().filter_map(edges).flatten();
                    posts.into_iter().any(crosses)
                };
                Build {
                    open: high && (within(plan.open, index) || bridges()),
                    bare: within(plan.bare, index),
                }
            })
            .collect();
        let build = |index: usize| builds.get(index % count).copied().unwrap_or_default();
        let (mut rises, mut rails, mut abutments) = (Vec::new(), Vec::new(), Vec::new());
        let mut posts = Vec::new();
        for (index, from, to) in self.segments().filter(|&(index, ..)| self.is_raised(index)) {
            let heights = (self.height(index), self.height(index + 1));
            let half = if build(index).bare { self.width / 2.0 } else { away };
            rises.push(Rise { index, from, to, heights, half, cut: false });
            let Some((start, end)) = edges(index).zip(edges(index + 1)) else { continue };
            let Build { open, bare } = build(index);
            let (lowest, highest) = (heights.0.min(heights.1), heights.0.max(heights.1));
            let low = if open { lowest - DECK } else { FOOT };
            // Ohne Geländer hält nur die Flanke des Damms auf, und nur, wer neben ihm fährt.
            let high = if bare { lowest - 0.05 } else { highest + RAIL_HEIGHT };
            if !(bare && open) && high > 0.0 {
                rails.extend(start.into_iter().zip(end).map(|(from, to)| Barrier {
                    from,
                    to,
                    low,
                    high,
                }));
            }
            if open != build(index + count - 1).open {
                let [from, to] = start;
                abutments.push(Barrier { from, to, low: FOOT, high: heights.0.min(HEADROOM) });
            }
            if open && index.is_multiple_of(POST_GAP) {
                let clear = |&post: &Position| {
                    self.segments()
                        .filter(|&(other, ..)| {
                            let apart = other.abs_diff(index);
                            apart.min(count - apart) > 2 * PIECES
                        })
                        .all(|(_, from, to)| {
                            nearest_between(from, to, post).distance(post) > away + 0.8
                        })
                };
                let inner = start.map(|post| from.lerp(post, 0.8));
                posts.extend(inner.into_iter().filter(clear).map(|post| (post, heights.0)));
            }
        }
        for (number, detour) in self.detours.iter().enumerate() {
            let Detour { from, to, heights, width } = *detour;
            // Weit genug auseinander, dass jedes Stück als eigene Ebene zählt.
            let index = (number + 1) * 1000 + count;
            rises.push(Rise { index, from, to, heights, half: width / 2.0, cut: true });
            let middle = f32::midpoint(heights.0, heights.1);
            let way = direction(from, to);
            let stand =
                Gate { position: from.lerp(to, 0.5), direction: way, reach: 0.0, height: 0.0 };
            posts.extend([-0.36, 0.36].map(|side| (stand.place(side * width).position, middle)));
        }
        rails.extend(posts.iter().map(|&(at, height)| Barrier {
            from: at,
            to: at,
            low: FOOT,
            high: height - DECK - 0.1,
        }));
        rails.extend(&abutments);
        self.barriers.extend(rails);
        (self.rises, self.builds, self.abutments, self.posts) = (rises, builds, abutments, posts);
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

impl Detour {
    fn new(&[from, to]: &[(f32, f32, f32); 2]) -> Self {
        /// Schmaler als die Fahrbahn: Wer hier fährt, muss zielen.
        const WIDTH: f32 = 4.6;
        let at = |(x, y, _)| Position { x, y };
        Self { from: at(from), to: at(to), heights: (from.2, to.2), width: WIDTH }
    }
}

/// So weit neben der Fahrbahn beginnt das schwere Gelände.
const ROUGH_MARGIN: f32 = 0.3;
/// Weiter reicht kein Auto von seiner Mitte bis zu einer Leitplanke, die es berührt.
pub(crate) const NEARBY: f32 = 3.6;
/// So tief reichen Dämme und Stützen, auch in einen See.
const FOOT: f32 = -4.0;
/// Stücke des Wegs von einem Paar Stützen zum nächsten.
const POST_GAP: usize = 5;

/// Höhe an jeder Stelle des Wegs, weich zwischen den Höhen der Punkte.
fn climbs(nodes: &[f32], count: usize) -> Vec<f32> {
    let node = |index: usize| nodes.get(index % nodes.len().max(1)).copied().unwrap_or(0.0);
    let height = |index: usize| {
        let (at, share) = (index / PIECES + nodes.len(), (index % PIECES) as f32 / PIECES as f32);
        let flat = |height: f32| Position { x: height, y: 0.0 };
        let around = [at.max(1) - 1, at, at + 1, at + 2].map(node).map(flat);
        let height = bent(around, share).x;
        // Ein Fingerbreit über dem Boden lohnt keine Brücke.
        if height < 0.03 { 0.0 } else { height }
    };
    (0..count).map(height).collect()
}

/// Halbmesser der Pfeiler an Engstellen, der Baumstämme, der Häuser und des Leuchtturms.
const PILLAR: f32 = 0.6;
const TRUNK: f32 = 0.35;
const HOUSE: f32 = 1.05;
const TOWER: f32 = 1.3;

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

/// Ob unter diesem Stück Platz ist; Abkürzungen stehen immer auf Stützen.
fn rise_is_open(track: &Track, index: usize) -> bool {
    index >= track.path.len() || track.build(index).open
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
    /// Ob es neben der Fahrbahn ebenso gut vorangeht wie auf ihr.
    paved: bool,
    nodes: &'static [(f32, f32)],
    /// Engstellen: Stück des Wegs und Breite der Lücke.
    narrow: &'static [(usize, f32)],
    /// Der Punkt, an dem die Fahrbahn über eine andere hinwegführt.
    bridge: Option<usize>,
    /// Statt einer einzelnen Brücke die Höhe an jedem Punkt.
    heights: &'static [f32],
    /// Von Punkt zu Punkt: wo die Fahrbahn auf Stützen steht und wo ihr das Geländer fehlt.
    open: &'static [(usize, usize)],
    bare: &'static [(usize, usize)],
    /// Punkte mit einem Tor, aufsteigend und mit dem ersten. Es genügen so viele, dass sich
    /// kein Umweg über das Gelände lohnt und sich der Weg dazwischen nicht selbst kreuzt.
    gates: &'static [usize],
    trees: &'static [(f32, f32)],
    houses: &'static [(f32, f32)],
    fields: &'static [(f32, f32, f32, f32)],
    tower: Option<(f32, f32)>,
    /// Beide Enden jeder Abkürzung mit ihrer Höhe.
    detours: &'static [[(f32, f32, f32); 2]],
}

impl Plan {
    /// Ebene Strecke ohne alles Weitere.
    const FLAT: Self = Self {
        laps: 1,
        width: 6.0,
        walled: false,
        paved: false,
        nodes: &[],
        narrow: &[],
        bridge: None,
        heights: &[],
        open: &[],
        bare: &[],
        gates: &[0],
        trees: &[],
        houses: &[],
        fields: &[],
        tower: None,
        detours: &[],
    };
}

/// Schnell und breit, mit einem Knick in der Gegengeraden.
pub(crate) static DIRT: LazyLock<Track> = LazyLock::new(|| {
    Track::new(&Plan {
        laps: 4,
        width: 6.0,
        walled: false,
        gates: &[0, 4, 7, 10],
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
        ..Plan::FLAT
    })
});

/// Acht: In der Mitte kreuzt sich das Feld auf einer Ebene.
pub(crate) static EIGHT: LazyLock<Track> = LazyLock::new(|| {
    Track::new(&Plan {
        laps: 4,
        width: 6.0,
        walled: true,
        gates: &[0, 3, 13],
        nodes: &[
            (44.0, 6.0),
            (49.8, 6.1),
            (51.9, 10.1),
            (48.8, 17.5),
            (51.9, 24.9),
            (49.8, 28.9),
            (44.0, 29.0),
            (36.0, 25.5),
            (28.0, 17.5),
            (20.0, 9.5),
            (12.0, 6.0),
            (6.2, 6.1),
            (4.1, 10.1),
            (7.2, 17.5),
            (4.1, 24.9),
            (6.2, 28.9),
            (12.0, 29.0),
            (20.0, 25.5),
            (28.0, 17.5),
            (36.0, 9.5),
        ],
        ..Plan::FLAT
    })
});

/// Zwei Wendeschleifen an einer gemeinsamen Geraden: Dort kommt einem das halbe Feld entgegen.
pub(crate) static ONCOMING: LazyLock<Track> = LazyLock::new(|| {
    Track::new(&Plan {
        laps: 4,
        width: 5.2,
        walled: true,
        gates: &[0, 4, 8, 12],
        nodes: &[
            (31.0, 19.2),
            (38.0, 20.0),
            (46.6, 31.0),
            (52.5, 28.6),
            (50.6, 17.5),
            (52.5, 6.4),
            (46.6, 4.0),
            (37.0, 15.5),
            (25.0, 15.8),
            (18.0, 15.0),
            (9.4, 4.0),
            (3.5, 6.4),
            (5.4, 17.5),
            (3.5, 28.6),
            (9.4, 31.0),
            (19.0, 19.5),
        ],
        ..Plan::FLAT
    })
});

/// Schmal und mit vielen Kurven. An den Engstellen stehen Pfeiler dicht am Rand.
pub(crate) static NEEDLE: LazyLock<Track> = LazyLock::new(|| {
    Track::new(&Plan {
        laps: 3,
        width: 5.0,
        walled: false,
        gates: &[0, 5, 8, 11],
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
        narrow: &[(12, 4.6), (28, 4.6), (68, 4.6), (100, 4.6)],
        ..Plan::FLAT
    })
});

/// Acht mit Überführung. Auf der linken Geraden kürzt eine Schanze den Weg über einen Wall ab.
pub(crate) static FLYOVER: LazyLock<Track> = LazyLock::new(|| {
    Track::new(&Plan {
        laps: 4,
        width: 5.8,
        walled: false,
        gates: &[0, 6, 9, 11, 14],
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
        bridge: Some(11),
        ..Plan::FLAT
    })
});

/// Über drei Ebenen: eine Schleife hinauf, eine Brücke ohne Geländer im Bogen über den See, eine
/// Schleife unter ihr hindurch hinab und auf einem flachen Damm durchs Wasser zurück. Den Bogen
/// spart, wer geradeaus über die Lücke zwischen zwei Bühnen springt.
pub(crate) static LAKE: LazyLock<Track> = LazyLock::new(|| {
    Track::new(&Plan {
        laps: 2,
        width: 5.6,
        gates: &[0, 5, 9, 12, 17, 21, 26, 30, 37],
        nodes: &[
            (38.0, 54.5),
            (49.0, 54.5),
            (60.0, 54.5),
            (70.5, 53.0),
            (78.0, 46.5),
            (79.5, 37.5),
            (79.0, 28.0),
            (79.0, 18.0),
            (82.0, 9.5),
            (88.5, 7.5),
            (91.5, 15.5),
            (88.5, 24.5),
            (79.0, 27.5),
            (69.5, 22.0),
            (61.5, 13.0),
            (49.0, 9.5),
            (37.0, 15.5),
            (28.0, 26.0),
            (18.0, 25.0),
            (9.0, 21.5),
            (5.5, 13.5),
            (10.5, 6.5),
            (19.5, 6.5),
            (26.0, 13.0),
            (28.5, 22.0),
            (30.5, 30.5),
            (37.5, 35.0),
            (47.0, 34.5),
            (56.0, 34.5),
            (64.5, 35.5),
            (69.5, 40.5),
            (65.5, 46.0),
            (56.0, 46.5),
            (45.0, 46.5),
            (34.0, 46.5),
            (23.0, 45.0),
            (12.5, 42.0),
            (5.6, 45.5),
            (6.0, 52.3),
            (14.0, 55.0),
            (26.0, 54.5),
        ],
        heights: &[
            0.0, 0.0, 0.0, 0.0, 0.0, 0.3, 1.0, 2.0, 3.0, 3.8, 4.5, 5.0, 5.2, 5.2, 5.0, 4.6, 4.1,
            3.6, 3.2, 2.7, 2.2, 1.9, 1.6, 1.3, 0.9, 0.7, 0.6, 0.6, 0.6, 0.3, 0.0, 0.0, 0.0, 0.0,
            0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0,
        ],
        open: &[(7, 23)],
        bare: &[(12, 17), (25, 29)],
        trees: &[
            (31.7, 10.2),
            (24.3, 34.2),
            (72.6, 34.1),
            (2.0, 25.4),
            (64.4, 4.7),
            (80.4, 58.0),
            (52.0, 3.1),
            (88.6, 57.7),
            (68.6, 2.7),
            (5.5, 2.9),
            (47.0, 1.8),
            (1.9, 29.5),
            (85.3, 18.1),
            (94.3, 35.1),
            (88.9, 32.8),
            (85.7, 58.2),
            (82.6, 2.8),
            (56.1, 1.6),
            (9.9, 36.9),
            (46.4, 4.6),
            (74.5, 14.2),
            (62.2, 2.9),
            (1.8, 21.8),
            (74.3, 42.2),
            (7.7, 35.1),
            (86.5, 55.2),
            (30.6, 37.3),
            (2.0, 40.4),
            (69.3, 6.4),
            (36.6, 40.5),
            (74.7, 10.5),
            (4.7, 57.9),
        ],
        houses: &[
            (13.2, 12.6),
            (18.6, 12.4),
            (12.8, 17.4),
            (18.8, 17.6),
            (16.0, 15.0),
            (77.2, 4.2),
            (4.2, 39.0),
            (4.2, 26.6),
            (92.0, 33.0),
            (25.6, 37.2),
        ],
        fields: &[
            (72.5, 5.6, 5.0, 4.4),
            (81.0, 55.0, 7.4, 4.4),
            (28.3, 4.0, 6.2, 3.8),
            (32.4, 40.2, 4.6, 3.4),
            (13.4, 48.5, 4.4, 3.4),
            (4.6, 35.2, 3.4, 3.6),
            (91.6, 29.3, 3.8, 3.2),
        ],
        tower: Some((51.5, 19.0)),
        detours: &[
            [(75.5, 27.2, 5.2), (62.0, 27.2, 5.2)],
            [(62.0, 27.2, 5.2), (58.0, 27.2, 5.9)],
            [(53.0, 27.2, 4.2), (41.0, 27.2, 4.2)],
            [(41.0, 27.2, 4.2), (30.0, 26.8, 3.7)],
        ],
        ..Plan::FLAT
    })
});

/// Runde durch die Innenstadt. Abkürzen lässt es sich quer durch das Kaufhaus, über die
/// Tankstelle und über den Markt; dazwischen steht überall etwas, das zu Bruch geht.
pub(crate) static CITY: LazyLock<Track> = LazyLock::new(|| {
    Track::new(&Plan {
        laps: 3,
        width: 5.8,
        paved: true,
        gates: &[0, 4, 6, 8, 14, 16, 18],
        nodes: &[
            (30.0, 40.0),
            (42.0, 40.0),
            (54.0, 40.0),
            (64.5, 38.6),
            (66.8, 29.0),
            (66.8, 18.0),
            (65.0, 7.5),
            (55.5, 5.5),
            (47.8, 7.6),
            (46.5, 17.5),
            (44.6, 24.4),
            (35.0, 25.0),
            (25.8, 24.4),
            (24.0, 16.5),
            (21.0, 7.5),
            (13.5, 5.5),
            (6.4, 7.6),
            (5.5, 19.0),
            (5.5, 29.0),
            (7.2, 38.4),
            (18.0, 40.0),
        ],
        ..Plan::FLAT
    })
});

/// Runde um eine Raffinerie. Quer durch das Tanklager ist es kürzer, aber dort explodiert, wer
/// nicht genau zielt.
pub(crate) static REFINERY: LazyLock<Track> = LazyLock::new(|| {
    Track::new(&Plan {
        laps: 3,
        width: 5.8,
        paved: true,
        gates: &[0, 3, 6, 8, 13, 16],
        nodes: &[
            (26.0, 35.0),
            (35.0, 35.0),
            (44.5, 35.0),
            (56.8, 34.8),
            (58.8, 24.5),
            (58.0, 14.5),
            (56.8, 5.8),
            (44.5, 5.6),
            (36.2, 7.4),
            (34.8, 17.0),
            (27.0, 22.8),
            (18.4, 20.4),
            (17.0, 11.6),
            (13.2, 5.4),
            (6.0, 7.4),
            (5.5, 19.0),
            (5.6, 29.0),
            (8.4, 34.2),
            (17.0, 35.0),
        ],
        ..Plan::FLAT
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
    fn roads_above_each_other_leave_room_for_a_car() {
        for (layout, track) in tracks() {
            let count = track.path.len();
            let mut crossings = 0;
            for (index, from, _) in track.segments() {
                for (other, start, end) in track.segments() {
                    let apart = other.abs_diff(index);
                    let is_far = apart.min(count - apart) > 2 * PIECES;
                    let on = nearest_between(start, end, from);
                    let (low, high) = (track.height(index), track.height(other));
                    if !is_far || on.distance(from) > 0.5 * track.width || high <= low {
                        continue;
                    }
                    crossings += 1;
                    assert!(high - low > HEADROOM, "{layout:?} {index} {other}: {low} {high}");
                    assert!(track.build(other).open, "{layout:?} {index} {other}");
                }
            }
            let has_levels = matches!(layout, Layout::Flyover | Layout::Lake);
            assert_eq!(crossings > 0, has_levels, "{layout:?}");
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
        let (at, _) = EIGHT.ahead(2, Position { x: 30.0, y: 19.5 }, 6.0);
        assert!(at.x < 27.0 && at.y < 17.0, "{at:?}");
        let (at, _) = EIGHT.ahead(3, Position { x: 26.0, y: 19.5 }, 6.0);
        assert!(at.x > 29.0 && at.y < 17.0, "{at:?}");
    }

    #[test]
    fn few_gates_suffice_to_make_cutting_a_waste_of_time() {
        /// Innen an einer Kurve über den Rand zu fahren spart höchstens so viel (Kacheln).
        const SPARED: f32 = 2.0;
        for (layout, track) in tracks() {
            assert!(2 * track.gates.len() <= track.marks.len(), "{layout:?}");
            // Hinter Leitplanken und zwischen Häusern gibt es nichts abzukürzen, was nicht
            // vorgesehen ist.
            if track.is_walled() || track.is_paved() {
                continue;
            }
            let rough = CarClass::ALL
                .map(|class| class.tuning_on(layout).rough)
                .into_iter()
                .fold(0.0, f32::max);
            let count = track.path.len();
            for passed in 1..=track.gates.len() as u8 {
                let (leg, pieces) = track.leg(passed);
                let mut ways = vec![0.0];
                for step in 0..pieces {
                    let [from, to] = [step, step + 1].map(|step| track.path[(leg + step) % count]);
                    ways.push(ways[step] + from.distance(to));
                }
                for start in 0..=pieces {
                    for end in start + 1..=pieces {
                        let [from, to] = [start, end].map(|step| track.path[(leg + step) % count]);
                        let is_low = [start, end].iter().all(|step| track.height(leg + step) < 0.1);
                        // Die Fahrbahn selbst zählt nicht zum Gelände.
                        let across = (from.distance(to) - track.width).max(0.0) / rough;
                        let along = ways[end] - ways[start];
                        assert!(
                            !is_low || across + track.width + SPARED > along,
                            "{layout:?} Tor {passed}: {from:?} {to:?} {across} {along}"
                        );
                    }
                }
            }
        }
    }

    #[test]
    fn between_two_gates_the_road_never_meets_itself() {
        // Sonst wüsste niemand, auf welchem der beiden Stücke ein Auto gerade ist.
        for (layout, track) in tracks() {
            let count = track.path.len();
            for passed in 1..=track.gates.len() as u8 {
                let (leg, pieces) = track.leg(passed);
                for start in 0..pieces {
                    for end in start + 2 * PIECES..pieces {
                        let [from, to] = [start, end].map(|step| track.path[(leg + step) % count]);
                        let apart = from.distance(to);
                        assert!(apart > track.width, "{layout:?} Tor {passed}: {from:?} {to:?}");
                    }
                }
            }
        }
    }

    #[test]
    fn laps_are_counted_from_the_first_gate() {
        let gates = DIRT.gates.len() as u8;
        assert_eq!([0, 1, gates, gates + 1].map(|passed| DIRT.lap(passed)), [1, 1, 1, 2]);
        assert_eq!(DIRT.lap(DIRT.goal()), DIRT.laps);
    }
}
