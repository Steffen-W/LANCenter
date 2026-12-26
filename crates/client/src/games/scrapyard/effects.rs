//! Kurzlebiges: Schüsse, Explosionen, Trümmer, aufsteigende Texte und alle Klänge.
//!
//! Der ausrichtende Rechner schickt [`Event`]s mit, jedes in mehreren Zuständen
//! hintereinander. [`Effects`] merkt sich das letzte gespielte und spielt nur neuere.

use lancenter_scrapyard::{
    BonusKind, EnemyKind, Event, EventKind, MAX_PLAYERS, Phase, PlayerId, PlayerState, Prop,
    PropKind, Spark, State, StrikeKind, Tile, Weapon, angle,
};
use macroquad::prelude::*;

use super::layout;
use crate::{
    games::realtime::set,
    scene::{
        Burst, Debris, Stage,
        palette::{self, FLAME, FLAME_CORE, GOOD, STONE, WARNING},
    },
    sound::{Sound, Speaker},
};

pub(super) const TRACER_SECONDS: f32 = 0.09;
pub(super) const MUZZLE_SECONDS: f32 = 0.07;
pub(super) const NOTE_SECONDS: f32 = 1.4;
/// Flugzeit einer Granate; danach explodiert sie.
pub(super) const THROW_SECONDS: f32 = 0.6;
/// Weiter entfernte Explosionen erschüttern die Kamera nicht.
const SHAKE_REACH: f32 = 8.0;
/// So weit leuchtet der Blitz der Atombombe, größer als der Hof.
const NUKE_FLASH: f32 = 26.0;
/// Abstand dieses Blitzes vom Boden zur Kamera hin; näher schnitte er in den Boden.
const NUKE_DISTANCE: f32 = 20.0;
/// Darunter warnt ein Ton vor wenig Leben.
const LOW_HEALTH: u8 = 30;
/// Höhe der Waffen über dem Boden.
pub(super) const GUN_HEIGHT: f32 = 0.52;
/// Abstand der Mündung von der Mitte der Figur.
pub(super) const MUZZLE: f32 = 0.62;

/// Weit genug zurück, dass nichts mehr davon zu sehen ist.
const LONG_AGO: f32 = -1000.0;

pub(super) fn weapon_name(weapon: Weapon) -> &'static str {
    match weapon {
        Weapon::Riveter => "Nietpistole",
        Weapon::RapidRiveter => "Schnellnieter",
        Weapon::Scatter => "Streuwerfer",
        Weapon::Barrel => "Druckfass",
        Weapon::Barricade => "Barrikade",
        Weapon::Mine => "Haftmine",
        Weapon::Launcher => "Werfer",
    }
}

fn shot_sound(weapon: Weapon) -> Sound {
    match weapon {
        Weapon::RapidRiveter => Sound::RapidRivet,
        Weapon::Scatter => Sound::Scatter,
        Weapon::Launcher => Sound::Launch,
        Weapon::Riveter | Weapon::Barrel | Weapon::Barricade | Weapon::Mine => Sound::Rivet,
    }
}

fn bonus_name(kind: BonusKind) -> &'static str {
    match kind {
        BonusKind::Turret => "Geschütz! E stellt es auf",
        BonusKind::Rain => "Bombenregen!",
        BonusKind::Nuke => "Atombombe!",
    }
}

/// Wer zusieht und zuhört, und von wo.
#[derive(Clone, Copy)]
pub(super) struct Viewer<'a> {
    pub speaker: &'a Speaker,
    pub me: Option<PlayerId>,
    /// Stelle der eigenen Figur, solange sie steht.
    pub near: Option<Vec3>,
}

impl Viewer<'_> {
    /// Spielt einen Klang; Entferntes ist leiser. Wer nirgends steht, hört alles mittellaut.
    fn hear(&self, sound: Sound, place: Vec3) {
        let volume = self.near.map_or(0.5, |near| 1.0 / (1.0 + near.distance(place) / 7.0));
        self.speaker.play(sound, volume);
    }

    /// Spielt einen Klang, der nicht vom Ort abhängt.
    fn notice(&self, sound: Sound) {
        self.speaker.play(sound, 0.8);
    }
}

/// Fliegende Granate.
#[derive(Debug, Clone, Copy)]
pub(super) struct Throw {
    pub from: Vec3,
    pub to: Vec3,
    pub age: f32,
}

/// Wohin ein Geschütz zuletzt schoss und wann, nach der Uhr von [`Effects`].
#[derive(Debug, Clone, Copy)]
struct Turret {
    tile: Tile,
    aim: f32,
    fired: f32,
}

/// Lage, deren Änderung man hören oder lesen soll.
#[derive(Debug, Default)]
struct Situation {
    round: u16,
    mine: Option<PlayerState>,
    /// `None` vor dem ersten Zustand.
    phase: Option<Phase>,
    boss: bool,
    threatened: bool,
    supplied: bool,
    props: Vec<Prop>,
    sparks: Vec<Spark>,
}

/// Leuchtspur eines Schusses.
#[derive(Debug, Clone, Copy)]
pub(super) struct Tracer {
    pub from: Vec3,
    pub angle: f32,
    pub length: f32,
    pub thickness: f32,
    pub age: f32,
}

#[derive(Debug, Clone)]
pub(super) struct Note {
    pub text: String,
    pub position: Vec3,
    pub color: Color,
    pub age: f32,
}

/// Welche Ereignisse schon gespielt sind. Die Nummern laufen nach 255 wieder bei 0 los.
#[derive(Debug, Default)]
struct Played {
    /// Ob schon ein Zustand ankam.
    started: bool,
    /// `None`, solange es noch kein Ereignis gab.
    last: Option<u8>,
}

impl Played {
    /// Liefert die neuen Ereignisse. Beim ersten Zustand keines: Was vor dem eigenen
    /// Beitritt geschah, ist vorbei.
    fn fresh(&mut self, events: &[Event]) -> Vec<EventKind> {
        if !std::mem::replace(&mut self.started, true) {
            self.last = events.last().map(|event| event.number);
            return Vec::new();
        }
        let mut fresh = Vec::new();
        for event in events {
            let newer = |last: u8| (1..128).contains(&event.number.wrapping_sub(last));
            if self.last.is_none_or(newer) {
                self.last = Some(event.number);
                fresh.push(event.kind);
            }
        }
        fresh
    }
}

pub(super) struct Effects {
    played: Played,
    alive: [bool; MAX_PLAYERS],
    before: Situation,
    /// Wann die Waffe eines Platzes zuletzt aufblitzte, nach der Uhr `clock`.
    muzzles: [f32; MAX_PLAYERS],
    entered: [f32; MAX_PLAYERS],
    turrets: Vec<Turret>,
    throws: Vec<Throw>,
    tracers: Vec<Tracer>,
    pub debris: Debris,
    notes: Vec<Note>,
    clock: f32,
}

impl Default for Effects {
    fn default() -> Self {
        Self {
            played: Played::default(),
            alive: [false; MAX_PLAYERS],
            before: Situation::default(),
            muzzles: [LONG_AGO; MAX_PLAYERS],
            entered: [LONG_AGO; MAX_PLAYERS],
            turrets: Vec::new(),
            throws: Vec::new(),
            tracers: Vec::new(),
            debris: Debris::default(),
            notes: Vec::new(),
            clock: 0.0,
        }
    }
}

impl Effects {
    /// Spielt ab, was seit dem letzten Bild geschehen ist. `places` nennt, wo die
    /// Figuren gerade zu sehen sind.
    pub(super) fn observe(
        &mut self,
        stage: &mut Stage,
        world: &State,
        viewer: Viewer,
        places: impl Fn(PlayerId) -> Option<Vec3>,
        seconds: f32,
    ) {
        self.advance(seconds);
        let first = !self.played.started;
        for event in self.played.fresh(&world.events) {
            self.play(stage, event, viewer, &places);
        }
        let now = Situation::of(world, viewer.me);
        if !first {
            self.compare(&now, viewer);
        }
        self.before = now;
        self.turrets.retain(|turret| {
            let stands = |prop: &Prop| prop.tile == turret.tile && prop.kind == PropKind::Turret;
            world.props.iter().any(stands)
        });
        for player in &world.players {
            let index = seat(player.id);
            let Some(was) = self.alive.get(index).copied() else { continue };
            let place = layout::ground(player.position) + Vec3::Y * 0.4;
            if player.alive() && !was && !first {
                set(&mut self.entered, index, self.clock);
                if matches!(world.phase, Phase::Wave { .. }) {
                    viewer.hear(Sound::Rescue, place);
                }
            } else if was && !player.alive() {
                self.debris.scatter(stage, place, palette::seat(index), 8);
                stage.burst(&Burst { count: 16, ..Burst::sparks(place, FLAME_CORE) });
                stage.burst(&Burst::dust(place));
                viewer.hear(Sound::Down, place);
            }
        }
        self.alive = [false; MAX_PLAYERS];
        for player in &world.players {
            if let Some(alive) = self.alive.get_mut(seat(player.id)) {
                *alive = player.alive();
            }
        }
    }

    /// Meldet, was sich an der Lage und an der eigenen Figur geändert hat.
    fn compare(&mut self, now: &Situation, viewer: Viewer) {
        if now.waving() && !self.before.waving() {
            viewer.notice(Sound::WaveStart);
        }
        if now.over() && !self.before.over() {
            viewer.notice(Sound::Lost);
        }
        if self.before.waving() && !now.waving() && !now.over() {
            viewer.notice(Sound::WaveCleared);
        }
        if now.supplied && !self.before.supplied {
            viewer.notice(Sound::Supply);
        }
        if now.round == self.before.round {
            self.compare_props(now, viewer);
        }
        for spark in &now.sparks {
            if self.before.sparks.iter().all(|other| other.id != spark.id) {
                viewer.hear(Sound::Spark, layout::ground(spark.position()));
            }
        }
        if now.boss && !self.before.boss {
            viewer.notice(Sound::Boss);
        }
        if now.threatened && !self.before.threatened {
            viewer.notice(Sound::Falling);
        }
        let (Some(mine), Some(before)) = (now.mine, self.before.mine) else { return };
        if mine.alive() && mine.health < before.health {
            let low = |health: u8| health < LOW_HEALTH;
            let falls_low = low(mine.health) && !low(before.health);
            viewer.notice(if falls_low { Sound::LowHealth } else { Sound::Hurt });
        }
        if mine.chosen && mine.upgrades != before.upgrades {
            viewer.notice(Sound::Choice);
        }
        if before.unlocked < mine.unlocked {
            let place = viewer.near.unwrap_or(layout::ground(mine.position));
            self.note(format!("Neu: {}", weapon_name(mine.unlocked)), place, WARNING);
            viewer.notice(Sound::Pickup);
        }
    }

    /// Hingestelltes kommt und geht. Fässer und Minen melden ihr Ende als Explosion.
    fn compare_props(&self, now: &Situation, viewer: Viewer) {
        let missing = |prop: &Prop, props: &[Prop]| {
            props.iter().all(|other| (other.tile, other.kind) != (prop.tile, prop.kind))
        };
        for prop in now.props.iter().filter(|prop| missing(prop, &self.before.props)) {
            viewer.hear(Sound::Placed, layout::tile(prop.tile));
        }
        for prop in self.before.props.iter().filter(|prop| missing(prop, &now.props)) {
            if matches!(prop.kind, PropKind::Barricade | PropKind::Turret) {
                viewer.hear(Sound::Wrecked, layout::tile(prop.tile));
            }
        }
    }

    fn advance(&mut self, seconds: f32) {
        // Nach einer Pause soll nichts einen Satz machen.
        let seconds = seconds.clamp(0.0, 0.05);
        self.clock += seconds;
        self.debris.advance(seconds);
        self.tracers.iter_mut().for_each(|tracer| tracer.age += seconds);
        self.tracers.retain(|tracer| tracer.age < TRACER_SECONDS);
        self.throws.iter_mut().for_each(|throw| throw.age += seconds);
        self.throws.retain(|throw| throw.age < THROW_SECONDS);
        self.notes.iter_mut().for_each(|note| note.age += seconds);
        self.notes.retain(|note| note.age < NOTE_SECONDS);
    }

    fn play(
        &mut self,
        stage: &mut Stage,
        event: EventKind,
        viewer: Viewer,
        places: &impl Fn(PlayerId) -> Option<Vec3>,
    ) {
        match event {
            EventKind::Shot { by, aim, reach, weapon } => {
                let Some(place) = places(by) else { return };
                self.trace(stage, place, angle(aim), f32::from(reach) / 4.0, weapon);
                // Das eigene Mündungsfeuer kam schon beim Druck auf die Taste.
                if Some(by) != viewer.me {
                    self.muzzle(by);
                    viewer.hear(shot_sound(weapon), place);
                }
            }
            EventKind::TurretShot { tile, aim, reach } => {
                let (place, aim) = (layout::tile(tile), angle(aim));
                self.trace(stage, place, aim, f32::from(reach) / 4.0, Weapon::RapidRiveter);
                self.turrets.retain(|turret| turret.tile != tile);
                self.turrets.push(Turret { tile, aim, fired: self.clock });
                viewer.hear(Sound::TurretShot, place);
            }
            EventKind::Thrown { by, tile } => {
                let Some(place) = places(by) else { return };
                let from = place + Vec3::Y * GUN_HEIGHT;
                self.throws.push(Throw { from, to: layout::tile(tile), age: 0.0 });
                viewer.hear(Sound::Throw, place);
            }
            EventKind::Explosion { tile } => {
                self.explode(stage, layout::tile(tile), viewer);
            }
            EventKind::Impact { tile, kind } => {
                let place = layout::tile(tile);
                let count = if kind == StrikeKind::Stomp { 14 } else { 5 };
                stage.burst(&Burst {
                    count,
                    size: 0.9,
                    spread: kind.radius(),
                    ..Burst::dust(place)
                });
                self.debris.scatter(stage, place, STONE, count);
                quake(stage, place, viewer, 0.5);
                viewer.hear(Sound::Impact, place);
            }
            EventKind::Wrecked { tile } => {
                let place = layout::tile(tile) + Vec3::Y * 0.4;
                self.debris.scatter(stage, place, STONE, 5);
                stage.burst(&Burst { count: 7, ..Burst::sparks(place, FLAME) });
                stage.burst(&Burst { count: 2, ..Burst::dust(place) });
                viewer.hear(Sound::Wrecked, place);
            }
            EventKind::Refill { by, weapon } => {
                let Some(place) = places(by) else { return };
                let sparks = Burst::sparks(place + Vec3::Y * 0.5, GOOD);
                stage.burst(&Burst { count: 8, speed: 2.6, size: 0.12, ..sparks });
                if Some(by) == viewer.me {
                    self.note(format!("+ {}", weapon_name(weapon)), place, GOOD);
                    viewer.notice(Sound::Pickup);
                }
            }
            EventKind::Bonus { by, kind } => {
                let Some(place) = places(by) else { return };
                self.note(bonus_name(kind).into(), place, WARNING);
                self.debris.flash(place + Vec3::Y * 0.6, WARNING, 3.0);
                viewer.hear(Sound::Bonus, place);
                match kind {
                    BonusKind::Turret => {}
                    BonusKind::Rain => viewer.notice(Sound::Falling),
                    BonusKind::Nuke => {
                        let above = layout::to_camera() * NUKE_DISTANCE;
                        self.debris.flash(above, FLAME_CORE, NUKE_FLASH);
                        stage.shake(1.0);
                        viewer.notice(Sound::Nuke);
                    }
                }
            }
        }
    }

    fn trace(&mut self, stage: &mut Stage, place: Vec3, angle: f32, reach: f32, weapon: Weapon) {
        let thickness = match weapon {
            Weapon::Scatter => 0.05,
            Weapon::Launcher => 0.16,
            _ => 0.07,
        };
        for offset in weapon.fan() {
            let angle = angle + offset;
            let from = place + Vec3::Y * GUN_HEIGHT + layout::direction(angle) * MUZZLE;
            let length = (reach - MUZZLE).max(0.1);
            self.tracers.push(Tracer { from, angle, length, thickness, age: 0.0 });
        }
        let hit = place + Vec3::Y * GUN_HEIGHT + layout::direction(angle) * reach;
        let sparks = Burst::sparks(hit, FLAME_CORE);
        stage.burst(&Burst { count: 3, speed: 2.4, lift: 1.2, size: 0.1, life: 0.3, ..sparks });
    }

    /// Eigener Schuss, sobald die Taste gedrückt ist.
    pub(super) fn shoot(&mut self, id: PlayerId, weapon: Weapon, speaker: &Speaker) {
        self.muzzle(id);
        speaker.play(shot_sound(weapon), 0.6);
    }

    /// Lässt die Waffe eines Platzes aufblitzen.
    fn muzzle(&mut self, id: PlayerId) {
        set(&mut self.muzzles, seat(id), self.clock);
    }

    fn explode(&mut self, stage: &mut Stage, place: Vec3, viewer: Viewer) {
        let sparks = Burst::sparks(place + Vec3::Y * 0.4, FLAME_CORE);
        stage.burst(&Burst { count: 14, speed: 7.0, lift: 3.2, life: 0.8, ..sparks });
        let flames = Burst::flame(place + Vec3::Y * 0.4);
        stage.burst(&Burst { count: 10, speed: 3.0, size: 1.1, spread: 0.9, ..flames });
        stage.burst(&Burst { count: 5, size: 0.9, spread: 0.8, ..Burst::dust(place) });
        self.debris.flash(place + Vec3::Y * 0.5, FLAME, 3.4);
        quake(stage, place, viewer, 0.6);
        viewer.hear(Sound::Explosion, place);
    }

    fn note(&mut self, text: String, place: Vec3, color: Color) {
        self.notes.push(Note { text, position: place + Vec3::Y * 1.6, color, age: 0.0 });
    }

    // ----- Für die Darstellung -----

    /// Stärke des Mündungsfeuers von 0 bis 1.
    pub(super) fn muzzle_glow(&self, id: PlayerId) -> f32 {
        (1.0 - self.since(&self.muzzles, id) / MUZZLE_SECONDS).max(0.0)
    }

    /// Sekunden, seit die Figur auf dem Feld steht.
    pub(super) fn entered_for(&self, id: PlayerId) -> f32 {
        self.since(&self.entered, id)
    }

    /// Richtung, in die das Geschütz auf der Kachel zuletzt schoss, und die Stärke seines
    /// Mündungsfeuers von 0 bis 1. `None`, solange es noch nicht geschossen hat.
    pub(super) fn turret(&self, tile: Tile) -> Option<(f32, f32)> {
        let turret = self.turrets.iter().find(|turret| turret.tile == tile)?;
        Some((turret.aim, (1.0 - (self.clock - turret.fired) / MUZZLE_SECONDS).max(0.0)))
    }

    pub(super) fn throws(&self) -> &[Throw] {
        &self.throws
    }

    pub(super) fn tracers(&self) -> &[Tracer] {
        &self.tracers
    }

    pub(super) fn notes(&self) -> &[Note] {
        &self.notes
    }

    fn since(&self, times: &[f32], id: PlayerId) -> f32 {
        self.clock - times.get(seat(id)).copied().unwrap_or(LONG_AGO)
    }
}

impl Situation {
    fn waving(&self) -> bool {
        matches!(self.phase, Some(Phase::Wave { .. }))
    }

    fn over(&self) -> bool {
        matches!(self.phase, Some(Phase::Over { .. }))
    }

    fn of(world: &State, me: Option<PlayerId>) -> Self {
        Self {
            round: world.round,
            mine: me.and_then(|me| world.player(me)).copied(),
            phase: Some(world.phase),
            boss: world.enemies.iter().any(|enemy| enemy.kind() == EnemyKind::Shredder),
            threatened: world.strikes.iter().any(|strike| strike.kind.is_hostile()),
            supplied: world.bonus.is_some(),
            props: world.props.clone(),
            sparks: world.sparks.clone(),
        }
    }
}

/// Erschüttert die Kamera, je näher, desto stärker.
fn quake(stage: &mut Stage, place: Vec3, viewer: Viewer, strength: f32) {
    let closeness = viewer.near.map_or(0.0, |near| 1.0 - near.distance(place) / SHAKE_REACH);
    if closeness > 0.0 {
        stage.shake(strength * (0.25 + 0.75 * closeness));
    }
}

/// Platznummern kommen aus dem Netz: nie ungeprüft als Index benutzen.
pub(super) fn seat(id: PlayerId) -> usize {
    usize::from(id.0)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn events(numbers: &[u8]) -> Vec<Event> {
        let kind = EventKind::Refill { by: PlayerId(0), weapon: Weapon::Mine };
        numbers.iter().map(|&number| Event { number, kind }).collect()
    }

    #[test]
    fn every_event_plays_once_even_when_the_numbers_wrap() {
        let mut played = Played::default();
        assert_eq!(played.fresh(&events(&[250, 251])).len(), 0, "vor dem Beitritt");
        assert_eq!(played.fresh(&events(&[250, 251, 252])).len(), 1);
        assert_eq!(played.fresh(&events(&[251, 252])).len(), 0);
        assert_eq!(played.fresh(&events(&[254, 255, 0, 1])).len(), 4, "Lücke und Überlauf");
        assert_eq!(played.fresh(&events(&[255, 0, 1, 2])).len(), 1);
    }

    #[test]
    fn the_very_first_event_of_a_match_is_not_lost() {
        let mut played = Played::default();
        assert_eq!(played.fresh(&[]), []);
        assert_eq!(played.fresh(&events(&[200])).len(), 1);
    }
}
