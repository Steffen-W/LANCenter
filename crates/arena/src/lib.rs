//! Echtzeitlogik der Arena von `LANCenter`, bewusst ohne Netzwerk und Grafik.
//!
//! Die Arena ist ein Bombenspiel auf einem Raster: Bomben sprengen Blöcke und
//! Mitspieler, in manchen Blöcken stecken Extras, wer übrig bleibt, gewinnt die Runde.
//!
//! Alle benutzen denselben Code: Der ausrichtende Rechner simuliert verbindlich
//! ([`World`]) und verschickt den Zustand ([`Snapshot`]). Jeder Mitspieler sagt seine
//! eigene Bewegung voraus ([`Predictor`]) und stellt alles andere geglättet dar
//! ([`Interpolator`]).
//!
//! Längen und Positionen zählen in Kacheln: Die Kachel `(x, y)` reicht von `(x, y)` bis
//! `(x + 1, y + 1)`, `(0, 0)` liegt oben links.

mod bot;
mod field;
mod input;
mod interpolation;
mod prediction;
mod rng;
mod state;
mod world;

pub use bot::{Bot, Level};
pub use field::{Obstacles, Position, Tile, TileKind, TileSet, blast, step};
pub use input::{Input, InputPacket, InputQueue, MAX_INPUTS_PER_PACKET};
pub use interpolation::Interpolator;
pub use prediction::Predictor;
pub use state::{Bomb, Extra, ExtraKind, Phase, PlayerId, PlayerState, Snapshot, State};
pub use world::World;

/// Simulationsschritte pro Sekunde.
pub const TICK_RATE: u32 = 60;
/// Dauer eines Simulationsschritts in Sekunden.
pub const TICK_SECONDS: f32 = 1.0 / TICK_RATE as f32;
/// Der ausrichtende Rechner verschickt jeden n-ten Schritt einen Zustand. Bei jedem
/// Schritt sind es je Mitspieler rund 0,1 Mbit/s, dafür sieht man die anderen früher.
pub const TICKS_PER_SNAPSHOT: u32 = 1;

/// Größe des Spielfelds in Kacheln. Beide ungerade, damit ringsum ein Gang bleibt.
pub const GRID_WIDTH: u8 = 15;
pub const GRID_HEIGHT: u8 = 11;

/// Kantenlänge einer Spielfigur. Kleiner als eine Kachel, damit sie nicht an jeder
/// Ecke hängen bleibt.
pub const PLAYER_SIZE: f32 = 0.7;
/// Geschwindigkeit ohne Extras in Kacheln pro Sekunde.
pub const PLAYER_SPEED: f32 = 4.0;
/// Zuwachs je Extra [`ExtraKind::Speed`].
pub const SPEED_PER_EXTRA: f32 = 0.5;

/// Höchstzahl der Spieler.
pub const MAX_PLAYERS: usize = 8;

/// Schritte vom Legen einer Bombe bis zur Explosion (2,5 s).
pub const FUSE_TICKS: u8 = 150;
/// So viele Schritte bleiben Flammen stehen (0,5 s).
pub const FLAME_TICKS: u8 = 30;

/// Ausstattung zu Beginn jeder Runde und ihre Obergrenzen.
pub const START_BOMBS: u8 = 1;
pub const START_RANGE: u8 = 2;
pub const MAX_BOMBS: u8 = 6;
pub const MAX_RANGE: u8 = 8;
pub const MAX_SPEED_EXTRAS: u8 = 4;
/// Mehr Extras versteckt ein Feld nie. Das begrenzt zusammen mit [`MAX_BOMBS`] die
/// Größe eines Zustands, der in ein einzelnes Datagramm passen muss.
pub const MAX_EXTRAS: usize = 32;

/// Zeitlimit einer Runde in Schritten (3 min), danach endet sie unentschieden.
pub const ROUND_TICKS: u16 = 180 * TICK_RATE as u16;
/// Wer in den ersten Schritten einer Runde dazukommt, spielt sofort mit (5 s). In der Zeit
/// kommt niemand auch nur in die Nähe eines fremden Startplatzes.
pub const JOIN_TICKS: u16 = 5 * TICK_RATE as u16;
/// Pause nach einer Runde, in der das Ergebnis zu sehen ist (3 s).
pub const PAUSE_TICKS: u16 = 3 * TICK_RATE as u16;
/// Wer allein spielt, steht so viele Schritte nach seinem Tod wieder am Start (2 s).
pub const RESPAWN_TICKS: u16 = 2 * TICK_RATE as u16;
