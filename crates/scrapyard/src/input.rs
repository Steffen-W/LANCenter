//! Eingaben eines Wachroboters.

use lancenter_realtime::Direction;
use serde::{Deserialize, Serialize};

use crate::{Weapon, state::steps};

pub type InputPacket = lancenter_realtime::InputPacket<Input>;
pub type InputQueue = lancenter_realtime::InputQueue<Input>;

/// Was ein Spieler außer fahren und zielen tut.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum Action {
    #[default]
    Idle,
    /// Feuert oder stellt hin, je nach gewählter Waffe.
    Fire,
    /// Stellt das getragene Geschütz auf; ohne eines wirkt es wie [`Self::Fire`] mit einer
    /// Waffe zum Hinstellen.
    Place,
    /// Wirft eine Granate.
    Throw,
    /// Nimmt in der Pause die Karte mit dieser Nummer, gezählt ab 0.
    Choose(u8),
}

/// Was ein Spieler während eines Simulationsschritts will.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct Input {
    direction: Direction,
    /// Wie [`crate::PlayerState::aim`].
    pub aim: u8,
    pub action: Action,
    pub weapon: Weapon,
}

impl Default for Input {
    fn default() -> Self {
        Self {
            direction: Direction::default(),
            aim: 0,
            action: Action::Idle,
            weapon: Weapon::Riveter,
        }
    }
}

impl Input {
    /// Laufrichtung. Die Länge bestimmt das Tempo, ab 1 ist es das volle.
    pub fn towards(x: f32, y: f32) -> Self {
        Self { direction: Direction::new(x, y), ..Self::default() }
    }

    /// Blickrichtung im Bogenmaß, siehe [`crate::PlayerState::facing`].
    pub fn aiming(self, angle: f32) -> Self {
        Self { aim: steps(angle), ..self }
    }

    pub fn acting(self, action: Action) -> Self {
        Self { action, ..self }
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
    fn aim_action_and_weapon_leave_the_direction_alone() {
        let right = Input::towards(1.0, 0.0);
        let input = right.aiming(PI).acting(Action::Throw).holding(Weapon::Mine);
        assert_eq!((input.aim, input.action, input.weapon), (128, Action::Throw, Weapon::Mine));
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
