//! Eingaben der Arena.

use lancenter_realtime::Direction;
use serde::{Deserialize, Serialize};

pub type InputPacket = lancenter_realtime::InputPacket<Input>;
pub type InputQueue = lancenter_realtime::InputQueue<Input>;

/// Gewünschte Bewegung während eines Simulationsschritts, dazu der Wunsch, eine
/// Bombe zu legen.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Input {
    direction: Direction,
    bomb: bool,
}

impl Input {
    /// Richtungstasten.
    #[expect(clippy::fn_params_excessive_bools, reason = "vier Richtungstasten")]
    pub fn new(up: bool, down: bool, left: bool, right: bool) -> Self {
        let axis = |negative, positive| f32::from(i8::from(positive) - i8::from(negative));
        Self::towards(axis(left, right), axis(up, down))
    }

    /// Beliebige Richtung. Die Länge bestimmt das Tempo, ab 1 ist es das volle.
    pub fn towards(x: f32, y: f32) -> Self {
        Self { direction: Direction::new(x, y), bomb: false }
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

    /// Bewegungsrichtung, höchstens 1 lang.
    pub fn direction(self) -> (f32, f32) {
        self.direction.vector()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn opposite_directions_cancel_and_diagonals_are_normalised() {
        assert_eq!(Input::new(true, true, true, true).direction(), (0.0, 0.0));
        let (x, y) = Input::new(true, false, true, false).direction();
        assert!((x.hypot(y) - 1.0).abs() < 0.01);
    }

    #[test]
    fn the_bomb_flag_leaves_the_direction_alone() {
        let right = Input::new(false, false, false, true);
        let input = right.with_bomb(true);
        assert!(input.bomb() && !right.bomb());
        assert_eq!(input.direction(), right.direction());
    }
}
