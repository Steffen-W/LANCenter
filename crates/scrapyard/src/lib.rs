//! Regeln und Echtzeitlogik von „Schrottwache“, bewusst ohne Netzwerk und Grafik.
//!
//! Wachroboter verteidigen gemeinsam einen Recyclinghof gegen Wellen durchgedrehter
//! Maschinen. Aufbau wie bei der Bombenarena: Der ausrichtende Rechner simuliert
//! verbindlich ([`World`]) und verschickt den Zustand ([`Snapshot`]). Jeder Mitspieler
//! sagt seine eigene Bewegung voraus ([`Predictor`]) und stellt alles andere geglättet
//! dar ([`Interpolator`]).
//!
//! Längen und Positionen zählen in Kacheln, `(0, 0)` liegt oben links.

mod field;
mod input;
mod interpolation;
mod prediction;
mod state;
mod world;

pub use lancenter_realtime::{MAX_INPUTS_PER_PACKET, PlayerId, TICK_SECONDS};
pub(crate) use lancenter_realtime::{PLAYER_SIZE, TICK_RATE};

pub(crate) use field::step;
pub use field::{Layout, Obstacles, Position, Tile};
pub use input::{Input, InputPacket, InputQueue};
pub use interpolation::Interpolator;
pub use prediction::Predictor;
pub use state::{
    Enemy, EnemyKind, Event, EventKind, Phase, PlayerState, Prop, PropKind, Snapshot, Spark, State,
    Weapon, angle,
};
pub use world::World;

/// Jeder zweite Schritt wird verschickt, also 30 Zustände pro Sekunde.
pub const TICKS_PER_SNAPSHOT: u32 = 2;

pub const GRID_WIDTH: u8 = 32;
pub const GRID_HEIGHT: u8 = 20;

/// Tempo einer Spielfigur in Kacheln pro Sekunde.
pub(crate) const PLAYER_SPEED: f32 = 4.5;
pub const PLAYER_HEALTH: u8 = 100;

pub const MAX_PLAYERS: usize = 8;

// Obergrenzen, damit ein Zustand in ein Datagramm von 1000 Bytes passt.
pub const MAX_ENEMIES: usize = 80;
pub const MAX_PROPS: usize = 32;
pub const MAX_SPARKS: usize = 12;
pub const MAX_CRATES: usize = 8;
pub const MAX_EVENTS: usize = 12;

/// Pause vor jeder Welle (4 s) und nach einer verlorenen Runde (6 s).
pub(crate) const BREAK_TICKS: u16 = 4 * TICK_RATE as u16;
pub(crate) const OVER_TICKS: u16 = 6 * TICK_RATE as u16;
/// So lange hält eine Serie ohne neuen Abschuss (3 s).
pub const STREAK_TICKS: u8 = 180;
