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
pub mod ludo;

use serde::{Deserialize, Serialize};

pub use chess::Chess;
pub use connect_four::{COLUMNS, ConnectFour, ROWS};
pub use ludo::Ludo;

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
    Chess,
    Ludo,
}

impl BoardKind {
    /// So viele können höchstens mitspielen.
    pub fn max_players(self) -> usize {
        match self {
            Self::ConnectFour | Self::Chess => 2,
            Self::Ludo => ludo::Seat::ALL.len(),
        }
    }
}

/// Zug in einem beliebigen Brettspiel.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum Move {
    ConnectFour { column: u8 },
    Chess(chess::Action),
    Ludo(ludo::Action),
}

/// Vollständiger Stand eines beliebigen Brettspiels.
///
/// Mitspieler heißen hier nur nach ihrer Nummer ab 0, in der Reihenfolge, in der sie
/// Platz genommen haben. Zu zweit ist Nummer 0 [`Side::One`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum Board {
    ConnectFour(ConnectFour),
    /// Auf dem Heap: Die Partie ist um ein Vielfaches größer als die anderen Spiele
    /// und bliese sonst jede Nachricht auf, die ein Brett enthalten kann.
    Chess(Box<Chess>),
    /// `None`, solange sich die Mitspieler sammeln: Welche Plätze besetzt sind, steht
    /// erst mit [`Board::begin`] fest.
    Ludo(Option<Ludo>),
}

impl Board {
    /// `first` beginnt ein Spiel zu zweit. Mit mehr Plätzen beginnt die Partie erst mit
    /// [`Self::begin`].
    pub fn new(kind: BoardKind, first: Side) -> Self {
        match kind {
            BoardKind::ConnectFour => Self::ConnectFour(ConnectFour::new(first)),
            BoardKind::Chess => Self::Chess(Box::new(Chess::new(first))),
            BoardKind::Ludo => Self::Ludo(None),
        }
    }

    pub fn kind(&self) -> BoardKind {
        match self {
            Self::ConnectFour(_) => BoardKind::ConnectFour,
            Self::Chess(_) => BoardKind::Chess,
            Self::Ludo(_) => BoardKind::Ludo,
        }
    }

    /// Stand eines Spiels zu zweit; `None` für alle anderen.
    pub fn status(&self) -> Option<Status> {
        match self {
            Self::ConnectFour(game) => Some(game.status()),
            Self::Chess(game) => Some(game.status()),
            Self::Ludo(_) => None,
        }
    }

    pub fn is_over(&self) -> bool {
        match self {
            Self::ConnectFour(_) | Self::Chess(_) => {
                !matches!(self.status(), Some(Status::Turn(_)))
            }
            Self::Ludo(game) => game.as_ref().is_some_and(Ludo::is_over),
        }
    }

    /// Ob noch jemand Platz nehmen kann, solange Plätze frei sind. Wer später kommt,
    /// sieht zu.
    pub fn is_open(&self) -> bool {
        match self {
            Self::ConnectFour(_) | Self::Chess(_) => true,
            Self::Ludo(game) => game.is_none(),
        }
    }

    /// Zähler für den Stand: die Zahl der bisherigen Züge oder, wo auch anderes den
    /// Stand ändert, die Zahl der Änderungen. Daran erkennt der Empfänger verspätete
    /// Züge.
    pub fn turn(&self) -> u16 {
        match self {
            Self::ConnectFour(game) => game.turn(),
            Self::Chess(game) => game.turn(),
            Self::Ludo(game) => game.as_ref().map_or(0, Ludo::step),
        }
    }

    /// Beginnt die Partie mit so vielen Mitspielern, wenn das Spiel sie vorher kennen
    /// muss und es genug sind; Nummer 0 fängt an. Liefert, ob das geschehen ist.
    pub fn begin(&mut self, players: usize) -> bool {
        match self {
            Self::ConnectFour(_) | Self::Chess(_) | Self::Ludo(Some(_)) => false,
            Self::Ludo(game) => {
                *game =
                    ludo::Seat::table(players).and_then(|seats| Ludo::new(seats, *seats.first()?));
                game.is_some()
            }
        }
    }

    /// Beginnt nach dem Ende eine neue Partie desselben Spiels mit so vielen
    /// Mitspielern, fortlaufend nummeriert; es fängt der Nächste an. Liefert, ob das
    /// geschehen ist.
    pub fn rematch(&mut self, players: usize) -> bool {
        if !self.is_over() {
            return false;
        }
        let next = match self {
            Self::ConnectFour(game) => Self::ConnectFour(ConnectFour::new(game.first().other())),
            Self::Chess(game) => Self::Chess(Box::new(Chess::new(game.first().other()))),
            Self::Ludo(game) => {
                let before = game.as_ref().and_then(|game| game.player(game.first()));
                let fresh = ludo::Seat::table(players).and_then(|seats| {
                    let first = before.map_or(0, |before| (before + 1) % seats.len());
                    Ludo::new(seats, *seats.get(first)?)
                });
                let Some(fresh) = fresh else { return false };
                Self::Ludo(Some(fresh))
            }
        };
        *self = next;
        true
    }

    /// Ein Mitspieler geht. Liefert, ob das Spiel ohne ihn weitergeht: Zu zweit endet
    /// es, sonst spielen die anderen die Partie zu Ende.
    pub fn leave(&mut self, player: usize) -> bool {
        match self {
            Self::ConnectFour(_) | Self::Chess(_) => false,
            Self::Ludo(game) => {
                if let Some(game) = game
                    && let Some(seat) = game.seat(player)
                {
                    // Wer schon im Ziel ist, behält seinen Rang.
                    game.retire(seat).ok();
                }
                true
            }
        }
    }

    /// Führt einen Zug des Mitspielers mit dieser Nummer aus. Bei einem Fehler bleibt
    /// der Stand unverändert.
    ///
    /// `die` ist eine frische, zufällige Augenzahl von 1 bis 6, die der Aufrufer bei
    /// jedem Aufruf neu auswürfelt; Spiele ohne Würfel beachten sie nicht. So liegt
    /// der Zufall allein beim Rechner, der das Spiel ausrichtet.
    ///
    /// Wer gerade handeln darf, entscheidet jedes Spiel selbst: Im Schach darf auch
    /// aufgeben, wer nicht am Zug ist.
    pub fn play(&mut self, player: usize, action: Move, die: u8) -> Result<(), IllegalMove> {
        match (self, action) {
            (Self::ConnectFour(game), Move::ConnectFour { column }) => {
                on_turn(game.status(), side(player)?)?;
                game.drop_disc(column)
            }
            (Self::Chess(game), Move::Chess(action)) => game.play(side(player)?, action),
            (Self::Ludo(Some(game)), Move::Ludo(action)) => {
                let seat = game.seat(player).ok_or(IllegalMove::NotAllowed)?;
                game.play(seat, action, die)
            }
            // Zug eines anderen Spiels, oder die Partie hat noch nicht begonnen.
            (Self::ConnectFour(_) | Self::Chess(_) | Self::Ludo(_), _) => {
                Err(IllegalMove::NotAllowed)
            }
        }
    }
}

/// Partei eines Mitspielers in einem Spiel zu zweit.
fn side(player: usize) -> Result<Side, IllegalMove> {
    match player {
        0 => Ok(Side::One),
        1 => Ok(Side::Two),
        _ => Err(IllegalMove::NotAllowed),
    }
}

/// Für Spiele, in denen nur handeln darf, wer am Zug ist.
fn on_turn(status: Status, side: Side) -> Result<(), IllegalMove> {
    match status {
        Status::Turn(turn) if turn == side => Ok(()),
        Status::Turn(_) => Err(IllegalMove::NotYourTurn),
        Status::Won(_) | Status::Draw => Err(IllegalMove::GameOver),
    }
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, clippy::indexing_slicing, reason = "Testcode")]

    use super::{
        ludo::{Action, Seat, SeatState},
        *,
    };

    const ROLL: Move = Move::Ludo(Action::Roll);

    fn race(board: &Board) -> &Ludo {
        match board {
            Board::Ludo(Some(game)) => game,
            other => panic!("{other:?}"),
        }
    }

    /// Würfelrennen mit so vielen Mitspielern.
    fn racing(players: usize) -> Board {
        let mut board = Board::new(BoardKind::Ludo, Side::One);
        assert!(board.begin(players));
        board
    }

    /// Wer am Zug ist, tut, was die Regeln vorschlagen, bis die Partie endet.
    fn finish(board: &mut Board) {
        for step in 0..100_000_usize {
            let game = race(board);
            let Some(seat) = game.to_move() else { return };
            let (player, action) = (game.player(seat).unwrap(), game.suggest().unwrap());
            board.play(player, Move::Ludo(action), (step % 6) as u8 + 1).unwrap();
        }
        panic!("die Partie endet nicht");
    }

    #[test]
    fn two_player_games_start_at_once_and_number_their_sides() {
        for kind in [BoardKind::ConnectFour, BoardKind::Chess] {
            let mut board = Board::new(kind, Side::One);
            assert_eq!((kind.max_players(), board.kind()), (2, kind));
            assert!(board.is_open() && !board.is_over() && !board.begin(2));
            assert_eq!(board.status(), Some(Status::Turn(Side::One)));
            assert!(!board.rematch(2) && !board.leave(1));
            assert_eq!(board.play(0, ROLL, 3), Err(IllegalMove::NotAllowed));
        }
        let mut board = Board::new(BoardKind::ConnectFour, Side::One);
        let drop_disc = Move::ConnectFour { column: 3 };
        assert_eq!(board.play(1, drop_disc, 1), Err(IllegalMove::NotYourTurn));
        assert_eq!(board.play(2, drop_disc, 1), Err(IllegalMove::NotAllowed));
        // Der Würfel spielt hier keine Rolle.
        assert_eq!(board.play(0, drop_disc, 0), Ok(()));
        assert_eq!((board.turn(), board.status()), (1, Some(Status::Turn(Side::Two))));
    }

    #[test]
    fn ludo_waits_for_its_players_and_seats_them() {
        let mut board = Board::new(BoardKind::Ludo, Side::One);
        assert_eq!((board.kind(), BoardKind::Ludo.max_players()), (BoardKind::Ludo, 4));
        assert!(board.is_open() && !board.is_over());
        assert_eq!((board.turn(), board.status()), (0, None));
        assert_eq!(board.play(0, ROLL, 6), Err(IllegalMove::NotAllowed));
        assert!(board.leave(1), "wer vor dem Beginn geht, hält niemanden auf");
        for players in [0, 1, 5] {
            assert!(!board.begin(players));
            assert_eq!(board, Board::Ludo(None));
        }
        let bytes = postcard::to_stdvec(&board).unwrap();
        assert_eq!(postcard::from_bytes::<Board>(&bytes).unwrap(), board);

        let seats = [[Seat::One, Seat::Three].as_slice(), &Seat::ALL[..3], &Seat::ALL];
        for (players, seats) in (2..).zip(seats) {
            let mut board = racing(players);
            assert!(!board.is_open() && !board.begin(players));
            assert_eq!(race(&board).seats().collect::<Vec<_>>(), seats);
            assert_eq!(race(&board).to_move(), Some(Seat::One));
            for (player, &seat) in seats.iter().enumerate() {
                assert_eq!(race(&board).seat(player), Some(seat));
                assert_eq!(race(&board).player(seat), Some(player));
            }
            assert_eq!(race(&board).seat(players), None);
            assert_eq!(board.play(players, ROLL, 6), Err(IllegalMove::NotAllowed));
            assert_eq!(board.play(1, ROLL, 6), Err(IllegalMove::NotYourTurn));
            let bytes = postcard::to_stdvec(&board).unwrap();
            assert_eq!(postcard::from_bytes::<Board>(&bytes).unwrap(), board);
        }
    }

    #[test]
    fn ludo_takes_the_die_from_the_caller_and_counts_every_change() {
        let mut board = racing(3);
        for die in [0, 7] {
            assert_eq!(board.play(0, ROLL, die), Err(IllegalMove::NotAllowed));
        }
        assert_eq!(board.play(0, Move::ConnectFour { column: 0 }, 6), Err(IllegalMove::NotAllowed));
        assert_eq!(board.play(0, ROLL, 6), Ok(()));
        assert_eq!(board.turn(), 1);
        assert_eq!(race(&board).last_roll().map(|roll| roll.value), Some(6));
        assert_eq!(board.play(0, ROLL, 6), Err(IllegalMove::NotAllowed));
        assert_eq!(board.play(0, Move::Ludo(Action::Move { token: 2 }), 1), Ok(()));
        assert_eq!(board.turn(), 2);
        // Aussteigen darf auch, wer nicht am Zug ist.
        assert_eq!(board.play(1, Move::Ludo(Action::Retire), 1), Ok(()));
        assert_eq!((board.turn(), race(&board).state(Seat::Two)), (3, SeatState::Retired));
    }

    #[test]
    fn ludo_goes_on_when_a_player_leaves_until_one_is_left() {
        let mut board = racing(3);
        assert!(board.leave(1));
        assert_eq!(race(&board).state(Seat::Two), SeatState::Retired);
        assert!(!board.is_over() && !board.rematch(2));
        // Ein zweites Mal und ein unbekannter Mitspieler ändern nichts.
        let before = board.clone();
        assert!(board.leave(1) && board.leave(7));
        assert_eq!(board, before);
        assert!(board.leave(2));
        assert!(board.is_over());
        assert_eq!(race(&board).ranking(), [Seat::One, Seat::Three, Seat::Two]);
    }

    #[test]
    fn ludo_ends_with_a_ranking_and_the_next_player_begins_the_rematch() {
        let mut board = racing(4);
        assert!(!board.rematch(4));
        finish(&mut board);
        assert!(board.is_over());
        assert_eq!(race(&board).ranking().len(), 4);
        assert_eq!(board.play(0, ROLL, 6), Err(IllegalMove::GameOver));

        // Allein geht es nicht weiter; der Stand bleibt.
        assert!(!board.rematch(1) && board.is_over());
        assert!(board.rematch(4));
        assert_eq!((board.turn(), race(&board).to_move()), (0, Some(Seat::Two)));
        finish(&mut board);
        // Einer ist gegangen: Die drei rücken auf, und wieder beginnt der Nächste.
        assert!(board.rematch(3));
        assert_eq!(race(&board).seats().count(), 3);
        assert_eq!(race(&board).to_move(), Some(Seat::Three));
        finish(&mut board);
        // Zu zweit sitzt Mitspieler 1 gegenüber, und nach Mitspieler 2 ist wieder er dran.
        assert!(board.rematch(2));
        assert_eq!(race(&board).to_move(), Some(Seat::Three));
    }
}
