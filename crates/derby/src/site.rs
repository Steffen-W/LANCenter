//! Bebauung: Häuser, die im Weg stehen, und alles, was sich kaputt fahren lässt.
//!
//! Zerstörbares steht in jeder Runde an derselben Stelle. Deshalb genügt ein Bit je Stück, um
//! allen zu sagen, was davon noch steht, siehe [`crate::Ruins`].

use std::sync::LazyLock;

use crate::{
    BARRIER_RADIUS, Barrier, Body, Layout, Position, Track,
    cells::Cells,
    contact::{Touch, car_touches_line, clearance},
    track::{NEARBY, nearest_between},
};

/// Was auf einem Schauplatz gebaut ist.
#[derive(Debug)]
pub struct Site {
    pub blocks: Vec<Block>,
    /// Höchstens [`crate::MAX_FIXTURES`]; die Stelle in der Liste ist die Nummer.
    pub fixtures: Vec<Fixture>,
    /// Wände der Häuser in kurzen Stücken.
    pub(crate) barriers: Vec<Barrier>,
    near_barriers: Cells,
    near_fixtures: Cells,
}

/// Festes Haus, parallel zum Rand.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Block {
    pub kind: BlockKind,
    /// Ecke links oben und rechts unten.
    pub low: Position,
    pub high: Position,
    pub height: f32,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BlockKind {
    /// Wohn- oder Geschäftshaus mit vielen Fenstern.
    House,
    /// Flaches Gebäude mit Attika: Laden, Kaufhaus.
    Shop,
    /// Werkhalle aus Wellblech.
    Hall,
    /// Schiffscontainer.
    Container,
}

/// Etwas Zerstörbares zwischen zwei Punkten; bei Rundem sind beide gleich.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Fixture {
    pub kind: FixtureKind,
    pub from: Position,
    pub to: Position,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FixtureKind {
    /// Fensterscheibe.
    Pane,
    /// Bauzaun.
    Fence,
    /// Mauer aus Ziegeln: hält alle auf, die nicht schnell genug sind.
    Wall,
    /// Rohrleitung, aus der danach Dampf schießt.
    Pipe,
    /// Marktbude.
    Stall,
    /// Telefonzelle.
    Booth,
    Lamp,
    /// Hydrant: hinterlässt eine Fontäne.
    Hydrant,
    /// Zapfsäule: explodiert und brennt.
    Pump,
    /// Öltank: explodiert viel heftiger.
    Tank,
}

impl FixtureKind {
    pub const ALL: [Self; 10] = [
        Self::Pane,
        Self::Fence,
        Self::Wall,
        Self::Pipe,
        Self::Stall,
        Self::Booth,
        Self::Lamp,
        Self::Hydrant,
        Self::Pump,
        Self::Tank,
    ];

    /// Halbmesser oder halbe Dicke in Kacheln.
    pub const fn radius(self) -> f32 {
        match self {
            Self::Pane => 0.1,
            Self::Fence => 0.12,
            Self::Wall | Self::Pipe => 0.22,
            Self::Stall => 0.7,
            Self::Booth | Self::Pump => 0.42,
            Self::Lamp => 0.15,
            Self::Hydrant => 0.24,
            Self::Tank => 1.1,
        }
    }

    pub const fn height(self) -> f32 {
        match self {
            Self::Hydrant | Self::Pipe => 0.6,
            Self::Fence | Self::Wall => 0.95,
            Self::Pump => 1.2,
            Self::Pane | Self::Stall | Self::Booth => 1.6,
            Self::Tank => 1.9,
            Self::Lamp => 2.8,
        }
    }

    /// Ab diesem Aufpralltempo geht es zu Bruch; langsamer hält es auf.
    pub(crate) const fn toughness(self) -> f32 {
        match self {
            Self::Pane => 1.0,
            Self::Fence | Self::Stall => 1.5,
            Self::Booth | Self::Pipe => 2.0,
            Self::Lamp | Self::Hydrant => 2.5,
            Self::Pump => 3.0,
            Self::Tank => 4.0,
            Self::Wall => 5.5,
        }
    }

    /// Anteil des Tempos, den ein mittelschweres Auto dabei verliert.
    pub(crate) const fn drag(self) -> f32 {
        match self {
            Self::Pane => 0.04,
            Self::Fence => 0.06,
            Self::Lamp | Self::Hydrant | Self::Pipe => 0.1,
            Self::Stall | Self::Booth => 0.12,
            Self::Pump => 0.15,
            Self::Wall => 0.28,
            Self::Tank => 0.35,
        }
    }

    /// Nitro, das es bringt.
    pub(crate) const fn reward(self) -> f32 {
        match self {
            Self::Pane | Self::Fence | Self::Lamp => 3.0,
            Self::Wall | Self::Pipe | Self::Stall | Self::Booth | Self::Hydrant => 5.0,
            Self::Pump | Self::Tank => 12.0,
        }
    }

    /// Wucht der Explosion im Verhältnis zu einem Fass; `None`, wenn nichts hochgeht.
    pub(crate) const fn blast(self) -> Option<f32> {
        match self {
            Self::Pump => Some(1.0),
            Self::Tank => Some(1.5),
            _ => None,
        }
    }

    /// Ob es jemanden spürbar aufhält.
    pub(crate) const fn is_sturdy(self) -> bool {
        matches!(self, Self::Lamp | Self::Hydrant | Self::Wall | Self::Pump | Self::Tank)
    }
}

impl Fixture {
    const fn new(kind: FixtureKind, from: (f32, f32), to: (f32, f32)) -> Self {
        let (from, to) = (Position { x: from.0, y: from.1 }, Position { x: to.0, y: to.1 });
        Self { kind, from, to }
    }

    pub fn middle(&self) -> Position {
        self.from.lerp(self.to, 0.5)
    }

    pub(crate) fn nearest(&self, at: Position) -> Position {
        nearest_between(self.from, self.to, at)
    }

    /// Wo ein Auto anstößt; `None` auch, wenn es darüber hinweg fliegt.
    pub(crate) fn touch(&self, body: &Body) -> Option<Touch> {
        let is_below = body.height < self.kind.height();
        let touch = || car_touches_line(body, (self.from, self.to), self.kind.radius());
        is_below.then(touch).flatten()
    }
}

impl Block {
    const fn new(kind: BlockKind, low: (f32, f32), high: (f32, f32), height: f32) -> Self {
        let (low, high) = (Position { x: low.0, y: low.1 }, Position { x: high.0, y: high.1 });
        Self { kind, low, high, height }
    }

    /// Ob eine Stelle darin oder näher als `reach` daran liegt.
    pub fn covers(&self, at: Position, reach: f32) -> bool {
        (self.low.x - reach..self.high.x + reach).contains(&at.x)
            && (self.low.y - reach..self.high.y + reach).contains(&at.y)
    }

    /// Seine Wände, so weit eingerückt, dass sie mit ihrer Dicke am Rand abschließen.
    fn walls(&self) -> impl Iterator<Item = Barrier> + use<> {
        const PIECE: f32 = 1.2;
        let (low, high) = (self.low, self.high);
        let (left, right) = (low.x + BARRIER_RADIUS, high.x - BARRIER_RADIUS);
        let (top, bottom) = (low.y + BARRIER_RADIUS, high.y - BARRIER_RADIUS);
        let corners = [(left, top), (right, top), (right, bottom), (left, bottom)]
            .map(|(x, y)| Position { x, y });
        let height = self.height;
        let next = corners.into_iter().cycle().skip(1);
        corners.into_iter().zip(next).flat_map(move |(from, to)| {
            let count = (from.distance(to) / PIECE).ceil().max(1.0);
            (0..count as u8).map(move |piece| {
                let at = |piece: u8| from.lerp(to, f32::from(piece) / count);
                Barrier { from: at(piece), to: at(piece + 1), low: 0.0, high: height }
            })
        })
    }
}

impl Site {
    fn new(blocks: Vec<Block>, fixtures: Vec<Fixture>) -> Self {
        let barriers: Vec<_> = blocks.iter().flat_map(Block::walls).collect();
        let near = |barrier: &Barrier| (barrier.from, barrier.to, NEARBY);
        let near_fixtures = fixtures
            .iter()
            .map(|fixture| (fixture.from, fixture.to, NEARBY + fixture.kind.radius()));
        Self {
            near_barriers: Cells::sorted(barriers.iter().map(near)),
            near_fixtures: Cells::sorted(near_fixtures),
            blocks,
            fixtures,
            barriers,
        }
    }

    pub(crate) fn barriers_near(&self, at: Position) -> impl Iterator<Item = Barrier> {
        self.near_barriers.at(at).filter_map(|number| self.barriers.get(number)).copied()
    }

    /// Zerstörbares in der Nähe mit seiner Nummer.
    pub(crate) fn fixtures_near(&self, at: Position) -> impl Iterator<Item = (usize, Fixture)> {
        let numbered = |number| Some((number, *self.fixtures.get(number)?));
        self.near_fixtures.at(at).filter_map(numbered)
    }

    /// Ob im Umkreis `reach` weder ein Haus noch etwas Zerstörbares steht.
    pub(crate) fn is_clear(&self, at: Position, reach: f32) -> bool {
        !self.blocks.iter().any(|block| block.covers(at, reach))
            && self
                .fixtures
                .iter()
                .all(|fixture| fixture.nearest(at).distance(at) > fixture.kind.radius() + reach)
    }

    /// Was dieses Auto gerade umfährt, solange es noch steht. Der ausrichtende Rechner meldet es
    /// erst kurz darauf; bis dahin zeigt die Darstellung es schon.
    pub fn smashed_by(&self, body: &Body) -> impl Iterator<Item = usize> {
        self.fixtures_near(body.position)
            .filter(|(_, fixture)| {
                fixture.touch(body).is_some_and(|touch| {
                    crate::contact::approach(body, &touch) > fixture.kind.toughness()
                })
            })
            .map(|(number, _)| number)
    }
}

/// Reihe gleich langer Stücke zwischen zwei Punkten.
fn row(kind: FixtureKind, from: (f32, f32), to: (f32, f32), count: u8) -> Vec<Fixture> {
    let at = |step: u8| {
        let share = f32::from(step) / f32::from(count);
        (from.0 + (to.0 - from.0) * share, from.1 + (to.1 - from.1) * share)
    };
    (0..count).map(|step| Fixture::new(kind, at(step), at(step + 1))).collect()
}

/// Rundes an diesen Stellen.
fn each(kind: FixtureKind, places: &[(f32, f32)]) -> Vec<Fixture> {
    places.iter().map(|&at| Fixture::new(kind, at, at)).collect()
}

/// Laternen am Straßenrand, abwechselnd links und rechts, wo Platz ist.
fn lamps(layout: Layout, track: &Track, blocks: &[Block], others: &[Fixture]) -> Vec<Fixture> {
    /// Stücke des Wegs von einer zur nächsten und Abstand vom Rand der Fahrbahn.
    const EVERY: usize = 9;
    const AWAY: f32 = 0.9;
    let count = track.path.len();
    (0..count)
        .step_by(EVERY)
        .filter_map(|index| {
            let side = if (index / EVERY).is_multiple_of(2) { 1.0 } else { -1.0 };
            let away = track.width / 2.0 + AWAY;
            let at = track.beside(index as f32 / count as f32 + 1e-4, 0.0, side * away);
            let is_free = clearance(layout, at) > 0.6
                && track.distance(at) > away - 0.2
                && !blocks.iter().any(|block| block.covers(at, 0.4))
                && others.iter().all(|other| other.nearest(at).distance(at) > 1.6);
            is_free.then_some(Fixture { kind: FixtureKind::Lamp, from: at, to: at })
        })
        .collect()
}

use BlockKind::{Container, Hall, House, Shop};
use FixtureKind::{Booth, Fence, Hydrant, Lamp, Pane, Pipe, Pump, Stall, Tank, Wall};

/// Zapfsäulen in der Mitte, Laden und Waschhalle zum Hindurchfahren.
pub(crate) static STATION: LazyLock<Site> = LazyLock::new(|| {
    let blocks = vec![
        Block::new(Shop, (8.6, 14.2), (9.5, 17.4), 1.4),
        Block::new(Shop, (12.5, 14.2), (13.4, 17.4), 1.4),
        Block::new(Shop, (18.6, 2.6), (19.5, 5.8), 1.4),
        Block::new(Shop, (22.5, 2.6), (23.4, 5.8), 1.4),
    ];
    let fixtures = [
        each(Pump, &[(13.6, 8.8), (18.4, 8.8), (13.6, 11.2), (18.4, 11.2)]),
        // Glas an beiden Enden des Ladens und der Waschhalle, dazu ein Regal.
        row(Pane, (9.6, 14.4), (12.4, 14.4), 2),
        row(Pane, (9.6, 17.2), (12.4, 17.2), 2),
        row(Pane, (19.6, 2.8), (22.4, 2.8), 2),
        row(Pane, (19.6, 5.6), (22.4, 5.6), 2),
        each(Tank, &[(9.6, 4.4), (22.4, 15.6)]),
        row(Fence, (7.8, 2.4), (11.4, 2.4), 2),
        row(Fence, (20.6, 17.6), (24.2, 17.6), 2),
        each(Hydrant, &[(1.8, 6.4), (30.2, 13.6), (13.0, 1.6), (19.0, 18.4)]),
        each(Lamp, &[(7.0, 7.4), (25.0, 12.6), (7.0, 12.6), (25.0, 7.4)]),
        each(Booth, &[(1.6, 13.4), (30.4, 6.6)]),
        row(Wall, (10.2, 9.0), (10.2, 11.0), 2),
        row(Wall, (21.8, 9.0), (21.8, 11.0), 2),
    ];
    Site::new(blocks, fixtures.concat())
});

/// Buden im Kreis um den Brunnen, zwei Cafés mit Glasfront.
pub(crate) static MARKET: LazyLock<Site> = LazyLock::new(|| {
    let blocks = vec![
        Block::new(House, (8.4, 2.6), (9.3, 5.6), 1.5),
        Block::new(House, (12.3, 2.6), (13.2, 5.6), 1.5),
        Block::new(House, (18.8, 14.4), (19.7, 17.4), 1.5),
        Block::new(House, (22.7, 14.4), (23.6, 17.4), 1.5),
    ];
    let stalls = [
        (11.4, 8.0),
        (11.4, 12.0),
        (20.6, 8.0),
        (20.6, 12.0),
        (15.0, 6.2),
        (18.4, 6.0),
        (13.6, 14.0),
        (17.0, 13.8),
        (8.0, 10.0),
        (24.0, 10.0),
    ];
    let fixtures = [
        each(Stall, &stalls),
        row(Pane, (9.4, 2.8), (12.2, 2.8), 2),
        row(Pane, (9.4, 5.4), (12.2, 5.4), 2),
        row(Pane, (19.8, 14.6), (22.6, 14.6), 2),
        row(Pane, (19.8, 17.2), (22.6, 17.2), 2),
        each(Booth, &[(1.6, 6.8), (30.4, 13.2), (20.0, 1.4), (12.0, 18.6)]),
        each(Hydrant, &[(7.4, 7.0), (24.6, 13.0), (1.7, 13.0), (30.3, 7.0)]),
        each(Lamp, &[(12.6, 9.9), (19.4, 10.1), (9.6, 7.2), (22.4, 12.8)]),
        // Terrassen vor den Cafés.
        row(Fence, (19.6, 3.2), (23.2, 3.2), 2),
        row(Fence, (8.8, 16.8), (12.4, 16.8), 2),
    ];
    Site::new(blocks, fixtures.concat())
});

pub(crate) static CITY: LazyLock<Site> = LazyLock::new(|| {
    let blocks = vec![
        // Kaufhaus mit einer Passage.
        Block::new(Shop, (29.0, 2.0), (41.8, 10.6), 2.6),
        Block::new(Shop, (29.0, 15.4), (41.8, 19.4), 2.6),
        // Häuserzeile zwischen den beiden langen Straßen.
        Block::new(House, (20.4, 29.6), (27.0, 35.2), 3.4),
        Block::new(House, (29.8, 29.6), (36.6, 35.2), 4.2),
        Block::new(Shop, (39.4, 29.6), (46.4, 35.2), 2.6),
        // Wohnblocks links und rechts oben.
        Block::new(House, (10.4, 13.0), (18.6, 17.6), 4.0),
        Block::new(House, (10.4, 20.2), (18.6, 25.6), 3.2),
        Block::new(House, (51.8, 12.0), (61.4, 17.0), 3.6),
        Block::new(House, (51.8, 19.6), (61.4, 25.6), 4.4),
        // Kiosk der Tankstelle.
        Block::new(Shop, (49.4, 30.0), (52.4, 34.6), 1.8),
    ];
    let fixtures = [
        // Eingänge und Mitte der Passage; Buden darin.
        row(Pane, (41.6, 10.8), (41.6, 15.2), 2),
        row(Pane, (38.4, 10.8), (38.4, 15.2), 2),
        row(Pane, (32.4, 10.8), (32.4, 15.2), 2),
        row(Pane, (29.2, 10.8), (29.2, 15.2), 2),
        each(Stall, &[(40.0, 11.6), (31.0, 14.4)]),
        // Schaufenster zur Straße hin.
        row(Pane, (20.8, 35.35), (26.6, 35.35), 3),
        row(Pane, (30.2, 35.35), (36.2, 35.35), 3),
        row(Pane, (39.8, 35.35), (46.0, 35.35), 3),
        row(Pane, (29.4, 19.55), (41.4, 19.55), 5),
        row(Pane, (18.75, 13.4), (18.75, 17.2), 2),
        row(Pane, (61.55, 12.4), (61.55, 16.6), 2),
        row(Pane, (61.55, 20.0), (61.55, 25.2), 2),
        // Tankstelle an der Ecke.
        each(Pump, &[(56.4, 34.0), (58.4, 32.4), (60.4, 30.8)]),
        each(Tank, &[(55.4, 29.6)]),
        // Markt an der anderen Ecke.
        each(
            Stall,
            &[(10.6, 29.6), (13.4, 28.8), (11.4, 32.6), (14.6, 31.6), (17.4, 30.4), (16.2, 34.4)],
        ),
        each(Booth, &[(19.6, 28.6), (48.0, 28.6), (50.4, 22.0), (11.6, 11.8), (48.0, 35.6)]),
        each(
            Hydrant,
            &[(28.4, 31.0), (38.0, 34.6), (61.6, 33.4), (20.0, 20.6), (51.0, 10.4), (10.0, 27.0)],
        ),
        row(Fence, (44.4, 1.6), (50.4, 1.6), 3),
        row(Fence, (1.4, 33.0), (1.4, 38.0), 3),
    ]
    .concat();
    let lamps = lamps(Layout::City, &crate::track::CITY, &blocks, &fixtures);
    Site::new(blocks, [fixtures, lamps].concat())
});

pub(crate) static REFINERY: LazyLock<Site> = LazyLock::new(|| {
    let blocks = vec![
        Block::new(Hall, (40.6, 13.0), (52.6, 19.4), 3.0),
        Block::new(Hall, (36.0, 25.6), (47.4, 30.0), 2.6),
        Block::new(Container, (50.0, 22.4), (52.2, 27.6), 1.3),
        Block::new(Container, (47.0, 21.4), (49.2, 23.6), 1.3),
        Block::new(Container, (17.0, 26.4), (22.2, 28.6), 1.3),
        Block::new(Container, (17.0, 29.0), (22.2, 30.6), 2.6),
        Block::new(Container, (24.4, 27.4), (29.6, 29.6), 1.3),
        Block::new(Container, (10.4, 22.6), (12.6, 27.8), 1.3),
    ];
    let fixtures = [
        // Tanklager: Zaun, Rohre, Mauer, und dazwischen eine schmale Gasse.
        row(Fence, (30.6, 4.4), (30.6, 14.4), 5),
        each(Tank, &[(28.2, 7.2), (28.2, 13.4), (24.4, 6.6), (24.4, 13.0), (26.4, 16.6)]),
        row(Pipe, (26.3, 7.6), (26.3, 13.0), 3),
        row(Wall, (22.4, 5.6), (22.4, 14.6), 6),
        // Leitungen und Tanks entlang der Strecke.
        row(Pipe, (12.0, 11.0), (12.0, 18.2), 4),
        each(Tank, &[(12.8, 21.0), (39.4, 22.4), (44.0, 22.4), (52.4, 29.4), (33.0, 28.6)]),
        row(Fence, (53.6, 13.0), (53.6, 19.4), 3),
        row(Pipe, (36.4, 30.7), (47.0, 30.7), 5),
        row(Fence, (9.6, 29.4), (14.6, 29.4), 3),
        row(Fence, (24.0, 1.6), (33.0, 1.6), 4),
        each(Pump, &[(41.0, 11.4), (43.0, 11.4), (31.0, 26.6)]),
        each(Hydrant, &[(40.2, 20.6), (49.0, 30.4), (16.2, 25.4), (48.4, 12.0), (1.4, 24.0)]),
    ]
    .concat();
    let lamps = lamps(Layout::Refinery, &crate::track::REFINERY, &blocks, &fixtures);
    Site::new(blocks, [fixtures, lamps].concat())
});

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        CarClass, MAX_FIXTURES, MAX_PLAYERS,
        contact::{Ease, confine, corners},
    };

    fn sites() -> impl Iterator<Item = (Layout, &'static Site)> {
        let layouts = Layout::ARENAS.into_iter().chain(Layout::TRACKS);
        layouts.filter_map(|layout| Some((layout, layout.site()?)))
    }

    #[test]
    fn everything_stands_inside_and_in_nobodys_way() {
        for (layout, site) in sites() {
            assert!(site.fixtures.len() <= MAX_FIXTURES, "{layout:?}: {}", site.fixtures.len());
            for fixture in &site.fixtures {
                for at in [fixture.from, fixture.to] {
                    let room = clearance(layout, at) - fixture.kind.radius();
                    assert!(room > 0.3, "{layout:?}: {fixture:?}");
                    let inside = |block: &Block| block.covers(at, 0.0);
                    assert!(!site.blocks.iter().any(inside), "{layout:?}: {fixture:?} im Haus");
                }
                // Auf der Fahrbahn steht nichts.
                let Some(track) = layout.track() else { continue };
                for share in [0.0, 0.5, 1.0] {
                    let at = fixture.from.lerp(fixture.to, share);
                    let room = track.distance(at) - track.width / 2.0 - fixture.kind.radius();
                    assert!(room > 0.2, "{layout:?}: {fixture:?} {room}");
                }
            }
            for slot in 0..MAX_PLAYERS {
                let start = layout.start(slot);
                assert!(site.is_clear(start.position, 1.6), "{layout:?}: Startplatz {slot}");
            }
        }
    }

    #[test]
    fn houses_leave_the_road_free() {
        for (layout, site) in sites() {
            let Some(track) = layout.track() else { continue };
            for block in &site.blocks {
                for at in &track.path {
                    let wall = Position {
                        x: at.x.clamp(block.low.x, block.high.x),
                        y: at.y.clamp(block.low.y, block.high.y),
                    };
                    let room = wall.distance(*at) - track.width / 2.0;
                    assert!(room > 0.3, "{layout:?}: {block:?} {room}");
                }
            }
        }
    }

    #[test]
    fn no_gap_between_houses_is_a_trap() {
        // Schmaler als ein Auto oder breiter, als es lang ist: Sonst verkeilte es sich.
        for (layout, site) in sites() {
            for (index, block) in site.blocks.iter().enumerate() {
                for other in site.blocks.iter().skip(index + 1) {
                    let apart = |low: f32, high: f32, other: (f32, f32)| {
                        (other.0 - high).max(low - other.1).max(0.0)
                    };
                    let x = apart(block.low.x, block.high.x, (other.low.x, other.high.x));
                    let y = apart(block.low.y, block.high.y, (other.low.y, other.high.y));
                    let gap = x.max(y);
                    assert!(!(0.9..1.95).contains(&gap), "{layout:?}: {block:?} {other:?} {gap}");
                }
            }
        }
    }

    #[test]
    fn nobody_gets_into_a_house() {
        for (layout, site) in sites() {
            for block in &site.blocks {
                let middle = block.low.lerp(block.high, 0.5);
                for (x, y, heading) in [
                    (block.low.x - 0.8, middle.y, 0.0_f32),
                    (middle.x, block.low.y - 0.8, std::f32::consts::FRAC_PI_2),
                ] {
                    let mut body = Body::resting(Position { x, y }, heading);
                    let (sin, cos) = heading.sin_cos();
                    body.velocity = (cos * 24.0, sin * 24.0);
                    confine(&mut body, Ease::car(1.0, CarClass::Medium), layout);
                    let inside = |at: &Position| block.covers(*at, -0.1);
                    assert!(!corners(&body).iter().any(inside), "{layout:?}: {block:?}");
                }
            }
        }
    }
}
