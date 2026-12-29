//! Fahrzeugklassen.

use serde::{Deserialize, Serialize};

use crate::{AXLE, CAR_LENGTH, CAR_WIDTH, Layout};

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
    /// Rennwagen mit Triebwerk: zu schnell für Kurven mit Vollgas, und er hält nichts aus.
    Jet,
    /// Zugmaschine mit Auflieger: lang, träge und kaum aufzuhalten.
    Truck,
    /// Lang und hoch: schiebt viel weg, kippt aber leicht um.
    Bus,
    /// Geländewagen: hält die Spur und kommt auch neben der Strecke voran.
    Offroad,
    /// Straßenwalze: die Langsamste, aber nichts Loses hält sie auf.
    Roller,
}

impl CarClass {
    pub const ALL: [Self; 8] = [
        Self::Light,
        Self::Medium,
        Self::Heavy,
        Self::Jet,
        Self::Truck,
        Self::Bus,
        Self::Offroad,
        Self::Roller,
    ];

    pub fn name(self) -> &'static str {
        match self {
            Self::Light => "Flitzer",
            Self::Medium => "Muskelauto",
            Self::Heavy => "Panzerlimousine",
            Self::Jet => "Düsenrenner",
            Self::Truck => "Sattelschlepper",
            Self::Bus => "Linienbus",
            Self::Offroad => "Geländewagen",
            Self::Roller => "Straßenwalze",
        }
    }

    /// Was das Auto ausmacht, in wenigen Worten für die Auswahl.
    pub fn summary(self) -> &'static str {
        match self {
            Self::Light => "wendig, hält wenig aus",
            Self::Medium => "stark, bricht leicht aus",
            Self::Heavy => "träge, aber schwer",
            Self::Jet => "rasend, muss vor Kurven bremsen",
            Self::Truck => "schwer, lang und träge",
            Self::Bus => "lang und schwer, kippt leicht",
            Self::Offroad => "griffig, auch neben der Strecke",
            Self::Roller => "langsam, walzt Hindernisse platt",
        }
    }

    /// Länge und Breite in Kacheln.
    pub const fn size(self) -> (f32, f32) {
        match self {
            Self::Light | Self::Medium | Self::Heavy | Self::Jet => (CAR_LENGTH, CAR_WIDTH),
            Self::Truck => (2.7, 1.14),
            Self::Bus => (2.6, 1.1),
            Self::Offroad => (CAR_LENGTH, 1.06),
            Self::Roller => (2.2, 1.2),
        }
    }

    /// Abstand der Achsen, die lenken und schieben, von der Mitte.
    pub const fn axle(self) -> f32 {
        match self {
            Self::Light | Self::Medium | Self::Heavy | Self::Jet => AXLE,
            Self::Truck => 0.82,
            Self::Bus => 0.8,
            Self::Offroad => 0.58,
            Self::Roller => 0.7,
        }
    }

    /// Ob es über Kisten und Reifenstapel einfach hinwegrollt.
    pub(crate) fn flattens(self) -> bool {
        self == Self::Roller
    }

    /// Das nächste Auto in der Auswahl, reihum.
    pub fn following(self) -> Self {
        self.beside(1)
    }

    /// Das Auto davor.
    pub fn preceding(self) -> Self {
        self.beside(Self::ALL.len() - 1)
    }

    fn beside(self, steps: usize) -> Self {
        Self::ALL.into_iter().cycle().skip_while(|&other| other != self).nth(steps).unwrap_or(self)
    }

    /// Höchstes Tempo ohne Nitro in Kacheln pro Sekunde.
    pub fn top_speed(self, layout: Layout) -> f32 {
        self.tuning_on(layout).speed
    }

    /// Auf Strecken fährt sich jedes Auto anders als in der Arena, siehe [`Tuning::racing`].
    pub(crate) fn tuning_on(self, layout: Layout) -> Tuning {
        if layout.track().is_some() { self.tuning().racing(self) } else { self.tuning() }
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
                ..Tuning::ARENA
            },
            Self::Medium => Tuning::ARENA,
            Self::Heavy => Tuning {
                mass: 1.45,
                speed: 9.8,
                thrust: 12.5,
                turn: 2.7,
                grip: 12.0,
                slide: 27.0,
                armor: 1.2,
                ..Tuning::ARENA
            },
            Self::Jet => Tuning {
                mass: 0.7,
                speed: 18.0,
                thrust: 21.0,
                grip: 11.0,
                slide: 20.0,
                armor: 0.85,
                rough: 0.35,
                ..Tuning::ARENA
            },
            Self::Truck => Tuning {
                mass: 2.0,
                speed: 9.4,
                thrust: 11.5,
                turn: 2.3,
                grip: 12.0,
                slide: 26.0,
                armor: 1.2,
                tilt: 0.9,
                rough: 0.45,
                ..Tuning::ARENA
            },
            Self::Bus => Tuning {
                mass: 1.7,
                speed: 9.8,
                thrust: 12.5,
                turn: 2.4,
                grip: 10.5,
                slide: 23.0,
                armor: 1.1,
                tilt: 1.6,
                rough: 0.45,
                ..Tuning::ARENA
            },
            Self::Offroad => Tuning {
                mass: 1.15,
                speed: 10.4,
                thrust: 17.5,
                grip: 14.0,
                slide: 38.0,
                tilt: 1.1,
                rough: 0.85,
                ..Tuning::ARENA
            },
            Self::Roller => Tuning {
                mass: 2.25,
                speed: 8.2,
                thrust: 10.2,
                turn: 2.4,
                grip: 14.0,
                slide: 32.0,
                armor: 1.05,
                tilt: 0.35,
                rough: 0.7,
                ..Tuning::ARENA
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
    /// Wie leicht es umkippt, im Verhältnis zum Mittleren.
    pub tilt: f32,
    /// Was vom Höchsttempo neben einer offenen Strecke bleibt.
    pub rough: f32,
    /// Wie stark es bremst, in Kacheln pro Sekunde².
    pub brake: f32,
    /// Enger, als dieses Vielfache von `slide` erlaubt, lenkt es bei hohem Tempo nicht ein.
    pub bite: f32,
}

impl Tuning {
    /// Das mittlere Auto in der Arena. Die anderen Klassen nennen nur, worin sie abweichen.
    const ARENA: Self = Self {
        mass: 1.0,
        speed: 11.0,
        thrust: 18.0,
        turn: 3.2,
        grip: 8.0,
        slide: 19.0,
        armor: 1.0,
        tilt: 1.0,
        rough: 0.5,
        brake: 24.0,
        bite: f32::INFINITY,
    };

    /// Abstimmung für Rennen: schneller, mit weniger Haftung und längerem Bremsweg. Mit Vollgas
    /// schiebt das Auto über die Vorderräder aus der Kurve; wer sie bekommen will, muss vorher
    /// vom Gas, bremsen oder das Heck mit der Handbremse herumwerfen.
    ///
    /// Schwere Autos sind langsamer, ziehen träge an und bremsen schlecht. Der Abstand bleibt so
    /// klein, dass auch der Letzte noch in der Zeit nach dem Sieger ankommt.
    fn racing(self, class: CarClass) -> Self {
        let (speed, thrust, slide, brake) = match class {
            CarClass::Light => (14.4, 14.0, 13.8, 16.5),
            CarClass::Medium => (15.2, 15.5, 12.8, 16.0),
            CarClass::Heavy => (14.0, 11.5, 13.0, 14.5),
            CarClass::Jet => (17.5, 15.0, 12.6, 16.0),
            CarClass::Truck => (12.2, 8.0, 11.6, 12.0),
            CarClass::Bus => (13.0, 7.5, 11.6, 12.5),
            CarClass::Offroad => (13.6, 13.0, 14.0, 16.0),
            CarClass::Roller => (11.0, 8.5, 13.0, 14.0),
        };
        // Gelände bremst hier alle stärker, dafür unterscheiden sich die Klassen darin weniger.
        let rough = 0.17 + 0.5 * self.rough;
        // Sonst rutschte das Muskelauto bei diesem Tempo in jeder Kehre an die Planke.
        let grip = self.grip.max(10.0);
        Self { speed, thrust, grip, slide, rough, brake, bite: 1.2, ..self }
    }
}
