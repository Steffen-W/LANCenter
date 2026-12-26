//! Angekündigte Einschläge: Granaten, Bombenregen und die Angriffe des Schredders.

use super::{World, weapons::Blast};
use crate::{
    Bonus, BonusKind, EventKind, MAX_STRIKES, PlayerId, Position, Strike, StrikeKind, TICK_RATE,
    Tile, field::ray, state::angle,
};

/// So weit fliegt eine Granate höchstens, und so lange bis zur Explosion (0,6 s).
const THROW_REACH: f32 = 5.0;
const GRENADE_TICKS: u8 = 36;
/// Bombenregen: Zahl der Bomben, Vorwarnung der ersten (1 s) und Abstand der nächsten.
const RAIN_BOMBS: u8 = 12;
const RAIN_TICKS: u8 = TICK_RATE as u8;
const RAIN_INTERVAL: u8 = 7;
/// So weit liegen Bomben und Schrott, die nicht genau zielen, höchstens daneben.
const SCATTER: f32 = 2.5;
/// Vorwarnung vor den Angriffen des Schredders (1,2 s).
pub(super) const NOTICE_TICKS: u8 = 72;
/// So viel Schrott schleudert der Schredder mindestens auf einmal.
const SCRAP_PIECES: usize = 5;

/// Einschlag mit seinem Verursacher; der bekommt die Abschüsse.
#[derive(Debug, Clone, Copy)]
pub(super) struct Pending {
    pub strike: Strike,
    pub by: Option<PlayerId>,
}

fn damage(kind: StrikeKind) -> f32 {
    match kind {
        StrikeKind::Grenade => 130.0,
        StrikeKind::Bomb => 160.0,
        StrikeKind::Scrap => 25.0,
        StrikeKind::Stomp => 40.0,
    }
}

impl World {
    /// Kündigt einen Einschlag an; `false`, wenn schon zu viele unterwegs sind.
    fn announce(
        &mut self,
        tile: Tile,
        kind: StrikeKind,
        ticks_left: u8,
        by: Option<PlayerId>,
    ) -> bool {
        let free = self.strikes.len() < MAX_STRIKES;
        if free {
            self.strikes.push(Pending { strike: Strike { tile, kind, ticks_left }, by });
        }
        free
    }

    /// Wirft eine Granate in Blickrichtung bis vor das nächste Hindernis.
    pub(super) fn throw_grenade(&mut self, id: PlayerId) {
        let Some(player) = self.players.get(&id).filter(|player| player.state.grenades > 0) else {
            return;
        };
        let (from, facing) = (player.state.position, angle(player.state.aim));
        let reach = (ray(from, facing, THROW_REACH, &self.obstacles) - 0.1).max(0.0);
        let (sin, cos) = facing.sin_cos();
        let tile = Tile::containing(Position { x: from.x + cos * reach, y: from.y + sin * reach });
        if self.announce(tile, StrikeKind::Grenade, GRENADE_TICKS, Some(id)) {
            if let Some(player) = self.players.get_mut(&id) {
                player.state.grenades -= 1;
            }
            self.report(EventKind::Thrown { by: id, tile });
        }
    }

    /// Wirkung einer Superkiste; `false`, wenn sie gerade nichts nützte.
    pub(super) fn grant(&mut self, id: PlayerId, bonus: Bonus) -> bool {
        match bonus.kind {
            BonusKind::Turret => {
                let Some(player) = self.players.get_mut(&id).filter(|p| !p.state.turret) else {
                    return false;
                };
                player.state.turret = true;
            }
            BonusKind::Rain | BonusKind::Nuke if self.machines.is_empty() => return false,
            BonusKind::Rain => self.rain(id),
            BonusKind::Nuke => self.nuke(id),
        }
        true
    }

    fn rain(&mut self, by: PlayerId) {
        let targets: Vec<_> = self.machines.iter().map(|machine| machine.position).collect();
        for number in 0..RAIN_BOMBS {
            let Some(target) = self.rng.pick(&targets) else { return };
            let tile = self.near(target);
            let ticks = RAIN_TICKS + number * RAIN_INTERVAL;
            self.announce(tile, StrikeKind::Bomb, ticks, Some(by));
        }
    }

    fn nuke(&mut self, by: PlayerId) {
        for machine in std::mem::take(&mut self.machines) {
            // Die Serie bleibt gleich, sonst wären alle Waffen auf einmal frei.
            if let Some(player) = self.players.get_mut(&by) {
                player.score(machine.worth());
            }
            self.report(EventKind::Wrecked { tile: Tile::containing(machine.position) });
        }
    }

    /// Schrott auf jeden Spieler und, bis die Salve voll ist, dicht neben sie.
    pub(super) fn hurl_scrap(&mut self) {
        let targets: Vec<_> = self.alive().map(|player| player.position).collect();
        for number in 0..targets.len().max(SCRAP_PIECES) {
            let Some(&target) = targets.get(number % targets.len().max(1)) else { return };
            let tile =
                if number < targets.len() { Tile::containing(target) } else { self.near(target) };
            self.announce(tile, StrikeKind::Scrap, NOTICE_TICKS, None);
        }
    }

    pub(super) fn stomp(&mut self, at: Position) {
        self.announce(Tile::containing(at), StrikeKind::Stomp, NOTICE_TICKS, None);
    }

    /// Zufällige Kachel im Umkreis.
    fn near(&mut self, position: Position) -> Tile {
        let mut offset = || (self.rng.draw() % 201) as f32 / 100.0 - 1.0;
        let (x, y) = (offset() * SCATTER, offset() * SCATTER);
        Tile::containing(Position { x: position.x + x, y: position.y + y })
    }

    /// Lässt die Zeit bis zu den Einschlägen ablaufen und führt die fälligen aus.
    pub(super) fn land_strikes(&mut self) {
        let mut due = Vec::new();
        self.strikes.retain_mut(|pending| {
            pending.strike.ticks_left = pending.strike.ticks_left.saturating_sub(1);
            if pending.strike.ticks_left == 0 {
                due.push(*pending);
            }
            pending.strike.ticks_left > 0
        });
        for Pending { strike: Strike { tile, kind, .. }, by } in due {
            let blast = Blast::of_strike(kind, tile.center(), damage(kind));
            if kind.is_hostile() {
                for player in self.players.values_mut().filter(|player| player.state.alive()) {
                    let damage = blast.at(player.state.position.distance(tile.center()));
                    if damage > 0.0 {
                        player.hurt(damage as u8);
                    }
                }
                self.report(EventKind::Impact { tile, kind });
            } else {
                self.explode(blast, by);
                self.sweep();
            }
        }
    }
}
