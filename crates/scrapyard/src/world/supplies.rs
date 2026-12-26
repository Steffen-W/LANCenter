//! Munitionskisten und Superkisten.

use super::{World, is_boss_wave};
use crate::{Bonus, BonusKind, EventKind, MAX_CRATES, Phase, PlayerId, TICK_RATE, Tile, Weapon};

/// Eine geleerte Kiste ist nach 15 s ersetzt.
pub(super) const CRATE_TICKS: u16 = 15 * TICK_RATE as u16;
/// Ab dieser Welle erscheint je Welle eine Superkiste, frühestens nach 3 s und spätestens
/// nach 10 s.
const FIRST_BONUS_WAVE: u16 = 2;
const BONUS_TICKS: std::ops::Range<u32> = 3 * TICK_RATE..10 * TICK_RATE;
/// Womit eine Superkiste gefüllt wird; mehrfach Genanntes ist häufiger.
const BONUSES: [BonusKind; 7] = [
    BonusKind::Turret,
    BonusKind::Turret,
    BonusKind::Turret,
    BonusKind::Rain,
    BonusKind::Rain,
    BonusKind::Rain,
    BonusKind::Nuke,
];

impl World {
    /// Nimmt auf, was auf der Kachel des Spielers liegt, sofern es ihm etwas nützt.
    pub(super) fn collect(&mut self, id: PlayerId) {
        let Some(player) = self.players.get(&id) else { return };
        let tile = Tile::containing(player.state.position);
        if let Some(bonus) = self.bonus.filter(|bonus| bonus.tile == tile)
            && self.grant(id, bonus)
        {
            self.bonus = None;
            self.report(EventKind::Bonus { by: id, kind: bonus.kind });
        }
        if let Some(index) = self.crates.iter().position(|&place| place == tile)
            && let Some(weapon) = self.refill(id)
        {
            self.crates.swap_remove(index);
            self.restock.push(CRATE_TICKS);
            self.report(EventKind::Refill { by: id, weapon });
        }
    }

    /// Füllt eine zufällige freigeschaltete Waffe auf; `None`, wenn alle voll sind.
    fn refill(&mut self, id: PlayerId) -> Option<Weapon> {
        let player = self.players.get_mut(&id)?;
        let wanting: Vec<_> = Weapon::ALL
            .into_iter()
            .zip(player.ammo)
            .filter(|&(weapon, ammo)| {
                weapon <= player.state.unlocked && weapon.capacity().is_some_and(|full| ammo < full)
            })
            .map(|(weapon, _)| weapon)
            .collect();
        let weapon = self.rng.pick(&wanting)?;
        *player.ammo_mut(weapon)? = weapon.capacity()?;
        Some(weapon)
    }

    /// Hält eine Munitionskiste je zwei Spieler bereit und bringt die Superkiste.
    pub(super) fn supply(&mut self) {
        let wanted = self.players.len().div_ceil(2).clamp(1, MAX_CRATES);
        self.restock.retain_mut(|ticks| {
            *ticks = ticks.saturating_sub(1);
            *ticks > 0
        });
        // Trifft der Zufall nichts Freies, folgt der nächste Versuch im nächsten Schritt.
        if self.crates.len() + self.restock.len() < wanted
            && let Some(tile) = self.random_free_tile()
        {
            self.crates.push(tile);
        }
        if !matches!(self.phase, Phase::Wave { .. }) {
            return;
        }
        self.bonus_due = self.bonus_due.map(|ticks| ticks.saturating_sub(1));
        if self.bonus_due == Some(0)
            && let Some(tile) = self.random_free_tile()
        {
            // Die Atombombe nähme dem Endgegner jeden Schrecken.
            let nukes = !is_boss_wave(self.wave);
            let choices: Vec<_> =
                BONUSES.into_iter().filter(|&kind| nukes || kind != BonusKind::Nuke).collect();
            self.bonus = self.rng.pick(&choices).map(|kind| Bonus { tile, kind });
            self.bonus_due = None;
        }
    }

    /// Legt zu Beginn einer Welle fest, wann ihre Superkiste kommt.
    pub(super) fn schedule_bonus(&mut self) {
        let span = BONUS_TICKS.end - BONUS_TICKS.start;
        let ticks = BONUS_TICKS.start + self.rng.draw() % span;
        self.bonus_due = (self.wave >= FIRST_BONUS_WAVE).then_some(ticks as u16);
    }

    fn random_free_tile(&mut self) -> Option<Tile> {
        let index = self.rng.draw() % Tile::COUNT as u32;
        let tile = Tile::try_from(index as u16).ok()?;
        let free = self.is_vacant(tile)
            && self.alive().all(|player| Tile::containing(player.position) != tile);
        free.then_some(tile)
    }

    /// Ob auf der Kachel weder Mauer noch Tor, Kiste oder Hingestelltes ist.
    pub(super) fn is_vacant(&self, tile: Tile) -> bool {
        !self.layout.is_wall(tile)
            && !self.layout.gates().contains(&(tile.x(), tile.y()))
            && !self.crates.contains(&tile)
            && self.bonus.is_none_or(|bonus| bonus.tile != tile)
            && self.items.iter().all(|item| item.tile != tile)
    }
}
