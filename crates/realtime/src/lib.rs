//! Gemeinsame Bausteine der Echtzeitspiele, bewusst ohne Netzwerk, Grafik und Spielregeln.
//!
//! Der ausrichtende Rechner führt Eingaben aus einer [`InputQueue`] aus und verschickt
//! [`Snapshot`]s. Mitspieler sagen ihre eigene Bewegung mit [`Predictor`] voraus und
//! spielen alles andere leicht verzögert mit [`Playback`] ab.
//!
//! Längen und Positionen zählen in Kacheln: Die Kachel `(x, y)` reicht von `(x, y)` bis
//! `(x + 1, y + 1)`, `(0, 0)` liegt oben links.

mod input;
mod level;
mod motion;
mod playback;
mod prediction;
mod rng;
mod world;

use std::sync::Arc;

use serde::{Deserialize, Serialize};

pub use input::{Direction, InputPacket, InputQueue, MAX_INPUTS_PER_PACKET};
pub use level::Level;
pub use motion::{Position, slide, touches};
pub use playback::{Frame, Playback};
pub use prediction::{Body, Motion, Predictor};
pub use rng::Rng;
pub use world::World;

/// Simulationsschritte pro Sekunde.
pub const TICK_RATE: u32 = 60;
/// Dauer eines Simulationsschritts in Sekunden.
pub const TICK_SECONDS: f32 = 1.0 / TICK_RATE as f32;

/// Kantenlänge einer Spielfigur. Kleiner als eine Kachel, damit sie nicht an jeder
/// Ecke hängen bleibt.
pub const PLAYER_SIZE: f32 = 0.7;

/// Platznummer eines Spielers innerhalb eines Spiels.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
pub struct PlayerId(pub u8);

/// Zustand eines Spiels, wie ihn der ausrichtende Rechner regelmäßig verschickt.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Snapshot<S> {
    pub tick: u32,
    /// Letzte ausgeführte Eingabe des Empfängers.
    pub acknowledged_input: u32,
    /// Für alle Empfänger derselbe.
    pub state: Arc<S>,
}
