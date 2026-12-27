//! Kurzlebiges: Funken, Trümmer, Rauch, aufsteigende Texte und alle Klänge.
//!
//! Der ausrichtende Rechner schickt [`Event`]s mit, jedes in mehreren Zuständen
//! hintereinander. [`Effects`] merkt sich das letzte gespielte und spielt nur neuere.

use std::collections::VecDeque;

use lancenter_derby::{
    AXLE, Body, CarState, Event, EventKind, Layout, MAX_PLAYERS, Phase, PlayerId, PropKind, State,
};
use macroquad::prelude::*;

use super::layout;
use crate::{
    games::realtime::set,
    scene::{
        Burst, Debris, Paint, Shape, Stage, approach, ease_out,
        palette::{self, COAL, DUST, FLAME, FLAME_CORE, WARNING, WOOD},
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
/// Höchsttempo ohne Nitro, ungefähr; für die Drehzahl.
const TOP_SPEED: f32 = 11.0;

/// Wer zusieht und zuhört, und von wo.
#[derive(Clone, Copy)]
pub(super) struct Viewer<'a> {
    pub speaker: &'a Speaker,
    pub me: Option<PlayerId>,
    /// Das eigene Auto, solange es fährt.
    pub own: Option<Body>,
    /// Wie weit das eigene Gaspedal gedrückt ist, rückwärts negativ.
    pub throttle: f32,
}

impl Viewer<'_> {
    fn near(&self) -> Option<Vec3> {
        self.own.map(|own| layout::ground(own.position))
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
    /// Angefangener Anteil der nächsten Staubwolke je Platz.
    dust: [f32; MAX_PLAYERS],
    motor: Motor,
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
        }
        let first = !self.played.started;
        for event in self.played.fresh(&world.events) {
            self.play(stage, event.kind, world, cars, viewer);
        }
        if !first {
            self.signal(&now, cars, viewer);
        }
        self.before = now;
        for car in cars {
            self.slide(stage, car, world.layout, seconds);
        }
        self.run_motor(viewer, seconds);
    }

    pub(super) fn notes(&self) -> &[Note] {
        &self.notes
    }

    /// Reifenspuren; sie gehören unter alles andere.
    pub(super) fn draw_tracks(&self, stage: &mut Stage) {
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
                viewer.hear(Sound::Boost, layout::ground(car.body.position), 0.8);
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
        match event {
            EventKind::Hit { by, victim, damage, at, .. } => {
                let place = layout::ground(at.position()) + Vec3::Y * 0.4;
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
                if viewer.me == Some(by) && by != victim {
                    self.count_damage(victim, damage, place);
                }
            }
            EventKind::Bump { at, strength } => {
                let place = layout::ground(at.position()) + Vec3::Y * 0.3;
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
                let place = layout::ground(at.position()) + Vec3::Y * 0.3;
                self.debris.scatter(stage, place, WOOD, 7);
                stage.burst(&Burst { count: 4, ..Burst::dust(place) });
                viewer.hear(Sound::Splinter, place, 0.9);
            }
            EventKind::Explosion { at } => {
                let place = layout::ground(at.position());
                self.explode(stage, place, 1.0);
                self.debris.scatter(stage, place, palette::EMBER, 5);
                viewer.quake(stage, place, 0.7);
                viewer.hear(Sound::Explosion, place, 1.0);
            }
            EventKind::Wrecked { victim, by } => {
                let Some(car) = cars.iter().find(|car| car.id == victim) else { return };
                let place = layout::ground(car.body.position);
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

    fn explode(&mut self, stage: &mut Stage, place: Vec3, size: f32) {
        let middle = place + Vec3::Y * 0.4;
        let sparks = Burst::sparks(middle, FLAME_CORE);
        stage.burst(&Burst { count: 14, speed: 7.0 * size, lift: 3.2, life: 0.8, ..sparks });
        let flames = Burst::flame(middle);
        stage.burst(&Burst { count: 12, speed: 3.0, size: 1.1 * size, spread: 0.7, ..flames });
        self.flashes.push(Flash { place: middle, radius: 3.2 * size, age: 0.0 });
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

    /// Spuren und Staub hinter rutschenden Reifen.
    fn slide(&mut self, stage: &mut Stage, car: &CarState, ground: Layout, seconds: f32) {
        let seat = usize::from(car.id.0);
        let slip = car.body.slip().abs();
        let slides = car.drives() && slip > SLIDING;
        let wheels = slides.then(|| rear_wheels(&car.body));
        self.tracks.follow(seat, wheels);
        let Some(due) = self.dust.get_mut(seat) else { return };
        let Some(wheels) = wheels else {
            *due = 0.0;
            return;
        };
        *due += seconds * (4.0 * slip).min(26.0);
        let color = if ground == Layout::Pit { palette::mix(DUST, WOOD, 0.5) } else { DUST };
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
        let wanted = motor(&own, viewer.throttle);
        let follow = |current, target, rate| approach(current, target, rate, seconds);
        self.motor = Motor {
            revs: follow(self.motor.revs, wanted.revs, 9.0),
            load: follow(self.motor.load, wanted.load, 12.0),
            skid: follow(self.motor.skid, wanted.skid, 16.0),
        };
        viewer.speaker.motor(self.motor);
    }
}

/// Was der Motor eines Autos zu tun hat. Drei gedachte Gänge lassen die Drehzahl beim
/// Beschleunigen mehrmals steigen und fallen.
fn motor(body: &Body, throttle: f32) -> Motor {
    const GEARS: f32 = 3.0;
    let throttle = throttle.abs().min(1.0);
    let pace = body.forward_speed().abs() / TOP_SPEED * GEARS;
    let gear = pace.floor().min(GEARS - 1.0);
    let within = (pace - gear).min(1.5);
    // In höheren Gängen fällt die Drehzahl beim Schalten weniger tief.
    let low = if gear > 0.0 { 0.42 } else { 0.12 };
    let revs = low + (0.8 - low) * within + 0.1 * throttle;
    let skid = ((body.slip().abs() - SLIDING) / 5.0).clamp(0.0, 1.0);
    Motor { revs: revs.clamp(0.0, 1.0), load: throttle, skid }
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
        || (state.layout == Layout::Pit && by_rim())
}

fn rear_wheels(body: &Body) -> [Vec3; 2] {
    let forward = layout::along(body.forward());
    let side = forward.cross(Vec3::Y);
    let axle = layout::ground(body.position) - forward * AXLE;
    [axle - side * 0.42, axle + side * 0.42]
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
    use lancenter_derby::{Position, Spot};

    use super::*;

    fn events(numbers: &[u8]) -> Vec<Event> {
        let at = Spot::new(Position { x: 4.0, y: 4.0 });
        numbers.iter().map(|&number| Event { number, kind: EventKind::Broken { at } }).collect()
    }

    fn numbers(played: &mut Played, list: &[u8]) -> Vec<u8> {
        played.fresh(&events(list)).iter().map(|event| event.number).collect()
    }

    fn driving(heading: f32, velocity: (f32, f32)) -> Body {
        Body { position: Position { x: 9.0, y: 9.0 }, heading, velocity, spin: 0.0, steer: 0.0 }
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
                let motor = motor(&driving(0.4, (speed as f32 * 0.5, 6.0)), throttle);
                let values = [motor.revs, motor.load, motor.skid];
                assert!(values.iter().all(|value| (0.0..=1.0).contains(value)), "{motor:?}");
            }
        }
        let idle = motor(&driving(0.0, (0.0, 0.0)), 0.0);
        let fast = motor(&driving(0.0, (10.9, 0.0)), 1.0);
        assert!(idle.revs < 0.2 && fast.revs > 0.8 && fast.skid <= 0.0);
    }

    #[test]
    fn the_rear_wheels_are_behind_the_middle() {
        let [left, right] = rear_wheels(&driving(0.0, (0.0, 0.0)));
        let middle = layout::ground(Position { x: 9.0, y: 9.0 });
        assert!(left.x < middle.x && right.x < middle.x);
        assert!(left.z < middle.z && right.z > middle.z, "links ist bei Blick nach +x oben");
    }
}
