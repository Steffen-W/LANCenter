//! Plätze am Tisch und Felder des Bretts.

use serde::{Deserialize, Serialize};

/// Felder des Rundwegs, den alle Plätze teilen.
pub const RING: u8 = 40;
/// Figuren je Platz.
pub const TOKENS: usize = 4;
/// Felder der Zielreihe je Platz.
pub const HOME: u8 = 4;

/// Weg einer Figur in Schritten: 0 ist der Hof, 1 das eigene Startfeld, 40 das
/// letzte Feld des Rundwegs, 41 bis 44 die Zielreihe.
pub(super) const YARD: u8 = 0;
pub(super) const START: u8 = 1;
pub(super) const LAP: u8 = RING;
pub(super) const GOAL: u8 = RING + HOME;

/// Einer der vier Plätze am Brett, im Uhrzeigersinn gezählt. Welche Farbe ein Platz
/// trägt, entscheidet die Darstellung.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum Seat {
    One,
    Two,
    Three,
    Four,
}

impl Seat {
    pub const ALL: [Self; 4] = [Self::One, Self::Two, Self::Three, Self::Four];

    /// Übliche Sitzordnung für 2 bis 4 Spieler; zu zweit sitzt man sich gegenüber.
    pub fn table(players: usize) -> Option<&'static [Self]> {
        match players {
            2 => Some(&[Self::One, Self::Three]),
            3 => Some(&[Self::One, Self::Two, Self::Three]),
            4 => Some(&Self::ALL),
            _ => None,
        }
    }

    /// Nummer des Platzes, 0 bis 3.
    pub fn index(self) -> usize {
        match self {
            Self::One => 0,
            Self::Two => 1,
            Self::Three => 2,
            Self::Four => 3,
        }
    }

    /// Platz zu einer Nummer von 0 bis 3.
    pub fn from_index(index: usize) -> Option<Self> {
        Self::ALL.get(index).copied()
    }

    /// Der nächste Platz in Zugrichtung, ob besetzt oder nicht.
    pub fn next(self) -> Self {
        match self {
            Self::One => Self::Two,
            Self::Two => Self::Three,
            Self::Three => Self::Four,
            Self::Four => Self::One,
        }
    }

    pub fn opposite(self) -> Self {
        self.next().next()
    }

    /// Feld des Rundwegs, auf dem die Figuren dieses Platzes den Hof verlassen.
    pub fn start_field(self) -> u8 {
        self.index() as u8 * (RING / 4)
    }

    /// Letztes Feld des Rundwegs vor der eigenen Zielreihe, also das Feld vor dem
    /// eigenen Startfeld.
    pub fn home_entry(self) -> u8 {
        (self.start_field() + RING - 1) % RING
    }

    /// Ort nach so vielen Schritten auf dem Weg dieses Platzes.
    pub(super) fn place(self, progress: u8) -> Place {
        match progress {
            YARD => Place::Yard,
            START..=LAP => Place::Ring((self.start_field() + progress - START) % RING),
            _ => Place::Home((progress - LAP - 1).min(HOME - 1)),
        }
    }

    /// Schritte bis zu einem Ort; Umkehrung von [`Seat::place`].
    pub(super) fn progress(self, place: Place) -> u8 {
        match place {
            Place::Yard => YARD,
            Place::Ring(field) => (field % RING + RING - self.start_field()) % RING + START,
            Place::Home(index) => LAP + 1 + index.min(HOME - 1),
        }
    }
}

/// Wo eine Figur steht.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Place {
    /// Im Hof, noch nicht im Spiel. Die Figur mit der Nummer `n` hat dort den Platz `n`.
    Yard,
    /// Feld des Rundwegs, 0 bis 39 in Zugrichtung; 0 ist das Startfeld von
    /// [`Seat::One`]. Die Zählung gilt für alle Plätze gemeinsam.
    Ring(u8),
    /// Feld der eigenen Zielreihe, 0 bis 3 vom Rundweg nach innen. Wer hier steht,
    /// ist im Ziel und kann nicht mehr geschlagen werden.
    Home(u8),
}
