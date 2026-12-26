//! Verbindliche Spielwelt und ihre Regeln.
//!
//! - [`flow`]: der Weg aller Maschinen zum nächsten Spieler
//! - [`machines`]: Werte und Verhalten der Maschinen, Funkenkugeln
//! - [`strikes`]: angekündigte Einschläge
//! - [`supplies`]: Munitionskisten und Superkisten
//! - [`weapons`]: Schüsse, Hingestelltes, Explosionen
//!
//! Hier stehen Spieler, Rettung und der Ablauf von Wellen und Runden.

mod flow;
mod machines;
mod strikes;
mod supplies;
mod weapons;

#[cfg(test)]
mod tests;

use std::collections::BTreeMap;

use lancenter_realtime::Rng;

use self::{
    flow::Flow,
    machines::{Ball, Machine},
    strikes::Pending,
    weapons::Item,
};
use crate::{
    Action, BREAK_TICKS, Bonus, CHOICE_TICKS, EnemyKind, Event, EventKind, GRENADES, Input, Layout,
    MAX_ENEMIES, MAX_EVENTS, MAX_PLAYERS, OVER_TICKS, Obstacles, PLAYER_HEALTH, Phase, PlayerId,
    PlayerState, Position, PropKind, RESCUE_TICKS, STREAK_TICKS, State, TICK_RATE,
    TICKS_PER_SNAPSHOT, Tile, Upgrades, Weapon, step,
};

/// Nach so vielen Schritten ohne Treffer (4 s) kommt je Abstand ein Leben zurück (5 je s).
const CALM_TICKS: u16 = 4 * TICK_RATE as u16;
const HEAL_INTERVAL: u16 = TICK_RATE as u16 / 5;
/// Eine abgelaufene Serie verliert in diesem Abstand je eine Stufe (0,3 s).
const DECAY_TICKS: u8 = 18;
/// Haben alle eine Karte genommen, dauert die Pause höchstens noch so lange (1,5 s).
const READY_TICKS: u16 = 90;
/// So dicht muss ein Retter stehen, und mit so viel Leben steht der Gerettete auf.
const RESCUE_REACH: f32 = 1.3;
const RESCUED_HEALTH: u8 = 40;
/// So viele Schritte bleibt ein Ereignis in den Zuständen stehen.
const EVENT_TICKS: u8 = 8;

#[derive(Debug)]
struct Player {
    state: PlayerState,
    /// Munition je Waffe, in der Reihenfolge von [`Weapon::ALL`].
    ammo: [u8; Weapon::ALL.len()],
    /// Schritte bis zum nächsten Schuss.
    cooldown: u8,
    /// Dasselbe für Hingestelltes. Getrennt, damit man auch zwischen zwei Schüssen
    /// etwas setzen kann.
    place_cooldown: u8,
    /// Schritte seit dem letzten Treffer.
    calm: u16,
    /// Schritte, bis eine abgelaufene Serie weiter sinkt.
    decay: u8,
}

impl Player {
    /// Neu im Spiel, aber noch nicht auf dem Feld.
    fn new(id: PlayerId, layout: Layout) -> Self {
        let state = PlayerState {
            id,
            position: start(id, layout),
            aim: 0,
            health: 0,
            weapon: Weapon::Riveter,
            ammo: 0,
            unlocked: Weapon::Riveter,
            streak: 0,
            streak_ticks: 0,
            score: 0,
            wrecks: 0,
            rescues: 0,
            rescue: 0,
            grenades: 0,
            turret: false,
            upgrades: Upgrades::default(),
            chosen: true,
        };
        let ammo = [0; Weapon::ALL.len()];
        Self { state, ammo, cooldown: 0, place_cooldown: 0, calm: CALM_TICKS, decay: DECAY_TICKS }
    }

    /// Bereitet auf die nächste Welle vor. Ausgefallene kehren an ihren Start zurück, wer
    /// noch steht, bleibt, wo er ist.
    fn prepare(&mut self, layout: Layout, wave: u16) {
        if !self.state.alive() {
            self.state.position = start(self.state.id, layout);
            self.stand_up(PLAYER_HEALTH);
        }
        self.state.grenades = GRENADES;
        self.state.chosen = wave == 1;
    }

    fn stand_up(&mut self, health: u8) {
        (self.state.health, self.state.rescue) = (health, 0);
    }

    /// `false`, wenn es diese Karte nicht gibt.
    fn choose(&mut self, card: usize, round: u16, wave: u16) -> bool {
        let Some(&upgrade) = self.state.offer(round, wave).get(card) else { return false };
        self.state.upgrades.raise(upgrade);
        self.state.chosen = true;
        true
    }

    fn ammo_mut(&mut self, weapon: Weapon) -> Option<&mut u8> {
        self.ammo.get_mut(weapon as usize)
    }

    fn ammo(&self, weapon: Weapon) -> u8 {
        self.ammo.get(weapon as usize).copied().unwrap_or(0)
    }

    fn hurt(&mut self, damage: u8) {
        self.state.health = self.state.health.saturating_sub(self.state.upgrades.absorb(damage));
        self.calm = 0;
        if !self.state.alive() {
            (self.state.streak, self.state.streak_ticks) = (0, 0);
        }
    }

    /// Ein Abschuss verlängert die Serie, zählt mit ihr als Faktor und schaltet Waffen frei.
    fn reward(&mut self, base: u32) {
        self.state.streak = self.state.streak.saturating_add(1);
        self.state.streak_ticks = STREAK_TICKS;
        self.score(base);
        let state = &mut self.state;
        let before = state.unlocked;
        for (weapon, ammo) in Weapon::ALL.into_iter().zip(&mut self.ammo) {
            if weapon > before && weapon.unlocked_at() <= state.streak {
                state.unlocked = weapon;
                *ammo = weapon.capacity().unwrap_or(0);
            }
        }
    }

    fn score(&mut self, base: u32) {
        let state = &mut self.state;
        state.wrecks = state.wrecks.saturating_add(1);
        state.score = state.score.saturating_add(base * u32::from(state.streak.max(1)));
    }

    fn rest(&mut self) {
        self.cooldown = self.cooldown.saturating_sub(1);
        self.place_cooldown = self.place_cooldown.saturating_sub(1);
        if !self.state.alive() {
            return;
        }
        self.calm = self.calm.saturating_add(1);
        let calm = self.state.upgrades.repair_ticks(CALM_TICKS);
        if self.calm >= calm + self.state.upgrades.repair_ticks(HEAL_INTERVAL) {
            self.calm = calm;
            self.state.health = self.state.health.saturating_add(1).min(PLAYER_HEALTH);
        }
        if self.state.streak_ticks > 0 {
            self.state.streak_ticks -= 1;
            self.decay = DECAY_TICKS;
        } else if self.state.streak > 0 {
            self.decay = self.decay.saturating_sub(1);
            if self.decay == 0 {
                self.state.streak -= 1;
                self.decay = DECAY_TICKS;
            }
        }
    }
}

/// Mitte der Startkachel.
fn start(id: PlayerId, layout: Layout) -> Position {
    let spawns = layout.spawns();
    let (x, y) = spawns.get(usize::from(id.0)).copied().unwrap_or_default();
    Position { x: f32::from(x) + 0.5, y: f32::from(y) + 0.5 }
}

/// Jede fünfte Welle führt ein Schredder an.
fn is_boss_wave(wave: u16) -> bool {
    wave.is_multiple_of(5)
}

/// Faktor auf das Leben des Schredders: 1 für einen Einzelnen in der fünften Welle.
fn boss_toughness(wave: u16, players: usize) -> f32 {
    (players as f32 + 1.0) * f32::from(wave) / 10.0
}

/// Zahl der Maschinen einer Welle. Mit einem Schredder kommen nur halb so viele.
fn wave_size(wave: u16, players: usize) -> u16 {
    let base = 7 + 2 * u32::from(wave);
    let size = base * (players.max(1) as u32 + 1) / if is_boss_wave(wave) { 4 } else { 2 };
    u16::try_from(size).unwrap_or(u16::MAX)
}

/// Schritte zwischen zwei Maschinen. Mehr Spieler bekommen nicht nur mehr, sondern auch
/// dichtere Wellen; sonst fiele jede Maschine schon am Tor.
fn arrival_pause(wave: u16, players: usize) -> u16 {
    let alone = 30u16.saturating_sub(wave.saturating_mul(2)).max(6);
    (alone * 2 / (players.clamp(1, MAX_PLAYERS) as u16 + 1)).max(2)
}

/// Verbindlicher Spielzustand beim ausrichtenden Rechner.
#[derive(Debug)]
pub struct World {
    rng: Rng,
    round: u16,
    layout: Layout,
    wave: u16,
    phase: Phase,
    players: BTreeMap<PlayerId, Player>,
    machines: Vec<Machine>,
    /// Maschinen dieser Welle, die noch nicht erschienen sind.
    pending: u16,
    /// Die nächste Maschine ist die erste der Welle.
    vanguard: bool,
    /// Schritte, bis die nächste erscheint.
    arrival: u16,
    next_machine: u8,
    balls: Vec<Ball>,
    next_ball: u8,
    items: Vec<Item>,
    strikes: Vec<Pending>,
    crates: Vec<Tile>,
    /// Schritte, bis geleerte Kisten ersetzt werden.
    restock: Vec<u16>,
    bonus: Option<Bonus>,
    /// Schritte, bis die Superkiste dieser Welle erscheint. `None`, wenn keine mehr kommt.
    bonus_due: Option<u16>,
    /// Ereignisse und wie viele Schritte sie noch gemeldet werden.
    events: Vec<(Event, u8)>,
    next_event: u8,
    /// Passt immer zu `layout` und `items`.
    obstacles: Obstacles,
    flow: Flow,
}

impl lancenter_realtime::World for World {
    type Input = Input;
    type State = State;
    const TICKS_PER_SNAPSHOT: u32 = TICKS_PER_SNAPSHOT;

    fn new(seed: u64) -> Self {
        let mut world = Self {
            rng: Rng::new(seed),
            round: 0,
            layout: Layout::default(),
            wave: 1,
            phase: Phase::Break { ticks_left: BREAK_TICKS },
            players: BTreeMap::new(),
            machines: Vec::new(),
            pending: 0,
            vanguard: true,
            arrival: 0,
            next_machine: 0,
            balls: Vec::new(),
            next_ball: 0,
            items: Vec::new(),
            strikes: Vec::new(),
            crates: Vec::new(),
            restock: Vec::new(),
            bonus: None,
            bonus_due: None,
            events: Vec::new(),
            next_event: 0,
            obstacles: Obstacles::default(),
            flow: Flow::default(),
        };
        world.start_round();
        world
    }

    /// Setzt einen neuen Spieler auf den ersten freien Platz; `None`, wenn alles voll ist.
    ///
    /// In der Pause vor einer Welle spielt er sofort mit, sonst ab der nächsten.
    fn spawn(&mut self) -> Option<PlayerId> {
        let id = (0..MAX_PLAYERS as u8).map(PlayerId).find(|id| !self.players.contains_key(id))?;
        let mut player = Player::new(id, self.layout);
        if matches!(self.phase, Phase::Break { .. }) {
            player.prepare(self.layout, self.wave);
        }
        self.players.insert(id, player);
        Some(id)
    }

    /// Entfernt einen Spieler. Hingestelltes bleibt stehen. Geht der letzte, wartet eine
    /// frische Runde auf den nächsten.
    fn remove(&mut self, id: PlayerId) {
        if self.players.remove(&id).is_none() {
            return;
        }
        // Den Platz kann gleich jemand anders bekommen.
        let owners = self.items.iter_mut().map(|item| &mut item.owner);
        for owner in owners.chain(self.strikes.iter_mut().map(|pending| &mut pending.by)) {
            owner.take_if(|owner| *owner == id);
        }
        if self.players.is_empty() {
            self.start_round();
        }
    }

    /// Führt eine Eingabe aus: laufen, zielen, Kisten leeren, handeln. Ausgefallene und
    /// Unbekannte bleiben ohne Wirkung.
    fn apply(&mut self, id: PlayerId, input: Input) {
        let Some(player) = self.players.get_mut(&id).filter(|player| player.state.alive()) else {
            return;
        };
        let state = &mut player.state;
        state.position = step(state.position, input, state.upgrades.speed(), &self.obstacles);
        state.aim = input.aim;
        if input.weapon <= state.unlocked {
            state.weapon = input.weapon;
        }
        self.collect(id);
        match input.action {
            Action::Idle => {}
            Action::Fire => self.fire(id),
            Action::Place => self.place(id),
            Action::Throw => self.throw_grenade(id),
            Action::Choose(card) => self.choose(id, usize::from(card)),
        }
    }

    /// Lässt die Zeit um einen Schritt weiterlaufen. Ohne Spieler ruht die Welt.
    fn advance(&mut self) {
        if self.players.is_empty() {
            return;
        }
        self.events.retain_mut(|(_, ticks)| {
            *ticks = ticks.saturating_sub(1);
            *ticks > 0
        });
        self.players.values_mut().for_each(Player::rest);
        self.supply();
        self.arrive();
        self.move_machines();
        self.move_balls();
        self.trip_mines();
        self.run_turrets();
        self.land_strikes();
        self.rescue();
        self.referee();
    }

    /// Zustand für die Mitspieler.
    fn state(&self) -> State {
        let player = |player: &Player| PlayerState {
            ammo: player.ammo(player.state.weapon),
            ..player.state
        };
        State {
            round: self.round,
            layout: self.layout,
            wave: self.wave,
            phase: self.phase,
            players: self.players.values().map(player).collect(),
            enemies: self.machines.iter().map(Machine::state).collect(),
            sparks: self.balls.iter().map(Ball::state).collect(),
            props: self.items.iter().map(|item| item.state()).collect(),
            crates: self.crates.clone(),
            bonus: self.bonus,
            strikes: self.strikes.iter().map(|pending| pending.strike).collect(),
            events: self.events.iter().map(|&(event, _)| event).collect(),
        }
    }
}

impl World {
    fn remaining(&self) -> u16 {
        self.pending.saturating_add(self.machines.len() as u16)
    }

    fn alive(&self) -> impl Iterator<Item = &PlayerState> {
        self.players.values().map(|player| &player.state).filter(|state| state.alive())
    }

    fn report(&mut self, kind: EventKind) {
        if self.events.len() >= MAX_EVENTS {
            // Einzelne Trümmer fehlen am wenigsten.
            let wreck = |(event, _): &(Event, u8)| matches!(event.kind, EventKind::Wrecked { .. });
            self.events.remove(self.events.iter().position(wreck).unwrap_or(0));
        }
        self.next_event = self.next_event.wrapping_add(1);
        self.events.push((Event { number: self.next_event, kind }, EVENT_TICKS));
    }

    /// Nach jeder Änderung an `items` oder `layout`.
    fn rebuild_obstacles(&mut self) {
        let solid = self.items.iter().filter(|item| item.kind != PropKind::Mine);
        self.obstacles = Obstacles::new(self.layout, solid.map(|item| item.tile));
    }

    /// Wer lange genug neben einem Ausgefallenen steht, holt ihn zurück. Geht er zu früh,
    /// schwindet der Fortschritt wieder.
    fn rescue(&mut self) {
        if !matches!(self.phase, Phase::Wave { .. }) {
            return;
        }
        let helpers: Vec<_> = self.alive().map(|player| (player.id, player.position)).collect();
        let mut rescuers = Vec::new();
        for player in self.players.values_mut().filter(|player| !player.state.alive()) {
            let place = player.state.position;
            let helper = helpers.iter().find(|(_, at)| at.distance(place) < RESCUE_REACH);
            let Some(&(helper, _)) = helper else {
                player.state.rescue = player.state.rescue.saturating_sub(1);
                continue;
            };
            player.state.rescue += 1;
            if player.state.rescue >= RESCUE_TICKS {
                player.stand_up(RESCUED_HEALTH);
                rescuers.push(helper);
            }
        }
        for id in rescuers {
            if let Some(player) = self.players.get_mut(&id) {
                player.state.rescues = player.state.rescues.saturating_add(1);
            }
        }
    }

    // ----- Ablauf -----

    /// Nimmt eine Karte. Haben alle gewählt, geht es bald weiter.
    fn choose(&mut self, id: PlayerId, card: usize) {
        let Phase::Break { ticks_left } = self.phase else { return };
        let Some(player) = self.players.get_mut(&id) else { return };
        let done = |player: &Player| player.state.offer(self.round, self.wave).is_empty();
        if player.choose(card, self.round, self.wave) && self.players.values().all(done) {
            self.phase = Phase::Break { ticks_left: ticks_left.min(READY_TICKS) };
        }
    }

    /// Lässt die wartenden Maschinen nach und nach durch die Tore.
    fn arrive(&mut self) {
        if !matches!(self.phase, Phase::Wave { .. }) || self.pending == 0 {
            return;
        }
        self.arrival = self.arrival.saturating_sub(1);
        if self.arrival > 0 || self.machines.len() >= MAX_ENEMIES {
            return;
        }
        let Some((x, y)) = self.rng.pick(self.layout.gates()) else { return };
        let Some(gate) = Tile::new(x, y) else { return };
        let kind = machines::kind_for(self.wave, self.vanguard, self.rng.draw() % 100);
        // So viele Nummern wie Maschinen sind höchstens vergeben, eine ist also frei.
        while self.machines.iter().any(|machine| machine.id == self.next_machine) {
            self.next_machine = self.next_machine.wrapping_add(1);
        }
        let toughness = match kind {
            EnemyKind::Shredder => boss_toughness(self.wave, self.players.len()),
            _ => 1.0,
        };
        self.machines.push(Machine::new(self.next_machine, kind, gate.center(), toughness));
        self.next_machine = self.next_machine.wrapping_add(1);
        self.pending -= 1;
        self.vanguard = false;
        self.arrival = arrival_pause(self.wave, self.players.len());
    }

    fn referee(&mut self) {
        match self.phase {
            Phase::Over { ticks_left } if ticks_left <= 1 => self.start_round(),
            Phase::Over { ticks_left } => self.phase = Phase::Over { ticks_left: ticks_left - 1 },
            _ if self.alive().next().is_none() => {
                self.phase = Phase::Over { ticks_left: OVER_TICKS };
            }
            Phase::Break { ticks_left } if ticks_left <= 1 => {
                for player in self.players.values_mut() {
                    player.choose(0, self.round, self.wave);
                }
                self.schedule_bonus();
                self.pending = wave_size(self.wave, self.players.len());
                (self.vanguard, self.arrival) = (true, 0);
                self.phase = Phase::Wave { remaining: self.pending };
            }
            Phase::Break { ticks_left } => self.phase = Phase::Break { ticks_left: ticks_left - 1 },
            Phase::Wave { .. } if self.remaining() == 0 => {
                self.wave = self.wave.saturating_add(1);
                self.start_break();
            }
            Phase::Wave { .. } => self.phase = Phase::Wave { remaining: self.remaining() },
        }
    }

    fn start_break(&mut self) {
        let ticks_left = if self.wave == 1 { BREAK_TICKS } else { CHOICE_TICKS };
        self.phase = Phase::Break { ticks_left };
        self.balls.clear();
        self.strikes.clear();
        self.bonus = None;
        for player in self.players.values_mut() {
            player.prepare(self.layout, self.wave);
        }
    }

    /// Räumt auf und beginnt in der nächsten Arena von vorn.
    fn start_round(&mut self) {
        let index = usize::from(self.round) % Layout::ALL.len();
        self.layout = Layout::ALL.get(index).copied().unwrap_or_default();
        self.round = self.round.wrapping_add(1);
        self.wave = 1;
        self.pending = 0;
        self.machines.clear();
        self.items.clear();
        self.crates.clear();
        self.restock.clear();
        self.events.clear();
        for player in self.players.values_mut() {
            *player = Player::new(player.state.id, self.layout);
        }
        self.rebuild_obstacles();
        self.start_break();
    }
}
