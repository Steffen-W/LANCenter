//! Regeln des Schachspiels.
//!
//! [`Chess`] ist die Partie, alles andere beschreibt ihre Teile. Die Typen bleiben in
//! diesem Modul, weil Namen wie `Move` und `Square` sonst mit anderen Spielen kollidieren.

mod piece;
mod position;
mod square;
#[cfg(test)]
mod tests;

use std::iter;

use serde::{Deserialize, Serialize};

use self::position::{ARMY, Position};
pub use self::{
    piece::{Color, Piece, PieceKind, Promotion},
    position::LegalMove,
    square::{OffBoard, SIZE, Square},
};
use crate::{IllegalMove, Side, Status};

/// Halbzüge ohne Bauernzug und Schlagen, nach denen die Partie remis endet.
const FIFTY_MOVES: u8 = 100;
/// Mehr Züge hält eine Partie nie fest: den letzten Bauernzug oder Schlagzug und alle
/// bis zum Remis nach der 50-Züge-Regel.
const MAX_RECORDED: usize = FIFTY_MOVES as usize + 1;

/// Zug, wie ihn ein Spieler angibt. Die Umwandlung gehört dazu: Ohne sie ist der Zug
/// eines Bauern auf die letzte Reihe nicht erlaubt, bei jedem anderen Zug mit ihr.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct Move {
    pub from: Square,
    pub to: Square,
    pub promotion: Option<Promotion>,
}

/// Was ein Spieler tun kann.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum Action {
    Move(Move),
    /// Aufgeben, auch wenn der Gegner am Zug ist.
    Resign,
}

impl LegalMove {
    /// Dieser Zug als Auftrag für [`Chess::play`].
    pub fn action(self) -> Action {
        Action::Move(self.request())
    }

    fn request(self) -> Move {
        Move { from: self.from, to: self.to, promotion: self.promotion }
    }
}

/// Stand der Partie mit dem Grund ihres Endes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Standing {
    Turn(Color),
    Won { winner: Color, reason: WinReason },
    Draw(DrawReason),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WinReason {
    Checkmate,
    Resignation,
}

/// Alle Remis treten von selbst ein, niemand muss sie beanspruchen.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DrawReason {
    /// Wer am Zug ist, steht nicht im Schach und hat keinen erlaubten Zug.
    Stalemate,
    /// Kein Matt mehr möglich: nur Könige, dazu höchstens ein Springer oder nur
    /// Läufer auf Feldern einer Farbe.
    InsufficientMaterial,
    /// 50 Züge beider Seiten ohne Bauernzug und Schlagen.
    FiftyMoves,
    /// Dieselbe Stellung zum dritten Mal.
    Repetition,
}

/// Geschlagene Steine je Farbe, gezählt nach Art; Könige werden nie geschlagen.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
struct Captured {
    white: [u8; 5],
    black: [u8; 5],
}

impl Captured {
    fn of(&self, color: Color) -> &[u8; 5] {
        match color {
            Color::White => &self.white,
            Color::Black => &self.black,
        }
    }

    fn total(&self, color: Color) -> usize {
        self.of(color).iter().copied().map(usize::from).sum()
    }

    fn add(&mut self, color: Color, kind: PieceKind) {
        let counts = match color {
            Color::White => &mut self.white,
            Color::Black => &mut self.black,
        };
        if let Some(count) = counts.get_mut(kind.index()) {
            *count = count.saturating_add(1);
        }
    }
}

/// Schach. Weiß spielt, wer die Partie beginnt, siehe [`Chess::new`].
///
/// Übertragen wird die Stellung vor dem letzten Bauernzug oder Schlagzug und die
/// Zugfolge seitdem; ältere Stellungen können sich nicht mehr wiederholen. So bleibt
/// auch die längste Partie klein. Beim Einlesen wird die Stellung geprüft und die
/// Zugfolge nachgespielt, Regelwidriges kommt aus dem Netz also nicht an.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(try_from = "Record", into = "Record")]
pub struct Chess {
    record: Record,
    position: Position,
    /// Stellungen seit dem letzten Bauernzug oder Schlagzug.
    history: Vec<Position>,
    /// Halbzüge seit dem letzten Bauernzug oder Schlagzug.
    clock: u8,
    captured: Captured,
    last: Option<LegalMove>,
    /// Leer, sobald die Partie beendet ist.
    legal: Vec<LegalMove>,
    standing: Standing,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
struct Record {
    /// Wer Weiß spielt.
    first: Side,
    start: Position,
    /// Halbzüge, die zu `start` geführt haben.
    plies: u16,
    /// Was bis `start` geschlagen wurde.
    captured: Captured,
    moves: Vec<Move>,
    resigned: Option<Color>,
}

impl TryFrom<Record> for Chess {
    type Error = IllegalMove;

    fn try_from(record: Record) -> Result<Self, IllegalMove> {
        // Jeder fehlende Stein wurde geschlagen, denn eine Umwandlung ersetzt nur.
        let complete = [Color::White, Color::Black]
            .into_iter()
            .all(|color| record.start.count(color, None) + record.captured.total(color) == ARMY);
        if !complete || record.moves.len() > MAX_RECORDED {
            return Err(IllegalMove::NotAllowed);
        }
        let mut game = Self::resume(record.first, record.start, record.plies, record.captured);
        for request in record.moves {
            game.make(request)?;
        }
        if let Some(color) = record.resigned {
            game.resign(color)?;
        }
        Ok(game)
    }
}

impl From<Chess> for Record {
    fn from(game: Chess) -> Self {
        game.record
    }
}

impl Chess {
    /// Neue Partie in der Grundstellung. `first` spielt Weiß und zieht zuerst.
    pub fn new(first: Side) -> Self {
        Self::resume(first, Position::initial(), 0, Captured::default())
    }

    /// Wer diese Partie begonnen hat, also Weiß spielt.
    pub fn first(&self) -> Side {
        self.record.first
    }

    /// Partei, die eine Farbe spielt.
    pub fn side(&self, color: Color) -> Side {
        match color {
            Color::White => self.record.first,
            Color::Black => self.record.first.other(),
        }
    }

    /// Farbe, die eine Partei spielt.
    pub fn color(&self, side: Side) -> Color {
        if side == self.record.first { Color::White } else { Color::Black }
    }

    /// Zahl der bisherigen Halbzüge; auch das Aufgeben zählt. Daran erkennt der
    /// Empfänger verspätete Züge.
    pub fn turn(&self) -> u16 {
        let played = self.record.moves.len() + usize::from(self.record.resigned.is_some());
        self.record.plies.saturating_add(u16::try_from(played).unwrap_or(u16::MAX))
    }

    /// Stand in der Form, die alle Brettspiele teilen.
    pub fn status(&self) -> Status {
        match self.standing {
            Standing::Turn(color) => Status::Turn(self.side(color)),
            Standing::Won { winner, .. } => Status::Won(self.side(winner)),
            Standing::Draw(_) => Status::Draw,
        }
    }

    /// Stand mit Farben und dem Grund des Endes.
    pub fn standing(&self) -> Standing {
        self.standing
    }

    /// Farbe am Zug; nach dem Ende die, die am Zug gewesen wäre.
    pub fn to_move(&self) -> Color {
        self.position.turn
    }

    /// Stein auf einem Feld.
    pub fn piece(&self, square: Square) -> Option<Piece> {
        self.position.piece(square)
    }

    /// Alle Steine auf dem Brett, reihenweise von a1 bis h8.
    pub fn pieces(&self) -> impl Iterator<Item = (Square, Piece)> + '_ {
        self.position.pieces()
    }

    /// Feld des Königs einer Farbe. `None` kommt in keiner Partie vor.
    pub fn king(&self, color: Color) -> Option<Square> {
        self.position.king(color)
    }

    /// Feld des Königs, wenn die Farbe am Zug im Schach steht; auch im Matt.
    pub fn check(&self) -> Option<Square> {
        let color = self.position.turn;
        self.king(color).filter(|_| self.position.in_check(color))
    }

    /// Alle erlaubten Züge der Farbe am Zug; leer, sobald die Partie beendet ist.
    pub fn legal_moves(&self) -> &[LegalMove] {
        &self.legal
    }

    /// Erlaubte Züge des Steins auf einem Feld. Eine Umwandlung steht je Zielfeld
    /// viermal darin.
    pub fn legal_moves_from(&self, from: Square) -> impl Iterator<Item = LegalMove> + '_ {
        self.legal.iter().copied().filter(move |candidate| candidate.from == from)
    }

    /// Der zuletzt ausgeführte Zug. Aufgeben ändert ihn nicht.
    pub fn last_move(&self) -> Option<LegalMove> {
        self.last
    }

    /// Geschlagene Steine einer Farbe, also die Beute ihres Gegners, aufsteigend
    /// nach Wert. Ein umgewandelter Bauer zählt als die Figur, die geschlagen wurde.
    pub fn captured(&self, color: Color) -> impl Iterator<Item = PieceKind> + '_ {
        PieceKind::ALL
            .into_iter()
            .zip(self.captured.of(color))
            .flat_map(|(kind, &count)| iter::repeat_n(kind, usize::from(count)))
    }

    /// Führt einen Zug aus oder gibt auf. Bei einem Fehler bleibt der Stand unverändert.
    ///
    /// Aufgeben darf jede Partei jederzeit, ziehen nur die am Zug.
    pub fn play(&mut self, side: Side, action: Action) -> Result<(), IllegalMove> {
        let color = self.color(side);
        match action {
            Action::Resign => self.resign(color),
            Action::Move(_) if self.is_over() => Err(IllegalMove::GameOver),
            Action::Move(_) if color != self.position.turn => Err(IllegalMove::NotYourTurn),
            Action::Move(request) => self.make(request),
        }
    }

    pub fn is_over(&self) -> bool {
        !matches!(self.standing, Standing::Turn(_))
    }

    fn resume(first: Side, start: Position, plies: u16, captured: Captured) -> Self {
        let record = Record {
            first,
            start: start.clone(),
            plies,
            captured,
            moves: Vec::new(),
            resigned: None,
        };
        let mut game = Self {
            record,
            position: start,
            history: Vec::new(),
            clock: 0,
            captured,
            last: None,
            legal: Vec::new(),
            standing: Standing::Turn(Color::White),
        };
        game.settle();
        game
    }

    fn resign(&mut self, color: Color) -> Result<(), IllegalMove> {
        if self.is_over() {
            return Err(IllegalMove::GameOver);
        }
        self.record.resigned = Some(color);
        self.standing = Standing::Won { winner: color.other(), reason: WinReason::Resignation };
        self.legal.clear();
        Ok(())
    }

    /// Zug der Farbe, die am Zug ist.
    fn make(&mut self, request: Move) -> Result<(), IllegalMove> {
        if self.is_over() {
            return Err(IllegalMove::GameOver);
        }
        let played = self.legal.iter().copied().find(|candidate| candidate.request() == request);
        let played = played.ok_or(IllegalMove::NotAllowed)?;

        if played.is_irreversible() {
            // Frühere Stellungen kehren nie wieder: Die Aufzeichnung beginnt neu.
            let recorded = u16::try_from(self.record.moves.len()).unwrap_or(u16::MAX);
            self.record.plies = self.record.plies.saturating_add(recorded);
            self.record.start = self.position.clone();
            self.record.captured = self.captured;
            self.record.moves.clear();
            self.history.clear();
            self.clock = 0;
        } else {
            self.clock = self.clock.saturating_add(1);
        }
        self.record.moves.push(request);
        if let Some((_, kind)) = played.captured {
            self.captured.add(self.position.turn.other(), kind);
        }
        self.position.apply(played);
        self.last = Some(played);
        self.settle();
        Ok(())
    }

    /// Bestimmt nach jeder Änderung der Stellung die erlaubten Züge und den Stand.
    fn settle(&mut self) {
        let turn = self.position.turn;
        let legal = self.position.legal_moves();
        let key = self.position.repetition_key(&legal);
        let earlier = self.history.iter().filter(|&position| *position == key).count();
        self.history.push(key);

        // Matt geht vor: Der Zug, der die 50 Züge vollendet, darf noch mattsetzen.
        self.standing = if legal.is_empty() {
            if self.position.in_check(turn) {
                Standing::Won { winner: turn.other(), reason: WinReason::Checkmate }
            } else {
                Standing::Draw(DrawReason::Stalemate)
            }
        } else if self.position.is_dead() {
            Standing::Draw(DrawReason::InsufficientMaterial)
        } else if earlier >= 2 {
            Standing::Draw(DrawReason::Repetition)
        } else if self.clock >= FIFTY_MOVES {
            Standing::Draw(DrawReason::FiftyMoves)
        } else {
            Standing::Turn(turn)
        };
        self.legal = if self.is_over() { Vec::new() } else { legal };
    }
}
