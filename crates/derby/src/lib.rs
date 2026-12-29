//! Regeln und Echtzeitlogik von „Blechschaden“, bewusst ohne Netzwerk und Grafik.
//!
//! Autos rammen einander in einer Arena, bis eines übrig bleibt oder die Zeit um ist.
//! Punkte gibt es für angerichteten Schaden. Aufbau wie bei der Bombenarena: Der
//! ausrichtende Rechner simuliert verbindlich ([`World`]) und verschickt den Zustand
//! ([`Snapshot`]). Jeder Mitspieler sagt sein eigenes Auto voraus ([`Predictor`]) und stellt
//! alles andere geglättet dar ([`Interpolator`]). Zusammenstöße entscheidet allein der
//! ausrichtende Rechner.
//!
//! „Blechrennen“ ist dasselbe Spiel auf Rennstrecken ([`Track`], [`World::race`]): Es gewinnt,
//! wer als Erster alle Runden durch alle Tore gefahren ist.
//!
//! Erdwälle, Schanzen und Brücken geben dem Boden eine Höhe ([`Layout::floor`]). Autos fahren
//! darüber, springen, neigen sich und überschlagen sich, siehe [`Body`].
//!
//! In der Stadt, an Tankstellen und um die Raffinerie geht vieles zu Bruch ([`Site`]). Was dort
//! steht, wissen alle; übertragen wird nur, was davon zerstört ist ([`Ruins`]).
//!
//! Längen und Positionen zählen in Kacheln wie in den anderen Spielen, auch wenn Autos
//! sich frei bewegen; `(0, 0)` liegt oben links. Winkel sind im Bogenmaß: 0 zeigt nach
//! rechts (+x), ein Viertelkreis nach unten (+y).

mod body;
mod bot;
mod cells;
mod class;
mod contact;
mod field;
mod input;
mod interpolation;
mod prediction;
mod site;
mod state;
mod terrain;
mod track;
mod world;

pub(crate) use lancenter_realtime::TICK_RATE;
pub use lancenter_realtime::{Level, MAX_INPUTS_PER_PACKET, PlayerId, TICK_SECONDS};

pub use body::{AXLE, Body, CAR_LENGTH, CAR_WIDTH, MAX_STEER, turn_between};
pub use bot::Bot;
pub use class::CarClass;
pub use contact::scrape;
pub use field::{CHAMFER, Layout, Pillar, Position};
pub use input::{Input, InputPacket, InputQueue, Signal};
pub use interpolation::Interpolator;
pub use prediction::Predictor;
pub use site::{Block, BlockKind, Fixture, FixtureKind, Site};
pub use state::{
    CarState, Dents, Event, EventKind, Phase, Prop, PropKind, Ruins, Side, Snapshot, Spot, State,
};
pub use terrain::{CAR_HEIGHT, Footing, Mound, Ramp, WATER_LEVEL};
pub use track::{BARRIER_RADIUS, Barrier, Build, DECK, Detour, Gate, Track};
pub use world::World;

/// Jeder zweite Schritt wird verschickt, also 30 Zustände pro Sekunde.
pub const TICKS_PER_SNAPSHOT: u32 = 2;

/// Größe der Arenen.
pub const ARENA_WIDTH: u8 = 32;
pub const ARENA_HEIGHT: u8 = 20;
/// Größe der gewöhnlichen Rennstrecken.
pub const TRACK_WIDTH: u8 = 56;
pub const TRACK_HEIGHT: u8 = 35;
/// Größe der größten Strecke und damit die Grenze für jede Stelle.
pub const GRID_WIDTH: u8 = 96;
pub const GRID_HEIGHT: u8 = 60;

pub const MAX_PLAYERS: usize = 8;
// Obergrenzen, damit ein Zustand in ein Datagramm von 1000 Bytes passt.
pub const MAX_PROPS: usize = 40;
pub const MAX_EVENTS: usize = 12;
/// Mehr Zerstörbares hat kein Schauplatz; je Stück wird ein Bit übertragen.
pub const MAX_FIXTURES: usize = 128;

/// Zustand eines unbeschädigten Autos und voller Nitrotank.
pub const FULL_HEALTH: u8 = 100;
pub const FULL_NITRO: u8 = 100;

/// Vor dem Start stehen alle still (3 s).
pub const COUNTDOWN_TICKS: u16 = 3 * TICK_RATE as u16;
/// Zeitlimit einer Runde (2 min).
pub const ROUND_TICKS: u16 = 120 * TICK_RATE as u16;
/// Zeitlimit eines Rennens, bis der Erste im Ziel ist (4 min), und was den anderen danach bleibt
/// (30 s).
pub const RACE_TICKS: u16 = 240 * TICK_RATE as u16;
pub const CHASERS_TICKS: u16 = 30 * TICK_RATE as u16;
/// So viel davon haben die anderen in jedem Fall, siehe [`State::can_end`] (10 s).
pub const LEAST_CHASE_TICKS: u16 = 10 * TICK_RATE as u16;
/// Pause nach einer Runde, in der das Ergebnis zu sehen ist (5 s).
pub const PAUSE_TICKS: u16 = 5 * TICK_RATE as u16;

/// Zehntelsekunden, die jemand ohne Treffer bleiben darf, siehe [`CarState::patience`].
pub const FULL_PATIENCE: u8 = 180;
/// Ab diesem Rest wird gewarnt.
pub const LOW_PATIENCE: u8 = 40;

/// Punkte für einen Abschuss und für den, der als Letzter noch fährt. Dazu kommt ein Punkt
/// je Prozent Schaden an anderen.
pub const WRECK_POINTS: u16 = 25;
pub const SURVIVOR_POINTS: u16 = 50;
