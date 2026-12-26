//! Felder des Schachbretts.

use std::fmt;

use serde::{Deserialize, Serialize};

/// Zahl der Linien und der Reihen.
pub const SIZE: u8 = 8;
pub(super) const SQUARES: usize = SIZE as usize * SIZE as usize;

/// Feld des Schachbretts.
///
/// Ein Feld außerhalb des Bretts lässt sich nicht bilden, auch nicht aus dem Netz.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(try_from = "u8", into = "u8")]
pub struct Square(u8);

/// Zahl, die kein Feld des Bretts bezeichnet.
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
#[error("kein Feld des Schachbretts")]
pub struct OffBoard;

impl Square {
    /// Feld aus Linie (0 = a) und Reihe (0 = Grundreihe von Weiß); `None` außerhalb.
    pub fn new(file: u8, rank: u8) -> Option<Self> {
        (file < SIZE && rank < SIZE).then(|| Self(rank * SIZE + file))
    }

    /// Alle Felder, reihenweise von a1 bis h8.
    pub fn all() -> impl Iterator<Item = Self> {
        (0..SIZE * SIZE).map(Self)
    }

    /// Linie, 0 = a bis 7 = h.
    pub fn file(self) -> u8 {
        self.0 % SIZE
    }

    /// Reihe, 0 = Grundreihe von Weiß bis 7 = Grundreihe von Schwarz.
    pub fn rank(self) -> u8 {
        self.0 / SIZE
    }

    /// Ob das Feld dunkel ist; a1 ist dunkel.
    pub fn is_dark(self) -> bool {
        (self.file() + self.rank()).is_multiple_of(2)
    }

    pub(super) fn index(self) -> usize {
        usize::from(self.0)
    }

    /// Feld um einige Linien und Reihen weiter; `None` jenseits des Rands.
    pub(super) fn offset(self, files: i8, ranks: i8) -> Option<Self> {
        Self::new(self.file().checked_add_signed(files)?, self.rank().checked_add_signed(ranks)?)
    }
}

impl TryFrom<u8> for Square {
    type Error = OffBoard;

    fn try_from(index: u8) -> Result<Self, OffBoard> {
        (index < SIZE * SIZE).then_some(Self(index)).ok_or(OffBoard)
    }
}

impl From<Square> for u8 {
    fn from(square: Square) -> Self {
        square.0
    }
}

/// Übliche Schreibweise wie „e4“.
impl fmt::Display for Square {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}{}", char::from(b'a' + self.file()), self.rank() + 1)
    }
}
