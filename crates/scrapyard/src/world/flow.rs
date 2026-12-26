//! Der Weg zum nächsten Spieler, für alle Maschinen gemeinsam berechnet.

use std::{cmp::Reverse, collections::BinaryHeap};

use crate::{Obstacles, Tile};

/// Kosten je Schritt; schräg ist die Wurzel aus zwei länger.
const STRAIGHT: u16 = 10;
const DIAGONAL: u16 = 14;
/// Aufschlag für Hingestelltes: Ein Umweg von acht Kacheln ist besser, eine
/// geschlossene Mauer hält aber niemanden für immer auf.
const PROP: u16 = 80;

const NEIGHBOURS: [(i8, i8); 8] =
    [(1, 0), (-1, 0), (0, 1), (0, -1), (1, 1), (-1, 1), (1, -1), (-1, -1)];

/// Entfernung jeder Kachel zum nächsten Spieler.
#[derive(Debug, Default)]
pub(super) struct Flow {
    costs: Vec<u16>,
    /// Wofür die Entfernungen gelten.
    sources: Vec<Tile>,
    obstacles: Obstacles,
}

impl Flow {
    /// Rechnet nur neu, wenn sich etwas geändert hat.
    pub(super) fn update(&mut self, sources: Vec<Tile>, obstacles: &Obstacles) {
        if self.costs.is_empty() || self.sources != sources || self.obstacles != *obstacles {
            (self.sources, self.obstacles) = (sources, *obstacles);
            self.rebuild();
        }
    }

    fn rebuild(&mut self) {
        self.costs.clear();
        self.costs.resize(Tile::COUNT, u16::MAX);
        let mut open = BinaryHeap::new();
        for &tile in &self.sources {
            if let Some(cost) = self.costs.get_mut(tile.index()) {
                *cost = 0;
            }
            open.push(Reverse((0, tile)));
        }
        while let Some(Reverse((cost, tile))) = open.pop() {
            if cost > self.cost(tile) {
                continue;
            }
            // Rückwärts gerechnet: Wer hier ankommt, musste `tile` betreten.
            let toll = self.toll(tile);
            for (next, length) in neighbours(tile, &self.obstacles) {
                let total = cost.saturating_add(length + toll);
                if let Some(known) = self.costs.get_mut(next.index())
                    && total < *known
                {
                    *known = total;
                    open.push(Reverse((total, next)));
                }
            }
        }
    }

    fn cost(&self, tile: Tile) -> u16 {
        self.costs.get(tile.index()).copied().unwrap_or(u16::MAX)
    }

    fn toll(&self, tile: Tile) -> u16 {
        if self.obstacles.contains(tile) { PROP } else { 0 }
    }

    /// Nächste Kachel auf dem Weg; `None` am Ziel und ohne erreichbaren Spieler.
    pub(super) fn next(&self, tile: Tile) -> Option<Tile> {
        neighbours(tile, &self.obstacles)
            .map(|(next, length)| (self.cost(next).saturating_add(length + self.toll(next)), next))
            .filter(|&(_, next)| self.cost(next) < self.cost(tile))
            .min()
            .map(|(_, next)| next)
    }
}

/// Betretbare Nachbarn. Schräg geht es nur, wenn beide Kacheln daneben frei sind.
fn neighbours(tile: Tile, obstacles: &Obstacles) -> impl Iterator<Item = (Tile, u16)> {
    NEIGHBOURS.into_iter().filter_map(move |(dx, dy)| {
        let next = tile.offset(dx, dy).filter(|&next| !obstacles.is_wall(next))?;
        if dx == 0 || dy == 0 {
            return Some((next, STRAIGHT));
        }
        let free = |dx, dy| tile.offset(dx, dy).is_some_and(|side| !obstacles.contains(side));
        (free(dx, 0) && free(0, dy) && !obstacles.contains(next) && !obstacles.contains(tile))
            .then_some((next, DIAGONAL))
    })
}
