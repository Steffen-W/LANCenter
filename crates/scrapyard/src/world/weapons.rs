//! Schüsse, Hingestelltes und Explosionen.

use super::{World, machines::Machine};
use crate::{
    EventKind, MAX_PROPS, PLAYER_SIZE, PlayerId, Position, Prop, PropKind, StrikeKind, TICK_RATE,
    Tile, Weapon,
    field::ray,
    state::{angle, steps},
};

/// Dem Verursacher schadet seine eigene Explosion nur zu diesem Anteil.
const OWN_BLAST: f32 = 0.3;

/// Geschütz: Lebensdauer (15 s), Abstand zwischen zwei Schüssen, Reichweite und Schaden.
const TURRET_TICKS: u16 = 15 * TICK_RATE as u16;
const TURRET_PAUSE: u16 = 8;
const TURRET_RANGE: f32 = 9.0;
const TURRET_DAMAGE: f32 = 9.0;

struct Shot {
    /// Schaden je Geschoss oder in der Mitte der Explosion.
    damage: f32,
    /// Reichweite in Kacheln.
    range: f32,
    /// Umkreis der Explosion am Ende der Bahn; 0 heißt keine.
    blast: f32,
}

/// `None` für alles zum Hinstellen.
fn shot(weapon: Weapon) -> Option<Shot> {
    let (damage, range, blast) = match weapon {
        Weapon::Riveter => (15.0, 14.0, 0.0),
        Weapon::RapidRiveter => (10.0, 12.0, 0.0),
        Weapon::Scatter => (10.0, 7.0, 0.0),
        Weapon::Launcher => (180.0, 14.0, 2.2),
        Weapon::Barrel | Weapon::Barricade | Weapon::Mine => return None,
    };
    Some(Shot { damage, range, blast })
}

/// Eine einzelne Explosion.
#[derive(Debug, Clone, Copy)]
pub(super) struct Blast {
    center: Position,
    radius: f32,
    damage: f32,
    /// Ob sie auch dem Verursacher schadet.
    backfires: bool,
}

impl Blast {
    pub(super) fn mine(center: Position) -> Self {
        Self { center, radius: 2.0, damage: 150.0, backfires: true }
    }

    pub(super) fn of_strike(kind: StrikeKind, center: Position, damage: f32) -> Self {
        Self { center, radius: kind.radius(), damage, backfires: kind == StrikeKind::Grenade }
    }

    /// Womit etwas Hingestelltes hochgeht; der Rest zerfällt nur.
    fn of(kind: PropKind, center: Position) -> Option<Self> {
        match kind {
            PropKind::Barrel => Some(Self { center, radius: 2.5, damage: 120.0, backfires: true }),
            PropKind::Mine => Some(Self::mine(center)),
            PropKind::Barricade | PropKind::Turret => None,
        }
    }

    /// Schaden im angegebenen Abstand: in der Mitte voll, am Rand noch halb.
    pub(super) fn at(&self, distance: f32) -> f32 {
        if distance > self.radius {
            0.0
        } else {
            self.damage * (1.0 - distance / self.radius / 2.0)
        }
    }
}

/// Etwas Hingestelltes.
#[derive(Debug, Clone, Copy)]
pub(super) struct Item {
    pub tile: Tile,
    pub kind: PropKind,
    pub health: u16,
    /// Wer es hingestellt hat, bekommt die Abschüsse. `None`, wenn er gegangen ist.
    pub owner: Option<PlayerId>,
}

impl Item {
    fn full_health(kind: PropKind) -> u16 {
        match kind {
            PropKind::Barrel => 40,
            PropKind::Barricade => 200,
            PropKind::Mine => 1,
            PropKind::Turret => TURRET_TICKS,
        }
    }

    pub(super) fn new(tile: Tile, kind: PropKind, owner: Option<PlayerId>) -> Self {
        Self { tile, kind, health: Self::full_health(kind), owner }
    }

    pub(super) fn state(self) -> Prop {
        let health =
            (u32::from(self.health) * 255).div_ceil(u32::from(Self::full_health(self.kind)));
        Prop { tile: self.tile, kind: self.kind, health: health.min(255) as u8 }
    }
}

/// Strecke in Vierteln einer Kachel, wie sie in Ereignissen steht.
fn quarters(distance: f32) -> u8 {
    (distance * 4.0).round().clamp(0.0, 255.0) as u8
}

impl World {
    /// Benutzt die gewählte Waffe, sofern sie bereit und geladen ist.
    pub(super) fn fire(&mut self, id: PlayerId) {
        let Some(player) = self.players.get(&id) else { return };
        let (weapon, aim, from) = (player.state.weapon, player.state.aim, player.state.position);
        let loaded = weapon.capacity().is_none() || player.ammo(weapon) > 0;
        let waiting = if weapon.places_prop() { player.place_cooldown } else { player.cooldown };
        if waiting > 0 || !loaded {
            return;
        }
        if let Some(kind) = weapon.prop() {
            let Some(tile) = self.place_for(from, angle(aim)) else { return };
            self.items.push(Item::new(tile, kind, Some(id)));
            self.rebuild_obstacles();
        } else {
            self.shoot(id, weapon, aim, from);
        }
        if let Some(player) = self.players.get_mut(&id) {
            if weapon.places_prop() {
                player.place_cooldown = weapon.pause_ticks();
            } else {
                player.cooldown = player.state.upgrades.pause_ticks(weapon.pause_ticks());
            }
            if weapon.capacity().is_some()
                && let Some(ammo) = player.ammo_mut(weapon)
            {
                *ammo = ammo.saturating_sub(1);
            }
        }
        self.sweep();
    }

    /// Stellt das getragene Geschütz auf, sonst etwas aus der gewählten Waffe.
    pub(super) fn place(&mut self, id: PlayerId) {
        let Some(player) = self.players.get(&id) else { return };
        let state = player.state;
        if !state.turret {
            if state.weapon.places_prop() {
                self.fire(id);
            }
            return;
        }
        let Some(tile) = self.place_for(state.position, state.facing()) else { return };
        self.items.push(Item::new(tile, PropKind::Turret, Some(id)));
        self.rebuild_obstacles();
        if let Some(player) = self.players.get_mut(&id) {
            player.state.turret = false;
            // Derselbe Tastendruck soll nicht gleich noch etwas dahinterstellen.
            player.place_cooldown = Weapon::Barrel.pause_ticks();
        }
    }

    /// Geschütze altern und feuern auf die nächste Maschine, die sie sehen.
    pub(super) fn run_turrets(&mut self) {
        let turrets: Vec<_> =
            self.items.iter().filter(|item| item.kind == PropKind::Turret).copied().collect();
        for turret in turrets {
            // Ihre Restzeit gibt auch den Takt der Schüsse vor.
            if turret.health.is_multiple_of(TURRET_PAUSE) {
                self.fire_turret(turret);
            }
            self.demolish(turret.tile, 1);
        }
        self.sweep();
    }

    fn fire_turret(&mut self, turret: Item) {
        let from = turret.tile.center();
        let obstacles = self.obstacles.without(turret.tile);
        let aim = |machine: &Machine| {
            let (dx, dy) = (machine.position.x - from.x, machine.position.y - from.y);
            (dy.atan2(dx), dx.hypot(dy))
        };
        let target = self
            .machines
            .iter()
            .enumerate()
            .filter(|(_, machine)| machine.health > 0.0)
            .map(|(index, machine)| (index, aim(machine)))
            .filter(|&(_, (facing, distance))| {
                distance < TURRET_RANGE && ray(from, facing, distance, &obstacles) >= distance
            })
            .min_by(|(_, (_, a)), (_, (_, b))| a.total_cmp(b));
        let Some((index, (facing, distance))) = target else { return };
        self.damage(index, TURRET_DAMAGE, turret.owner);
        self.report(EventKind::TurretShot {
            tile: turret.tile,
            aim: steps(facing),
            reach: quarters(distance),
        });
    }

    /// Kachel vor der Figur, sofern dort nichts ist.
    fn place_for(&self, from: Position, facing: f32) -> Option<Tile> {
        let (sin, cos) = facing.sin_cos();
        let ahead = Position { x: from.x + cos * 1.2, y: from.y + sin * 1.2 };
        let tile = Tile::containing(ahead);
        let center = tile.center();
        let covers = |position: Position, half: f32| {
            (position.x - center.x).abs() < 0.5 + half && (position.y - center.y).abs() < 0.5 + half
        };
        let free = self.items.len() < MAX_PROPS
            && self.is_vacant(tile)
            && self.alive().all(|player| !covers(player.position, PLAYER_SIZE / 2.0))
            && self.machines.iter().all(|machine| !covers(machine.position, machine.radius()));
        free.then_some(tile)
    }

    fn shoot(&mut self, id: PlayerId, weapon: Weapon, aim: u8, from: Position) {
        let Some(Shot { damage, range, blast }) = shot(weapon) else { return };
        let Some(upgrades) = self.players.get(&id).map(|player| player.state.upgrades) else {
            return;
        };
        let damage = damage * upgrades.damage();
        let mut farthest = 0.0f32;
        for offset in weapon.fan() {
            let facing = angle(aim) + offset;
            let (hit, reach) = self.trace(from, facing, range);
            farthest = farthest.max(reach);
            let (sin, cos) = facing.sin_cos();
            let along =
                |distance: f32| Position { x: from.x + cos * distance, y: from.y + sin * distance };
            if blast > 0.0 {
                // Kurz vor dem Hindernis, damit die Explosion nicht in der Mauer sitzt.
                let center = along((reach - 0.1).max(0.0));
                self.explode(Blast { center, radius: blast, damage, backfires: true }, Some(id));
            } else if let Some(index) = hit {
                self.damage(index, damage, Some(id));
            } else if reach < range {
                self.hit_barrel(Tile::containing(along(reach)), damage as u16, id);
            }
        }
        self.report(EventKind::Shot { by: id, aim, reach: quarters(farthest), weapon });
    }

    /// Verfolgt einen Schuss: die getroffene Maschine, falls eine vor dem ersten
    /// Hindernis steht, und die Strecke bis zum Treffer. Mitspieler sind nie im Weg.
    fn trace(&self, from: Position, facing: f32, range: f32) -> (Option<usize>, f32) {
        let clear = ray(from, facing, range, &self.obstacles);
        let (sin, cos) = facing.sin_cos();
        let distance = |machine: &Machine| {
            let (x, y) = (machine.position.x - from.x, machine.position.y - from.y);
            let (along, aside) = (x * cos + y * sin, x * sin - y * cos);
            let depth = machine.radius().powi(2) - aside * aside;
            (along > 0.0 && depth > 0.0).then(|| (along - depth.sqrt()).max(0.0))
        };
        self.machines
            .iter()
            .enumerate()
            .filter(|(_, machine)| machine.health > 0.0)
            .filter_map(|(index, machine)| Some((index, distance(machine)?)))
            .filter(|&(_, reach)| reach < clear)
            .min_by(|a, b| a.1.total_cmp(&b.1))
            .map_or((None, clear), |(index, reach)| (Some(index), reach))
    }

    /// Schüsse zünden Fässer. Barrikaden halten sie auf, ohne Schaden zu nehmen.
    fn hit_barrel(&mut self, tile: Tile, damage: u16, by: PlayerId) {
        let barrel = |item: &Item| item.tile == tile && item.kind == PropKind::Barrel;
        let Some(index) = self.items.iter().position(barrel) else { return };
        self.wear(index, damage, Some(by));
    }

    /// Eine Maschine schlägt auf Hingestelltes ein. Ein Fass geht dabei hoch.
    pub(super) fn demolish(&mut self, tile: Tile, damage: u16) {
        // In diesem Schritt kann es schon jemand anders zerlegt haben.
        let Some(index) = self.items.iter().position(|item| item.tile == tile) else { return };
        let owner = self.items.get(index).and_then(|item| item.owner);
        self.wear(index, damage, owner);
    }

    /// Nutzt Hingestelltes ab. Ist es hinüber, verschwindet es oder geht hoch.
    fn wear(&mut self, index: usize, damage: u16, cause: Option<PlayerId>) {
        let Some(item) = self.items.get_mut(index) else { return };
        item.health = item.health.saturating_sub(damage);
        if item.health > 0 {
            return;
        }
        let item = self.items.swap_remove(index);
        self.rebuild_obstacles();
        if let Some(blast) = Blast::of(item.kind, item.tile.center()) {
            self.explode(blast, cause);
        }
    }

    /// Zündet eine Explosion samt allen, die sie auslöst. Alle Abschüsse zählen für den
    /// Verursacher, und nur ihm unter den Spielern schadet sie.
    ///
    /// Jedes Fass und jede Mine verschwindet, bevor ihre Explosion an die Reihe kommt.
    /// Die Kette endet deshalb spätestens, wenn nichts Hingestelltes mehr übrig ist.
    pub(super) fn explode(&mut self, first: Blast, cause: Option<PlayerId>) {
        let mut waiting = vec![first];
        let mut done = 0;
        while let Some(&blast) = waiting.get(done) {
            done += 1;
            self.report(EventKind::Explosion { tile: Tile::containing(blast.center) });
            for index in 0..self.machines.len() {
                let Some(machine) = self.machines.get(index) else { break };
                let damage = blast.at(machine.position.distance(blast.center));
                self.damage(index, damage, cause);
            }
            if let Some(player) = cause.and_then(|id| self.players.get_mut(&id))
                && player.state.alive()
                && blast.backfires
            {
                let damage = blast.at(player.state.position.distance(blast.center)) * OWN_BLAST;
                if damage > 0.0 {
                    player.hurt(damage as u8);
                }
            }
            self.items.retain_mut(|item| {
                let damage = blast.at(item.tile.center().distance(blast.center));
                if damage <= 0.0 {
                    return true;
                }
                if let Some(next) = Blast::of(item.kind, item.tile.center()) {
                    waiting.push(next);
                    return false;
                }
                item.health = item.health.saturating_sub(damage as u16);
                item.health > 0
            });
        }
        self.rebuild_obstacles();
    }

    /// Beschädigt eine Maschine. Zerstörte bleiben bis [`Self::sweep`] in der Liste, damit
    /// Nummern in laufenden Schleifen gültig bleiben.
    fn damage(&mut self, index: usize, damage: f32, by: Option<PlayerId>) {
        let Some(machine) = self.machines.get_mut(index) else { return };
        if damage <= 0.0 || machine.health <= 0.0 {
            return;
        }
        machine.health -= damage;
        if machine.health > 0.0 {
            return;
        }
        let (tile, worth) = (Tile::containing(machine.position), machine.worth());
        if let Some(player) = by.and_then(|id| self.players.get_mut(&id))
            && player.state.alive()
        {
            player.reward(worth);
        }
        self.report(EventKind::Wrecked { tile });
    }

    /// Räumt zerstörte Maschinen weg.
    pub(super) fn sweep(&mut self) {
        self.machines.retain(|machine| machine.health > 0.0);
    }
}
