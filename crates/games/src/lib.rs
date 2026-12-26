//! Brettspiele von `LANCenter`, bewusst ohne Netzwerk und Grafik.
//!
//! [`Board`] ist die gemeinsame Schnittstelle: Das Netzwerk kennt nur sie und muss
//! für ein neues Spiel nicht angefasst werden. Ein neues Spiel braucht
//!
//! 1. ein Modul mit seinen Regeln,
//! 2. je einen Eintrag in [`BoardKind`], [`Board`] und [`Move`],
//! 3. eine Darstellung im Client.

pub mod chess;
mod connect_four;

use serde::{Deserialize, Serialize};

pub use connect_four::{COLUMNS, ConnectFour, ROWS};

/// Eine der beiden Parteien eines Brettspiels.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum Side {
    One,
    Two,
}

impl Side {
    pub fn other(self) -> Self {
        match self {
            Self::One => Self::Two,
            Self::Two => Self::One,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Status {
    Turn(Side),
    Won(Side),
    Draw,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
pub enum IllegalMove {
    #[error("nicht am Zug")]
    NotYourTurn,
    #[error("das Spiel ist beendet")]
    GameOver,
    #[error("dieser Zug ist nicht erlaubt")]
    NotAllowed,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum BoardKind {
    ConnectFour,
}

/// Zug in einem beliebigen Brettspiel.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum Move {
    ConnectFour { column: u8 },
}

/// Vollständiger Stand eines beliebigen Brettspiels.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum Board {
    ConnectFour(ConnectFour),
}

impl Board {
    pub fn new(kind: BoardKind, first: Side) -> Self {
        match kind {
            BoardKind::ConnectFour => Self::ConnectFour(ConnectFour::new(first)),
        }
    }

    pub fn kind(&self) -> BoardKind {
        match self {
            Self::ConnectFour(_) => BoardKind::ConnectFour,
        }
    }

    /// Wer diese Partie begonnen hat.
    pub fn first(&self) -> Side {
        match self {
            Self::ConnectFour(game) => game.first(),
        }
    }

    pub fn status(&self) -> Status {
        match self {
            Self::ConnectFour(game) => game.status(),
        }
    }

    pub fn is_over(&self) -> bool {
        !matches!(self.status(), Status::Turn(_))
    }

    /// Anzahl der bisherigen Züge. Daran erkennt der Empfänger verspätete Züge.
    pub fn turn(&self) -> u16 {
        match self {
            Self::ConnectFour(game) => game.turn(),
        }
    }

    /// Führt einen Zug aus. Bei einem Fehler bleibt der Stand unverändert.
    pub fn play(&mut self, side: Side, action: Move) -> Result<(), IllegalMove> {
        match self.status() {
            Status::Turn(turn) if turn == side => {}
            Status::Turn(_) => return Err(IllegalMove::NotYourTurn),
            Status::Won(_) | Status::Draw => return Err(IllegalMove::GameOver),
        }
        match (self, action) {
            (Self::ConnectFour(game), Move::ConnectFour { column }) => game.drop_disc(column),
        }
    }
}
