//! Kurzlebiges: Schüsse, Explosionen, Trümmer, aufsteigende Texte.
//!
//! Der ausrichtende Rechner schickt [`Event`]s mit, jedes in mehreren Zuständen
//! hintereinander. [`Effects`] merkt sich das letzte gespielte und spielt nur neuere.

use lancenter_scrapyard::{Event, EventKind, MAX_PLAYERS, PlayerId, State, Weapon, angle};
use macroquad::prelude::*;

use super::layout;
use crate::{
    games::realtime::set,
    scene::{
        Burst, Debris, Stage,
        palette::{self, FLAME, FLAME_CORE, GOOD, STONE, WARNING},
    },
};

pub(super) const TRACER_SECONDS: f32 = 0.09;
pub(super) const MUZZLE_SECONDS: f32 = 0.07;
pub(super) const NOTE_SECONDS: f32 = 1.4;
/// Weiter entfernte Explosionen erschüttern die Kamera nicht.
const SHAKE_REACH: f32 = 8.0;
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
    unlocked: Option<Weapon>,
    /// Wann die Waffe eines Platzes zuletzt aufblitzte, nach der Uhr `clock`.
    muzzles: [f32; MAX_PLAYERS],
    entered: [f32; MAX_PLAYERS],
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
            unlocked: None,
            muzzles: [LONG_AGO; MAX_PLAYERS],
            entered: [LONG_AGO; MAX_PLAYERS],
            tracers: Vec::new(),
            debris: Debris::default(),
            notes: Vec::new(),
            clock: 0.0,
        }
    }
}

impl Effects {
    /// Spielt ab, was seit dem letzten Bild geschehen ist. `places` nennt, wo die
    /// Figuren gerade zu sehen sind, `near` die Stelle der eigenen.
    pub(super) fn observe(
        &mut self,
        stage: &mut Stage,
        world: &State,
        me: Option<PlayerId>,
        places: impl Fn(PlayerId) -> Option<Vec3>,
        near: Option<Vec3>,
        seconds: f32,
    ) {
        self.advance(seconds);
        let first = !self.played.started;
        for event in self.played.fresh(&world.events) {
            self.play(stage, event, me, &places, near);
        }
        for player in &world.players {
            let index = seat(player.id);
            let Some(was) = self.alive.get(index).copied() else { continue };
            let place = layout::ground(player.position) + Vec3::Y * 0.4;
            if player.alive() && !was && !first {
                set(&mut self.entered, index, self.clock);
            } else if was && !player.alive() {
                self.debris.scatter(stage, place, palette::seat(index), 8);
                stage.burst(&Burst { count: 16, ..Burst::sparks(place, FLAME_CORE) });
                stage.burst(&Burst::dust(place));
            }
            if Some(player.id) == me {
                if self.unlocked.is_some_and(|before| before < player.unlocked) {
                    let text = format!("Neu: {}", weapon_name(player.unlocked));
                    self.note(text, near.unwrap_or(place), WARNING);
                }
                self.unlocked = Some(player.unlocked);
            }
        }
        self.alive = [false; MAX_PLAYERS];
        for player in &world.players {
            if let Some(alive) = self.alive.get_mut(seat(player.id)) {
                *alive = player.alive();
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
        self.notes.iter_mut().for_each(|note| note.age += seconds);
        self.notes.retain(|note| note.age < NOTE_SECONDS);
    }

    fn play(
        &mut self,
        stage: &mut Stage,
        event: EventKind,
        me: Option<PlayerId>,
        places: &impl Fn(PlayerId) -> Option<Vec3>,
        near: Option<Vec3>,
    ) {
        match event {
            EventKind::Shot { by, aim, reach, weapon } => {
                let Some(place) = places(by) else { return };
                self.trace(stage, place, angle(aim), f32::from(reach) / 4.0, weapon);
                // Das eigene Mündungsfeuer war schon beim Druck auf die Taste zu sehen.
                if Some(by) != me {
                    self.muzzle(by);
                }
            }
            EventKind::Explosion { tile } => self.explode(stage, layout::tile(tile), near),
            EventKind::Wrecked { tile } => {
                let place = layout::tile(tile) + Vec3::Y * 0.4;
                self.debris.scatter(stage, place, STONE, 5);
                stage.burst(&Burst { count: 7, ..Burst::sparks(place, FLAME) });
                stage.burst(&Burst { count: 2, ..Burst::dust(place) });
            }
            EventKind::Refill { by, weapon } => {
                let Some(place) = places(by) else { return };
                let sparks = Burst::sparks(place + Vec3::Y * 0.5, GOOD);
                stage.burst(&Burst { count: 8, speed: 2.6, size: 0.12, ..sparks });
                if Some(by) == me {
                    self.note(format!("+ {}", weapon_name(weapon)), place, GOOD);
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

    /// Lässt die Waffe eines Platzes aufblitzen.
    pub(super) fn muzzle(&mut self, id: PlayerId) {
        set(&mut self.muzzles, seat(id), self.clock);
    }

    fn explode(&mut self, stage: &mut Stage, place: Vec3, near: Option<Vec3>) {
        let sparks = Burst::sparks(place + Vec3::Y * 0.4, FLAME_CORE);
        stage.burst(&Burst { count: 14, speed: 7.0, lift: 3.2, life: 0.8, ..sparks });
        let flames = Burst::flame(place + Vec3::Y * 0.4);
        stage.burst(&Burst { count: 10, speed: 3.0, size: 1.1, spread: 0.9, ..flames });
        stage.burst(&Burst { count: 5, size: 0.9, spread: 0.8, ..Burst::dust(place) });
        self.debris.flash(place + Vec3::Y * 0.5, FLAME, 3.4);
        let closeness = near.map_or(0.0, |near| 1.0 - near.distance(place) / SHAKE_REACH);
        if closeness > 0.0 {
            stage.shake(0.15 + 0.45 * closeness);
        }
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
