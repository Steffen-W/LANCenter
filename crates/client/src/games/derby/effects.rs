//! Kurzlebiges: Funken, Trümmer, Rauch, aufsteigende Texte und alle Klänge.
//!
//! Der ausrichtende Rechner schickt [`Event`]s mit, jedes in mehreren Zuständen
//! hintereinander. [`Effects`] merkt sich das letzte gespielte und spielt nur neuere.

use std::collections::VecDeque;

use lancenter_derby::{
    Body, CarClass, CarState, Event, EventKind, Fixture, FixtureKind, Layout, MAX_PLAYERS, Phase,
    PlayerId, Position, PropKind, Ruins, Spot, State, WATER_LEVEL, scrape, turn_between,
};
use macroquad::prelude::*;

use super::{
    layout,
    town::{BRICK, GLASS, WATER},
};
use crate::{
    games::realtime::set,
    scene::{
        Burst, Debris, Paint, Shape, Stage, approach, ease_out, grain,
        palette::{self, COAL, DUST, EMBER, FLAME, FLAME_CORE, IVORY, STONE, WARNING, WOOD},
    },
    sound::{Motor, Sound, Speaker},
};

pub(super) const NOTE_SECONDS: f32 = 1.2;
const FLASH_SECONDS: f32 = 0.32;
/// Schaden am selben Gegner innerhalb dieser Zeit wird zu einem Text zusammengezählt.
const NOTE_MERGE_SECONDS: f32 = 0.45;
/// Weiter Entferntes erschüttert die Kamera nicht.
const SHAKE_REACH: f32 = 7.0;
/// Ab diesem Tempo quer zur Fahrtrichtung (Kacheln pro Sekunde) rutschen die Reifen.
const SLIDING: f32 = 2.2;

/// Sprünge ab dieser Dauer (Sekunden) und Drehungen ab diesem Winkel bekommen einen Text.
const PROUD_JUMP: f32 = 0.45;
const FULL_ROLL: f32 = 4.7;
/// So lange bleibt der Rußfleck einer Explosion.
const SCORCH_SECONDS: f32 = 25.0;
const MAX_SCORCHES: usize = 16;
/// Ab diesem Tempo wirbelt loser Boden Staub auf.
const DUSTY_SPEED: f32 = 5.0;
/// Schneller als das wirkt es wie Rasen, siehe [`Effects::rush`].
const RUSHING: f32 = 11.5;

/// Wer zusieht und zuhört, und von wo.
#[derive(Clone, Copy)]
pub(super) struct Viewer<'a> {
    pub speaker: &'a Speaker,
    pub me: Option<PlayerId>,
    /// Das eigene Auto, solange es fährt.
    pub own: Option<Body>,
    /// Wie weit das eigene Gaspedal gedrückt ist, rückwärts negativ.
    pub throttle: f32,
    pub layout: Layout,
    /// Ob das eigene Auto ein Triebwerk hat.
    pub jet: bool,
}

impl Viewer<'_> {
    fn near(&self) -> Option<Vec3> {
        self.own.map(|own| layout::place(&own))
    }

    /// Spielt einen Klang; Entferntes ist leiser. Wer nicht fährt, hört alles mittellaut.
    fn hear(&self, sound: Sound, place: Vec3, volume: f32) {
        let closeness = self.near().map_or(0.5, |near| 1.0 / (1.0 + near.distance(place) / 8.0));
        self.speaker.play(sound, (volume * closeness).clamp(0.0, 1.0));
    }

    /// Spielt einen Klang, der nicht vom Ort abhängt.
    fn notice(&self, sound: Sound) {
        self.speaker.play(sound, 0.8);
    }

    /// Erschüttert die Kamera, je näher am eigenen Auto, desto stärker.
    fn quake(&self, stage: &mut Stage, place: Vec3, strength: f32) {
        let closeness = self.near().map_or(0.0, |near| 1.0 - near.distance(place) / SHAKE_REACH);
        if closeness > 0.0 {
            stage.shake(strength * (0.25 + 0.75 * closeness));
        }
    }
}

/// Text, der von einer Stelle aufsteigt, etwa angerichteter Schaden.
#[derive(Debug, Clone)]
pub(super) struct Note {
    pub text: String,
    pub position: Vec3,
    pub color: Color,
    pub age: f32,
    /// Wem wie viel Schaden zugefügt wurde, damit weiterer dazugezählt werden kann.
    damage: Option<(PlayerId, u32)>,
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
    /// So weit voraus gilt eine Nummer noch als neuer. Mehr als die Hälfte, denn nach einer
    /// langen Pause kann viel fehlen, während Älteres nur knapp zurückliegt.
    const AHEAD: std::ops::RangeInclusive<u8> = 1..=192;

    /// Liefert die neuen Ereignisse. Beim ersten Zustand keines: Was vor dem eigenen
    /// Beitritt geschah, ist vorbei.
    ///
    /// Das zuletzt gespielte muss nicht mehr in der Liste stehen: Geht jemand, verschwinden
    /// auch die Ereignisse, die ihn nennen.
    fn fresh<'a>(&mut self, events: &'a [Event]) -> &'a [Event] {
        let before = self.last;
        self.last = events.last().map(|event| event.number).or(before);
        if !std::mem::replace(&mut self.started, true) {
            return &[];
        }
        let newer = |event: &Event| {
            before.is_none_or(|last| Self::AHEAD.contains(&event.number.wrapping_sub(last)))
        };
        let start = events.iter().position(newer).unwrap_or(events.len());
        events.get(start..).unwrap_or_default()
    }
}

/// Lage, deren Änderung man hören soll.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
struct Situation {
    round: u16,
    /// `None` vor dem ersten Zustand.
    phase: Option<Phase>,
    /// Ganze Sekunden bis zur Strafe für Untätigkeit, solange davor gewarnt wird.
    warning: Option<u8>,
    boosting: [bool; MAX_PLAYERS],
}

impl Situation {
    fn of(state: &State, me: Option<PlayerId>) -> Self {
        let mut boosting = [false; MAX_PLAYERS];
        for car in state.cars.iter().filter(|car| car.drives()) {
            set(&mut boosting, usize::from(car.id.0), car.boosting);
        }
        let mine = me.and_then(|me| state.car(me));
        let warning = mine.and_then(CarState::idle_warning).map(|left| left.ceil() as u8);
        Self { round: state.round, phase: Some(state.phase), warning, boosting }
    }

    /// Ganze Sekunden bis zum Start.
    fn countdown(&self) -> Option<u8> {
        let phase = self.phase.filter(|phase| matches!(phase, Phase::Countdown { .. }))?;
        // Drei Sekunden sind gerundet ein Hauch mehr und zählten sonst als vier.
        phase.seconds_left().map(|left| (left - 0.01).ceil() as u8)
    }

    fn is_playing(&self) -> bool {
        matches!(self.phase, Some(Phase::Playing { .. }))
    }

    /// Welcher Klang zum Wechsel von `before` hierher gehört, soweit er alle angeht.
    fn signal(&self, before: &Self, me: Option<PlayerId>) -> Option<Sound> {
        if let Some(count) = self.countdown() {
            let ticks = count > 0 && before.countdown() != Some(count);
            return ticks.then_some(Sound::Beep);
        }
        if self.is_playing() && before.countdown().is_some() {
            return Some(Sound::Go);
        }
        match (self.phase, before.phase) {
            (Some(Phase::Over { .. }), Some(Phase::Over { .. })) => None,
            (Some(Phase::Over { winner, .. }), _) => Some(Sound::outcome(winner, me)),
            _ => None,
        }
    }
}

/// Spuren rutschender Reifen auf dem Boden.
struct Tracks {
    marks: VecDeque<(Mat4, f32)>,
    /// Wo die Hinterräder eines Platzes die letzte Spur beendet haben.
    ends: [Option<[Vec3; 2]>; MAX_PLAYERS],
    /// Liegendes Quadrat mit Kantenlänge 1.
    strip: Shape,
}

impl Default for Tracks {
    fn default() -> Self {
        let mut strip = Shape::default();
        let [a, b, c, d] = [(-0.5, -0.5), (0.5, -0.5), (0.5, 0.5), (-0.5, 0.5)]
            .map(|(x, z)| strip.point(vec3(x, 0.0, z), Vec3::Y));
        strip.quad(a, b, c, d);
        Self { marks: VecDeque::new(), ends: [None; MAX_PLAYERS], strip }
    }
}

impl Tracks {
    const MOST: usize = 260;
    const SECONDS: f32 = 14.0;
    /// Länge eines Stücks. Kürzere wären zahlreich, längere in Kurven eckig.
    const PIECE: f32 = 0.3;
    /// Weiter rutscht nichts zwischen zwei Bildern.
    const GAP: f32 = 1.5;

    fn advance(&mut self, seconds: f32) {
        self.marks.iter_mut().for_each(|(_, age)| *age += seconds);
        self.marks.retain(|&(_, age)| age < Self::SECONDS);
    }

    fn follow(&mut self, seat: usize, wheels: Option<[Vec3; 2]>) {
        let Some(end) = self.ends.get_mut(seat) else { return };
        let (Some(from), Some(to)) = (*end, wheels) else {
            *end = wheels;
            return;
        };
        let reach = from.into_iter().zip(to).map(|(from, to)| from.distance(to));
        let longest = reach.fold(0.0, f32::max);
        if longest < Self::PIECE {
            return;
        }
        *end = wheels;
        if longest > Self::GAP {
            return;
        }
        for (from, to) in from.into_iter().zip(to) {
            let step = to - from;
            let mark = Mat4::from_scale_rotation_translation(
                vec3(0.13, 1.0, step.length() + 0.04),
                Quat::from_rotation_y(step.x.atan2(step.z)),
                (from + to) / 2.0,
            );
            if self.marks.len() >= Self::MOST {
                self.marks.pop_front();
            }
            self.marks.push_back((mark, 0.0));
        }
    }

    fn draw(&self, stage: &mut Stage) {
        for &(mark, age) in &self.marks {
            let opacity = 0.42 * ((Self::SECONDS - age) / 5.0).min(1.0);
            stage.shape(&self.strip, mark, Paint::decal(COAL, opacity));
        }
    }
}

/// Was ein Auto gerade in der Luft oder auf dem Dach treibt.
#[derive(Debug, Clone, Copy, Default)]
struct Stunt {
    /// Sekunden ohne Bodenkontakt.
    airborne: f32,
    /// Drehung um die Längsachse seit dem letzten festen Stand.
    rolled: f32,
    roll: f32,
    climb: f32,
}

/// Was beim Aufkommen zu melden ist.
#[derive(Debug, Clone, Copy, PartialEq)]
enum Landing {
    /// Mit diesem Tempo, nach so vielen Sekunden.
    Touchdown { speed: f32, airborne: f32 },
    /// Wieder auf den Rädern nach mindestens einer Drehung.
    Rolled,
}

impl Stunt {
    fn follow(&mut self, body: &Body, flies: bool, seconds: f32) -> Option<Landing> {
        let before = std::mem::replace(self, Self { roll: body.roll, climb: body.climb, ..*self });
        if flies || body.is_tipped() {
            self.rolled += turn_between(before.roll, body.roll);
        }
        if flies {
            self.airborne += seconds;
            return None;
        }
        self.airborne = 0.0;
        if !body.is_tipped() {
            let rolled = std::mem::take(&mut self.rolled);
            if rolled.abs() > FULL_ROLL {
                return Some(Landing::Rolled);
            }
        }
        (before.airborne > 0.12)
            .then_some(Landing::Touchdown { speed: -before.climb, airborne: before.airborne })
    }
}

/// Lichtblitz einer Explosion, der sich bis `radius` ausbreitet und verblasst.
struct Flash {
    place: Vec3,
    radius: f32,
    age: f32,
}

#[derive(Default)]
pub(super) struct Effects {
    played: Played,
    before: Situation,
    debris: Debris,
    flashes: Vec<Flash>,
    notes: Vec<Note>,
    tracks: Tracks,
    /// Angefangener Anteil der nächsten Staubwolke und des nächsten Funkens je Platz.
    dust: [f32; MAX_PLAYERS],
    grind: [f32; MAX_PLAYERS],
    stunts: [Stunt; MAX_PLAYERS],
    /// Rußflecken und ihr Alter.
    scorches: VecDeque<(Vec3, f32)>,
    /// Wer gerade im See liegt.
    wet: [bool; MAX_PLAYERS],
    /// Wer schon im Ziel gefeiert wurde.
    cheered: [bool; MAX_PLAYERS],
    /// Fahrtwind und Schmerz des eigenen Autos von 0 bis 1.
    rush: f32,
    pain: f32,
    motor: Motor,
    /// Was gerade als zerstört zu sehen ist; `None` vor dem ersten Zustand der Runde.
    ruins: Option<Ruins>,
    /// Was das eigene Auto schon umgefahren hat, ohne dass es bestätigt ist, und seit wann.
    foreseen: Vec<(usize, f32)>,
    leaks: Vec<Leak>,
}

/// Was aus Zerstörtem noch eine Weile herausschießt.
struct Leak {
    kind: FixtureKind,
    place: Vec3,
    age: f32,
    /// Angefangener Anteil des nächsten Teilchens.
    due: f32,
}

impl Leak {
    /// Sekunden, bis es versiegt, und Teilchen je Sekunde; `None`, wenn nichts austritt.
    fn of(kind: FixtureKind) -> Option<(f32, f32)> {
        match kind {
            FixtureKind::Hydrant => Some((30.0, 42.0)),
            FixtureKind::Pipe => Some((14.0, 14.0)),
            FixtureKind::Pump => Some((16.0, 13.0)),
            FixtureKind::Tank => Some((26.0, 24.0)),
            _ => None,
        }
    }

    /// 1, solange es kräftig austritt; zum Schluss versiegt es langsam.
    fn strength(&self) -> f32 {
        Self::of(self.kind).map_or(0.0, |(life, _)| ((life - self.age) / 5.0).clamp(0.0, 1.0))
    }

    /// Größe des Feuers; `None`, wenn hier nichts brennt.
    fn fire(&self) -> Option<f32> {
        match self.kind {
            FixtureKind::Pump => Some(0.65),
            FixtureKind::Tank => Some(1.05),
            _ => None,
        }
    }

    fn burst(&self) -> Burst {
        let place = self.place + Vec3::Y * 0.2;
        match self.kind {
            FixtureKind::Hydrant => {
                let water = Burst::sparks(place, WATER);
                Burst { speed: 1.1, lift: 7.0, size: 0.24, life: 1.2, ..water }
            }
            FixtureKind::Pipe => {
                let steam = Burst { color: IVORY, ..Burst::dust(place) };
                Burst { speed: 1.0, lift: 4.2, size: 0.5, life: 1.0, ..steam }
            }
            FixtureKind::Tank => {
                Burst { size: 1.1, spread: 0.9, lift: 1.6, life: 0.8, ..Burst::flame(place) }
            }
            _ => Burst { size: 0.75, spread: 0.35, lift: 1.4, ..Burst::flame(place) },
        }
    }
}

impl Effects {
    /// Vergleicht mit dem vorigen Bild und löst aus, was neu ist. `cars` sind die Autos, wie
    /// sie gezeichnet werden.
    pub(super) fn observe(
        &mut self,
        stage: &mut Stage,
        world: &State,
        cars: &[CarState],
        viewer: Viewer,
        seconds: f32,
    ) {
        // Nach einer Pause soll nichts einen Satz machen.
        let seconds = seconds.clamp(0.0, 0.05);
        self.advance(seconds);
        self.fade_flashes(stage, seconds);
        let now = Situation::of(world, viewer.me);
        if now.round != self.before.round {
            self.tracks = Tracks::default();
            self.scorches.clear();
            self.leaks.clear();
            self.foreseen.clear();
            self.ruins = None;
            (self.stunts, self.cheered) = Default::default();
        }
        self.demolish(stage, world, viewer, seconds);
        self.leak(stage, world, viewer, seconds);
        let first = !self.played.started;
        for event in self.played.fresh(&world.events) {
            self.play(stage, event.kind, world, cars, viewer);
        }
        if !first {
            self.signal(&now, cars, viewer);
        }
        self.before = now;
        for car in cars {
            let flies = car.body.is_flying(world.layout);
            self.slide(stage, car, world.layout, flies, seconds);
            self.scrape(stage, car, world.layout, flies, seconds);
            self.land(stage, car, flies, viewer, seconds);
            self.splash(stage, car, viewer);
            self.cheer(stage, car, first, viewer);
        }
        let speed = viewer.own.map_or(0.0, |own| own.speed());
        self.rush = approach(self.rush, ((speed - RUSHING) / 7.0).clamp(0.0, 1.0), 6.0, seconds);
        self.pain = approach(self.pain, 0.0, 3.5, seconds);
        self.run_motor(viewer, seconds);
    }

    /// Was gerade brennt: Fuß und Größe der Flammen.
    pub(super) fn fires(&self) -> impl Iterator<Item = (Vec3, f32)> {
        self.leaks.iter().filter_map(|leak| Some((leak.place, leak.fire()? * leak.strength())))
    }

    /// Was als zerstört zu zeichnen ist.
    pub(super) fn ruins(&self) -> Ruins {
        self.ruins.unwrap_or_default()
    }

    pub(super) fn notes(&self) -> &[Note] {
        &self.notes
    }

    /// Wie sehr das eigene Auto rast, von 0 bis 1.
    pub(super) fn rush(&self) -> f32 {
        self.rush
    }

    /// Wie frisch und hart es zuletzt getroffen wurde, von 0 bis 1.
    pub(super) fn pain(&self) -> f32 {
        self.pain
    }

    /// Ruß und Reifenspuren; sie gehören unter alles andere.
    pub(super) fn draw_tracks(&self, stage: &mut Stage) {
        for &(place, age) in &self.scorches {
            let strength = 0.4 * ((SCORCH_SECONDS - age) / 6.0).min(1.0);
            stage.shadow(place, Vec2::splat(1.7), strength);
        }
        self.tracks.draw(stage);
    }

    pub(super) fn draw_debris(&self, stage: &mut Stage, eye: Vec3) {
        self.debris.draw(stage);
        for flash in &self.flashes {
            let progress = flash.age / FLASH_SECONDS;
            let radius = flash.radius * (0.3 + 0.7 * ease_out(progress));
            let strength = 0.8 * (1.0 - progress).powi(2);
            let (place, radius) = above_ground(eye, flash.place, radius);
            stage.halo(place, radius, FLAME, strength);
        }
    }

    fn advance(&mut self, seconds: f32) {
        self.debris.advance(seconds);
        self.tracks.advance(seconds);
        self.scorches.iter_mut().for_each(|(_, age)| *age += seconds);
        self.scorches.retain(|&(_, age)| age < SCORCH_SECONDS);
        self.notes.iter_mut().for_each(|note| note.age += seconds);
        self.notes.retain(|note| note.age < NOTE_SECONDS);
    }

    /// Der Rauch kommt erst, wenn der Blitz verblasst ist. Davor verdeckte er ihn mit harten
    /// Rändern, denn auch Durchscheinendes schreibt die Tiefe.
    fn fade_flashes(&mut self, stage: &mut Stage, seconds: f32) {
        self.flashes.retain_mut(|flash| {
            flash.age += seconds;
            let glows = flash.age < FLASH_SECONDS;
            if !glows {
                let smoke = Burst::dust(flash.place + Vec3::Y * 0.2);
                let smoke = Burst { spread: 0.7, life: 1.3, color: COAL, ..smoke };
                stage.burst(&Burst { count: 6, size: 0.9, ..smoke });
            }
            glows
        });
    }

    fn signal(&self, now: &Situation, cars: &[CarState], viewer: Viewer) {
        if let Some(sound) = now.signal(&self.before, viewer.me) {
            viewer.notice(sound);
        }
        if now.warning.is_some() && now.warning != self.before.warning {
            let begins = self.before.warning.is_none();
            viewer.notice(if begins { Sound::LowHealth } else { Sound::Beep });
        }
        for car in cars {
            let seat = usize::from(car.id.0);
            let burns = |situation: &Situation| situation.boosting.get(seat) == Some(&true);
            if burns(now) && !burns(&self.before) {
                viewer.hear(Sound::Boost, layout::place(&car.body), 0.8);
            }
        }
    }

    fn play(
        &mut self,
        stage: &mut Stage,
        event: EventKind,
        world: &State,
        cars: &[CarState],
        viewer: Viewer,
    ) {
        let spot = |at: Spot| {
            let at = at.position();
            layout::ground(at) + Vec3::Y * height_at(at, cars, world.layout)
        };
        match event {
            EventKind::Hit { by, victim, damage, at, .. } => {
                let place = spot(at) + Vec3::Y * 0.4;
                let force = (f32::from(damage) / 25.0).min(1.0);
                let count = 6 + (18.0 * force) as usize;
                let sparks = Burst::sparks(place, FLAME_CORE);
                stage.burst(&Burst { count, speed: 4.0 + 4.0 * force, size: 0.12, ..sparks });
                self.debris.scatter(stage, place, seat_color(victim), 1 + (6.0 * force) as usize);
                if force > 0.4 {
                    // Glas und Staub.
                    let glass = Burst::sparks(place + Vec3::Y * 0.2, DUST);
                    stage.burst(&Burst { count: 8, speed: 3.0, size: 0.07, ..glass });
                    stage.burst(&Burst { count: 3, ..Burst::dust(place) });
                }
                viewer.hear(Sound::Crash, place, 0.45 + 0.55 * force);
                let involved = viewer.me == Some(by) || viewer.me == Some(victim);
                let strength = if involved { 0.25 + 0.45 * force } else { 0.3 * force };
                viewer.quake(stage, place, strength);
                if viewer.me == Some(victim) {
                    self.pain = self.pain.max(0.35 + 0.65 * force);
                }
                if viewer.me == Some(by) && by != victim {
                    self.count_damage(victim, damage, place);
                }
            }
            EventKind::Bump { at, strength } => {
                let place = spot(at) + Vec3::Y * 0.3;
                let force = f32::from(strength) / 255.0;
                let soft = is_soft(world, place);
                if soft {
                    stage.burst(&Burst { count: 3, ..Burst::dust(place) });
                } else {
                    let count = 2 + (9.0 * force) as usize;
                    let sparks = Burst::sparks(place, FLAME_CORE);
                    stage.burst(&Burst { count, speed: 3.5, size: 0.1, life: 0.45, ..sparks });
                }
                let sound = if soft { Sound::TyreBounce } else { Sound::Bump };
                viewer.hear(sound, place, 0.25 + 0.75 * force);
                viewer.quake(stage, place, 0.35 * force);
            }
            EventKind::Broken { at } => {
                let place = spot(at) + Vec3::Y * 0.3;
                self.debris.scatter(stage, place, WOOD, 7);
                stage.burst(&Burst { count: 4, ..Burst::dust(place) });
                viewer.hear(Sound::Splinter, place, 0.9);
            }
            EventKind::Explosion { at } => {
                let place = spot(at);
                self.explode(stage, place, 1.0);
                self.debris.scatter(stage, place, palette::EMBER, 5);
                viewer.quake(stage, place, 0.7);
                viewer.hear(Sound::Explosion, place, 1.0);
            }
            EventKind::Wrecked { victim, by } => {
                let Some(car) = cars.iter().find(|car| car.id == victim) else { return };
                let place = layout::place(&car.body);
                self.explode(stage, place, 0.8);
                self.debris.scatter(stage, place + Vec3::Y * 0.4, seat_color(victim), 9);
                self.debris.scatter(stage, place + Vec3::Y * 0.4, COAL, 4);
                viewer.hear(Sound::CarWrecked, place, 1.0);
                viewer.quake(stage, place, 0.6);
                if viewer.me == Some(victim) {
                    stage.shake(0.8);
                } else if viewer.me.is_some() && viewer.me == by {
                    // Etwas höher als der Schaden, der gerade an derselben Stelle aufsteigt.
                    self.note("Totalschaden!".into(), place + Vec3::Y * 0.9, WARNING, None);
                }
            }
        }
    }

    /// Zeigt, was neu zu Bruch ging. Was das eigene Auto umfährt, zerspringt sofort; das eigene Auto
    /// ist dem Zustand voraus, und das Glas bräche sonst erst hinter ihm.
    fn demolish(&mut self, stage: &mut Stage, world: &State, viewer: Viewer, seconds: f32) {
        /// So lange wird auf die Bestätigung gewartet, bevor es doch wieder steht.
        const PATIENCE: f32 = 0.6;
        let Some(site) = world.layout.site() else { return };
        self.foreseen.iter_mut().for_each(|(_, age)| *age += seconds);
        self.foreseen.retain(|&(number, age)| age < PATIENCE && !world.ruins.contains(number));
        if let Some(own) = &viewer.own {
            for number in site.smashed_by(own) {
                let is_known = self.foreseen.iter().any(|&(known, _)| known == number);
                if !is_known && !world.ruins.contains(number) {
                    self.foreseen.push((number, 0.0));
                }
            }
        }
        let mut now = world.ruins;
        for &(number, _) in &self.foreseen {
            now.insert(number);
        }
        // Was vor dem eigenen Beitritt zu Bruch ging, macht keinen Lärm mehr.
        let Some(before) = self.ruins.replace(now) else { return };
        for (number, fixture) in site.fixtures.iter().enumerate() {
            if now.contains(number) && !before.contains(number) {
                self.shatter(stage, fixture, viewer);
            }
        }
    }

    fn shatter(&mut self, stage: &mut Stage, fixture: &Fixture, viewer: Viewer) {
        let [from, to] = [fixture.from, fixture.to].map(layout::ground);
        let place = from.lerp(to, 0.5);
        let above = place + Vec3::Y * 0.7;
        let spread = 0.2 + from.distance(to) / 2.0;
        let sparks = |color: Color| Burst { spread, ..Burst::sparks(above, color) };
        let dust = Burst { spread, ..Burst::dust(place + Vec3::Y * 0.3) };
        let (sound, shake) = match fixture.kind {
            FixtureKind::Pane => {
                stage.burst(&Burst { count: 26, speed: 4.2, size: 0.13, ..sparks(GLASS) });
                stage.burst(&Burst { count: 10, speed: 2.4, size: 0.2, ..sparks(WHITE) });
                self.debris.scatter(stage, above, GLASS, 5);
                (Sound::Glass, 0.12)
            }
            FixtureKind::Booth => {
                stage.burst(&Burst { count: 16, speed: 3.6, size: 0.13, ..sparks(GLASS) });
                self.debris.scatter(stage, above, EMBER, 6);
                (Sound::Glass, 0.2)
            }
            FixtureKind::Stall => {
                self.debris.scatter(stage, above, WOOD, 7);
                self.debris.scatter(stage, above, WARNING, 4);
                self.debris.scatter(stage, above, palette::GOOD, 3);
                stage.burst(&Burst { count: 5, ..dust });
                (Sound::Splinter, 0.15)
            }
            FixtureKind::Wall => {
                self.debris.scatter(stage, above, BRICK, 9);
                stage.burst(&Burst { count: 12, size: 0.8, life: 1.1, ..dust });
                (Sound::Crash, 0.45)
            }
            FixtureKind::Fence | FixtureKind::Lamp => {
                stage.burst(&Burst { count: 12, ..sparks(FLAME_CORE) });
                self.debris.scatter(stage, above, STONE, 3);
                (Sound::Clang, 0.15)
            }
            FixtureKind::Hydrant | FixtureKind::Pipe => {
                stage.burst(&Burst { count: 8, ..sparks(FLAME_CORE) });
                (Sound::Clang, 0.2)
            }
            FixtureKind::Pump => {
                self.debris.scatter(stage, above, EMBER, 5);
                (Sound::Clang, 0.3)
            }
            FixtureKind::Tank => {
                // Zusätzlich zur gewöhnlichen Explosion aus dem Ereignis.
                self.explode(stage, place + Vec3::Y * 0.8, 1.7);
                self.debris.scatter(stage, above, IVORY, 9);
                (Sound::Explosion, 0.8)
            }
        };
        viewer.hear(sound, place, 0.9);
        viewer.quake(stage, place, shake);
        if Leak::of(fixture.kind).is_some() {
            self.leaks.push(Leak { kind: fixture.kind, place, age: 0.0, due: 0.0 });
        }
    }

    /// Wasser, Dampf und Feuer in der Nähe. Der Vorrat an Teilchen ist begrenzt, deshalb sprudeln
    /// nur die nächsten.
    fn leak(&mut self, stage: &mut Stage, world: &State, viewer: Viewer, seconds: f32) {
        const MOST: usize = 6;
        if world.layout == Layout::Market
            && let Some(fountain) = world.layout.pillars().first()
            && !self.leaks.iter().any(|leak| leak.kind == FixtureKind::Hydrant && leak.age < 0.0)
        {
            // Der Brunnen läuft immer.
            let place = layout::ground(fountain.position) + Vec3::Y * 0.9;
            let age = f32::MIN;
            self.leaks.push(Leak { kind: FixtureKind::Hydrant, place, age, due: 0.0 });
        }
        for leak in &mut self.leaks {
            leak.age += seconds;
        }
        self.leaks.retain(|leak| Leak::of(leak.kind).is_some_and(|(life, _)| leak.age < life));
        let near = viewer.near().unwrap_or_else(|| layout::middle(world.layout));
        self.leaks.sort_by(|a, b| a.place.distance(near).total_cmp(&b.place.distance(near)));
        for leak in self.leaks.iter_mut().take(MOST) {
            let Some((_, rate)) = Leak::of(leak.kind) else { continue };
            leak.due += rate * leak.strength() * seconds;
            let count = leak.due.floor();
            leak.due -= count;
            stage.burst(&Burst { count: count as usize, ..leak.burst() });
            if leak.fire().is_some() && grain((leak.age * 60.0) as usize, 281) < 4.0 * seconds {
                let smoke = Burst { color: COAL, life: 2.0, ..Burst::dust(leak.place) };
                stage.burst(&Burst { count: 1, size: 1.1, lift: 2.4, ..smoke });
            }
        }
    }

    fn explode(&mut self, stage: &mut Stage, place: Vec3, size: f32) {
        let middle = place + Vec3::Y * 0.4;
        let sparks = Burst::sparks(middle, FLAME_CORE);
        stage.burst(&Burst { count: 14, speed: 7.0 * size, lift: 3.2, life: 0.8, ..sparks });
        let flames = Burst::flame(middle);
        stage.burst(&Burst { count: 12, speed: 3.0, size: 1.1 * size, spread: 0.7, ..flames });
        self.flashes.push(Flash { place: middle, radius: 3.2 * size, age: 0.0 });
        // Rauch steht noch eine Weile über der Stelle.
        let smoke = Burst { color: COAL, spread: 0.6, life: 2.2, lift: 1.6, ..Burst::dust(middle) };
        stage.burst(&Burst { count: 7, size: 1.0 * size, speed: 0.8, ..smoke });
        if self.scorches.len() >= MAX_SCORCHES {
            self.scorches.pop_front();
        }
        self.scorches.push_back((place + Vec3::Y * 0.02, 0.0));
    }

    /// Lässt den selbst angerichteten Schaden aufsteigen. Mehrere Treffer kurz hintereinander
    /// ergeben eine Zahl, sonst wäre bei einer Drängelei keine zu lesen.
    fn count_damage(&mut self, victim: PlayerId, damage: u8, place: Vec3) {
        let recent = |note: &Note| {
            note.age < NOTE_MERGE_SECONDS && note.damage.is_some_and(|(other, _)| other == victim)
        };
        let mut sum = u32::from(damage);
        if let Some(index) = self.notes.iter().position(recent) {
            sum += self.notes.remove(index).damage.map_or(0, |(_, sum)| sum);
        }
        if sum > 0 {
            self.note(format!("+{sum}"), place, palette::TEXT, Some((victim, sum)));
        }
    }

    fn note(&mut self, text: String, at: Vec3, color: Color, damage: Option<(PlayerId, u32)>) {
        self.notes.push(Note { text, position: at + Vec3::Y * 0.7, color, age: 0.0, damage });
    }

    /// Funken, wo Blech an Leitplanken oder auf dem Boden entlangschrammt.
    fn scrape(
        &mut self,
        stage: &mut Stage,
        car: &CarState,
        ground: Layout,
        flies: bool,
        seconds: f32,
    ) {
        let Some(due) = self.grind.get_mut(usize::from(car.id.0)) else { return };
        let speed = car.body.speed();
        // Ein weicher Rand aus Reifen gibt keine Funken.
        let rim = || {
            if ground == Layout::Pit || ground == Layout::Hills {
                None
            } else {
                scrape(&car.body, ground)
            }
        };
        let at = if !car.present || flies || speed < 2.5 {
            None
        } else if car.body.is_tipped() {
            Some(layout::place(&car.body) + Vec3::Y * 0.08)
        } else {
            rim().map(|at| layout::ground(at) + Vec3::Y * (car.body.height + 0.3))
        };
        let Some(place) = at else {
            *due = 0.0;
            return;
        };
        *due += seconds * (4.0 * speed).min(45.0);
        let count = due.floor();
        *due -= count;
        let sparks = Burst {
            life: 0.45,
            size: 0.1,
            speed: 3.0,
            lift: 1.6,
            ..Burst::sparks(place, FLAME_CORE)
        };
        stage.burst(&Burst { count: count as usize, ..sparks });
    }

    /// Staub, Klang und Stoß beim Aufkommen, und Lob für Sprünge und Überschläge.
    fn land(
        &mut self,
        stage: &mut Stage,
        car: &CarState,
        flies: bool,
        viewer: Viewer,
        seconds: f32,
    ) {
        let Some(stunt) = self.stunts.get_mut(usize::from(car.id.0)) else { return };
        let Some(landing) = stunt.follow(&car.body, flies, seconds).filter(|_| car.present) else {
            return;
        };
        let (place, own) = (layout::place(&car.body), viewer.me == Some(car.id));
        let above = place + Vec3::Y * 0.9;
        match landing {
            Landing::Touchdown { speed, airborne } => {
                let force = ((speed - 0.8) / 5.0).clamp(0.0, 1.0);
                if force <= 0.0 {
                    return;
                }
                let dust = Burst {
                    size: 0.55,
                    speed: 2.4,
                    lift: 0.5,
                    ..Burst::dust(place + Vec3::Y * 0.1)
                };
                stage.burst(&Burst { count: 3 + (11.0 * force) as usize, ..dust });
                viewer.hear(Sound::Bump, place, 0.3 + 0.5 * force);
                if own {
                    stage.shake(0.15 + 0.3 * force);
                    let sinks = car.body.height < WATER_LEVEL;
                    if airborne > PROUD_JUMP && car.drives() && !sinks {
                        let text = format!("Sprung {airborne:.1} s").replace('.', ",");
                        self.note(text, above, palette::GOOD, None);
                    }
                }
            }
            Landing::Rolled if own && car.drives() => {
                self.note("Überschlag!".into(), above, WARNING, None);
            }
            Landing::Rolled => {}
        }
    }

    /// Gischt, wenn ein Auto in den See fällt.
    fn splash(&mut self, stage: &mut Stage, car: &CarState, viewer: Viewer) {
        let Some(wet) = self.wet.get_mut(usize::from(car.id.0)) else { return };
        let is_wet = car.present && car.body.height < WATER_LEVEL;
        if std::mem::replace(wet, is_wet) || !is_wet {
            return;
        }
        let place = layout::ground(car.body.position) + Vec3::Y * WATER_LEVEL;
        let color = palette::mix(palette::BOARD_LIGHT, WHITE, 0.72);
        let spray = Burst { color, ..Burst::dust(place + Vec3::Y * 0.2) };
        stage.burst(&Burst { count: 26, speed: 3.4, lift: 4.6, size: 0.5, ..spray });
        stage.burst(&Burst { count: 14, speed: 5.2, lift: 1.2, size: 0.7, ..spray });
        viewer.hear(Sound::Splash, place, 0.9);
        if viewer.me == Some(car.id) {
            stage.shake(0.4);
        }
    }

    /// Konfetti für jeden, der im Rennen ankommt.
    fn cheer(&mut self, stage: &mut Stage, car: &CarState, first: bool, viewer: Viewer) {
        let Some(cheered) = self.cheered.get_mut(usize::from(car.id.0)) else { return };
        let arrived = car.place > 0;
        if std::mem::replace(cheered, arrived) || !arrived || first {
            return;
        }
        let place = layout::place(&car.body) + Vec3::Y * 1.2;
        let colors =
            [seat_color(car.id), palette::GOOD, WARNING, FLAME_CORE, palette::ACCENT_HOVER];
        for color in colors {
            let paper = Burst { life: 1.6, size: 0.17, spread: 0.8, ..Burst::sparks(place, color) };
            stage.burst(&Burst { count: 12, speed: 4.0, lift: 6.0, ..paper });
        }
        if viewer.me != Some(car.id) {
            viewer.hear(Sound::Bonus, place, 0.5);
        }
    }

    /// Spuren hinter rutschenden Reifen und Staub, wo sie rutschen oder der Boden lose ist.
    fn slide(
        &mut self,
        stage: &mut Stage,
        car: &CarState,
        ground: Layout,
        flies: bool,
        seconds: f32,
    ) {
        let seat = usize::from(car.id.0);
        let slip = car.body.slip().abs();
        let rolls = car.drives() && !flies && !car.body.is_tipped();
        let slides = rolls && slip > SLIDING;
        let wheels = rear_wheels(&car.body);
        self.tracks.follow(seat, slides.then_some(wheels));
        let speed = car.body.speed();
        let stirs = rolls && speed > DUSTY_SPEED && is_loose(ground, car.body.position);
        let Some(due) = self.dust.get_mut(seat) else { return };
        if !slides && !stirs {
            *due = 0.0;
            return;
        }
        let trail = if stirs { 0.7 * speed } else { 0.0 };
        let smoke = if slides { 4.0 * slip } else { 0.0 };
        *due += seconds * (trail + smoke).min(26.0);
        let color =
            if is_loose(ground, car.body.position) { palette::mix(DUST, WOOD, 0.5) } else { DUST };
        while *due >= 1.0 {
            *due -= 1.0;
            for place in wheels {
                let dust = Burst::dust(place + Vec3::Y * 0.12);
                stage.burst(&Burst { count: 1, speed: 0.7, size: 0.4, life: 0.8, color, ..dust });
            }
        }
    }

    fn run_motor(&mut self, viewer: Viewer, seconds: f32) {
        let Some(own) = viewer.own else {
            self.motor = Motor::default();
            return;
        };
        let mut wanted = motor(&own, viewer.layout, viewer.throttle);
        wanted.jet = viewer.jet;
        if own.is_flying(viewer.layout) {
            // Ohne Last dreht der Motor hoch.
            (wanted.revs, wanted.skid) = (wanted.revs + 0.25 * wanted.load, 0.0);
        }
        let follow = |current, target, rate| approach(current, target, rate, seconds);
        self.motor = Motor {
            revs: follow(self.motor.revs, wanted.revs, 9.0),
            load: follow(self.motor.load, wanted.load, 12.0),
            skid: follow(self.motor.skid, wanted.skid, 16.0),
            jet: wanted.jet,
            deep: wanted.deep,
        };
        viewer.speaker.motor(self.motor);
    }
}

/// Was der Motor eines Autos zu tun hat. Drei gedachte Gänge lassen die Drehzahl beim
/// Beschleunigen mehrmals steigen und fallen.
fn motor(body: &Body, layout: Layout, throttle: f32) -> Motor {
    const GEARS: f32 = 3.0;
    let throttle = throttle.abs().min(1.0);
    let pace = body.forward_speed().abs() / body.class.top_speed(layout) * GEARS;
    let gear = pace.floor().min(GEARS - 1.0);
    let within = (pace - gear).min(1.5);
    // In höheren Gängen fällt die Drehzahl beim Schalten weniger tief.
    let low = if gear > 0.0 { 0.42 } else { 0.12 };
    let revs = low + (0.8 - low) * within + 0.1 * throttle;
    let deep = matches!(body.class, CarClass::Truck | CarClass::Bus | CarClass::Roller);
    let skid = ((body.slip().abs() - SLIDING) / 5.0).clamp(0.0, 1.0);
    Motor { revs: revs.clamp(0.0, 1.0), load: throttle, skid, jet: false, deep }
}

/// Ob der Boden hier staubt: überall in den Gruben, auf Sandstrecken und neben der Fahrbahn.
fn is_loose(ground: Layout, at: Position) -> bool {
    match ground {
        Layout::Pit | Layout::Hills | Layout::Dirt | Layout::Needle => true,
        _ => ground.track().is_some_and(|track| {
            !track.is_paved() && track.distance(at) > track.width / 2.0 && !track.is_built(at)
        }),
    }
}

/// Höhe eines Ereignisses: die des Autos, dem es widerfuhr, sonst die des Bodens.
fn height_at(at: Position, cars: &[CarState], ground: Layout) -> f32 {
    let near = cars
        .iter()
        .filter(|car| car.present)
        .map(|car| (car.body.position.distance(at), car.body.height))
        .min_by(|a, b| a.0.total_cmp(&b.0))
        .filter(|&(distance, _)| distance < 1.6);
    near.map_or_else(|| ground.floor(at, 0.0).height, |(_, height)| height)
}

/// Ob an dieser Stelle Reifen den Stoß dämpfen: ein Stapel oder der Rand der Kiesgrube.
fn is_soft(state: &State, place: Vec3) -> bool {
    let near =
        |other: Vec3, reach: f32| vec2(other.x - place.x, other.z - place.z).length() < reach;
    let by_rim = || {
        layout::walls(state.layout, 0.0).any(|wall| {
            let out = wall.frame.z_axis.truncate();
            out.dot(wall.frame.w_axis.truncate() - place) < 0.6
        })
    };
    let stack = |prop: &&lancenter_derby::Prop| prop.kind == PropKind::Tyres;
    state.props.iter().filter(stack).any(|prop| near(layout::ground(prop.spot.position()), 1.0))
        || (matches!(state.layout, Layout::Pit | Layout::Hills) && by_rim())
}

fn rear_wheels(body: &Body) -> [Vec3; 2] {
    let forward = layout::along(body.forward());
    let side = forward.cross(Vec3::Y);
    let axle = layout::place(body) - forward * body.class.axle();
    let aside = body.class.size().1 / 2.0 - 0.08;
    [axle - side * aside, axle + side * aside]
}

fn seat_color(id: PlayerId) -> Color {
    palette::seat(usize::from(id.0))
}

/// Rückt einen Lichthof so weit auf die Kamera zu, dass er nicht in den Boden schneidet, und
/// verkleinert ihn dabei so, dass er gleich groß aussieht.
fn above_ground(eye: Vec3, place: Vec3, radius: f32) -> (Vec3, f32) {
    let way = eye - place;
    let distance = way.length().max(0.1);
    let sine = (way.y / distance).clamp(0.05, 1.0);
    // Etwas Reserve, denn am Bildrand steht der Lichthof schräg zum Blick.
    let below = 1.15 * radius * (1.0 - sine * sine).sqrt();
    let forward = ((below - place.y) / (sine + below / distance)).clamp(0.0, 0.8 * distance);
    (place + way / distance * forward, radius * (1.0 - forward / distance))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn events(numbers: &[u8]) -> Vec<Event> {
        let at = Spot::new(Position { x: 4.0, y: 4.0 });
        numbers.iter().map(|&number| Event { number, kind: EventKind::Broken { at } }).collect()
    }

    fn numbers(played: &mut Played, list: &[u8]) -> Vec<u8> {
        played.fresh(&events(list)).iter().map(|event| event.number).collect()
    }

    fn driving(heading: f32, velocity: (f32, f32)) -> Body {
        Body { velocity, ..Body::resting(Position { x: 9.0, y: 9.0 }, heading) }
    }

    #[test]
    fn every_event_plays_once_even_when_the_numbers_wrap() {
        let mut played = Played::default();
        assert_eq!(numbers(&mut played, &[250, 251]), [], "vor dem Beitritt");
        assert_eq!(numbers(&mut played, &[250, 251, 252]), [252]);
        assert_eq!(numbers(&mut played, &[251, 252]), []);
        assert_eq!(numbers(&mut played, &[]), [], "abgelaufen");
        assert_eq!(numbers(&mut played, &[254, 255, 0, 1]), [254, 255, 0, 1], "Lücke, Überlauf");
        assert_eq!(numbers(&mut played, &[255, 0, 1, 2]), [2]);
        assert_eq!(numbers(&mut played, &[190, 191]), [190, 191], "nach langer Pause");
        assert_eq!(numbers(&mut played, &[189, 190]), [], "das letzte wurde gestrichen");
        assert_eq!(numbers(&mut played, &[190, 192]), [192]);
    }

    #[test]
    fn the_very_first_event_of_a_match_is_not_lost() {
        let mut played = Played::default();
        assert_eq!(numbers(&mut played, &[]), []);
        assert_eq!(numbers(&mut played, &[200]), [200]);
    }

    #[test]
    fn the_start_is_counted_down_once_per_second() {
        let mut before = Situation::default();
        let mut heard = Vec::new();
        let mut enter = |phase| {
            let now = Situation { round: 1, phase: Some(phase), ..Situation::default() };
            heard.extend(now.signal(&before, Some(PlayerId(1))));
            before = now;
        };
        for ticks_left in (1..=180).rev() {
            enter(Phase::Countdown { ticks_left });
        }
        for ticks_left in (0..100).rev() {
            enter(Phase::Playing { ticks_left });
        }
        for ticks_left in (0..9).rev() {
            enter(Phase::Over { winner: Some(PlayerId(1)), ticks_left });
        }
        assert_eq!(heard, [Sound::Beep, Sound::Beep, Sound::Beep, Sound::Go, Sound::Won]);
    }

    #[test]
    fn a_glow_never_cuts_into_the_ground() {
        let place = Vec3::Y * 0.4;
        for (distance, pitch) in [(8.5, 0.4), (100.0, 1.08), (30.0, 0.7)] {
            let towards = vec3(0.0, f32::sin(pitch), f32::cos(pitch));
            let eye = place + towards * distance;
            for radius in [0.3, 0.7, 3.2] {
                let (center, shrunk) = above_ground(eye, place, radius);
                assert!(center.y - shrunk * f32::cos(pitch) > 0.0, "{distance} {radius}");
                let same = shrunk / eye.distance(center) * distance / radius;
                assert!((same - 1.0).abs() < 1e-3, "sieht gleich groß aus");
            }
        }
    }

    #[test]
    fn blows_in_quick_succession_add_up() {
        let mut effects = Effects::default();
        effects.count_damage(PlayerId(1), 5, Vec3::ZERO);
        effects.count_damage(PlayerId(2), 3, Vec3::ZERO);
        effects.count_damage(PlayerId(1), 7, Vec3::ZERO);
        let texts = |effects: &Effects| {
            effects.notes().iter().map(|note| note.text.clone()).collect::<Vec<_>>()
        };
        assert_eq!(texts(&effects), ["+3", "+12"]);
        effects.advance(NOTE_MERGE_SECONDS + 0.01);
        effects.count_damage(PlayerId(1), 1, Vec3::ZERO);
        assert_eq!(texts(&effects), ["+3", "+12", "+1"]);
    }

    #[test]
    fn tracks_stay_limited_and_never_span_a_jump() {
        let mut tracks = Tracks::default();
        for step in 0..2000 {
            let x = step as f32 * 0.1;
            tracks.follow(0, Some([vec3(x, 0.0, 0.0), vec3(x, 0.0, 1.0)]));
        }
        assert_eq!(tracks.marks.len(), Tracks::MOST);
        tracks.marks.clear();
        tracks.follow(0, Some([Vec3::ZERO; 2]));
        assert!(tracks.marks.is_empty(), "Sprung an den Start");
        tracks.follow(200, Some([Vec3::ZERO; 2]));
    }

    #[test]
    fn the_motor_stays_within_its_range() {
        for speed in 0..60 {
            for throttle in [-1.0, 0.0, 1.0] {
                let motor = motor(&driving(0.4, (speed as f32 * 0.5, 6.0)), Layout::Pit, throttle);
                let values = [motor.revs, motor.load, motor.skid];
                assert!(values.iter().all(|value| (0.0..=1.0).contains(value)), "{motor:?}");
            }
        }
        let idle = motor(&driving(0.0, (0.0, 0.0)), Layout::Pit, 0.0);
        let fast = motor(&driving(0.0, (10.9, 0.0)), Layout::Pit, 1.0);
        assert!(idle.revs < 0.2 && fast.revs > 0.8 && fast.skid <= 0.0);
    }

    #[test]
    fn jumps_and_rolls_are_noticed_once_on_landing() {
        let mut stunt = Stunt::default();
        let mut body = driving(0.0, (9.0, 0.0));
        let step = 1.0 / 60.0;
        assert_eq!(stunt.follow(&body, false, step), None);
        body.climb = -3.0;
        for _ in 0..40 {
            assert_eq!(stunt.follow(&body, true, step), None);
        }
        body.climb = 0.0;
        let landing = stunt.follow(&body, false, step);
        let Some(Landing::Touchdown { speed, airborne }) = landing else { panic!("{landing:?}") };
        assert!((speed - 3.0).abs() < 1e-5 && (airborne - 40.0 * step).abs() < 1e-3);
        assert_eq!(stunt.follow(&body, false, step), None);
        // Einmal ganz herum, über das Dach hinweg.
        for turn in 0..=62_u8 {
            body.roll = turn_between(0.0, f32::from(turn) * 0.1);
            assert_eq!(stunt.follow(&body, true, step), None);
        }
        assert_eq!(stunt.follow(&body, false, step), Some(Landing::Rolled));
        assert_eq!(stunt.follow(&body, false, step), None);
    }

    #[test]
    fn the_rear_wheels_are_behind_the_middle() {
        let [left, right] = rear_wheels(&driving(0.0, (0.0, 0.0)));
        let middle = layout::ground(Position { x: 9.0, y: 9.0 });
        assert!(left.x < middle.x && right.x < middle.x);
        assert!(left.z < middle.z && right.z > middle.z, "links ist bei Blick nach +x oben");
    }
}
