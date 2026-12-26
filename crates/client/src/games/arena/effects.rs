//! Was sich aus dem Vergleich zweier Zustände ergibt: Explosionen, Trümmer, Tode.
//!
//! Zustände kommen als unzuverlässige Datagramme, Ereignisse gibt es nicht. Deshalb
//! merkt sich [`Effects`] den zuletzt gezeichneten Zustand und liest aus dem
//! Unterschied zum nächsten ab, was passiert ist. Geht ein Zustand verloren, fällt
//! höchstens ein Effekt etwas später aus.

use lancenter_arena::{Bomb, Extra, ExtraKind, MAX_PLAYERS, Phase, PlayerId, State, Tile, TileSet};
use macroquad::prelude::*;

use super::layout;
use crate::{
    games::realtime::set,
    scene::{
        Burst, Debris, Stage,
        palette::{self, ACCENT_HOVER, FLAME, FLAME_CORE, GOOD, WOOD},
    },
    sound::{Sound, Speaker},
};

/// So lange dauern die einzelnen Effekte in Sekunden.
pub(super) const DEATH_SECONDS: f32 = 0.7;
pub(super) const NOTE_SECONDS: f32 = 1.1;
/// So lange glimmt eine Kachel nach, auf der Flammen standen.
pub(super) const EMBER_SECONDS: f32 = 1.6;
/// Trümmer je gesprengtem Block.
const CHUNKS_PER_BLOCK: usize = 6;
/// Ab dieser Entfernung in Kacheln ist etwas nur noch leise und lässt die Kamera kaum wackeln.
const SHAKE_REACH: f32 = 7.0;

/// Farbe, an der man ein Extra erkennt, auch in den Tafeln.
pub(super) fn extra_color(kind: ExtraKind) -> Color {
    match kind {
        ExtraKind::Bomb => ACCENT_HOVER,
        ExtraKind::Range => FLAME,
        ExtraKind::Speed => GOOD,
    }
}

/// Figur, die gerade getroffen wurde.
#[derive(Debug, Clone, Copy)]
pub(super) struct Death {
    pub id: PlayerId,
    pub age: f32,
}

/// Kurzer Text, der über einer Stelle aufsteigt.
#[derive(Debug, Clone, Copy)]
pub(super) struct Note {
    pub text: &'static str,
    pub position: Vec3,
    pub color: Color,
    pub age: f32,
}

pub(super) struct Effects {
    // ----- Zuletzt gezeichneter Zustand -----
    round: Option<u16>,
    /// Ob die Runde entschieden war.
    over: bool,
    blocks: TileSet,
    flames: TileSet,
    bombs: Vec<Bomb>,
    extras: Vec<Extra>,
    alive: [bool; MAX_PLAYERS],

    // ----- Laufende Effekte -----
    /// Seit wann eine Kachel brennt und seit wann nicht mehr, in Sekunden der Uhr `clock`.
    ignited: [f32; Tile::COUNT],
    doused: [f32; Tile::COUNT],
    /// Seit wann ein Extra offen liegt und seit wann eine Figur auf dem Feld steht.
    revealed: [f32; Tile::COUNT],
    entered: [f32; MAX_PLAYERS],
    pub debris: Debris,
    deaths: Vec<Death>,
    notes: Vec<Note>,
    /// Läuft, solange gezeichnet wird; genauer als die Uhr des Programms in `f32`.
    clock: f32,
}

/// Weit genug zurück, dass nichts mehr davon zu sehen ist.
const LONG_AGO: f32 = -1000.0;

impl Default for Effects {
    fn default() -> Self {
        Self {
            round: None,
            over: false,
            blocks: TileSet::EMPTY,
            flames: TileSet::EMPTY,
            bombs: Vec::new(),
            extras: Vec::new(),
            alive: [false; MAX_PLAYERS],
            ignited: [LONG_AGO; Tile::COUNT],
            doused: [LONG_AGO; Tile::COUNT],
            revealed: [LONG_AGO; Tile::COUNT],
            entered: [LONG_AGO; MAX_PLAYERS],
            debris: Debris::default(),
            deaths: Vec::new(),
            notes: Vec::new(),
            clock: 0.0,
        }
    }
}

impl Effects {
    /// Vergleicht den Zustand mit dem zuletzt gezeichneten und stößt an, was daraus
    /// folgt. `me` ist der eigene Platz, `near` die Stelle der eigenen Figur auf dem Tisch.
    pub(super) fn observe(
        &mut self,
        stage: &mut Stage,
        world: &State,
        me: Option<PlayerId>,
        near: Option<Vec3>,
        speaker: &Speaker,
        seconds: f32,
    ) {
        self.advance(seconds);
        if self.round == Some(world.round) {
            self.compare(stage, world, me, near, speaker);
        } else {
            // Neues Feld: Nichts vom alten gilt mehr, auch kein Effekt.
            let first = self.round.is_none();
            *self = Self { clock: self.clock, ..Self::default() };
            if !first {
                speaker.play(Sound::RoundStart, 0.8);
            }
            for player in world.players.iter().filter(|player| player.alive) {
                // Wer schon im Spiel ist, wenn man dazukommt, taucht nicht erst auf.
                let since = if first { LONG_AGO } else { self.clock };
                set(&mut self.entered, seat(player.id), since);
            }
        }
        self.remember(world);
    }

    fn advance(&mut self, seconds: f32) {
        // Nach einer Pause soll nichts einen Satz machen.
        let seconds = seconds.clamp(0.0, 0.05);
        self.clock += seconds;
        self.debris.advance(seconds);
        self.deaths.iter_mut().for_each(|death| death.age += seconds);
        self.deaths.retain(|death| death.age < DEATH_SECONDS);
        self.notes.iter_mut().for_each(|note| note.age += seconds);
        self.notes.retain(|note| note.age < NOTE_SECONDS);
    }

    fn compare(
        &mut self,
        stage: &mut Stage,
        world: &State,
        me: Option<PlayerId>,
        near: Option<Vec3>,
        speaker: &Speaker,
    ) {
        // Die Listen wandern kurz heraus, damit sie sich neben `self` lesen lassen.
        let bombs = std::mem::take(&mut self.bombs);
        for bomb in &bombs {
            if world.bombs.iter().all(|other| other.tile != bomb.tile) {
                self.explode(stage, bomb.tile, near, speaker);
            }
        }
        for bomb in &world.bombs {
            if bombs.iter().all(|other| other.tile != bomb.tile) {
                let closeness = closeness(near, layout::tile(bomb.tile));
                speaker.play(Sound::BombPlaced, 0.35 + 0.65 * closeness);
            }
        }
        self.bombs = bombs;
        if let Phase::Over { winner, .. } = world.phase
            && !self.over
        {
            speaker.play(Sound::outcome(winner, me), 0.9);
        }
        for tile in Tile::all() {
            if self.blocks.contains(tile) && !world.blocks.contains(tile) {
                let place = layout::tile(tile) + Vec3::Y * 0.15;
                self.debris.scatter(stage, place, WOOD, CHUNKS_PER_BLOCK);
            }
            let (burned, burns) = (self.flames.contains(tile), world.flames.contains(tile));
            if burns && !burned {
                set(&mut self.ignited, layout::slot(tile), self.clock);
                let flames = Burst::flame(layout::tile(tile) + Vec3::Y * 0.3);
                stage.burst(&Burst { count: 2, size: 0.55, ..flames });
            } else if burned && !burns {
                set(&mut self.doused, layout::slot(tile), self.clock);
            }
        }
        let extras = std::mem::take(&mut self.extras);
        for extra in &extras {
            let gone = world.extras.iter().all(|other| other.tile != extra.tile);
            if gone && self.collect(stage, world, *extra, me) {
                speaker.play(Sound::Pickup, 0.8);
            }
        }
        self.extras = extras;
        for extra in &world.extras {
            if self.extras.iter().all(|other| other.tile != extra.tile) {
                set(&mut self.revealed, layout::slot(extra.tile), self.clock);
            }
        }
        for player in &world.players {
            let Some(was_alive) = self.alive.get(seat(player.id)).copied() else { continue };
            if was_alive && !player.alive {
                self.deaths.push(Death { id: player.id, age: 0.0 });
                speaker.play(Sound::Down, 0.8);
                let place = layout::ground(player.position) + Vec3::Y * 0.45;
                let color = palette::mix(palette::seat(seat(player.id)), WHITE, 0.35);
                stage.burst(&Burst { count: 18, speed: 5.0, ..Burst::sparks(place, color) });
                stage.burst(&Burst { count: 4, size: 0.3, ..Burst::dust(place) });
            } else if player.alive && !was_alive {
                set(&mut self.entered, seat(player.id), self.clock);
            }
        }
    }

    fn remember(&mut self, state: &State) {
        self.round = Some(state.round);
        self.over = matches!(state.phase, Phase::Over { .. });
        (self.blocks, self.flames) = (state.blocks, state.flames);
        self.bombs.clear();
        self.bombs.extend_from_slice(&state.bombs);
        self.extras.clear();
        self.extras.extend_from_slice(&state.extras);
        self.alive = [false; MAX_PLAYERS];
        for player in &state.players {
            if let Some(alive) = self.alive.get_mut(seat(player.id)) {
                *alive = player.alive;
            }
        }
    }

    /// Eine Bombe ist verschwunden, also explodiert.
    fn explode(&mut self, stage: &mut Stage, tile: Tile, near: Option<Vec3>, speaker: &Speaker) {
        let place = layout::tile(tile);
        let sparks = Burst::sparks(place + Vec3::Y * 0.4, FLAME_CORE);
        stage.burst(&Burst { count: 16, speed: 6.5, lift: 3.2, life: 0.8, ..sparks });
        stage.burst(&Burst { count: 5, size: 0.9, ..Burst::flame(place + Vec3::Y * 0.35) });
        self.debris.flash(place + Vec3::Y * 0.5, FLAME_CORE, 2.6);
        let closeness = closeness(near, place);
        stage.shake(0.22 + 0.45 * closeness);
        speaker.play(Sound::Explosion, 0.35 + 0.65 * closeness);
    }

    /// Ein Extra ist verschwunden. Steht jemand darauf, hat er es aufgesammelt; sonst
    /// ist es verbrannt, und die Flammen dort sagen schon alles. Liefert, ob man es selbst
    /// war.
    fn collect(
        &mut self,
        stage: &mut Stage,
        world: &State,
        extra: Extra,
        me: Option<PlayerId>,
    ) -> bool {
        let taker = world
            .players
            .iter()
            .find(|player| player.alive && Tile::containing(player.position) == extra.tile);
        let Some(taker) = taker else { return false };
        let (place, color) = (layout::tile(extra.tile), extra_color(extra.kind));
        let bright = palette::mix(color, WHITE, 0.4);
        let sparks = Burst::sparks(place + Vec3::Y * 0.5, bright);
        stage.burst(&Burst { count: 10, speed: 3.0, lift: 2.6, size: 0.13, ..sparks });
        self.debris.flash(place + Vec3::Y * 0.5, color, 1.3);
        let mine = Some(taker.id) == me;
        if mine {
            let text = match extra.kind {
                ExtraKind::Bomb => "+1 Bombe",
                ExtraKind::Range => "+1 Reichweite",
                ExtraKind::Speed => "schneller",
            };
            self.notes.push(Note {
                text,
                position: place + Vec3::Y * 1.6,
                color: bright,
                age: 0.0,
            });
        }
        mine
    }

    // ----- Für die Darstellung -----

    /// Sekunden, seit die Kachel brennt.
    pub(super) fn burning_for(&self, tile: Tile) -> f32 {
        self.since(&self.ignited, layout::slot(tile))
    }

    /// Sekunden, seit die Flammen auf der Kachel erloschen sind.
    pub(super) fn doused_for(&self, tile: Tile) -> f32 {
        self.since(&self.doused, layout::slot(tile))
    }

    /// Sekunden, seit das Extra auf der Kachel offen liegt.
    pub(super) fn revealed_for(&self, tile: Tile) -> f32 {
        self.since(&self.revealed, layout::slot(tile))
    }

    /// Sekunden, seit die Figur auf dem Feld steht.
    pub(super) fn entered_for(&self, id: PlayerId) -> f32 {
        self.since(&self.entered, seat(id))
    }

    pub(super) fn deaths(&self) -> &[Death] {
        &self.deaths
    }

    pub(super) fn notes(&self) -> &[Note] {
        &self.notes
    }

    fn since(&self, times: &[f32], index: usize) -> f32 {
        self.clock - times.get(index).copied().unwrap_or(LONG_AGO)
    }
}

/// Wie nah die eigene Figur einer Stelle ist, von 0 bis 1. Zuschauer stehen nirgends: Für
/// sie ist alles mittelnah.
fn closeness(near: Option<Vec3>, place: Vec3) -> f32 {
    near.map_or(0.4, |near| 1.0 - (near.distance(place) / SHAKE_REACH).min(1.0))
}

/// Platznummern kommen aus dem Netz und können beliebig groß sein: nie ungeprüft
/// als Index benutzen.
pub(super) fn seat(id: PlayerId) -> usize {
    usize::from(id.0)
}
