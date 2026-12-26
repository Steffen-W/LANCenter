//! Spielfeld: Kacheln, Arenen, Hindernisse und Bewegung.

use lancenter_realtime::touches;
use serde::{Deserialize, Serialize};

use crate::{GRID_HEIGHT, GRID_WIDTH, Input, MAX_PLAYERS, TICK_SECONDS};

/// Kachel des Spielfelds. Jeder Wert liegt im Feld, auch nach dem Empfang.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(try_from = "u16")]
pub struct Tile(u16);

impl TryFrom<u16> for Tile {
    type Error = &'static str;

    fn try_from(index: u16) -> Result<Self, Self::Error> {
        if usize::from(index) < Self::COUNT {
            Ok(Self(index))
        } else {
            Err("tile outside the field")
        }
    }
}

impl Tile {
    pub const COUNT: usize = GRID_WIDTH as usize * GRID_HEIGHT as usize;

    pub fn new(x: u8, y: u8) -> Option<Self> {
        (x < GRID_WIDTH && y < GRID_HEIGHT)
            .then(|| Self(u16::from(y) * u16::from(GRID_WIDTH) + u16::from(x)))
    }

    pub fn containing(position: Position) -> Self {
        let position = position.clamped();
        let x = (position.x as u16).min(u16::from(GRID_WIDTH) - 1);
        let y = (position.y as u16).min(u16::from(GRID_HEIGHT) - 1);
        Self(y * u16::from(GRID_WIDTH) + x)
    }

    /// Alle Kacheln, zeilenweise von oben links.
    pub fn all() -> impl Iterator<Item = Self> {
        (0..Self::COUNT as u16).map(Self)
    }

    /// Laufende Nummer, kleiner als [`Self::COUNT`].
    pub fn index(self) -> usize {
        usize::from(self.0)
    }

    pub fn x(self) -> u8 {
        (self.0 % u16::from(GRID_WIDTH)) as u8
    }

    pub fn y(self) -> u8 {
        (self.0 / u16::from(GRID_WIDTH)) as u8
    }

    pub fn center(self) -> Position {
        Position { x: f32::from(self.x()) + 0.5, y: f32::from(self.y()) + 0.5 }
    }

    pub fn offset(self, dx: i8, dy: i8) -> Option<Self> {
        Self::new(self.x().checked_add_signed(dx)?, self.y().checked_add_signed(dy)?)
    }
}

/// Mittelpunkt einer Figur in Kacheln.
pub type Position = lancenter_realtime::Position<GRID_WIDTH, GRID_HEIGHT>;

/// Die drei Arenen.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum Layout {
    /// Hof: offen, wenige Deckungen.
    #[default]
    Yard,
    /// Sortierhalle: parallele Gänge mit Querverbindungen.
    SortingHall,
    /// Ofenraum: Ring um ein großes Hindernis in der Mitte.
    Furnace,
}

impl Layout {
    pub const ALL: [Self; 3] = [Self::Yard, Self::SortingHall, Self::Furnace];

    pub fn name(self) -> &'static str {
        match self {
            Self::Yard => "Hof",
            Self::SortingHall => "Sortierhalle",
            Self::Furnace => "Ofenraum",
        }
    }

    /// Ob hier eine unzerstörbare Mauer steht.
    pub fn is_wall(self, tile: Tile) -> bool {
        let (x, y) = (usize::from(tile.x()), usize::from(tile.y()));
        let (width, height) = (usize::from(GRID_WIDTH), usize::from(GRID_HEIGHT));
        // Die untere Hälfte ist die obere, um einen halben Kreis gedreht.
        let (x, y) = if y < height / 2 { (x, y) } else { (width - 1 - x, height - 1 - y) };
        self.map().get(y).and_then(|row| row.as_bytes().get(x)) == Some(&b'#')
    }

    /// Randkacheln, an denen Maschinen erscheinen.
    pub fn gates(self) -> &'static [(u8, u8)] {
        match self {
            Self::Yard => {
                &[(0, 3), (31, 16), (31, 3), (0, 16), (10, 0), (21, 19), (21, 0), (10, 19)]
            }
            Self::SortingHall => &[(0, 1), (31, 18), (31, 4), (0, 15), (0, 9), (31, 10)],
            Self::Furnace => {
                &[(0, 0), (31, 19), (31, 0), (0, 19), (15, 0), (16, 19), (0, 9), (31, 10)]
            }
        }
    }

    /// Startkacheln nach Platznummer.
    pub(crate) fn spawns(self) -> [(u8, u8); MAX_PLAYERS] {
        match self {
            Self::Yard | Self::SortingHall => {
                [(14, 8), (17, 11), (17, 8), (14, 11), (12, 8), (19, 11), (19, 8), (12, 11)]
            }
            Self::Furnace => {
                [(13, 4), (18, 15), (18, 4), (13, 15), (9, 8), (22, 11), (22, 8), (9, 11)]
            }
        }
    }

    /// Obere Hälfte der Arena, `#` ist Mauer.
    fn map(self) -> &'static [&'static str; GRID_HEIGHT as usize / 2] {
        match self {
            Self::Yard => &[
                "................................",
                "................................",
                "....##..............###.........",
                "....#.....................##....",
                "..........##..............##....",
                "..........##.....#..............",
                ".................#..............",
                "...###..................#.......",
                "........................#.......",
                "................................",
            ],
            Self::SortingHall => &[
                "................................",
                "................................",
                "..######..######..######..####..",
                "................................",
                "................................",
                "..####..######..######..######..",
                "................................",
                "................................",
                "..######................######..",
                "................................",
            ],
            Self::Furnace => &[
                "................................",
                "................................",
                "......#####............#####....",
                "......#....................#....",
                "................................",
                "...#........................#...",
                "...#.........######.........#...",
                "...#.......##########.......#...",
                "...........##########...........",
                "...........##########...........",
            ],
        }
    }
}

const WORDS: usize = Tile::COUNT.div_ceil(64);

/// Alles, was im Weg stehen kann. Der Feldrand kommt von selbst dazu.
///
/// Hingestelltes hält nur Figuren auf, die es nicht schon berühren. So kommt jeder von
/// der Stelle weg, an der etwas neben ihm auftaucht. Die Regel braucht kein Gedächtnis,
/// deshalb rechnen Vorhersage und ausrichtender Rechner gleich.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Obstacles {
    layout: Layout,
    /// Ein Bit je Kachel.
    props: [u64; WORDS],
}

impl Obstacles {
    pub(crate) fn new(layout: Layout, props: impl IntoIterator<Item = Tile>) -> Self {
        let mut obstacles = Self { layout, props: [0; WORDS] };
        for tile in props {
            if let Some(word) = obstacles.props.get_mut(tile.index() / 64) {
                *word |= 1 << (tile.index() % 64);
            }
        }
        obstacles
    }

    /// Dieselben Hindernisse ohne das, was auf der Kachel hingestellt ist.
    pub(crate) fn without(mut self, tile: Tile) -> Self {
        if let Some(word) = self.props.get_mut(tile.index() / 64) {
            *word &= !(1 << (tile.index() % 64));
        }
        self
    }

    pub(crate) fn contains(&self, tile: Tile) -> bool {
        self.is_wall(tile) || self.has_prop(tile)
    }

    pub(crate) fn is_wall(&self, tile: Tile) -> bool {
        self.layout.is_wall(tile)
    }

    fn has_prop(&self, tile: Tile) -> bool {
        self.props.get(tile.index() / 64).is_some_and(|word| word >> (tile.index() % 64) & 1 == 1)
    }

    /// Ob die Kachel für eine Figur an der Stelle `body` gesperrt ist.
    fn blocks(&self, x: i32, y: i32, body: Position) -> bool {
        let tile =
            u8::try_from(x).ok().zip(u8::try_from(y).ok()).and_then(|(x, y)| Tile::new(x, y));
        let Some(tile) = tile else { return true };
        self.is_wall(tile) || (self.has_prop(tile) && !touches(body, tile.center()))
    }
}

/// Bewegt eine Figur um einen Simulationsschritt; `speed` in Kacheln pro Sekunde.
///
/// Das Ergebnis hängt nur von den Argumenten ab und liegt immer im Feld, auch bei
/// ungültigen Werten.
pub(crate) fn step(
    position: Position,
    input: Input,
    speed: f32,
    obstacles: &Obstacles,
) -> Position {
    let (dx, dy) = input.direction();
    let distance = speed * TICK_SECONDS;
    slide(position, dx * distance, dy * distance, obstacles)
}

/// Verschiebt eine Figur oder Maschine um `(dx, dy)` Kacheln bis vor das nächste
/// Hindernis.
pub(crate) fn slide(position: Position, dx: f32, dy: f32, obstacles: &Obstacles) -> Position {
    lancenter_realtime::slide(position, (dx, dy), |x, y, body| obstacles.blocks(x, y, body))
}

/// Strecke von `from` in Richtung `angle` (im Bogenmaß) bis zum ersten Hindernis oder
/// Feldrand, höchstens `reach` Kacheln.
pub(crate) fn ray(from: Position, angle: f32, reach: f32, obstacles: &Obstacles) -> f32 {
    /// Fein genug, dass nichts durch eine Mauerecke schlüpft, die man sehen könnte.
    const STRIDE: f32 = 0.05;
    let (sin, cos) = angle.sin_cos();
    let steps = (reach / STRIDE).clamp(0.0, 2000.0) as u16;
    for number in 0..=steps {
        let distance = f32::from(number) * STRIDE;
        let (x, y) = ((from.x + cos * distance).floor(), (from.y + sin * distance).floor());
        let inside =
            x >= 0.0 && y >= 0.0 && x < f32::from(GRID_WIDTH) && y < f32::from(GRID_HEIGHT);
        let tile = if inside { Tile::new(x as u8, y as u8) } else { None };
        if tile.is_none_or(|tile| obstacles.contains(tile)) {
            return distance;
        }
    }
    reach.max(0.0)
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeSet;

    use super::*;
    use crate::{PLAYER_SIZE, PLAYER_SPEED};

    const HALF: f32 = PLAYER_SIZE / 2.0;

    fn tile((x, y): (u8, u8)) -> Tile {
        Tile::new(x, y).unwrap()
    }

    fn walk(from: Position, (x, y): (f32, f32), ticks: u32, obstacles: &Obstacles) -> Position {
        (0..ticks)
            .fold(from, |position, _| step(position, Input::towards(x, y), PLAYER_SPEED, obstacles))
    }

    /// Alle freien Kacheln, die ohne `closed` von `start` aus erreichbar sind.
    fn reachable(layout: Layout, start: Tile, closed: Option<Tile>) -> BTreeSet<Tile> {
        let (mut seen, mut open) = (BTreeSet::from([start]), vec![start]);
        while let Some(tile) = open.pop() {
            for (dx, dy) in [(1, 0), (-1, 0), (0, 1), (0, -1)] {
                if let Some(next) = tile.offset(dx, dy)
                    && !layout.is_wall(next)
                    && Some(next) != closed
                    && seen.insert(next)
                {
                    open.push(next);
                }
            }
        }
        seen
    }

    #[test]
    fn no_single_tile_cuts_an_arena_apart() {
        for layout in Layout::ALL {
            assert!(layout.map().iter().all(|row| row.len() == usize::from(GRID_WIDTH)));
            let free: Vec<_> = Tile::all().filter(|&tile| !layout.is_wall(tile)).collect();
            assert!(free.len() > 400 && free.len() < Tile::COUNT - 20, "{layout:?}");
            assert_eq!(reachable(layout, free[0], None).len(), free.len(), "{layout:?}");
            for &closed in &free {
                let start = if closed == free[0] { free[1] } else { free[0] };
                let rest = reachable(layout, start, Some(closed)).len();
                assert_eq!(rest, free.len() - 1, "{layout:?}: Sackgasse hinter {closed:?}");
            }
        }
    }

    #[test]
    fn gates_and_starts_are_free_and_apart() {
        for layout in Layout::ALL {
            let gates: BTreeSet<_> = layout.gates().iter().map(|&at| tile(at)).collect();
            let starts: BTreeSet<_> = layout.spawns().iter().map(|&at| tile(at)).collect();
            assert_eq!(starts.len(), MAX_PLAYERS);
            assert_eq!(gates.len(), layout.gates().len());
            assert!((6..=8).contains(&gates.len()));
            assert!(gates.iter().chain(&starts).all(|&tile| !layout.is_wall(tile)), "{layout:?}");
            for gate in gates {
                let edge = gate.x() % (GRID_WIDTH - 1) == 0 || gate.y() % (GRID_HEIGHT - 1) == 0;
                assert!(edge, "{layout:?} {gate:?}");
                let near = starts.iter().map(|s| s.center().distance(gate.center()));
                assert!(near.fold(f32::MAX, f32::min) > 3.5, "{layout:?} {gate:?}");
            }
        }
    }

    #[test]
    fn walls_stop_and_corners_are_passed() {
        let hall = Obstacles::new(Layout::SortingHall, []);
        // Von unten gegen die lange Wand in Zeile 5.
        let below = Position { x: 10.5, y: 7.5 };
        let stopped = walk(below, (0.0, -1.0), 120, &hall);
        let wall = Position { y: 6.0 + HALF, ..below };
        assert!(stopped.distance(wall) < 1e-3, "{stopped:?}");
        // Knapp neben der Lücke bei 14 und 15 rutscht die Figur hinein.
        let passed = walk(Position { x: 14.2, y: 7.5 }, (0.0, -1.0), 60, &hall);
        assert!(passed.y < 5.0, "{passed:?}");
        let edge = walk(Position { x: 1.0, y: 9.5 }, (-1.0, 0.0), 60, &hall);
        assert!((edge.x - HALF).abs() < 1e-3);
    }

    #[test]
    fn props_block_only_those_outside() {
        let prop = tile((15, 9));
        let obstacles = Obstacles::new(Layout::Yard, [prop]);
        assert!(obstacles.contains(prop) && !obstacles.contains(tile((16, 9))));
        let stopped = walk(Position { x: 12.5, y: 9.5 }, (1.0, 0.0), 120, &obstacles);
        assert!((stopped.x - (15.0 - HALF)).abs() < 1e-3, "{stopped:?}");
        let left = walk(prop.center(), (1.0, 0.0), 60, &obstacles);
        assert!(left.x > 17.0, "{left:?}");
        let back = walk(left, (-1.0, 0.0), 120, &obstacles);
        assert!((back.x - (16.0 + HALF)).abs() < 1e-3, "{back:?}");
    }

    #[test]
    fn rays_end_at_walls_props_and_the_edge() {
        let obstacles = Obstacles::new(Layout::Yard, [tile((15, 9))]);
        let from = Position { x: 10.5, y: 9.5 };
        assert!((ray(from, 0.0, 30.0, &obstacles) - 4.5).abs() < 0.11);
        assert!((ray(from, std::f32::consts::PI, 30.0, &obstacles) - 10.5).abs() < 0.11);
        assert!((ray(from, 0.0, 2.0, &obstacles) - 2.0).abs() < 1e-3);
        let nowhere = Position { x: f32::NAN, y: f32::INFINITY };
        assert!(ray(nowhere, f32::NAN, f32::NAN, &obstacles).is_finite());
    }

    #[test]
    fn hostile_values_stay_inside_the_field() {
        let obstacles = Obstacles::new(Layout::Furnace, Tile::all());
        let inside = |p: Position| {
            (HALF..=f32::from(GRID_WIDTH) - HALF).contains(&p.x)
                && (HALF..=f32::from(GRID_HEIGHT) - HALF).contains(&p.y)
        };
        let values = [f32::NAN, f32::INFINITY, f32::NEG_INFINITY, f32::MAX, -1.0, 15.5];
        for x in values {
            for y in values {
                let position = Position { x, y };
                assert!(inside(position.clamped()));
                assert!(inside(slide(position, y, x, &obstacles)));
                assert!(inside(step(position, Input::towards(x, y), x, &obstacles)));
                assert!(Tile::containing(position).index() < Tile::COUNT);
            }
        }
        assert!(Tile::try_from(Tile::COUNT as u16).is_err());
        assert_eq!(tile((0, 0)).offset(-1, 0), None);
        assert_eq!(tile((31, 19)).offset(1, 0), None);
    }
}
