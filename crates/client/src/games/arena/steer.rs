//! Mit der Maus laufen: Die Figur sucht sich selbst den Weg um Säulen und Kisten.
//!
//! Geradewegs auf den Zeiger zu bliebe sie an jeder Ecke hängen. Stattdessen läuft sie
//! von Kachel zu Kachel den kürzesten freien Weg und erst auf der letzten genau zum Zeiger.

use lancenter_arena::{Input, Position, State, Tile, TileKind};

use super::layout;

/// Ab diesem Abstand zum Ziel in Kacheln läuft die Figur mit vollem Tempo; davor
/// wird sie langsamer, statt darüber hinauszuschießen.
const BRAKING_DISTANCE: f32 = 0.25;

/// Eingabe, die die Figur von `from` in Richtung `goal` bringt. Ist das Ziel nicht zu
/// erreichen, läuft sie so nah heran, wie es geht. Bomben und Flammen umgeht sie.
pub(super) fn towards(state: &State, from: Position, goal: Position) -> Input {
    let start = Tile::containing(from);
    let open = |tile: Tile| {
        state.tile(tile) == TileKind::Floor
            && !state.flames.contains(tile)
            && state.bombs.iter().all(|bomb| bomb.tile != tile)
    };
    let distance = |tile: Tile| {
        let center = tile.center();
        (center.x - goal.x).hypot(center.y - goal.y)
    };
    // Breitensuche über die freien Kacheln. Zu jeder erreichten merkt sie sich die
    // erste Kachel des Wegs dorthin.
    let mut first = [None; Tile::COUNT];
    let mut queue = [start; Tile::COUNT];
    let (mut head, mut tail) = (0, 1);
    let mut best = (start, distance(start));
    while let Some(&tile) = queue.get(head).filter(|_| head < tail) {
        head += 1;
        for (dx, dy) in [(1, 0), (-1, 0), (0, 1), (0, -1)] {
            let Some(next) = tile.offset(dx, dy).filter(|&next| next != start && open(next)) else {
                continue;
            };
            let lead = first.get(layout::slot(tile)).copied().flatten().unwrap_or(next);
            let Some(step) = first.get_mut(layout::slot(next)).filter(|step| step.is_none()) else {
                continue;
            };
            *step = Some(lead);
            if let Some(place) = queue.get_mut(tail) {
                *place = next;
                tail += 1;
            }
            if distance(next) < best.1 {
                best = (next, distance(next));
            }
        }
    }
    let center = start.center();
    // Unterwegs zur Mitte der nächsten Kachel, dann bleibt keine Ecke im Weg. Auf der
    // richtigen Kachel angekommen, geht es zum Zeiger, soweit er auf ihr liegt.
    let target = first.get(layout::slot(best.0)).copied().flatten().map_or(
        Position {
            x: goal.x.clamp(center.x - 0.5, center.x + 0.5),
            y: goal.y.clamp(center.y - 0.5, center.y + 0.5),
        },
        Tile::center,
    );
    Input::towards((target.x - from.x) / BRAKING_DISTANCE, (target.y - from.y) / BRAKING_DISTANCE)
}

#[cfg(test)]
mod tests {
    use lancenter_arena::{Bomb, PLAYER_SPEED, Phase, PlayerId, TileSet, step};

    use super::*;

    fn tile(x: u8, y: u8) -> Tile {
        Tile::new(x, y).unwrap()
    }

    fn state(blocks: &[(u8, u8)], bombs: &[(u8, u8)]) -> State {
        State {
            round: 1,
            phase: Phase::Free,
            players: Vec::new(),
            blocks: blocks.iter().map(|&(x, y)| tile(x, y)).collect(),
            flames: TileSet::EMPTY,
            bombs: bombs
                .iter()
                .map(|&(x, y)| Bomb { tile: tile(x, y), fuse: 100, range: 2, owner: PlayerId(0) })
                .collect(),
            extras: Vec::new(),
        }
    }

    /// Hält die Maus so viele Schritte lang auf das Ziel.
    fn walk(state: &State, from: Position, goal: Position, ticks: u32) -> Position {
        (0..ticks).fold(from, |position, _| {
            step(position, towards(state, position, goal), PLAYER_SPEED, &state.obstacles())
        })
    }

    fn near(a: Position, b: Position) -> bool {
        (a.x - b.x).hypot(a.y - b.y) < 0.05
    }

    #[test]
    fn the_figure_finds_its_way_around_pillars_and_crates() {
        // Von oben links hinter die Säule (1, 1) und um die Kiste (2, 1) herum.
        let state = state(&[(2, 1)], &[]);
        let goal = Position { x: 2.3, y: 2.6 };
        let arrived = walk(&state, tile(0, 0).center(), goal, 120);
        assert!(near(arrived, goal), "{arrived:?}");
    }

    #[test]
    fn an_unreachable_goal_is_approached_as_far_as_possible() {
        // Eingeschlossen von Kiste und Bombe; das Ziel liegt dahinter.
        let state = state(&[(0, 2)], &[(2, 0)]);
        let arrived = walk(&state, tile(0, 0).center(), tile(4, 0).center(), 120);
        assert_eq!(Tile::containing(arrived), tile(1, 0), "{arrived:?}");
        // Mitten in einer Säule: bis an sie heran und dort ruhig stehen bleiben.
        let pillar = tile(1, 1).center();
        let arrived = walk(&state, tile(0, 0).center(), pillar, 120);
        assert!((arrived.x - pillar.x).hypot(arrived.y - pillar.y) < 0.9, "{arrived:?}");
        assert!(near(walk(&state, arrived, pillar, 1), arrived));
    }

    #[test]
    fn the_figure_walks_off_its_own_bomb() {
        let state = state(&[], &[(0, 0)]);
        let goal = tile(2, 0).center();
        assert!(near(walk(&state, tile(0, 0).center(), goal, 60), goal));
    }
}
