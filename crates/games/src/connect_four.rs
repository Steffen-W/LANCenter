//! Regeln von „Vier gewinnt“.

use serde::{Deserialize, Serialize};

use crate::{IllegalMove, Side, Status};

pub const COLUMNS: u8 = 7;
pub const ROWS: u8 = 6;
const CELLS: usize = COLUMNS as usize * ROWS as usize;

/// Feld als Spalte und Reihe, gezählt von links und von unten.
type Cell = (u8, u8);

/// „Vier gewinnt“: Wer zuerst vier Steine in einer Linie hat, gewinnt.
///
/// Übertragen wird nur die Zugfolge. Beim Einlesen wird sie nachgespielt, ein
/// unmöglicher Stand kann aus dem Netz also gar nicht erst entstehen.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(try_from = "Record", into = "Record")]
pub struct ConnectFour {
    record: Record,
    discs: [Option<Side>; CELLS],
    winning: Option<[Cell; 4]>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
struct Record {
    first: Side,
    columns: Vec<u8>,
}

impl TryFrom<Record> for ConnectFour {
    type Error = IllegalMove;

    fn try_from(record: Record) -> Result<Self, IllegalMove> {
        let mut game = Self::new(record.first);
        for column in record.columns {
            game.drop_disc(column)?;
        }
        Ok(game)
    }
}

impl From<ConnectFour> for Record {
    fn from(game: ConnectFour) -> Self {
        game.record
    }
}

impl ConnectFour {
    pub(crate) fn new(first: Side) -> Self {
        Self { record: Record { first, columns: Vec::new() }, discs: [None; CELLS], winning: None }
    }

    pub(crate) fn first(&self) -> Side {
        self.record.first
    }

    pub(crate) fn turn(&self) -> u16 {
        self.record.columns.len() as u16
    }

    pub fn status(&self) -> Status {
        // Gewonnen hat immer, wer zuletzt gezogen hat.
        if self.winning.is_some() {
            Status::Won(self.side_to_move().other())
        } else if self.record.columns.len() == CELLS {
            Status::Draw
        } else {
            Status::Turn(self.side_to_move())
        }
    }

    /// Stein auf einem Feld; `None` auch außerhalb des Bretts.
    pub fn disc(&self, column: u8, row: u8) -> Option<Side> {
        self.discs.get(index(column, row)?).copied().flatten()
    }

    /// Reihe, in der ein Stein landen würde; `None`, wenn die Spalte voll ist.
    pub fn landing_row(&self, column: u8) -> Option<u8> {
        (column < COLUMNS)
            .then(|| (0..ROWS).find(|&row| self.disc(column, row).is_none()))
            .flatten()
    }

    /// Feld des letzten Zugs.
    pub fn last(&self) -> Option<Cell> {
        let &column = self.record.columns.last()?;
        let row = (0..ROWS).rev().find(|&row| self.disc(column, row).is_some())?;
        Some((column, row))
    }

    /// Vier zusammenhängende Felder des Siegers.
    pub fn winning_line(&self) -> Option<[Cell; 4]> {
        self.winning
    }

    pub(crate) fn drop_disc(&mut self, column: u8) -> Result<(), IllegalMove> {
        let Status::Turn(side) = self.status() else { return Err(IllegalMove::GameOver) };
        let row = self.landing_row(column).ok_or(IllegalMove::NotAllowed)?;
        let slot = index(column, row).and_then(|index| self.discs.get_mut(index));
        *slot.ok_or(IllegalMove::NotAllowed)? = Some(side);
        self.record.columns.push(column);
        self.winning = self.line_through((column, row), side);
        Ok(())
    }

    fn side_to_move(&self) -> Side {
        if self.record.columns.len().is_multiple_of(2) {
            self.record.first
        } else {
            self.record.first.other()
        }
    }

    /// Sucht eine Viererlinie, die das gerade belegte Feld enthält.
    fn line_through(&self, (column, row): Cell, side: Side) -> Option<[Cell; 4]> {
        let offset = |start: u8, step: i8, count: i8| start.checked_add_signed(step * count);
        [(1, 0), (0, 1), (1, 1), (1, -1)].into_iter().find_map(|(dx, dy)| {
            (-3..=0).find_map(|begin| {
                let mut line = [(0, 0); 4];
                for (count, cell) in (begin..).zip(&mut line) {
                    *cell = (offset(column, dx, count)?, offset(row, dy, count)?);
                    if self.disc(cell.0, cell.1) != Some(side) {
                        return None;
                    }
                }
                Some(line)
            })
        })
    }
}

fn index(column: u8, row: u8) -> Option<usize> {
    (column < COLUMNS && row < ROWS)
        .then(|| usize::from(row) * usize::from(COLUMNS) + usize::from(column))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Board, BoardKind, Move};

    fn play(columns: &[u8]) -> ConnectFour {
        let mut game = ConnectFour::new(Side::One);
        for &column in columns {
            game.drop_disc(column).unwrap();
        }
        game
    }

    #[test]
    fn four_in_a_row_win_in_every_direction() {
        for (name, moves, line) in [
            ("waagerecht", &[0, 0, 1, 1, 2, 2, 3][..], [(0, 0), (1, 0), (2, 0), (3, 0)]),
            ("rechter Rand", &[6, 6, 5, 5, 4, 4, 3], [(3, 0), (4, 0), (5, 0), (6, 0)]),
            ("senkrecht", &[2, 3, 2, 3, 2, 3, 2], [(2, 0), (2, 1), (2, 2), (2, 3)]),
            ("steigend", &[0, 1, 1, 2, 2, 3, 2, 3, 3, 6, 3], [(0, 0), (1, 1), (2, 2), (3, 3)]),
            ("fallend", &[6, 5, 5, 4, 4, 3, 4, 3, 3, 0, 3], [(3, 3), (4, 2), (5, 1), (6, 0)]),
            // Der letzte Stein schließt die Lücke in der Mitte.
            ("Lücke", &[0, 0, 1, 1, 3, 3, 2], [(0, 0), (1, 0), (2, 0), (3, 0)]),
        ] {
            let before = play(&moves[..moves.len() - 1]);
            assert_eq!(before.status(), Status::Turn(Side::One), "{name}: zu früh beendet");
            let game = play(moves);
            assert_eq!(game.status(), Status::Won(Side::One), "{name}");
            assert_eq!(game.winning_line(), Some(line), "{name}");
        }
    }

    #[test]
    fn three_or_a_line_across_the_edge_do_not_win() {
        assert_eq!(play(&[0, 6, 1, 6, 2, 6]).status(), Status::Turn(Side::One));
        // Felder 5 und 6 unten, 0 und 1 eine Reihe höher: im Speicher benachbart.
        let game = play(&[5, 0, 6, 1, 0, 3, 1]);
        assert_eq!(game.winning_line(), None);
    }

    #[test]
    fn a_full_board_without_a_line_is_a_draw() {
        let mut moves = Vec::new();
        // Spaltenpaare versetzt füllen, dann entsteht nirgends eine Viererlinie.
        for columns in [[0, 1], [2, 3], [4, 5]] {
            for pair in 0..6 {
                let swap = usize::from(pair / 2 % 2 == 1);
                moves.extend([columns[swap], columns[1 - swap]]);
            }
        }
        moves.extend([6; 6]);
        let game = play(&moves);
        assert_eq!(game.turn(), 42);
        assert_eq!(game.status(), Status::Draw);
    }

    #[test]
    fn illegal_moves_change_nothing() {
        let mut board = Board::new(BoardKind::ConnectFour, Side::Two);
        let drop = |column| Move::ConnectFour { column };
        // Mitspieler 0 ist die erste Partei, und der Würfel spielt keine Rolle.
        let (one, two, die) = (0, 1, 1);
        assert_eq!(board.play(one, drop(0), die), Err(IllegalMove::NotYourTurn));
        for turn in 0..6 {
            let player = if turn % 2 == 0 { two } else { one };
            board.play(player, drop(0), die).unwrap();
        }
        let before = board.clone();
        assert_eq!(board.play(two, drop(0), die), Err(IllegalMove::NotAllowed));
        assert_eq!(board.play(two, drop(COLUMNS), die), Err(IllegalMove::NotAllowed));
        assert_eq!(board.play(two, drop(u8::MAX), die), Err(IllegalMove::NotAllowed));
        assert_eq!(board, before);

        let mut won = Board::ConnectFour(play(&[0, 0, 1, 1, 2, 2, 3]));
        assert_eq!(won.play(two, drop(4), die), Err(IllegalMove::GameOver));
    }

    #[test]
    fn games_survive_the_network_but_impossible_ones_do_not() {
        let game = play(&[3, 3, 4, 2, 0]);
        let bytes = postcard::to_stdvec(&game).unwrap();
        assert_eq!(postcard::from_bytes::<ConnectFour>(&bytes).unwrap(), game);

        for columns in [vec![0; 7], vec![7], vec![0, 0, 1, 1, 2, 2, 3, 3], vec![1; 5000]] {
            let bytes = postcard::to_stdvec(&Record { first: Side::One, columns }).unwrap();
            assert!(postcard::from_bytes::<ConnectFour>(&bytes).is_err());
        }
    }
}
