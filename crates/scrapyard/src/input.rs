//! Eingaben eines Wachroboters.

use lancenter_realtime::Direction;
use serde::{Deserialize, Serialize};

use crate::Weapon;

pub type InputPacket = lancenter_realtime::InputPacket<Input>;
pub type InputQueue = lancenter_realtime::InputQueue<Input>;

/// Was ein Spieler während eines Simulationsschritts will.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct Input {
    direction: Direction,
    /// Wie [`crate::PlayerState::aim`].
    pub aim: u8,
    pub fire: bool,
    pub weapon: Weapon,
}

impl Default for Input {
    fn default() -> Self {
        Self { direction: Direction::default(), aim: 0, fire: false, weapon: Weapon::Riveter }
    }
}

impl Input {
    /// Laufrichtung. Die Länge bestimmt das Tempo, ab 1 ist es das volle.
    pub fn towards(x: f32, y: f32) -> Self {
        Self { direction: Direction::new(x, y), ..Self::default() }
    }

    /// Blickrichtung im Bogenmaß, siehe [`crate::PlayerState::facing`].
    pub fn aiming(self, angle: f32) -> Self {
        let steps = (angle / std::f32::consts::TAU * 256.0).round().rem_euclid(256.0);
        Self { aim: steps as u8, ..self }
    }

    pub fn firing(self, fire: bool) -> Self {
        Self { fire, ..self }
    }

    pub fn holding(self, weapon: Weapon) -> Self {
        Self { weapon, ..self }
    }

    /// Laufrichtung, höchstens 1 lang.
    pub fn direction(self) -> (f32, f32) {
        self.direction.vector()
    }
}

#[cfg(test)]
mod tests {
    use std::f32::consts::{PI, TAU};

    use super::*;

    #[test]
    fn aim_fire_and_weapon_leave_the_direction_alone() {
        let right = Input::towards(1.0, 0.0);
        let input = right.aiming(PI).firing(true).holding(Weapon::Mine);
        assert_eq!((input.aim, input.fire, input.weapon), (128, true, Weapon::Mine));
        assert_eq!(input.direction(), right.direction());
    }

    #[test]
    fn every_angle_becomes_a_step() {
        let aim = |angle| Input::default().aiming(angle).aim;
        assert_eq!(aim(-PI / 2.0), 192);
        assert_eq!(aim(TAU - 1e-4), 0, "läuft rund");
        assert_eq!(aim(f32::NAN), 0);
        assert_eq!(aim(f32::INFINITY), 0);
    }
}
