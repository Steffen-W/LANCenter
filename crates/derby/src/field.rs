//! Arenen und Rennstrecken: Größe, Rand und feste Hindernisse.

use serde::{Deserialize, Serialize};

use crate::{ARENA_HEIGHT, ARENA_WIDTH, Body, GRID_HEIGHT, GRID_WIDTH, MAX_PLAYERS, Track, track};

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

/// Schauplatz einer Runde; er wechselt von Runde zu Runde. Auf einer Strecke wird gefahren,
/// in einer Arena gerammt.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum Layout {
    /// Offene Fläche ohne feste Hindernisse.
    #[default]
    Pit,
    /// Vier Pfeiler um die Mitte.
    Pillars,
    /// Ring um einen dicken Sockel in der Mitte.
    Ring,
    /// Schnelle, breite Strecke.
    Dirt,
    /// Acht mit einer Kreuzung.
    Eight,
    /// Strecke mit Gegenverkehr.
    Oncoming,
    /// Kurvige Strecke mit Engstellen.
    Needle,
}

impl Layout {
    pub const ARENAS: [Self; 3] = [Self::Pit, Self::Pillars, Self::Ring];
    pub const TRACKS: [Self; 4] = [Self::Dirt, Self::Eight, Self::Oncoming, Self::Needle];

    pub fn name(self) -> &'static str {
        match self {
            Self::Pit => "Kiesgrube",
            Self::Pillars => "Rohbau",
            Self::Ring => "Kreisel",
            Self::Dirt => "Sandbahn",
            Self::Eight => "Achterbahn",
            Self::Oncoming => "Gegenverkehr",
            Self::Needle => "Nadelöhr",
        }
    }

    /// `None` in den Arenen.
    pub fn track(self) -> Option<&'static Track> {
        match self {
            Self::Pit | Self::Pillars | Self::Ring => None,
            Self::Dirt => Some(&track::DIRT),
            Self::Eight => Some(&track::EIGHT),
            Self::Oncoming => Some(&track::ONCOMING),
            Self::Needle => Some(&track::NEEDLE),
        }
    }

    /// Breite und Höhe in Kacheln, vom Ursprung aus.
    pub fn size(self) -> (f32, f32) {
        let (width, height) = match self {
            Self::Pit | Self::Pillars | Self::Ring => (ARENA_WIDTH, ARENA_HEIGHT),
            Self::Dirt | Self::Eight | Self::Oncoming | Self::Needle => (GRID_WIDTH, GRID_HEIGHT),
        };
        (width.into(), height.into())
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
            _ => self.track().map_or(&[], Track::pillars),
        }
    }

    /// Das Auto auf einem Startplatz: in Arenen am Rand verteilt mit Blick zur Mitte, auf
    /// Strecken hinter der Linie.
    pub(crate) fn start(self, slot: usize) -> Body {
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
        if let Some(track) = self.track() {
            return track.start(slot);
        }
        let (x, y) = STARTS.get(slot).copied().unwrap_or((16.0, 10.0));
        let (dx, dy) = (f32::from(ARENA_WIDTH) / 2.0 - x, f32::from(ARENA_HEIGHT) / 2.0 - y);
        Body::resting(Position { x, y }, dy.atan2(dx))
    }
}
