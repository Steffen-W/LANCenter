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
mod upgrades;
mod world;

pub use lancenter_realtime::{MAX_INPUTS_PER_PACKET, PlayerId, TICK_SECONDS};
pub(crate) use lancenter_realtime::{PLAYER_SIZE, TICK_RATE};

pub(crate) use field::step;
pub use field::{Layout, Obstacles, Position, Tile};
pub use input::{Action, Input, InputPacket, InputQueue};
pub use interpolation::Interpolator;
pub use prediction::Predictor;
pub use state::{
    Bonus, BonusKind, Enemy, EnemyKind, Event, EventKind, Phase, PlayerState, Prop, PropKind,
    Snapshot, Spark, State, Strike, StrikeKind, Weapon, angle,
};
pub use upgrades::{MAX_CARDS, Upgrade, Upgrades};
pub use world::World;

/// Jeder zweite Schritt wird verschickt, also 30 Zustände pro Sekunde.
pub const TICKS_PER_SNAPSHOT: u32 = 2;

pub const GRID_WIDTH: u8 = 32;
pub const GRID_HEIGHT: u8 = 20;

/// Tempo einer Spielfigur ohne Verbesserung in Kacheln pro Sekunde.
pub(crate) const PLAYER_SPEED: f32 = 4.5;
pub const PLAYER_HEALTH: u8 = 100;

pub const MAX_PLAYERS: usize = 8;

// Obergrenzen, damit ein Zustand in ein Datagramm von 1000 Bytes passt.
pub const MAX_ENEMIES: usize = 72;
pub const MAX_PROPS: usize = 24;
pub const MAX_SPARKS: usize = 12;
pub const MAX_CRATES: usize = 8;
pub const MAX_STRIKES: usize = 16;
pub const MAX_EVENTS: usize = 12;

/// Pause vor der ersten Welle (4 s) und vor allen weiteren (8 s), in denen man sich eine
/// Verbesserung aussucht.
pub(crate) const BREAK_TICKS: u16 = 4 * TICK_RATE as u16;
pub(crate) const CHOICE_TICKS: u16 = 8 * TICK_RATE as u16;
/// Pause nach einer verlorenen Runde (10 s).
pub(crate) const OVER_TICKS: u16 = 10 * TICK_RATE as u16;
/// So lange hält eine Serie ohne neuen Abschuss (3 s).
pub const STREAK_TICKS: u8 = 180;
/// So lange muss ein Mitspieler neben einem Ausgefallenen stehen, um ihn zu retten (3 s).
pub const RESCUE_TICKS: u8 = 180;
/// Granaten zu Beginn jeder Welle.
pub const GRENADES: u8 = 3;
