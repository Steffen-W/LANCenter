//! Regeln von „Würfelrennen“, einem Wettlauf mit Würfel für 2 bis 4 Spieler.
//!
//! Jeder Platz führt vier Figuren aus dem Hof einmal um den Rundweg in seine
//! Zielreihe. [`Ludo`] ist die Partie, alles andere beschreibt ihre Teile.
//!
//! Die Regeln kennen keinen Zufall: Die Augenzahl liefert, wer [`Ludo::play`] aufruft.
//! Der Stand enthält deshalb nichts, woraus sich kommende Würfe ablesen ließen.

mod seat;
mod table;
#[cfg(test)]
mod tests;

use serde::{Deserialize, Serialize};

use self::{
    seat::{GOAL, LAP, START, YARD},
    table::{Hop, Player, Table},
};
pub use self::{
    seat::{HOME, Place, RING, Seat, TOKENS},
    table::{ATTEMPTS, LegalMove, SIX},
};
use crate::IllegalMove;

/// Was ein Spieler tun kann.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum Action {
    Roll,
    /// Die Figur mit dieser Nummer um die gewürfelte Augenzahl ziehen.
    Move {
        token: u8,
    },
    /// Aussteigen, auch wenn ein anderer am Zug ist; siehe [`Ludo::retire`].
    Retire,
}

/// Was der Platz am Zug als Nächstes tun muss.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Expected {
    /// Würfeln. `attempts` zählt die Würfe, die ihm noch zustehen, diesen eingerechnet:
    /// bis zu [`ATTEMPTS`], wenn nur eine Sechs hilft, sonst einer.
    Roll { attempts: u8 },
    /// Eine Figur um den letzten Wurf ziehen, siehe [`Ludo::legal_moves`].
    Move,
}

/// Stand der Partie.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Standing {
    Turn {
        seat: Seat,
        expected: Expected,
    },
    /// Nur ein Platz ist noch nicht im Ziel; die Rangfolge steht fest.
    Over,
}

/// Rolle eines Platzes in der Partie.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SeatState {
    /// Nie besetzt.
    Absent,
    Playing,
    /// Alle Figuren im Ziel.
    Finished,
    /// Ausgestiegen, ohne Figuren auf dem Brett.
    Retired,
}

/// Ein Wurf und wer ihn getan hat.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct Roll {
    pub seat: Seat,
    /// Augenzahl, 1 bis 6.
    pub value: u8,
}

/// Wodurch der Stand zuletzt entstanden ist. Daran erkennt die Darstellung, ob sie
/// den Würfel oder eine Figur bewegen soll.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum Change {
    /// Beginn der Partie.
    Start,
    /// Siehe [`Ludo::last_roll`].
    Roll,
    /// Siehe [`Ludo::last_move`].
    Move,
    /// Ein Platz ist ausgestiegen, siehe [`Ludo::retired`].
    Retire,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
enum Phase {
    Roll { seat: Seat, attempts: u8 },
    Move { seat: Seat },
    Over,
}

/// „Würfelrennen“: Wer zuerst alle vier Figuren in der Zielreihe hat, gewinnt; die
/// anderen spielen die weiteren Plätze aus.
///
/// Übertragen wird der ganze Stand, er ist winzig. Beim Einlesen wird geprüft, dass
/// er in sich stimmt; Unmögliches kommt aus dem Netz also nicht an.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(try_from = "Record", into = "Record")]
pub struct Ludo {
    record: Record,
    /// Züge für den letzten Wurf; leer, solange kein Zug erwartet wird.
    legal: Vec<Hop>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
struct Record {
    first: Seat,
    table: Table,
    /// Plätze im Ziel, in der Reihenfolge ihrer Ankunft.
    finished: Vec<Seat>,
    /// Ausgestiegene Plätze, in der Reihenfolge ihres Ausstiegs.
    retired: Vec<Seat>,
    phase: Phase,
    roll: Option<Roll>,
    moved: Option<Hop>,
    change: Change,
    steps: u16,
}

impl Record {
    /// Ob alle Angaben zueinander passen. Die Figuren müssen schon geprüft sein.
    fn is_consistent(&self) -> bool {
        let table = &self.table;
        let listed = |list: &[Seat], seat| list.iter().filter(|&&entry| entry == seat).count();
        let lists = Seat::ALL.into_iter().all(|seat| {
            listed(&self.finished, seat) == usize::from(table.is_home(seat))
                && listed(&self.retired, seat) == usize::from(table.player(seat) == Player::Retired)
        });
        let took_part = |seat| table.player(seat) != Player::Absent;
        let contends = |seat| table.contenders().any(|contender| contender == seat);
        let phase = match (self.phase, table.contenders().count()) {
            (Phase::Over, 1) => true,
            (Phase::Roll { seat, attempts }, 2..) => {
                contends(seat) && (1..=table.attempts(seat)).contains(&attempts)
            }
            (Phase::Move { seat }, 2..) => {
                contends(seat)
                    && self.roll.is_some_and(|roll| {
                        roll.seat == seat && !table.legal(seat, roll.value).is_empty()
                    })
            }
            _ => false,
        };
        let roll =
            self.roll.is_none_or(|roll| took_part(roll.seat) && (1..=SIX).contains(&roll.value));
        let moved = self.moved.is_none_or(|hop| {
            let stands = |seat, token: u8, progress| {
                table.tokens(seat).is_none_or(|tokens| {
                    tokens.get(usize::from(token)).is_some_and(|&at| at == progress)
                })
            };
            let numbered = |token: u8| usize::from(token) < TOKENS;
            let length = if hop.from == YARD { hop.to == START } else { hop.from < hop.to };
            let reach = hop.to <= GOAL && hop.to.saturating_sub(hop.from) <= SIX;
            let capture = hop.captured.is_none_or(|(seat, token)| {
                let other = seat != hop.seat && took_part(seat) && numbered(token);
                other && hop.to <= LAP && stands(seat, token, YARD)
            });
            let mover = took_part(hop.seat) && numbered(hop.token);
            mover && length && reach && capture && stands(hop.seat, hop.token, hop.to)
        });
        let change = match self.change {
            Change::Start => self.roll.is_none() && self.moved.is_none(),
            Change::Roll => self.roll.is_some(),
            Change::Move => self.moved.is_some(),
            Change::Retire => !self.retired.is_empty(),
        };
        took_part(self.first) && lists && phase && roll && moved && change
    }
}

impl TryFrom<Record> for Ludo {
    type Error = IllegalMove;

    fn try_from(record: Record) -> Result<Self, IllegalMove> {
        if !record.table.is_valid() || !record.is_consistent() {
            return Err(IllegalMove::NotAllowed);
        }
        let mut game = Self { record, legal: Vec::new() };
        game.refresh();
        Ok(game)
    }
}

impl From<Ludo> for Record {
    fn from(game: Ludo) -> Self {
        game.record
    }
}

impl Ludo {
    /// Neue Partie mit allen Figuren im Hof; `first` würfelt zuerst, danach geht es
    /// reihum in der Reihenfolge von [`Seat::next`].
    ///
    /// `None`, wenn es nicht 2 bis 4 verschiedene Plätze sind, zwei sich nicht
    /// gegenübersitzen oder `first` nicht dazugehört. [`Seat::table`] liefert eine
    /// passende Sitzordnung.
    pub fn new(seats: &[Seat], first: Seat) -> Option<Self> {
        let table = Table::new(seats);
        let distinct = table.participants().count() == seats.len();
        if !distinct || !table.is_valid() || !seats.contains(&first) {
            return None;
        }
        let record = Record {
            first,
            table,
            finished: Vec::new(),
            retired: Vec::new(),
            phase: Phase::Roll { seat: first, attempts: table.attempts(first) },
            roll: None,
            moved: None,
            change: Change::Start,
            steps: 0,
        };
        Some(Self { record, legal: Vec::new() })
    }

    /// Wer diese Partie begonnen hat.
    pub fn first(&self) -> Seat {
        self.record.first
    }

    /// Plätze, die mitspielen oder mitgespielt haben, in Zugrichtung.
    pub fn seats(&self) -> impl Iterator<Item = Seat> + '_ {
        self.record.table.participants()
    }

    /// Platz des Mitspielers mit dieser Nummer ab 0: Die Mitspieler sitzen in der
    /// Reihenfolge von [`Self::seats`], so wie [`Seat::table`] sie verteilt.
    pub fn seat(&self, player: usize) -> Option<Seat> {
        self.seats().nth(player)
    }

    /// Nummer des Mitspielers auf einem Platz; Umkehrung von [`Self::seat`].
    pub fn player(&self, seat: Seat) -> Option<usize> {
        self.seats().position(|taken| taken == seat)
    }

    pub fn state(&self, seat: Seat) -> SeatState {
        match self.record.table.player(seat) {
            Player::Absent => SeatState::Absent,
            Player::Retired => SeatState::Retired,
            Player::Active(_) if self.record.table.is_home(seat) => SeatState::Finished,
            Player::Active(_) => SeatState::Playing,
        }
    }

    /// Wo die Figuren eines Platzes stehen, nach ihrer Nummer; `None`, wenn der Platz
    /// leer oder ausgestiegen ist.
    pub fn tokens(&self, seat: Seat) -> Option<[Place; TOKENS]> {
        Some(self.record.table.tokens(seat)?.map(|progress| seat.place(progress)))
    }

    /// Wo eine einzelne Figur steht.
    pub fn token(&self, seat: Seat, token: u8) -> Option<Place> {
        self.tokens(seat)?.get(usize::from(token)).copied()
    }

    /// Figur auf einem Feld des Rundwegs: Platz und Nummer.
    pub fn occupant(&self, field: u8) -> Option<(Seat, u8)> {
        self.record.table.occupant(field)
    }

    pub fn standing(&self) -> Standing {
        match self.record.phase {
            Phase::Roll { seat, attempts } => {
                Standing::Turn { seat, expected: Expected::Roll { attempts } }
            }
            Phase::Move { seat } => Standing::Turn { seat, expected: Expected::Move },
            Phase::Over => Standing::Over,
        }
    }

    /// Platz am Zug; `None` nach dem Ende.
    pub fn to_move(&self) -> Option<Seat> {
        match self.record.phase {
            Phase::Roll { seat, .. } | Phase::Move { seat } => Some(seat),
            Phase::Over => None,
        }
    }

    pub fn is_over(&self) -> bool {
        self.record.phase == Phase::Over
    }

    /// Der letzte Wurf. Er bleibt stehen, bis wieder gewürfelt wird, auch wenn
    /// inzwischen ein anderer am Zug ist: So sehen alle, womit jemand aussetzen musste.
    pub fn last_roll(&self) -> Option<Roll> {
        self.record.roll
    }

    /// Der zuletzt ausgeführte Zug, auch wenn sein Platz inzwischen ausgestiegen ist.
    pub fn last_move(&self) -> Option<LegalMove> {
        self.record.moved.map(LegalMove::from)
    }

    pub fn last_change(&self) -> Change {
        self.record.change
    }

    /// Erlaubte Züge für den letzten Wurf, aufsteigend nach der Nummer der Figur;
    /// leer, solange gewürfelt werden muss, und nach dem Ende.
    pub fn legal_moves(&self) -> impl Iterator<Item = LegalMove> + '_ {
        self.legal.iter().copied().map(LegalMove::from)
    }

    /// Erlaubter Zug einer Figur des Platzes am Zug.
    pub fn legal_move(&self, token: u8) -> Option<LegalMove> {
        self.legal_moves().find(|candidate| candidate.token == token)
    }

    /// Rang eines Platzes ab 1, sobald er feststeht: im Ziel nach der Reihenfolge der
    /// Ankunft, für Ausgestiegene der jeweils letzte noch offene Rang, am Ende auch
    /// für den, der übrig bleibt.
    pub fn place(&self, seat: Seat) -> Option<u8> {
        let record = &self.record;
        let position = |list: &[Seat]| list.iter().position(|&entry| entry == seat);
        let place = if let Some(arrival) = position(&record.finished) {
            arrival + 1
        } else if let Some(exit) = position(&record.retired) {
            record.table.participants().count().saturating_sub(exit)
        } else if self.is_over() && self.state(seat) == SeatState::Playing {
            record.finished.len() + 1
        } else {
            return None;
        };
        Some(place as u8)
    }

    /// Alle Plätze, deren Rang feststeht, vom Sieger an; vollständig nach dem Ende.
    pub fn ranking(&self) -> Vec<Seat> {
        let mut ranked: Vec<(u8, Seat)> =
            self.seats().filter_map(|seat| Some((self.place(seat)?, seat))).collect();
        ranked.sort_by_key(|&(place, _)| place);
        ranked.into_iter().map(|(_, seat)| seat).collect()
    }

    /// Ausgestiegene Plätze in der Reihenfolge ihres Ausstiegs.
    pub fn retired(&self) -> &[Seat] {
        &self.record.retired
    }

    /// Zähler, der sich mit jeder Änderung des Stands um eins erhöht: Wurf, Zug und
    /// Ausstieg. Daran erkennt der Empfänger verspätete und doppelte Aufträge; er
    /// entspricht `turn()` der anderen Spiele. Nach 65535 beginnt er wieder bei 0.
    pub fn step(&self) -> u16 {
        self.record.steps
    }

    /// Einfacher, sinnvoller Vorschlag für den Platz am Zug: würfeln, wenn das dran
    /// ist, sonst der Reihe nach lieber schlagen, den Hof verlassen, in die Zielreihe
    /// einziehen, die am stärksten bedrohte Figur retten, die vorderste Figur ziehen.
    /// Bei Gleichstand die Figur mit der kleinsten Nummer. `None` nach dem Ende.
    pub fn suggest(&self) -> Option<Action> {
        let table = &self.record.table;
        match self.record.phase {
            Phase::Roll { .. } => Some(Action::Roll),
            Phase::Move { .. } => {
                let rank = |hop: &Hop| {
                    let shown = LegalMove::from(*hop);
                    let class = if shown.is_capture() {
                        3
                    } else if shown.leaves_yard() {
                        2
                    } else {
                        u8::from(shown.enters_home())
                    };
                    let relief = i16::from(table.danger(hop.seat, hop.from))
                        - i16::from(table.danger(hop.seat, hop.to));
                    (class, relief, hop.to)
                };
                // `max_by_key` nimmt den letzten der Besten, also rückwärts suchen.
                let best = self.legal.iter().rev().max_by_key(|&hop| rank(hop))?;
                Some(Action::Move { token: best.token })
            }
            Phase::Over => None,
        }
    }

    /// Führt einen Auftrag aus. Bei einem Fehler bleibt der Stand unverändert.
    ///
    /// `die` ist eine frische, zufällige Augenzahl von 1 bis 6, die der Aufrufer bei
    /// **jedem** Aufruf neu auswürfelt, gleich welcher Auftrag es ist. Verwendet wird
    /// sie nur für [`Action::Roll`], sonst verfällt sie. So liegt der Zufall allein
    /// beim Rechner, der das Spiel ausrichtet, und nie im übertragenen Stand. Eine
    /// andere Zahl wird bei jedem Auftrag abgelehnt.
    ///
    /// Würfeln und ziehen darf nur der Platz am Zug, aussteigen jeder. Wer nach
    /// seinem Wurf nicht ziehen kann, setzt von selbst aus.
    pub fn play(&mut self, seat: Seat, action: Action, die: u8) -> Result<(), IllegalMove> {
        if !(1..=SIX).contains(&die) {
            return Err(IllegalMove::NotAllowed);
        }
        match (self.record.phase, action) {
            (_, Action::Retire) => self.retire(seat),
            (Phase::Over, _) => Err(IllegalMove::GameOver),
            (Phase::Roll { seat: turn, .. } | Phase::Move { seat: turn }, _) if turn != seat => {
                Err(IllegalMove::NotYourTurn)
            }
            (Phase::Roll { attempts, .. }, Action::Roll) => {
                self.roll(seat, attempts, die);
                Ok(())
            }
            (Phase::Move { .. }, Action::Move { token }) => self.advance(token),
            (Phase::Roll { .. } | Phase::Move { .. }, _) => Err(IllegalMove::NotAllowed),
        }
    }

    /// Nimmt einen Platz aus der laufenden Partie, etwa weil sein Spieler gegangen
    /// ist: Seine Figuren verschwinden, er erhält den letzten noch offenen Rang, und
    /// war er am Zug, ist der Nächste dran. Bleibt nur einer übrig, endet die Partie.
    ///
    /// Wer schon im Ziel ist, behält Rang und Figuren und kann nicht mehr aussteigen.
    pub fn retire(&mut self, seat: Seat) -> Result<(), IllegalMove> {
        if self.is_over() {
            return Err(IllegalMove::GameOver);
        }
        if self.state(seat) != SeatState::Playing {
            return Err(IllegalMove::NotAllowed);
        }
        self.record.table.set(seat, Player::Retired);
        self.record.retired.push(seat);
        self.record.phase = match self.record.phase {
            _ if self.is_decided() => Phase::Over,
            Phase::Roll { seat: turn, .. } | Phase::Move { seat: turn } if turn == seat => {
                self.turn_of(self.after(seat))
            }
            phase => phase,
        };
        self.commit(Change::Retire);
        Ok(())
    }

    fn roll(&mut self, seat: Seat, attempts: u8, die: u8) {
        self.record.roll = Some(Roll { seat, value: die });
        self.record.phase = if !self.record.table.legal(seat, die).is_empty() {
            Phase::Move { seat }
        } else if die == SIX {
            // Die Sechs gewährt den nächsten Wurf, auch wenn sie keinen Zug erlaubt.
            self.turn_of(seat)
        } else if attempts > 1 {
            Phase::Roll { seat, attempts: attempts - 1 }
        } else {
            self.turn_of(self.after(seat))
        };
        self.commit(Change::Roll);
    }

    fn advance(&mut self, token: u8) -> Result<(), IllegalMove> {
        let hop = self.legal.iter().copied().find(|hop| hop.token == token);
        let hop = hop.ok_or(IllegalMove::NotAllowed)?;
        let again = self.record.roll.is_some_and(|roll| roll.value == SIX);
        self.record.table.apply(hop);
        self.record.moved = Some(hop);
        let arrived = self.record.table.is_home(hop.seat);
        if arrived {
            self.record.finished.push(hop.seat);
        }
        self.record.phase = if self.is_decided() {
            Phase::Over
        } else if again && !arrived {
            self.turn_of(hop.seat)
        } else {
            self.turn_of(self.after(hop.seat))
        };
        self.commit(Change::Move);
        Ok(())
    }

    /// Ob nur noch ein Platz um seinen Rang spielt.
    fn is_decided(&self) -> bool {
        self.record.table.contenders().count() <= 1
    }

    /// Der nächste Platz in Zugrichtung, der noch um seinen Rang spielt.
    fn after(&self, seat: Seat) -> Seat {
        let table = &self.record.table;
        let mut order = Seat::ALL.into_iter().cycle().skip(seat.index() + 1).take(Seat::ALL.len());
        order.find(|&next| table.contenders().any(|contender| contender == next)).unwrap_or(seat)
    }

    /// Beginn eines Wurfs mit allen Versuchen, die dem Platz gerade zustehen.
    fn turn_of(&self, seat: Seat) -> Phase {
        Phase::Roll { seat, attempts: self.record.table.attempts(seat) }
    }

    fn commit(&mut self, change: Change) {
        self.record.change = change;
        self.record.steps = self.record.steps.wrapping_add(1);
        self.refresh();
    }

    /// Bestimmt nach jeder Änderung die Züge, die gerade erlaubt sind. Steigt ein
    /// anderer aus, bleiben es dieselben Züge, nur schlagen sie niemanden mehr.
    fn refresh(&mut self) {
        self.legal = match (self.record.phase, self.record.roll) {
            (Phase::Move { seat }, Some(roll)) => self.record.table.legal(seat, roll.value),
            _ => Vec::new(),
        };
    }
}
