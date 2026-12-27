//! Fahrzeugklassen.

use serde::{Deserialize, Serialize};

/// Größe und Charakter eines Autos.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum CarClass {
    /// Wendig und schnell weg, steckt wenig ein.
    Light,
    /// Viel Leistung, das Heck bricht leicht aus.
    #[default]
    Medium,
    /// Träge, aber mit Masse.
    Heavy,
    /// Rennwagen mit Triebwerk: braucht Anlauf, ist dann der Schnellste und hält nichts aus.
    Jet,
}

impl CarClass {
    pub const ALL: [Self; 4] = [Self::Light, Self::Medium, Self::Heavy, Self::Jet];

    pub fn name(self) -> &'static str {
        match self {
            Self::Light => "Flitzer",
            Self::Medium => "Muskelauto",
            Self::Heavy => "Panzerlimousine",
            Self::Jet => "Düsenrenner",
        }
    }

    pub(crate) const fn tuning(self) -> Tuning {
        match self {
            Self::Light => Tuning {
                mass: 0.75,
                speed: 11.2,
                thrust: 20.5,
                turn: 3.6,
                grip: 13.0,
                slide: 36.0,
                armor: 0.95,
            },
            Self::Medium => Tuning {
                mass: 1.0,
                speed: 11.0,
                thrust: 18.0,
                turn: 3.2,
                grip: 8.0,
                slide: 19.0,
                armor: 1.0,
            },
            Self::Heavy => Tuning {
                mass: 1.45,
                speed: 9.8,
                thrust: 12.5,
                turn: 2.7,
                grip: 12.0,
                slide: 27.0,
                armor: 1.2,
            },
            Self::Jet => Tuning {
                mass: 0.7,
                speed: 14.5,
                thrust: 18.0,
                turn: 2.7,
                grip: 11.0,
                slide: 28.0,
                armor: 0.85,
            },
        }
    }
}

/// Worin sich die Klassen unterscheiden. Der Ablauf ist für alle derselbe.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Tuning {
    /// Im Verhältnis zum Mittleren.
    pub mass: f32,
    /// Höchsttempo ohne Nitro in Kacheln pro Sekunde.
    pub speed: f32,
    /// Beschleunigung in Kacheln pro Sekunde².
    pub thrust: f32,
    /// Drehung bei vollem Einschlag im Bogenmaß pro Sekunde.
    pub turn: f32,
    /// Wie schnell seitliches Rutschen endet, als Anteil je Sekunde im Exponenten.
    pub grip: f32,
    /// Mehr Rutschen fangen die Reifen nicht ab (Kacheln pro Sekunde²); darüber bricht das
    /// Heck aus.
    pub slide: f32,
    /// Teiler für erlittenen Schaden.
    pub armor: f32,
}
