//! Echtzeitlogik der Arena von `LANCenter`, bewusst ohne Netzwerk und Grafik.
//!
//! Alle benutzen denselben Code: Der ausrichtende Rechner simuliert verbindlich
//! ([`World`]), jeder Mitspieler sagt seine eigene Bewegung voraus
//! ([`Predictor`]) und stellt die anderen geglättet dar ([`Interpolator`]).

mod input;
mod interpolation;
mod prediction;
mod world;

pub use input::{Input, InputPacket, InputQueue, MAX_INPUTS_PER_PACKET};
pub use interpolation::Interpolator;
pub use prediction::Predictor;
pub use world::{PlayerId, PlayerState, Position, Snapshot, World, step};

/// Simulationsschritte pro Sekunde.
pub const TICK_RATE: u32 = 60;
/// Dauer eines Simulationsschritts in Sekunden.
pub const TICK_SECONDS: f32 = 1.0 / TICK_RATE as f32;
/// Der ausrichtende Rechner verschickt jeden n-ten Schritt einen Zustand. Bei jedem
/// Schritt sind es mit acht Spielern rund 0,5 Mbit/s, dafür sieht man die anderen früher.
pub const TICKS_PER_SNAPSHOT: u32 = 1;

/// Größe der Spielwelt.
pub const WORLD_WIDTH: f32 = 1280.0;
pub const WORLD_HEIGHT: f32 = 720.0;
/// Kantenlänge einer Spielfigur.
pub const PLAYER_SIZE: f32 = 36.0;
/// Geschwindigkeit in Welteinheiten pro Sekunde.
pub const PLAYER_SPEED: f32 = 320.0;

/// Höchstzahl der Spieler.
pub const MAX_PLAYERS: usize = 8;
