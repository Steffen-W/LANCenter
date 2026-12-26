//! Verbesserungen, die sich jeder Spieler in den Pausen aussucht.

use lancenter_realtime::Rng;
use serde::{Deserialize, Serialize};

use crate::{PLAYER_SPEED, PlayerId};

/// So viele Karten liegen höchstens zur Auswahl.
pub const MAX_CARDS: usize = 3;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Upgrade {
    /// Mehr Schaden mit Schüssen.
    Damage,
    /// Kürzere Pausen zwischen Schüssen.
    FireRate,
    /// Weniger Schaden durch Treffer.
    Armor,
    /// Höheres Fahrtempo.
    Speed,
    /// Leben kommt früher und schneller zurück.
    Repair,
}

impl Upgrade {
    pub const ALL: [Self; 5] =
        [Self::Damage, Self::FireRate, Self::Armor, Self::Speed, Self::Repair];
    pub const MAX_LEVEL: u8 = 5;

    fn shift(self) -> u32 {
        self as u32 * 3
    }
}

/// Erreichte Stufen, je Verbesserung drei Bits.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Upgrades(u16);

impl Upgrades {
    pub fn level(self, upgrade: Upgrade) -> u8 {
        ((self.0 >> upgrade.shift() & 7) as u8).min(Upgrade::MAX_LEVEL)
    }

    pub(crate) fn raise(&mut self, upgrade: Upgrade) {
        if self.level(upgrade) < Upgrade::MAX_LEVEL {
            self.0 += 1 << upgrade.shift();
        }
    }

    /// Karten für einen Spieler in dieser Pause, ohne bereits ausgereizte Verbesserungen.
    /// Sie folgen allein aus den Argumenten und müssen deshalb nicht verschickt werden.
    pub(crate) fn offer(self, round: u16, wave: u16, id: PlayerId) -> Vec<Upgrade> {
        let seed = u64::from(round) << 24 | u64::from(wave) << 8 | u64::from(id.0);
        let mut rng = Rng::new(seed);
        let mut open: Vec<_> = Upgrade::ALL
            .into_iter()
            .filter(|&upgrade| self.level(upgrade) < Upgrade::MAX_LEVEL)
            .collect();
        while open.len() > MAX_CARDS {
            open.remove(rng.draw() as usize % open.len());
        }
        open
    }

    fn scaled(self, upgrade: Upgrade, per_level: f32) -> f32 {
        1.0 + per_level * f32::from(self.level(upgrade))
    }

    /// Faktor auf den Schaden jedes Geschosses.
    pub(crate) fn damage(self) -> f32 {
        self.scaled(Upgrade::Damage, 0.15)
    }

    /// Verkürzt die Pause zwischen zwei Schüssen.
    pub fn pause_ticks(self, ticks: u8) -> u8 {
        (f32::from(ticks) * self.scaled(Upgrade::FireRate, -0.08)).round() as u8
    }

    /// Was von einem Treffer übrig bleibt.
    pub(crate) fn absorb(self, damage: u8) -> u8 {
        (f32::from(damage) * self.scaled(Upgrade::Armor, -0.1)).ceil() as u8
    }

    /// Fahrtempo in Kacheln pro Sekunde.
    pub(crate) fn speed(self) -> f32 {
        PLAYER_SPEED * self.scaled(Upgrade::Speed, 0.06)
    }

    /// Verkürzt die Zeiten, nach denen Leben zurückkommt.
    pub(crate) fn repair_ticks(self, ticks: u16) -> u16 {
        (f32::from(ticks) * self.scaled(Upgrade::Repair, -0.14)).round() as u16
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn levels_are_independent_and_limited() {
        let mut upgrades = Upgrades::default();
        for _ in 0..9 {
            upgrades.raise(Upgrade::Armor);
        }
        upgrades.raise(Upgrade::Speed);
        let levels = Upgrade::ALL.map(|upgrade| upgrades.level(upgrade));
        assert_eq!(levels, [0, 0, Upgrade::MAX_LEVEL, 1, 0]);
        assert!(upgrades.speed() > PLAYER_SPEED && upgrades.absorb(20) == 10);
        assert_eq!(upgrades.pause_ticks(20), 20);
        let forged = Upgrades(u16::MAX);
        assert!(Upgrade::ALL.iter().all(|&upgrade| forged.level(upgrade) == Upgrade::MAX_LEVEL));
        assert!(forged.pause_ticks(6) > 0 && forged.repair_ticks(12) > 0);
    }

    #[test]
    fn cards_differ_between_players_and_leave_out_what_is_complete() {
        let mut upgrades = Upgrades::default();
        let offers: Vec<_> = (0..8).map(|id| upgrades.offer(1, 2, PlayerId(id))).collect();
        assert!(offers.iter().all(|cards| cards.len() == MAX_CARDS));
        assert!(offers.iter().any(|cards| *cards != offers[0]));
        for upgrade in &Upgrade::ALL[..4] {
            (0..Upgrade::MAX_LEVEL).for_each(|_| upgrades.raise(*upgrade));
        }
        assert_eq!(upgrades.offer(1, 2, PlayerId(0)), [Upgrade::Repair]);
    }
}
