//! Was sich aus dem Vergleich zweier Zustände ergibt: Explosionen, Trümmer, Tode.
//!
//! Zustände kommen als unzuverlässige Datagramme, Ereignisse gibt es nicht. Deshalb
//! merkt sich [`Effects`] den zuletzt gezeichneten Zustand und liest aus dem
//! Unterschied zum nächsten ab, was passiert ist. Geht ein Zustand verloren, fällt
//! höchstens ein Effekt etwas später aus.

use std::f32::consts::TAU;

use lancenter_arena::{Bomb, Extra, ExtraKind, MAX_PLAYERS, PlayerId, State, Tile, TileSet};
use macroquad::prelude::*;

use super::layout;
use crate::scene::{
    Burst, Stage,
    palette::{self, ACCENT_HOVER, FLAME, FLAME_CORE, GOOD, WOOD},
};

/// So lange dauern die einzelnen Effekte in Sekunden.
pub(super) const DEATH_SECONDS: f32 = 0.7;
pub(super) const FLASH_SECONDS: f32 = 0.32;
pub(super) const NOTE_SECONDS: f32 = 1.1;
/// So lange glimmt eine Kachel nach, auf der Flammen standen.
pub(super) const EMBER_SECONDS: f32 = 1.6;
const CHUNK_SECONDS: f32 = 0.85;
/// Trümmer je gesprengtem Block.
const CHUNKS_PER_BLOCK: usize = 6;
/// Mehr Trümmer fliegen nie gleichzeitig; kommen weitere, weichen die ältesten.
const MAX_CHUNKS: usize = 72;
/// Ab dieser Entfernung in Kacheln wackelt die Kamera bei einer Explosion nur noch leicht.
const SHAKE_REACH: f32 = 7.0;

/// Farbe, an der man ein Extra erkennt, auch in den Tafeln.
pub(super) fn extra_color(kind: ExtraKind) -> Color {
    match kind {
        ExtraKind::Bomb => ACCENT_HOVER,
        ExtraKind::Range => FLAME,
        ExtraKind::Speed => GOOD,
    }
}

/// Trümmerstück eines gesprengten Blocks.
#[derive(Debug, Clone, Copy)]
pub(super) struct Chunk {
    pub position: Vec3,
    velocity: Vec3,
    pub axis: Vec3,
    /// Drehung in Bogenmaß je Sekunde.
    spin: f32,
    pub size: f32,
    pub tone: Color,
    pub age: f32,
}

impl Chunk {
    /// Wie weit sich das Stück bisher gedreht hat.
    pub(super) fn turn(&self) -> f32 {
        self.spin * self.age
    }

    /// Anteil der Größe; am Ende schrumpft das Stück weg.
    pub(super) fn scale(&self) -> f32 {
        ((CHUNK_SECONDS - self.age) / 0.25).clamp(0.0, 1.0)
    }
}

/// Lichtblitz, der sich ausbreitet und verblasst.
#[derive(Debug, Clone, Copy)]
pub(super) struct Flash {
    pub position: Vec3,
    pub color: Color,
    pub radius: f32,
    pub age: f32,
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
    chunks: Vec<Chunk>,
    flashes: Vec<Flash>,
    deaths: Vec<Death>,
    notes: Vec<Note>,
    /// Läuft, solange gezeichnet wird; genauer als die Uhr des Programms in `f32`.
    clock: f32,
    random: u32,
}

/// Weit genug zurück, dass nichts mehr davon zu sehen ist.
const LONG_AGO: f32 = -1000.0;

impl Default for Effects {
    fn default() -> Self {
        Self {
            round: None,
            blocks: TileSet::EMPTY,
            flames: TileSet::EMPTY,
            bombs: Vec::new(),
            extras: Vec::new(),
            alive: [false; MAX_PLAYERS],
            ignited: [LONG_AGO; Tile::COUNT],
            doused: [LONG_AGO; Tile::COUNT],
            revealed: [LONG_AGO; Tile::COUNT],
            entered: [LONG_AGO; MAX_PLAYERS],
            chunks: Vec::with_capacity(MAX_CHUNKS),
            flashes: Vec::new(),
            deaths: Vec::new(),
            notes: Vec::new(),
            clock: 0.0,
            random: 0x2545_F491,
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
        seconds: f32,
    ) {
        self.advance(seconds);
        if self.round == Some(world.round) {
            self.compare(stage, world, me, near);
        } else {
            // Neues Feld: Nichts vom alten gilt mehr, auch kein Effekt.
            let first = self.round.is_none();
            *self = Self { clock: self.clock, random: self.random, ..Self::default() };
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
        for chunk in &mut self.chunks {
            chunk.age += seconds;
            chunk.velocity.y -= 16.0 * seconds;
            chunk.position += chunk.velocity * seconds;
            let floor = chunk.size / 2.0;
            if chunk.position.y < floor && chunk.velocity.y < 0.0 {
                chunk.position.y = floor;
                chunk.velocity *= vec3(0.6, -0.4, 0.6);
                chunk.spin *= 0.6;
            }
        }
        self.chunks.retain(|chunk| chunk.age < CHUNK_SECONDS);
        self.flashes.iter_mut().for_each(|flash| flash.age += seconds);
        self.flashes.retain(|flash| flash.age < FLASH_SECONDS);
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
    ) {
        // Die Listen wandern kurz heraus, damit sie sich neben `self` lesen lassen.
        let bombs = std::mem::take(&mut self.bombs);
        for bomb in &bombs {
            if world.bombs.iter().all(|other| other.tile != bomb.tile) {
                self.explode(stage, bomb.tile, near);
            }
        }
        self.bombs = bombs;
        for tile in Tile::all() {
            if self.blocks.contains(tile) && !world.blocks.contains(tile) {
                self.shatter(stage, tile);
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
            if world.extras.iter().all(|other| other.tile != extra.tile) {
                self.collect(stage, world, *extra, me);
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
    fn explode(&mut self, stage: &mut Stage, tile: Tile, near: Option<Vec3>) {
        let place = layout::tile(tile);
        let sparks = Burst::sparks(place + Vec3::Y * 0.4, FLAME_CORE);
        stage.burst(&Burst { count: 16, speed: 6.5, lift: 3.2, life: 0.8, ..sparks });
        stage.burst(&Burst { count: 5, size: 0.9, ..Burst::flame(place + Vec3::Y * 0.35) });
        self.flashes.push(Flash {
            position: place + Vec3::Y * 0.5,
            color: FLAME_CORE,
            radius: 2.6,
            age: 0.0,
        });
        // Zuschauer stehen nirgends: Für sie wackelt es mittelstark.
        let closeness =
            near.map_or(0.4, |near| 1.0 - (near.distance(place) / SHAKE_REACH).min(1.0));
        stage.shake(0.22 + 0.45 * closeness);
    }

    /// Ein Block ist verschwunden: Er zerfällt in Trümmer.
    fn shatter(&mut self, stage: &mut Stage, tile: Tile) {
        let place = layout::tile(tile);
        let count = if stage.is_simple() { CHUNKS_PER_BLOCK / 2 } else { CHUNKS_PER_BLOCK };
        for _ in 0..count {
            let (sin, cos) = (self.unit() * TAU).sin_cos();
            let out = vec3(cos, 0.0, sin);
            let chunk = Chunk {
                position: place + out * 0.25 * self.unit() + Vec3::Y * (0.15 + 0.4 * self.unit()),
                velocity: out * (1.2 + 2.6 * self.unit()) + Vec3::Y * (3.0 + 3.5 * self.unit()),
                axis: vec3(self.unit() - 0.5, self.unit() - 0.5, self.unit() - 0.5)
                    .try_normalize()
                    .unwrap_or(Vec3::X),
                spin: 6.0 + 10.0 * self.unit(),
                size: 0.14 + 0.16 * self.unit(),
                tone: palette::shade(WOOD, 0.7 + 0.4 * self.unit()),
                age: 0.0,
            };
            if self.chunks.len() == MAX_CHUNKS {
                self.chunks.remove(0);
            }
            self.chunks.push(chunk);
        }
    }

    /// Ein Extra ist verschwunden. Steht jemand darauf, hat er es aufgesammelt; sonst
    /// ist es verbrannt, und die Flammen dort sagen schon alles.
    fn collect(&mut self, stage: &mut Stage, world: &State, extra: Extra, me: Option<PlayerId>) {
        let taker = world
            .players
            .iter()
            .find(|player| player.alive && Tile::containing(player.position) == extra.tile);
        let Some(taker) = taker else { return };
        let (place, color) = (layout::tile(extra.tile), extra_color(extra.kind));
        let bright = palette::mix(color, WHITE, 0.4);
        let sparks = Burst::sparks(place + Vec3::Y * 0.5, bright);
        stage.burst(&Burst { count: 10, speed: 3.0, lift: 2.6, size: 0.13, ..sparks });
        self.flashes.push(Flash { position: place + Vec3::Y * 0.5, color, radius: 1.3, age: 0.0 });
        if Some(taker.id) == me {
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

    pub(super) fn chunks(&self) -> &[Chunk] {
        &self.chunks
    }

    pub(super) fn flashes(&self) -> &[Flash] {
        &self.flashes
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

    /// Gleichmäßig verteilte Zahl von 0 bis 1; es geht nur ums Aussehen.
    fn unit(&mut self) -> f32 {
        self.random ^= self.random << 13;
        self.random ^= self.random >> 17;
        self.random ^= self.random << 5;
        (self.random >> 8) as f32 / (1 << 24) as f32
    }
}

fn set(times: &mut [f32], index: usize, value: f32) {
    if let Some(time) = times.get_mut(index) {
        *time = value;
    }
}

/// Platznummern kommen aus dem Netz und können beliebig groß sein: nie ungeprüft
/// als Index benutzen.
pub(super) fn seat(id: PlayerId) -> usize {
    usize::from(id.0)
}
