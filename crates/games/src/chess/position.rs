//! Stellung auf dem Brett und die Züge, die sie erlaubt.

use serde::{Deserialize, Serialize};

use super::{
    piece::{Color, Piece, PieceKind, Promotion},
    square::{SQUARES, Square},
};
use crate::IllegalMove;

const KNIGHT_JUMPS: [(i8, i8); 8] =
    [(1, 2), (2, 1), (2, -1), (1, -2), (-1, -2), (-2, -1), (-2, 1), (-1, 2)];
const STRAIGHT: [(i8, i8); 4] = [(1, 0), (0, 1), (-1, 0), (0, -1)];
const DIAGONAL: [(i8, i8); 4] = [(1, 1), (-1, 1), (-1, -1), (1, -1)];
const AROUND: [(i8, i8); 8] =
    [(1, 0), (0, 1), (-1, 0), (0, -1), (1, 1), (-1, 1), (-1, -1), (1, -1)];

/// Linie, auf der der König beginnt.
const KING_FILE: u8 = 4;
/// Steine, mit denen jede Farbe beginnt.
pub(super) const ARMY: usize = 16;
const PAWNS: usize = 8;

/// Erlaubter Zug mit allem, was eine Darstellung für Markierung und Bewegung braucht.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct LegalMove {
    pub from: Square,
    pub to: Square,
    /// Gewählte Figur, wenn ein Bauer die letzte Reihe erreicht. Solche Züge stehen
    /// viermal in der Liste, einmal je Figur.
    pub promotion: Option<Promotion>,
    /// Stein, der zieht; bei einer Umwandlung der Bauer.
    pub piece: PieceKind,
    /// Geschlagener Stein und sein Feld. Nur beim Schlagen im Vorbeigehen ist das
    /// nicht das Zielfeld.
    pub captured: Option<(Square, PieceKind)>,
    /// Weg des Turms bei einer Rochade, von wo nach wo.
    pub rook: Option<(Square, Square)>,
}

impl LegalMove {
    pub fn is_capture(self) -> bool {
        self.captured.is_some()
    }

    pub fn is_castling(self) -> bool {
        self.rook.is_some()
    }

    pub fn is_en_passant(self) -> bool {
        self.captured.is_some_and(|(square, _)| square != self.to)
    }

    pub fn is_promotion(self) -> bool {
        self.promotion.is_some()
    }

    /// Ob danach jede frühere Stellung unerreichbar ist.
    pub(super) fn is_irreversible(self) -> bool {
        self.piece == PieceKind::Pawn || self.is_capture()
    }
}

/// Seite des Bretts, zu der hin rochiert wird.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Wing {
    King,
    Queen,
}

impl Wing {
    /// Linie, auf der der Turm beginnt.
    fn rook_file(self) -> u8 {
        match self {
            Self::King => 7,
            Self::Queen => 0,
        }
    }
}

/// Rechte zur Rochade, ein Bit je Farbe und Flügel.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub(super) struct Castling(u8);

impl Castling {
    const ALL: Self = Self(0b1111);

    fn bit(color: Color, wing: Wing) -> u8 {
        match (color, wing) {
            (Color::White, Wing::King) => 1,
            (Color::White, Wing::Queen) => 2,
            (Color::Black, Wing::King) => 4,
            (Color::Black, Wing::Queen) => 8,
        }
    }

    fn has(self, color: Color, wing: Wing) -> bool {
        self.0 & Self::bit(color, wing) != 0
    }

    pub(super) fn grant(&mut self, color: Color, wing: Wing) {
        self.0 |= Self::bit(color, wing);
    }

    fn revoke(&mut self, color: Color, wing: Wing) {
        self.0 &= !Self::bit(color, wing);
    }
}

/// Stellung: alles, wovon die erlaubten Züge abhängen.
///
/// Aus dem Netz kommt sie gepackt als [`Setup`] und wird beim Einlesen geprüft.
/// Danach hat jede Farbe genau einen König, und der Gegner kann ihn nicht schlagen.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(try_from = "Setup", into = "Setup")]
pub(super) struct Position {
    pub(super) squares: [Option<Piece>; SQUARES],
    pub(super) turn: Color,
    pub(super) castling: Castling,
    /// Feld, das ein Bauer im letzten Zug mit einem Doppelschritt übersprungen hat.
    pub(super) en_passant: Option<Square>,
}

/// Stellung, wie sie übertragen wird: ein halbes Byte je Feld.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub(super) struct Setup {
    squares: [u8; SQUARES / 2],
    turn: Color,
    castling: u8,
    en_passant: Option<Square>,
}

/// 0 für ein leeres Feld, dann die sechs weißen und die sechs schwarzen Steine.
fn encode(piece: Option<Piece>) -> u8 {
    piece.map_or(0, |piece| {
        let offset = match piece.color {
            Color::White => 1,
            Color::Black => 7,
        };
        offset + piece.kind as u8
    })
}

fn decode(code: u8) -> Result<Option<Piece>, IllegalMove> {
    let Some(index) = code.checked_sub(1) else { return Ok(None) };
    let color = match index / 6 {
        0 => Color::White,
        1 => Color::Black,
        _ => return Err(IllegalMove::NotAllowed),
    };
    let kind = PieceKind::ALL.get(usize::from(index % 6)).ok_or(IllegalMove::NotAllowed)?;
    Ok(Some(Piece { color, kind: *kind }))
}

impl From<Position> for Setup {
    fn from(position: Position) -> Self {
        let mut squares = [0; SQUARES / 2];
        for (byte, pair) in squares.iter_mut().zip(position.squares.chunks(2)) {
            for (shift, piece) in [0, 4].into_iter().zip(pair) {
                *byte |= encode(*piece) << shift;
            }
        }
        Self {
            squares,
            turn: position.turn,
            castling: position.castling.0,
            en_passant: position.en_passant,
        }
    }
}

impl TryFrom<Setup> for Position {
    type Error = IllegalMove;

    fn try_from(setup: Setup) -> Result<Self, IllegalMove> {
        let mut squares = [None; SQUARES];
        for (byte, pair) in setup.squares.iter().zip(squares.chunks_mut(2)) {
            for (shift, square) in [0, 4].into_iter().zip(pair) {
                *square = decode((byte >> shift) & 0xF)?;
            }
        }
        let position = Self {
            squares,
            turn: setup.turn,
            castling: Castling(setup.castling),
            en_passant: setup.en_passant,
        };
        if position.is_sound() { Ok(position) } else { Err(IllegalMove::NotAllowed) }
    }
}

impl Position {
    /// Grundstellung.
    pub(super) fn initial() -> Self {
        use PieceKind::{Bishop, King, Knight, Queen, Rook};
        let mut position = Self {
            squares: [None; SQUARES],
            turn: Color::White,
            castling: Castling::default(),
            en_passant: None,
        };
        for color in [Color::White, Color::Black] {
            position.castling.grant(color, Wing::King);
            position.castling.grant(color, Wing::Queen);
            let officers = [Rook, Knight, Bishop, Queen, King, Bishop, Knight, Rook];
            for (file, kind) in (0..).zip(officers) {
                position.put(Square::new(file, color.home_rank()), Some(Piece { color, kind }));
                let pawn = Piece { color, kind: PieceKind::Pawn };
                position.put(Square::new(file, color.pawn_rank()), Some(pawn));
            }
        }
        position
    }

    pub(super) fn piece(&self, square: Square) -> Option<Piece> {
        self.squares.get(square.index()).copied().flatten()
    }

    pub(super) fn pieces(&self) -> impl Iterator<Item = (Square, Piece)> + '_ {
        Square::all().zip(&self.squares).filter_map(|(square, piece)| Some((square, (*piece)?)))
    }

    pub(super) fn king(&self, color: Color) -> Option<Square> {
        let king = Piece { color, kind: PieceKind::King };
        self.pieces().find_map(|(square, piece)| (piece == king).then_some(square))
    }

    pub(super) fn in_check(&self, color: Color) -> bool {
        self.king(color).is_some_and(|king| self.attacked(king, color.other()))
    }

    /// Zahl der Steine einer Farbe, wahlweise nur einer Art.
    pub(super) fn count(&self, color: Color, kind: Option<PieceKind>) -> usize {
        self.pieces()
            .filter(|(_, piece)| piece.color == color && kind.is_none_or(|kind| piece.kind == kind))
            .count()
    }

    /// Alle Züge, nach denen der eigene König nicht im Schach steht.
    pub(super) fn legal_moves(&self) -> Vec<LegalMove> {
        let mut moves = self.candidates();
        moves.retain(|&candidate| {
            let mut next = self.clone();
            next.apply(candidate);
            !next.in_check(self.turn)
        });
        moves
    }

    /// Führt einen Zug aus, den [`Self::legal_moves`] geliefert hat.
    pub(super) fn apply(&mut self, played: LegalMove) {
        let color = self.turn;
        if let Some((square, _)) = played.captured {
            self.put(Some(square), None);
        }
        let kind = played.promotion.map_or(played.piece, Promotion::kind);
        self.put(Some(played.from), None);
        self.put(Some(played.to), Some(Piece { color, kind }));
        if let Some((from, to)) = played.rook {
            self.put(Some(from), None);
            self.put(Some(to), Some(Piece { color, kind: PieceKind::Rook }));
        }

        if played.piece == PieceKind::King {
            self.castling.revoke(color, Wing::King);
            self.castling.revoke(color, Wing::Queen);
        }
        // Ein Turm, der sein Eckfeld verlässt oder dort geschlagen wird, rochiert nie mehr.
        for corner in [played.from, played.to] {
            for owner in [Color::White, Color::Black] {
                for wing in [Wing::King, Wing::Queen] {
                    if Square::new(wing.rook_file(), owner.home_rank()) == Some(corner) {
                        self.castling.revoke(owner, wing);
                    }
                }
            }
        }

        let double_step =
            played.piece == PieceKind::Pawn && played.from.rank().abs_diff(played.to.rank()) == 2;
        self.en_passant = double_step.then(|| played.from.offset(0, color.forward())).flatten();
        self.turn = color.other();
    }

    /// Stellung, wie sie für die dreifache Wiederholung zählt: Das Schlagen im
    /// Vorbeigehen unterscheidet zwei Stellungen nur, wenn es wirklich möglich ist.
    pub(super) fn repetition_key(&self, legal: &[LegalMove]) -> Self {
        let mut key = self.clone();
        if !legal.iter().any(|candidate| candidate.is_en_passant()) {
            key.en_passant = None;
        }
        key
    }

    /// Ob keine Folge erlaubter Züge mehr zu einem Matt führen kann: nur Könige,
    /// dazu höchstens ein Springer oder nur Läufer auf Feldern einer Farbe.
    pub(super) fn is_dead(&self) -> bool {
        let mut knights = 0;
        let mut bishops_on_dark = Vec::new();
        for (square, piece) in self.pieces() {
            match piece.kind {
                PieceKind::King => {}
                PieceKind::Knight => knights += 1,
                PieceKind::Bishop => bishops_on_dark.push(square.is_dark()),
                PieceKind::Pawn | PieceKind::Rook | PieceKind::Queen => return false,
            }
        }
        let one_shade = bishops_on_dark.windows(2).all(|pair| pair.first() == pair.last());
        (knights == 0 && one_shade) || (knights == 1 && bishops_on_dark.is_empty())
    }

    /// Prüft eine Stellung aus dem Netz. Erreichbar muss sie nicht sein, aber die
    /// Regeln müssen auf ihr aufgehen.
    pub(super) fn is_sound(&self) -> bool {
        let armies = [Color::White, Color::Black].into_iter().all(|color| {
            self.count(color, Some(PieceKind::King)) == 1
                && self.count(color, Some(PieceKind::Pawn)) <= PAWNS
                && self.count(color, None) <= ARMY
        });
        let pawns = self.pieces().all(|(square, piece)| {
            piece.kind != PieceKind::Pawn || (1..=6).contains(&square.rank())
        });
        // Ein Recht zur Rochade setzt König und Turm auf ihren Ausgangsfeldern voraus.
        let castling = self.castling.0 & !Castling::ALL.0 == 0
            && [Color::White, Color::Black].into_iter().all(|color| {
                [Wing::King, Wing::Queen].into_iter().all(|wing| {
                    let stands = |file, kind| {
                        Square::new(file, color.home_rank()).and_then(|square| self.piece(square))
                            == Some(Piece { color, kind })
                    };
                    !self.castling.has(color, wing)
                        || (stands(KING_FILE, PieceKind::King)
                            && stands(wing.rook_file(), PieceKind::Rook))
                })
            });
        // Hinter dem übersprungenen Feld steht der Bauer, davor ist sein Ausgangsfeld frei.
        let en_passant = self.en_passant.is_none_or(|skipped| {
            let pusher = self.turn.other();
            let origin = skipped.offset(0, -pusher.forward());
            let pawn = skipped.offset(0, pusher.forward()).and_then(|square| self.piece(square));
            origin.is_some_and(|origin| {
                origin.rank() == pusher.pawn_rank() && self.piece(origin).is_none()
            }) && self.piece(skipped).is_none()
                && pawn == Some(Piece { color: pusher, kind: PieceKind::Pawn })
        });
        armies && pawns && castling && en_passant && !self.in_check(self.turn.other())
    }

    fn put(&mut self, square: Option<Square>, piece: Option<Piece>) {
        if let Some(slot) = square.and_then(|square| self.squares.get_mut(square.index())) {
            *slot = piece;
        }
    }

    /// Ob ein Stein der Farbe `by` das Feld schlagen könnte.
    fn attacked(&self, target: Square, by: Color) -> bool {
        let stands = |square: Option<Square>, kind| {
            square.and_then(|square| self.piece(square)) == Some(Piece { color: by, kind })
        };
        let jumps = |steps: &[(i8, i8)], kind| {
            steps.iter().any(|&(files, ranks)| stands(target.offset(files, ranks), kind))
        };
        let slides = |directions: &[(i8, i8)], kind| {
            directions.iter().any(|&(files, ranks)| {
                let mut square = target;
                while let Some(next) = square.offset(files, ranks) {
                    if let Some(piece) = self.piece(next) {
                        return piece.color == by
                            && (piece.kind == kind || piece.kind == PieceKind::Queen);
                    }
                    square = next;
                }
                false
            })
        };
        jumps(&KNIGHT_JUMPS, PieceKind::Knight)
            || jumps(&AROUND, PieceKind::King)
            || [-1, 1]
                .into_iter()
                .any(|files| stands(target.offset(files, -by.forward()), PieceKind::Pawn))
            || slides(&STRAIGHT, PieceKind::Rook)
            || slides(&DIAGONAL, PieceKind::Bishop)
    }

    /// Züge nach den Gangarten der Steine; ob der eigene König danach im Schach
    /// steht, ist noch nicht geprüft.
    fn candidates(&self) -> Vec<LegalMove> {
        let mut moves = Vec::with_capacity(48);
        for (from, piece) in self.pieces().filter(|(_, piece)| piece.color == self.turn) {
            match piece.kind {
                PieceKind::Pawn => self.pawn_moves(from, &mut moves),
                PieceKind::Knight => {
                    for (files, ranks) in KNIGHT_JUMPS {
                        self.reach(from, from.offset(files, ranks), piece.kind, &mut moves);
                    }
                }
                PieceKind::King => {
                    for (files, ranks) in AROUND {
                        self.reach(from, from.offset(files, ranks), piece.kind, &mut moves);
                    }
                    self.castlings(from, &mut moves);
                }
                PieceKind::Bishop => self.slides(from, piece.kind, &DIAGONAL, &mut moves),
                PieceKind::Rook => self.slides(from, piece.kind, &STRAIGHT, &mut moves),
                PieceKind::Queen => self.slides(from, piece.kind, &AROUND, &mut moves),
            }
        }
        moves
    }

    /// Nimmt den Zug auf ein Feld auf, wenn dort kein eigener Stein steht. Meldet,
    /// ob das Feld frei war, eine Linie also weitergeht.
    fn reach(
        &self,
        from: Square,
        to: Option<Square>,
        piece: PieceKind,
        moves: &mut Vec<LegalMove>,
    ) -> bool {
        let Some(to) = to else { return false };
        let target = self.piece(to);
        if target.is_none_or(|target| target.color != self.turn) {
            let captured = target.map(|target| (to, target.kind));
            moves.push(LegalMove { from, to, promotion: None, piece, captured, rook: None });
        }
        target.is_none()
    }

    fn slides(
        &self,
        from: Square,
        piece: PieceKind,
        directions: &[(i8, i8)],
        moves: &mut Vec<LegalMove>,
    ) {
        for &(files, ranks) in directions {
            let mut square = from;
            while let Some(next) = square.offset(files, ranks) {
                if !self.reach(from, Some(next), piece, moves) {
                    break;
                }
                square = next;
            }
        }
    }

    fn pawn_moves(&self, from: Square, moves: &mut Vec<LegalMove>) {
        let color = self.turn;
        let empty = |square: &Square| self.piece(*square).is_none();
        let mut push = |to: Square, captured| {
            let pawn = LegalMove {
                from,
                to,
                promotion: None,
                piece: PieceKind::Pawn,
                captured,
                rook: None,
            };
            if to.rank() == color.other().home_rank() {
                moves.extend(
                    Promotion::ALL
                        .map(|promotion| LegalMove { promotion: Some(promotion), ..pawn }),
                );
            } else {
                moves.push(pawn);
            }
        };

        if let Some(to) = from.offset(0, color.forward()).filter(empty) {
            push(to, None);
            if from.rank() == color.pawn_rank()
                && let Some(far) = to.offset(0, color.forward()).filter(empty)
            {
                push(far, None);
            }
        }
        for files in [-1, 1] {
            let Some(to) = from.offset(files, color.forward()) else { continue };
            match self.piece(to) {
                Some(target) if target.color != color => push(to, Some((to, target.kind))),
                // Im Vorbeigehen: Der geschlagene Bauer steht neben dem eigenen.
                None if self.en_passant == Some(to) => {
                    let victim = Piece { color: color.other(), kind: PieceKind::Pawn };
                    if let Some(beside) = Square::new(to.file(), from.rank())
                        && self.piece(beside) == Some(victim)
                    {
                        push(to, Some((beside, PieceKind::Pawn)));
                    }
                }
                _ => {}
            }
        }
    }

    fn castlings(&self, king: Square, moves: &mut Vec<LegalMove>) {
        let color = self.turn;
        let on_home_rank = |file| Square::new(file, color.home_rank());
        // Aus dem Schach heraus darf der König nicht rochieren.
        if Some(king) != on_home_rank(KING_FILE) || self.attacked(king, color.other()) {
            return;
        }
        for wing in [Wing::King, Wing::Queen] {
            // Linien: Ziel des Turms, Ziel des Königs, alle Felder zwischen beiden.
            let (rook_to, king_to, between): (u8, u8, &[u8]) = match wing {
                Wing::King => (5, 6, &[5, 6]),
                Wing::Queen => (3, 2, &[1, 2, 3]),
            };
            let (Some(rook_from), Some(rook_to), Some(king_to)) =
                (on_home_rank(wing.rook_file()), on_home_rank(rook_to), on_home_rank(king_to))
            else {
                continue;
            };
            let rook = Piece { color, kind: PieceKind::Rook };
            let free = between
                .iter()
                .all(|&file| on_home_rank(file).is_some_and(|square| self.piece(square).is_none()));
            // Der König überquert das Zielfeld des Turms; beide Felder müssen sicher sein.
            if self.castling.has(color, wing)
                && self.piece(rook_from) == Some(rook)
                && free
                && !self.attacked(rook_to, color.other())
                && !self.attacked(king_to, color.other())
            {
                moves.push(LegalMove {
                    from: king,
                    to: king_to,
                    promotion: None,
                    piece: PieceKind::King,
                    captured: None,
                    rook: Some((rook_from, rook_to)),
                });
            }
        }
    }
}
