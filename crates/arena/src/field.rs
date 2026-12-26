//! Spielfeld der Arena: Kacheln, Hindernisse und die Bewegung dazwischen.

use lancenter_realtime::{slide, touches};
use serde::{Deserialize, Serialize};

use crate::{GRID_HEIGHT, GRID_WIDTH, Input, TICK_SECONDS};

/// Kachel des Spielfelds. Jeder Wert liegt im Feld, auch nach dem Empfang aus dem Netz.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(try_from = "u8")]
pub struct Tile(u8);

impl TryFrom<u8> for Tile {
    type Error = &'static str;

    fn try_from(index: u8) -> Result<Self, Self::Error> {
        if usize::from(index) < Self::COUNT {
            Ok(Self(index))
        } else {
            Err("tile outside the field")
        }
    }
}

impl Tile {
    /// Zahl der Kacheln des Felds.
    pub const COUNT: usize = GRID_WIDTH as usize * GRID_HEIGHT as usize;

    /// `None` außerhalb des Felds.
    pub fn new(x: u8, y: u8) -> Option<Self> {
        (x < GRID_WIDTH && y < GRID_HEIGHT).then(|| Self(y * GRID_WIDTH + x))
    }

    fn at(x: i32, y: i32) -> Option<Self> {
        Self::new(u8::try_from(x).ok()?, u8::try_from(y).ok()?)
    }

    /// Kachel unter dem Mittelpunkt einer Figur.
    pub fn containing(position: Position) -> Self {
        let position = position.clamped();
        // Nach `clamped` liegen beide Werte im Feld; `min` sichert das nur ab.
        let x = (position.x as u8).min(GRID_WIDTH - 1);
        let y = (position.y as u8).min(GRID_HEIGHT - 1);
        Self(y * GRID_WIDTH + x)
    }

    /// Alle Kacheln, zeilenweise von oben links.
    pub fn all() -> impl Iterator<Item = Self> {
        (0..Self::COUNT as u8).map(Self)
    }

    pub fn x(self) -> u8 {
        self.0 % GRID_WIDTH
    }

    pub fn y(self) -> u8 {
        self.0 / GRID_WIDTH
    }

    /// Laufende Nummer, zeilenweise von oben links; kleiner als [`Self::COUNT`].
    pub(crate) fn index(self) -> usize {
        usize::from(self.0)
    }

    /// Mittelpunkt der Kachel.
    pub fn center(self) -> Position {
        Position { x: f32::from(self.x()) + 0.5, y: f32::from(self.y()) + 0.5 }
    }

    /// Nachbar in der angegebenen Entfernung; `None` außerhalb des Felds.
    pub fn offset(self, dx: i8, dy: i8) -> Option<Self> {
        Self::at(i32::from(self.x()) + i32::from(dx), i32::from(self.y()) + i32::from(dy))
    }

    /// Ob hier eine der unzerstörbaren Säulen steht. Sie stehen in jedem Feld gleich.
    pub fn is_pillar(self) -> bool {
        self.x() % 2 == 1 && self.y() % 2 == 1
    }
}

/// Was auf einer Kachel steht.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TileKind {
    Floor,
    /// Unzerstörbar.
    Pillar,
    /// Lässt sich wegsprengen.
    Block,
}

/// Menge von Kacheln, ein Bit je Kachel.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct TileSet([u8; Self::BYTES]);

impl TileSet {
    const BYTES: usize = Tile::COUNT.div_ceil(8);
    pub const EMPTY: Self = Self([0; Self::BYTES]);

    pub fn contains(&self, tile: Tile) -> bool {
        self.0.get(usize::from(tile.0 / 8)).is_some_and(|byte| byte & Self::bit(tile) != 0)
    }

    pub fn insert(&mut self, tile: Tile) {
        if let Some(byte) = self.0.get_mut(usize::from(tile.0 / 8)) {
            *byte |= Self::bit(tile);
        }
    }

    pub fn remove(&mut self, tile: Tile) {
        if let Some(byte) = self.0.get_mut(usize::from(tile.0 / 8)) {
            *byte &= !Self::bit(tile);
        }
    }

    pub fn is_empty(&self) -> bool {
        self.iter().next().is_none()
    }

    pub fn len(&self) -> usize {
        self.iter().count()
    }

    /// Ob beide Mengen eine Kachel gemeinsam haben.
    pub fn intersects(&self, other: &Self) -> bool {
        self.0.iter().zip(other.0).any(|(own, other)| own & other != 0)
    }

    /// Enthaltene Kacheln, zeilenweise von oben links. Überzählige Bits aus dem Netz
    /// bleiben ohne Wirkung.
    pub fn iter(&self) -> impl Iterator<Item = Tile> + '_ {
        Tile::all().filter(|&tile| self.contains(tile))
    }

    fn bit(tile: Tile) -> u8 {
        1 << (tile.0 % 8)
    }
}

impl FromIterator<Tile> for TileSet {
    fn from_iter<I: IntoIterator<Item = Tile>>(tiles: I) -> Self {
        let mut set = Self::EMPTY;
        tiles.into_iter().for_each(|tile| set.insert(tile));
        set
    }
}

/// Mittelpunkt einer Figur in Kacheln.
pub type Position = lancenter_realtime::Position<GRID_WIDTH, GRID_HEIGHT>;

/// Alles, was einer Figur im Weg stehen kann. Säulen und der Feldrand kommen von
/// selbst dazu.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Obstacles {
    pub blocks: TileSet,
    /// Eine Bombe hält nur Figuren auf, die sie nicht schon berühren. So kommt jeder
    /// von seiner eigenen Bombe herunter, aber nicht wieder zurück. Die Regel braucht
    /// kein Gedächtnis, deshalb rechnen Vorhersage und ausrichtender Rechner gleich.
    pub bombs: TileSet,
}

impl Obstacles {
    /// Ob die Kachel für eine Figur an der Stelle `body` gesperrt ist.
    fn blocks(&self, x: i32, y: i32, body: Position) -> bool {
        let Some(tile) = Tile::at(x, y) else { return true };
        tile.is_pillar()
            || self.blocks.contains(tile)
            || (self.bombs.contains(tile) && !touches(body, tile.center()))
    }
}

/// Bewegt eine Figur um einen Simulationsschritt; `speed` in Kacheln pro Sekunde.
pub fn step(position: Position, input: Input, speed: f32, obstacles: &Obstacles) -> Position {
    let (dx, dy) = input.direction();
    let distance = speed * TICK_SECONDS;
    slide(position, (dx * distance, dy * distance), |x, y, body| obstacles.blocks(x, y, body))
}

/// Kacheln, die eine Explosion mit dieser Reichweite erfasst: die eigene und in jede
/// Richtung bis zur Säule, zum Rand oder bis einschließlich des ersten Blocks.
pub fn blast(origin: Tile, range: u8, blocks: &TileSet) -> TileSet {
    let mut reached = TileSet::from_iter([origin]);
    for (dx, dy) in [(1, 0), (-1, 0), (0, 1), (0, -1)] {
        let mut tile = origin;
        for _ in 0..range {
            let Some(next) = tile.offset(dx, dy).filter(|next| !next.is_pillar()) else { break };
            reached.insert(next);
            if blocks.contains(next) {
                break;
            }
            tile = next;
        }
    }
    reached
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{PLAYER_SIZE, PLAYER_SPEED, TICK_RATE};

    const HALF: f32 = PLAYER_SIZE / 2.0;
    const RIGHT: (f32, f32) = (1.0, 0.0);
    const LEFT: (f32, f32) = (-1.0, 0.0);
    const DOWN: (f32, f32) = (0.0, 1.0);

    fn tile(x: u8, y: u8) -> Tile {
        Tile::new(x, y).unwrap()
    }

    fn tiles<const N: usize>(tiles: [(u8, u8); N]) -> TileSet {
        tiles.into_iter().map(|(x, y)| tile(x, y)).collect()
    }

    /// Hält die Richtung so viele Schritte lang.
    fn walk(from: Position, (x, y): (f32, f32), ticks: u32, obstacles: &Obstacles) -> Position {
        (0..ticks)
            .fold(from, |position, _| step(position, Input::towards(x, y), PLAYER_SPEED, obstacles))
    }

    fn close(a: Position, b: Position) -> bool {
        (a.x - b.x).abs() < 1e-3 && (a.y - b.y).abs() < 1e-3
    }

    #[test]
    fn tiles_know_their_place() {
        assert_eq!(Tile::all().count(), Tile::COUNT);
        let corner = tile(GRID_WIDTH - 1, GRID_HEIGHT - 1);
        assert_eq!((corner.x(), corner.y()), (GRID_WIDTH - 1, GRID_HEIGHT - 1));
        assert_eq!(Tile::new(GRID_WIDTH, 0), None);
        assert_eq!(corner.offset(1, 0), None);
        assert_eq!(tile(0, 0).offset(-1, 0), None);
        assert_eq!(tile(3, 4).offset(-1, 2), Some(tile(2, 6)));
        assert_eq!(Tile::containing(tile(3, 4).center()), tile(3, 4));
        assert!(tile(1, 1).is_pillar() && !tile(1, 2).is_pillar() && !tile(0, 0).is_pillar());
    }

    #[test]
    fn tiles_outside_the_field_are_rejected() {
        assert_eq!(Tile::try_from(Tile::COUNT as u8 - 1).map(Tile::y), Ok(GRID_HEIGHT - 1));
        assert!(Tile::try_from(Tile::COUNT as u8).is_err());
    }

    #[test]
    fn tile_sets_remember_their_tiles() {
        let mut set = tiles([(0, 0), (14, 10), (7, 3)]);
        assert_eq!(set.len(), 3);
        assert!(set.contains(tile(7, 3)) && !set.contains(tile(3, 7)));
        set.remove(tile(7, 3));
        assert_eq!(set.iter().collect::<Vec<_>>(), [tile(0, 0), tile(14, 10)]);
        assert_eq!(TileSet::EMPTY.len(), 0);
        // Bits jenseits des Felds, wie sie nur aus dem Netz kommen können.
        assert_eq!(TileSet([u8::MAX; TileSet::BYTES]).len(), Tile::COUNT);
    }

    #[test]
    fn figures_stop_at_blocks_pillars_and_the_border() {
        let obstacles = Obstacles { blocks: tiles([(3, 0)]), ..Obstacles::default() };
        let start = tile(0, 0).center();
        let stopped = walk(start, RIGHT, 200, &obstacles);
        assert!(close(stopped, Position { x: 3.0 - HALF, y: 0.5 }), "{stopped:?}");
        let corner = walk(start, (-1.0, -1.0), 200, &obstacles);
        assert!(close(corner, Position { x: HALF, y: HALF }), "{corner:?}");
        // Mittig vor einer Säule geht es nicht weiter.
        let lane = tile(0, 1).center();
        let stopped = walk(lane, RIGHT, 200, &obstacles);
        assert!(close(stopped, Position { x: 1.0 - HALF, y: 1.5 }), "{stopped:?}");
    }

    #[test]
    fn full_speed_is_the_same_in_every_direction() {
        let start = tile(4, 4).center();
        let after = walk(start, RIGHT, 6, &Obstacles::default());
        assert!((after.x - start.x - 6.0 * PLAYER_SPEED / TICK_RATE as f32).abs() < 1e-4);
        let diagonal = walk(start, (1.0, 1.0), 3, &Obstacles::default());
        let moved = (diagonal.x - start.x).hypot(diagonal.y - start.y);
        assert!((moved - 3.0 * PLAYER_SPEED / TICK_RATE as f32).abs() < 1e-3, "{moved}");
    }

    #[test]
    fn figures_slip_around_corners_into_corridors() {
        // Etwas zu tief vor der Säule (3, 1): nach oben ausweichen und weiterlaufen.
        let low = Position { x: 2.5, y: 0.9 };
        let through = walk(low, RIGHT, 40, &Obstacles::default());
        assert!(through.x > 4.0 && (through.y - (1.0 - HALF)).abs() < 1e-3, "{through:?}");
        // Dasselbe von der anderen Seite der Säule und in der anderen Achse.
        let high = Position { x: 2.5, y: 2.1 };
        let through = walk(high, RIGHT, 40, &Obstacles::default());
        assert!(through.x > 4.0 && (through.y - (2.0 + HALF)).abs() < 1e-3, "{through:?}");
        let beside = Position { x: 2.1, y: 2.5 };
        let through = walk(beside, DOWN, 40, &Obstacles::default());
        assert!(through.y > 4.0 && (through.x - (2.0 + HALF)).abs() < 1e-3, "{through:?}");
        // Unterwegs wird die Figur nie schneller als sonst.
        let mut position = low;
        for _ in 0..40 {
            let next = walk(position, RIGHT, 1, &Obstacles::default());
            let moved = (next.x - position.x).abs() + (next.y - position.y).abs();
            assert!(moved <= PLAYER_SPEED / TICK_RATE as f32 + 1e-4, "{moved}");
            position = next;
        }
    }

    #[test]
    fn corner_assist_never_fights_the_player() {
        // Schräg gegen die Ecke gedrückt: kein Ausweichen entgegen der Eingabe.
        let low = Position { x: 2.5, y: 0.9 };
        let pressed = walk(low, (1.0, 1.0), 20, &Obstacles::default());
        assert!((pressed.x - (3.0 - HALF)).abs() < 1e-3 && pressed.y > 1.5, "{pressed:?}");
        // Zwischen zwei Blöcken gibt es nichts, wohin die Figur ausweichen könnte.
        let obstacles = Obstacles { blocks: tiles([(3, 0), (3, 1)]), ..Obstacles::default() };
        let stuck = walk(Position { x: 2.5, y: 0.9 }, RIGHT, 40, &obstacles);
        assert!(close(stuck, Position { x: 3.0 - HALF, y: 0.9 }), "{stuck:?}");
    }

    #[test]
    fn bombs_let_figures_leave_but_not_return() {
        let obstacles = Obstacles { bombs: tiles([(0, 0), (4, 0)]), ..Obstacles::default() };
        // Von der eigenen Bombe herunter und bis vor die fremde.
        let away = walk(tile(0, 0).center(), RIGHT, 200, &obstacles);
        assert!(close(away, Position { x: 4.0 - HALF, y: 0.5 }), "{away:?}");
        let back = walk(away, LEFT, 200, &obstacles);
        assert!(close(back, Position { x: 1.0 + HALF, y: 0.5 }), "{back:?}");
    }

    #[test]
    fn invalid_values_are_harmless() {
        let nowhere = Position { x: f32::NAN, y: f32::INFINITY };
        assert_eq!(nowhere.clamped(), Position { x: 0.5, y: f32::from(GRID_HEIGHT) - HALF });
        let obstacles = Obstacles::default();
        for speed in [f32::NAN, f32::INFINITY, -5.0, 1e9] {
            let moved = step(nowhere, Input::towards(1.0, -1.0), speed, &obstacles);
            assert_eq!(moved, moved.clamped(), "{speed}");
            assert!((moved.x - 0.5).abs() < 0.5 && moved.x.is_finite(), "{speed}");
        }
        // Mitten in einer Säule: stehen bleiben oder herauskommen, aber kein Absturz.
        let inside = walk(tile(1, 1).center(), RIGHT, 100, &obstacles);
        assert_eq!(inside, inside.clamped());
        assert_eq!(Tile::containing(nowhere), tile(0, GRID_HEIGHT - 1));
    }

    #[test]
    fn explosions_stop_at_pillars_and_take_one_block() {
        let blocks = tiles([(4, 2), (5, 2), (2, 5)]);
        // Reichweite 3: links endet das Feld, rechts und unten steht ein Block.
        let reached = blast(tile(2, 2), 3, &blocks);
        let expected =
            tiles([(2, 2), (0, 2), (1, 2), (3, 2), (4, 2), (2, 0), (2, 1), (2, 3), (2, 4), (2, 5)]);
        assert_eq!(reached, expected);
        // Zwischen zwei Säulen bleibt nur die Senkrechte.
        assert_eq!(blast(tile(2, 1), 1, &blocks), tiles([(2, 0), (2, 1), (2, 2)]));
        assert_eq!(blast(tile(0, 0), u8::MAX, &TileSet::EMPTY).len(), 25);
    }
}
