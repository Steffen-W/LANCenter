//! Figuren auf dem Brett und die Züge, die ein Wurf erlaubt.

use serde::{Deserialize, Serialize};

use super::seat::{GOAL, LAP, Place, RING, START, Seat, TOKENS, YARD};

/// Höchste Augenzahl; sie holt Figuren aus dem Hof und gewährt einen weiteren Wurf.
pub const SIX: u8 = 6;
/// Würfe für den, der ohne Sechs nicht ziehen könnte.
pub const ATTEMPTS: u8 = 3;

/// Erlaubter oder ausgeführter Zug mit allem, was eine Darstellung für Markierung und
/// Bewegung braucht.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct LegalMove {
    pub seat: Seat,
    /// Nummer der Figur, 0 bis 3.
    pub token: u8,
    pub from: Place,
    pub to: Place,
    /// Geschlagene Figur, die in ihren Hof zurückkehrt: Platz und Nummer. Sie stand
    /// auf dem Zielfeld.
    pub captured: Option<(Seat, u8)>,
}

impl LegalMove {
    pub fn is_capture(self) -> bool {
        self.captured.is_some()
    }

    /// Ob die Figur den Hof verlässt.
    pub fn leaves_yard(self) -> bool {
        self.from == Place::Yard
    }

    /// Ob die Figur vom Rundweg in die Zielreihe einzieht.
    pub fn enters_home(self) -> bool {
        matches!((self.from, self.to), (Place::Ring(_), Place::Home(_)))
    }

    /// Felder, die die Figur nacheinander betritt; das letzte ist das Ziel.
    pub fn path(self) -> impl Iterator<Item = Place> {
        let (from, to) = (self.seat.progress(self.from), self.seat.progress(self.to));
        (from.saturating_add(1)..=to).map(move |progress| self.seat.place(progress))
    }
}

/// Zug in Schritten auf dem Weg seines Platzes; so wird er auch übertragen.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub(super) struct Hop {
    pub(super) seat: Seat,
    pub(super) token: u8,
    pub(super) from: u8,
    pub(super) to: u8,
    pub(super) captured: Option<(Seat, u8)>,
}

impl From<Hop> for LegalMove {
    fn from(hop: Hop) -> Self {
        Self {
            seat: hop.seat,
            token: hop.token,
            from: hop.seat.place(hop.from),
            to: hop.seat.place(hop.to),
            captured: hop.captured,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub(super) enum Player {
    /// Der Platz war nie besetzt.
    Absent,
    /// Schritte jeder Figur, siehe [`Seat::place`].
    Active([u8; TOKENS]),
    /// Ausgestiegen; die Figuren sind vom Brett genommen.
    Retired,
}

/// Die Figuren aller Plätze.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub(super) struct Table([Player; 4]);

impl Table {
    /// Alle Figuren der genannten Plätze im Hof.
    pub(super) fn new(seats: &[Seat]) -> Self {
        let mut table = Self([Player::Absent; 4]);
        for &seat in seats {
            table.set(seat, Player::Active([YARD; TOKENS]));
        }
        table
    }

    pub(super) fn player(&self, seat: Seat) -> Player {
        self.0.get(seat.index()).copied().unwrap_or(Player::Absent)
    }

    pub(super) fn set(&mut self, seat: Seat, player: Player) {
        if let Some(slot) = self.0.get_mut(seat.index()) {
            *slot = player;
        }
    }

    /// Schritte der Figuren eines Platzes, der noch mitspielt.
    pub(super) fn tokens(&self, seat: Seat) -> Option<[u8; TOKENS]> {
        match self.player(seat) {
            Player::Active(tokens) => Some(tokens),
            Player::Absent | Player::Retired => None,
        }
    }

    /// Plätze, die je mitgespielt haben.
    pub(super) fn participants(&self) -> impl Iterator<Item = Seat> + '_ {
        Seat::ALL.into_iter().filter(|&seat| self.player(seat) != Player::Absent)
    }

    /// Ob alle Figuren des Platzes im Ziel stehen.
    pub(super) fn is_home(&self, seat: Seat) -> bool {
        self.tokens(seat).is_some_and(|tokens| tokens.iter().all(|&progress| progress > LAP))
    }

    /// Plätze, die noch um eine Platzierung spielen.
    pub(super) fn contenders(&self) -> impl Iterator<Item = Seat> + '_ {
        Seat::ALL.into_iter().filter(|&seat| self.tokens(seat).is_some() && !self.is_home(seat))
    }

    /// Figur auf einem Feld des Rundwegs: Platz und Nummer.
    pub(super) fn occupant(&self, field: u8) -> Option<(Seat, u8)> {
        Seat::ALL.into_iter().filter(|_| field < RING).find_map(|seat| {
            let progress = seat.progress(Place::Ring(field));
            let token = self.tokens(seat)?.iter().position(|&at| at == progress)?;
            Some((seat, token as u8))
        })
    }

    /// Ob der Stand auf einem Brett vorkommen kann: 2 bis 4 Plätze, zu zweit einander
    /// gegenüber, und nirgends zwei Figuren auf einem Feld.
    pub(super) fn is_valid(&self) -> bool {
        let seated = match self.participants().count() {
            2 => self.participants().all(|seat| self.player(seat.opposite()) != Player::Absent),
            players => (3..=4).contains(&players),
        };
        // Belegte Felder als Bits; ein Feld, das schon belegt ist, verdirbt den Stand.
        let claim = |taken: &mut u64, field: u8| {
            let bit = 1u64.checked_shl(field.into()).unwrap_or(0);
            let free = bit != 0 && *taken & bit == 0;
            *taken |= bit;
            free
        };
        let mut ring = 0;
        let placed = Seat::ALL.into_iter().all(|seat| {
            let mut own = 0;
            self.tokens(seat).unwrap_or([YARD; TOKENS]).into_iter().all(|progress| {
                progress == YARD
                    || progress <= GOAL
                        && claim(&mut own, progress)
                        && match seat.place(progress) {
                            Place::Ring(field) => claim(&mut ring, field),
                            Place::Yard | Place::Home(_) => true,
                        }
            })
        });
        seated && placed
    }

    /// Erlaubte Züge eines Platzes für eine Augenzahl.
    pub(super) fn legal(&self, seat: Seat, die: u8) -> Vec<Hop> {
        let Some(tokens) = self.tokens(seat) else { return Vec::new() };
        if !(1..=SIX).contains(&die) {
            return Vec::new();
        }
        let own = |progress: u8| tokens.contains(&progress);
        let mut hops: Vec<Hop> = (0u8..)
            .zip(tokens)
            .filter_map(|(token, from)| {
                let to = match from {
                    YARD if die == SIX => START,
                    YARD => return None,
                    _ => from.saturating_add(die),
                };
                // Auf dem Rundweg darf übersprungen werden, in der Zielreihe nicht.
                let free = to <= GOAL
                    && !own(to)
                    && (from.max(LAP).saturating_add(1)..to).all(|step| !own(step));
                free.then(|| Hop { seat, token, from, to, captured: self.victim(seat, to) })
            })
            .collect();
        // Solange Figuren im Hof warten, geht zuerst das Herauskommen vor, dann das
        // Räumen des Startfelds. Wer dazu nicht ziehen kann, zieht frei.
        if own(YARD) {
            for duty in [YARD, START] {
                if hops.iter().any(|hop| hop.from == duty) {
                    hops.retain(|hop| hop.from == duty);
                    break;
                }
            }
        }
        hops
    }

    /// Fremde Figur, die ein Zug auf dieses Feld schlägt.
    fn victim(&self, seat: Seat, to: u8) -> Option<(Seat, u8)> {
        let Place::Ring(field) = seat.place(to) else { return None };
        self.occupant(field).filter(|&(owner, _)| owner != seat)
    }

    /// Würfe, die dem Platz zustehen: drei, wenn keine Figur auf dem Rundweg steht
    /// und in der Zielreihe keine mehr vorrücken kann, sonst einer.
    pub(super) fn attempts(&self, seat: Seat) -> u8 {
        // Springen gilt in der Zielreihe nicht: Dort rückt nur vor, wer das nächste
        // Feld frei hat.
        let waits = self.tokens(seat).is_some_and(|tokens| {
            tokens.iter().all(|&progress| {
                let done = progress == GOAL || tokens.contains(&progress.saturating_add(1));
                progress == YARD || progress > LAP && done
            })
        });
        if waits { ATTEMPTS } else { 1 }
    }

    pub(super) fn apply(&mut self, hop: Hop) {
        self.put(hop.seat, hop.token, hop.to);
        if let Some((seat, token)) = hop.captured {
            self.put(seat, token, YARD);
        }
    }

    fn put(&mut self, seat: Seat, token: u8, progress: u8) {
        let slot = self.0.get_mut(seat.index()).and_then(|player| match player {
            Player::Active(tokens) => tokens.get_mut(usize::from(token)),
            Player::Absent | Player::Retired => None,
        });
        if let Some(slot) = slot {
            *slot = progress;
        }
    }

    /// Wie viele fremde Figuren eine Figur des Platzes nach so vielen Schritten mit
    /// einem Wurf schlagen könnten, vom Rundweg aus oder aus dem Hof heraus.
    pub(super) fn danger(&self, seat: Seat, progress: u8) -> u8 {
        let Place::Ring(field) = seat.place(progress) else { return 0 };
        let rivals = Seat::ALL.into_iter().filter(|&owner| owner != seat);
        rivals
            .filter_map(|owner| Some((owner, self.tokens(owner)?)))
            .map(|(owner, tokens)| {
                let chasers = tokens.iter().filter(|&&from| {
                    let Place::Ring(at) = owner.place(from) else { return false };
                    // Der Verfolger biegt vorher ab, wenn sein Rundweg dazwischen endet.
                    let gap = (field + RING - at) % RING;
                    (1..=SIX).contains(&gap) && from + gap <= LAP
                });
                let waiting = owner.start_field() == field && tokens.contains(&YARD);
                chasers.count() as u8 + u8::from(waiting)
            })
            .sum()
    }
}
