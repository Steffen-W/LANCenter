//! Arenen und Rennstrecken: Größe, Rand und feste Hindernisse.

use serde::{Deserialize, Serialize};

use crate::{
    ARENA_HEIGHT, ARENA_WIDTH, Body, Footing, GRID_HEIGHT, GRID_WIDTH, MAX_PLAYERS, Mound, Ramp,
    Track,
    terrain::{Rise, STEP},
    track,
};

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

/// Schauplatz einer Runde; er wechselt von Runde zu Runde, wenn niemand einen wählt. Auf einer Strecke wird gefahren,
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
    /// Ein Wall in der Mitte und zwei Schanzen.
    Hills,
    /// Schnelle, breite Strecke.
    Dirt,
    /// Acht mit einer Kreuzung.
    Eight,
    /// Strecke mit Gegenverkehr.
    Oncoming,
    /// Kurvige Strecke mit Engstellen.
    Needle,
    /// Acht mit einer Brücke, einer Schanze und einem Wall.
    Flyover,
}

impl Layout {
    pub const ARENAS: [Self; 4] = [Self::Pit, Self::Hills, Self::Pillars, Self::Ring];
    pub const TRACKS: [Self; 5] =
        [Self::Dirt, Self::Flyover, Self::Eight, Self::Oncoming, Self::Needle];

    pub fn name(self) -> &'static str {
        match self {
            Self::Pit => "Kiesgrube",
            Self::Pillars => "Rohbau",
            Self::Ring => "Kreisel",
            Self::Hills => "Schanzenfeld",
            Self::Dirt => "Sandbahn",
            Self::Eight => "Achterbahn",
            Self::Oncoming => "Gegenverkehr",
            Self::Needle => "Nadelöhr",
            Self::Flyover => "Hochbrücke",
        }
    }

    /// Der Schauplatz danach, reihum unter seinesgleichen.
    pub fn following(self) -> Self {
        self.beside(1)
    }

    /// Der Schauplatz davor.
    pub fn preceding(self) -> Self {
        self.beside(self.siblings().len() - 1)
    }

    fn siblings(self) -> &'static [Self] {
        if self.track().is_some() { &Self::TRACKS } else { &Self::ARENAS }
    }

    fn beside(self, steps: usize) -> Self {
        let siblings = self.siblings();
        siblings
            .iter()
            .copied()
            .cycle()
            .skip_while(|&other| other != self)
            .nth(steps)
            .unwrap_or(self)
    }

    /// `None` in den Arenen.
    pub fn track(self) -> Option<&'static Track> {
        match self {
            Self::Pit | Self::Pillars | Self::Ring | Self::Hills => None,
            Self::Dirt => Some(&track::DIRT),
            Self::Eight => Some(&track::EIGHT),
            Self::Oncoming => Some(&track::ONCOMING),
            Self::Needle => Some(&track::NEEDLE),
            Self::Flyover => Some(&track::FLYOVER),
        }
    }

    /// Breite und Höhe in Kacheln, vom Ursprung aus.
    pub fn size(self) -> (f32, f32) {
        let (width, height) = match self {
            Self::Pit | Self::Pillars | Self::Ring | Self::Hills => (ARENA_WIDTH, ARENA_HEIGHT),
            Self::Dirt | Self::Eight | Self::Oncoming | Self::Needle | Self::Flyover => {
                (GRID_WIDTH, GRID_HEIGHT)
            }
        };
        (width.into(), height.into())
    }

    pub fn pillars(self) -> &'static [Pillar] {
        match self {
            Self::Pit | Self::Hills => &[],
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

    pub fn mounds(self) -> &'static [Mound] {
        match self {
            Self::Hills => const { &[Mound::new((13.0, 10.0), (19.0, 10.0), 2.6, 0.9)] },
            // Zwei Bodenwellen quer über die Gegengerade.
            Self::Dirt => {
                const {
                    &[
                        Mound::new((30.6, 20.4), (27.6, 28.0), 1.9, 0.42),
                        Mound::new((26.4, 18.8), (24.0, 26.8), 1.9, 0.42),
                    ]
                }
            }
            Self::Flyover => const { &[Mound::new((2.6, 15.0), (7.6, 15.0), 2.1, 0.55)] },
            _ => &[],
        }
    }

    pub fn ramps(self) -> &'static [Ramp] {
        match self {
            Self::Hills => {
                const {
                    &[
                        Ramp::new((11.0, 5.0), (1.0, 0.0), [3.0, 2.6, 0.75]),
                        Ramp::new((21.0, 15.0), (-1.0, 0.0), [3.0, 2.6, 0.75]),
                    ]
                }
            }
            Self::Flyover => const { &[Ramp::new((6.2, 23.0), (0.0, -1.0), [3.0, 2.4, 0.7])] },
            _ => &[],
        }
    }

    /// Der Boden unter einer Stelle, von der Höhe `from` aus gesehen: das Höchste, was nicht
    /// mehr als eine Stufe darüber liegt. Wer unter einer Brücke steht, bekommt den Boden
    /// darunter, wer auf ihr fährt, die Fahrbahn.
    pub fn floor(self, at: Position, from: f32) -> Footing {
        let ground = self.earth(at);
        let rises = self.track().map_or(&[][..], Track::rises);
        self.ramps()
            .iter()
            .filter_map(|ramp| ramp.footing(at))
            .chain(Rise::footing(rises, at))
            .filter(|footing| footing.height <= from + STEP)
            .fold(ground, |best, footing| if footing.height > best.height { footing } else { best })
    }

    /// Der Boden ohne alles Gebaute: eben oder ein Erdwall.
    pub fn earth(self, at: Position) -> Footing {
        self.mounds().iter().map(|mound| mound.footing(at)).fold(
            Footing::default(),
            |sum, mound| Footing {
                height: sum.height + mound.height,
                slope: (sum.slope.0 + mound.slope.0, sum.slope.1 + mound.slope.1),
            },
        )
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
