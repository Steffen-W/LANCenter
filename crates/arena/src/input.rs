//! Eingaben der Arena: Übertragung und Puffer beim ausrichtenden Rechner.

use std::collections::VecDeque;

use serde::{Deserialize, Serialize};

/// So viele der letzten Eingaben enthält jedes Paket höchstens. Dadurch
/// überbrückt das nächste Paket den Verlust seiner Vorgänger.
pub const MAX_INPUTS_PER_PACKET: usize = 12;

/// Gewünschte Bewegung während eines Simulationsschritts, dazu der Wunsch, eine
/// Bombe zu legen.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Input {
    x: i8,
    y: i8,
    bomb: bool,
}

impl Input {
    const FULL: f32 = i8::MAX as f32;

    /// Richtungstasten.
    #[expect(clippy::fn_params_excessive_bools, reason = "vier Richtungstasten")]
    pub fn new(up: bool, down: bool, left: bool, right: bool) -> Self {
        let axis = |negative, positive| f32::from(i8::from(positive) - i8::from(negative));
        Self::towards(axis(left, right), axis(up, down))
    }

    /// Beliebige Richtung. Die Länge bestimmt das Tempo, ab 1 ist es das volle.
    pub fn towards(x: f32, y: f32) -> Self {
        let (x, y) = limited(x, y);
        Self { x: (x * Self::FULL).round() as i8, y: (y * Self::FULL).round() as i8, bomb: false }
    }

    /// Legt in diesem Schritt zusätzlich eine Bombe auf die eigene Kachel, sofern die
    /// Regeln es erlauben. Jede Eingabe wird genau einmal ausgeführt: Für eine Bombe
    /// je Tastendruck also nur die erste Eingabe nach dem Druck so kennzeichnen.
    pub fn with_bomb(self, bomb: bool) -> Self {
        Self { bomb, ..self }
    }

    pub fn bomb(self) -> bool {
        self.bomb
    }

    /// Bewegungsrichtung mit einer Länge von höchstens 1. Das gilt auch für
    /// manipulierte Werte aus dem Netz.
    pub fn direction(self) -> (f32, f32) {
        limited(f32::from(self.x) / Self::FULL, f32::from(self.y) / Self::FULL)
    }
}

fn limited(x: f32, y: f32) -> (f32, f32) {
    let length = x.hypot(y).max(1.0);
    (x / length, y / length)
}

/// Die letzten Eingaben eines Mitspielers, aufsteigend nach Schritt geordnet.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct InputPacket {
    /// Laufende Nummer der letzten Eingabe in `inputs`.
    pub newest: u32,
    pub inputs: Vec<Input>,
}

/// Eingabepuffer des ausrichtenden Rechners für einen Spieler.
///
/// Er sortiert Wiederholungen aus und begrenzt das Tempo: Im Mittel wird
/// höchstens eine Eingabe pro Schritt ausgeführt. Ein manipulierter Client kann
/// sich durch zusätzliche Pakete also keinen Geschwindigkeitsvorteil verschaffen.
#[derive(Debug, Default)]
pub struct InputQueue {
    queue: VecDeque<(u32, Input)>,
    last_queued: u32,
    last_applied: u32,
    credit: u32,
}

impl InputQueue {
    /// Mehr gepufferte Eingaben wären nur zusätzliche Verzögerung.
    const MAX_QUEUED: usize = 12;
    /// Ab dieser Länge wird ein Rückstand zügig abgebaut.
    const CATCH_UP_ABOVE: usize = 3;
    const MAX_CREDIT: u32 = 12;

    pub fn push(&mut self, packet: &InputPacket) {
        if packet.inputs.len() > MAX_INPUTS_PER_PACKET {
            return;
        }
        for (age, input) in packet.inputs.iter().rev().enumerate().rev() {
            let Some(sequence) = packet.newest.checked_sub(age as u32) else {
                continue;
            };
            if sequence > self.last_queued {
                self.queue.push_back((sequence, *input));
                self.last_queued = sequence;
            }
        }
        while self.queue.len() > Self::MAX_QUEUED {
            self.queue.pop_front();
        }
    }

    /// Liefert die Eingaben für den aktuellen Simulationsschritt (0 bis 2).
    pub fn take_for_tick(&mut self) -> impl Iterator<Item = Input> + use<> {
        self.credit = (self.credit + 1).min(Self::MAX_CREDIT);
        let wanted = if self.queue.len() > Self::CATCH_UP_ABOVE { 2 } else { 1 };
        let mut taken = [None; 2];
        for slot in taken.iter_mut().take(wanted) {
            if self.credit == 0 {
                break;
            }
            let Some((sequence, input)) = self.queue.pop_front() else {
                break;
            };
            self.credit -= 1;
            self.last_applied = sequence;
            *slot = Some(input);
        }
        taken.into_iter().flatten()
    }

    /// Nummer der zuletzt ausgeführten Eingabe.
    pub fn last_applied(&self) -> u32 {
        self.last_applied
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn right() -> Input {
        Input::new(false, false, false, true)
    }

    fn packet(newest: u32, count: usize) -> InputPacket {
        InputPacket { newest, inputs: vec![right(); count] }
    }

    #[test]
    fn opposite_directions_cancel_and_diagonals_are_normalised() {
        assert_eq!(Input::new(true, true, true, true).direction(), (0.0, 0.0));
        let (x, y) = Input::new(true, false, true, false).direction();
        assert!((x.hypot(y) - 1.0).abs() < 0.01);
    }

    #[test]
    fn no_input_is_faster_than_full_speed() {
        let manipulated = Input { x: i8::MIN, y: i8::MIN, bomb: false };
        for input in [manipulated, Input::towards(500.0, -3.0), Input::towards(-0.8, 0.8)] {
            let (x, y) = input.direction();
            assert!(x.hypot(y) <= 1.0 + 1e-6, "{input:?}");
        }
        let (x, y) = Input::towards(0.5, 0.0).direction();
        assert!((x - 0.5).abs() < 0.01 && y == 0.0, "langsamer geht");
        assert_eq!(Input::towards(f32::NAN, 0.0), Input::default());
    }

    #[test]
    fn the_bomb_flag_leaves_the_direction_alone() {
        let input = right().with_bomb(true);
        assert!(input.bomb() && !right().bomb());
        assert_eq!(input.direction(), right().direction());
    }

    #[test]
    fn repeated_and_reordered_packets_apply_each_input_once() {
        let mut queue = InputQueue::default();
        queue.push(&packet(3, 3));
        queue.push(&packet(3, 3));
        queue.push(&packet(2, 2));
        let applied: usize = (0..20).map(|_| queue.take_for_tick().count()).sum();
        assert_eq!(applied, 3);
        assert_eq!(queue.last_applied(), 3);
    }

    #[test]
    fn lost_packet_is_covered_by_the_next_one() {
        let mut queue = InputQueue::default();
        queue.push(&packet(1, 1));
        queue.push(&packet(4, 4));
        let applied: usize = (0..20).map(|_| queue.take_for_tick().count()).sum();
        assert_eq!(applied, 4);
    }

    #[test]
    fn flooding_gives_no_speed_advantage() {
        let mut queue = InputQueue::default();
        let ticks = 600;
        let mut applied = 0;
        for tick in 1..=ticks {
            queue.push(&packet(tick * 10, 10));
            applied += queue.take_for_tick().count();
        }
        assert!(applied <= ticks as usize);
    }

    #[test]
    fn hostile_sequence_numbers_do_not_panic() {
        let mut queue = InputQueue::default();
        queue.push(&packet(0, MAX_INPUTS_PER_PACKET));
        queue.push(&packet(u32::MAX, MAX_INPUTS_PER_PACKET));
        queue.push(&packet(u32::MAX, 5000));
        assert!(queue.take_for_tick().count() <= 2);
    }
}
