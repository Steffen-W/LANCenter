//! Arenen: Rand und feste Hindernisse.

use serde::{Deserialize, Serialize};

use crate::{GRID_HEIGHT, GRID_WIDTH, MAX_PLAYERS};

/// Stelle in der Arena in Kacheln.
pub type Position = lancenter_realtime::Position<GRID_WIDTH, GRID_HEIGHT>;

/// So weit sind die Ecken der Arena abgeschrägt, gemessen entlang jeder Seite. In rechten
/// Winkeln führe man sich fest.
pub const CHAMFER: f32 = 3.5;

/// Runder Pfeiler, den nichts bewegt.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Pillar {
    pub position: Position,
    pub radius: f32,
}

const fn pillar(x: f32, y: f32, radius: f32) -> Pillar {
    Pillar { position: Position { x, y }, radius }
}

/// Die Arenen wechseln von Runde zu Runde.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum Layout {
    /// Offene Fläche ohne feste Hindernisse.
    #[default]
    Pit,
    /// Vier Pfeiler um die Mitte.
    Pillars,
    /// Ring um einen dicken Sockel in der Mitte.
    Ring,
}

impl Layout {
    pub const ALL: [Self; 3] = [Self::Pit, Self::Pillars, Self::Ring];

    pub fn name(self) -> &'static str {
        match self {
            Self::Pit => "Kiesgrube",
            Self::Pillars => "Rohbau",
            Self::Ring => "Kreisel",
        }
    }

    pub fn pillars(self) -> &'static [Pillar] {
        match self {
            Self::Pit => &[],
            Self::Pillars => {
                const {
                    &[
                        pillar(10.0, 6.5, 0.7),
                        pillar(22.0, 6.5, 0.7),
                        pillar(10.0, 13.5, 0.7),
                        pillar(22.0, 13.5, 0.7),
                    ]
                }
            }
            Self::Ring => const { &[pillar(16.0, 10.0, 2.6)] },
        }
    }

    /// Startplatz und Richtung nach Platznummer: am Rand verteilt, Blick zur Mitte.
    pub(crate) fn start(seat: usize) -> (Position, f32) {
        const STARTS: [(f32, f32); MAX_PLAYERS] = [
            (3.0, 10.0),
            (29.0, 10.0),
            (16.0, 2.5),
            (16.0, 17.5),
            (5.5, 4.5),
            (26.5, 15.5),
            (26.5, 4.5),
            (5.5, 15.5),
        ];
        let (x, y) = STARTS.get(seat).copied().unwrap_or((16.0, 10.0));
        let (dx, dy) = (f32::from(GRID_WIDTH) / 2.0 - x, f32::from(GRID_HEIGHT) / 2.0 - y);
        (Position { x, y }, dy.atan2(dx))
    }
}
