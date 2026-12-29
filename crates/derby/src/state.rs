//! Zustand des Spiels, wie ihn der ausrichtende Rechner verschickt.
//!
//! Alles hier kann von einem manipulierten Rechner stammen. Die Typen und ihre
//! Methoden halten deshalb jeden Wert aus.

use serde::{Deserialize, Serialize};

use crate::{
    Body, CHASERS_TICKS, CarClass, FULL_HEALTH, FULL_PATIENCE, GRID_HEIGHT, GRID_WIDTH,
    LEAST_CHASE_TICKS, LOW_PATIENCE, Layout, MAX_EVENTS, MAX_FIXTURES, MAX_PLAYERS, MAX_PROPS,
    PlayerId, Position, TICK_SECONDS, body::Course,
};

/// Seite eines Autos.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum Side {
    Front,
    Back,
    Left,
    Right,
}

impl Side {
    pub const ALL: [Self; 4] = [Self::Front, Self::Back, Self::Left, Self::Right];
}

/// Wie verbeult jede Seite ist, von 0 (heil) bis 255. Nur fürs Auge.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Dents {
    pub front: u8,
    pub back: u8,
    pub left: u8,
    pub right: u8,
}

impl Dents {
    pub fn on(&self, side: Side) -> u8 {
        match side {
            Side::Front => self.front,
            Side::Back => self.back,
            Side::Left => self.left,
            Side::Right => self.right,
        }
    }

    pub(crate) fn on_mut(&mut self, side: Side) -> &mut u8 {
        match side {
            Side::Front => &mut self.front,
            Side::Back => &mut self.back,
            Side::Left => &mut self.left,
            Side::Right => &mut self.right,
        }
    }
}

/// Ein Mitspieler und sein Auto.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct CarState {
    pub id: PlayerId,
    pub class: CarClass,
    /// Was der Spieler für den nächsten Start gewählt hat. Allein und vor dem Start gilt
    /// die Wahl sofort.
    pub next_class: CarClass,
    /// Ob der Spieler in [`Phase::Waiting`] losfahren will.
    pub ready: bool,
    /// `false` für Nachzügler, die erst in der nächsten Runde ein Auto bekommen.
    pub present: bool,
    pub body: Body,
    /// Bis [`FULL_HEALTH`]; 0 heißt Totalschaden. Das Wrack bleibt als Hindernis stehen.
    pub health: u8,
    /// Bis [`crate::FULL_NITRO`].
    pub nitro: u8,
    /// Ob das Nitro gerade brennt.
    pub boosting: bool,
    pub dents: Dents,
    /// Zehntelsekunden, bis Untätigkeit Zustand kostet; jeder Treffer an einem Gegner füllt
    /// sie wieder auf [`FULL_PATIENCE`].
    pub patience: u8,
    /// Punkte und Abschüsse dieser Runde.
    pub points: u16,
    pub wrecks: u8,
    /// Durchfahrene Tore in diesem Rennen, siehe [`crate::Track::next_gate`].
    pub gates: u8,
    /// Platz beim Zieleinlauf ab 1; 0, solange er noch fährt.
    pub place: u8,
    /// Gewonnene Runden, solange der Spieler auf diesem Platz sitzt.
    pub wins: u16,
}

impl CarState {
    /// Ob das Auto in der Arena steht und noch fährt.
    pub fn drives(&self) -> bool {
        self.present && self.health > 0
    }

    /// Ob es in dieser Runde gewertet wird. Im Rennen verschwinden Wracks von der Strecke und
    /// stehen trotzdem in der Wertung; nur wer noch auf die nächste Runde wartet, ist heil.
    pub fn takes_part(&self) -> bool {
        self.present || self.health == 0
    }

    /// Zustand von 0 bis 1.
    pub fn condition(&self) -> f32 {
        f32::from(self.health.min(FULL_HEALTH)) / f32::from(FULL_HEALTH)
    }

    /// Ob vor Untätigkeit gewarnt werden soll, und die Sekunden bis zur Strafe.
    pub fn idle_warning(&self) -> Option<f32> {
        let left = self.patience.min(FULL_PATIENCE);
        (self.drives() && left <= LOW_PATIENCE).then(|| f32::from(left) / 10.0)
    }
}

/// Stelle in vier Bytes, auf 1/512 Kachel genau und nach dem Empfang immer in der Arena.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct Spot([u8; 4]);

impl Spot {
    const STEP: f32 = 1.0 / 512.0;

    pub fn new(position: Position) -> Self {
        let position = position.clamped();
        let [a, b] = ((position.x / Self::STEP).round() as u16).to_le_bytes();
        let [c, d] = ((position.y / Self::STEP).round() as u16).to_le_bytes();
        Self([a, b, c, d])
    }

    pub fn position(self) -> Position {
        let Self([a, b, c, d]) = self;
        let read = |low, high| f32::from(u16::from_le_bytes([low, high])) * Self::STEP;
        Position { x: read(a, b), y: read(c, d) }.clamped()
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum PropKind {
    /// Reifenstapel: lässt sich schieben und bremst.
    Tyres,
    /// Holzkiste: zerbricht.
    Crate,
    /// Fass: rollt, und explodiert bei einem harten Treffer.
    Barrel,
}

impl PropKind {
    pub const ALL: [Self; 3] = [Self::Tyres, Self::Crate, Self::Barrel];

    /// Halbmesser in Kacheln; für Zusammenstöße ist alles rund.
    pub const fn radius(self) -> f32 {
        match self {
            Self::Tyres => 0.5,
            Self::Crate => 0.45,
            Self::Barrel => 0.38,
        }
    }
}

/// Bewegliches Hindernis.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct Prop {
    /// Bleibt während einer Runde gleich und wird nicht neu vergeben.
    pub id: u8,
    pub kind: PropKind,
    pub spot: Spot,
    /// Höhe des Fußes, siehe [`Self::height`].
    rise: u8,
}

impl Prop {
    const STEP: f32 = 1.0 / 40.0;
    /// Im Wasser liegt etwas tiefer als der ebene Boden.
    const LOWEST: f32 = -1.0;

    pub fn new(id: u8, kind: PropKind, spot: Spot, height: f32) -> Self {
        Self { id, kind, spot, rise: 0 }.at_height(height)
    }

    pub(crate) fn at_height(self, height: f32) -> Self {
        Self { rise: ((height - Self::LOWEST) / Self::STEP).round() as u8, ..self }
    }

    /// Höhe des Fußes über dem ebenen Boden in Kacheln.
    pub fn height(&self) -> f32 {
        f32::from(self.rise) * Self::STEP + Self::LOWEST
    }
}

/// Was auf dem Schauplatz schon zerstört ist: je Stück aus [`crate::Site::fixtures`] ein Bit.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Ruins([u8; MAX_FIXTURES / 8]);

impl Ruins {
    pub fn contains(&self, number: usize) -> bool {
        self.0.get(number / 8).is_some_and(|byte| byte >> (number % 8) & 1 == 1)
    }

    /// `false`, wenn es schon zerstört war.
    pub fn insert(&mut self, number: usize) -> bool {
        let is_new = !self.contains(number);
        if let Some(byte) = self.0.get_mut(number / 8) {
            *byte |= 1 << (number % 8);
        }
        is_new
    }
}

/// Kurzes Ereignis nur für die Darstellung. Es steht in mehreren Zuständen
/// hintereinander, damit es Paketverluste übersteht; `number` sortiert Wiederholungen aus.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct Event {
    pub number: u8,
    pub kind: EventKind,
}

/// Stärken reichen von 0 (kaum zu hören) bis 255.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum EventKind {
    /// `by` hat `victim` an dieser Seite getroffen und so viel Zustand gekostet.
    Hit { by: PlayerId, victim: PlayerId, side: Side, damage: u8, at: Spot },
    /// Ein Auto ist gegen Rand, Pfeiler, Reifen oder ohne Schaden gegen ein anderes geprallt.
    Bump { at: Spot, strength: u8 },
    /// Eine Kiste ist zerbrochen.
    Broken { at: Spot },
    /// Ein Fass ist explodiert.
    Explosion { at: Spot },
    /// Totalschaden; ohne `by` war es niemandes Verdienst.
    Wrecked { victim: PlayerId, by: Option<PlayerId> },
}

/// Abschnitt des Spiels.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum Phase {
    /// Ein Spieler allein: Punkte und Zeitlimit gibt es nicht, Rennrunden zählen endlos. Nach einem Totalschaden
    /// steht er kurz darauf in einem neuen Auto, nach einem Autowechsel sofort.
    Free,
    /// Alle stehen am Start, bis jeder bereit ist oder der Starter nicht länger wartet.
    Waiting,
    /// Alle stehen am Start. Wer jetzt sein Auto wechselt, bekommt es sofort.
    Countdown {
        ticks_left: u16,
    },
    Playing {
        ticks_left: u16,
    },
    /// Die Runde ist entschieden. Ohne Sieger endete sie unentschieden.
    Over {
        winner: Option<PlayerId>,
        ticks_left: u16,
    },
}

impl Phase {
    /// Ob gerade um Punkte gefahren wird, der Countdown eingeschlossen. Sonst lässt sich in
    /// Ruhe umstellen, wer mitfährt.
    pub fn is_running(self) -> bool {
        matches!(self, Self::Countdown { .. } | Self::Playing { .. })
    }

    /// Sekunden bis zum nächsten Abschnitt.
    pub fn seconds_left(self) -> Option<f32> {
        match self {
            Self::Free | Self::Waiting => None,
            Self::Countdown { ticks_left }
            | Self::Playing { ticks_left }
            | Self::Over { ticks_left, .. } => Some(f32::from(ticks_left) * TICK_SECONDS),
        }
    }
}

/// Alles, was für alle Mitspieler gleich ist.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct State {
    /// Zählt mit jeder neuen Runde weiter; dann stehen alle wieder am Start.
    pub round: u16,
    pub layout: Layout,
    /// Schauplatz der nächsten Runde.
    pub next: Layout,
    pub phase: Phase,
    /// Aufsteigend nach Platznummer.
    pub cars: Vec<CarState>,
    /// Aufsteigend nach Nummer.
    pub props: Vec<Prop>,
    pub ruins: Ruins,
    /// Die jüngsten Ereignisse, das neueste zuletzt.
    pub events: Vec<Event>,
}

impl State {
    /// Ob ein Spiel nach den Regeln je so aussehen kann. Ein Zustand aus dem Netz mit
    /// tausenden Einträgen kostete sonst beim Zeichnen beliebig viel.
    pub fn is_plausible(&self) -> bool {
        self.cars.iter().all(|car| usize::from(car.id.0) < MAX_PLAYERS)
            && self.cars.is_sorted_by(|car, next| car.id < next.id)
            && self.props.len() <= MAX_PROPS
            && self.props.is_sorted_by(|prop, next| prop.id < next.id)
            && self.events.len() <= MAX_EVENTS
    }

    /// Ob der Starter das Rennen schon beenden darf: 10 s, nachdem der Erste im Ziel war.
    pub fn can_end(&self) -> bool {
        let is_late = matches!(self.phase, Phase::Playing { ticks_left }
            if ticks_left <= CHASERS_TICKS - LEAST_CHASE_TICKS);
        is_late && self.layout.track().is_some() && self.cars.iter().any(|car| car.place > 0)
    }

    pub fn car(&self, id: PlayerId) -> Option<&CarState> {
        self.cars.iter().find(|car| car.id == id)
    }

    /// Reihenfolge im Rennen, der Führende zuerst: wer im Ziel ist, dann wer noch fährt, dann die
    /// Ausgeschiedenen. Unter ihnen zählen erst die Tore und dann, wie weit es auf der Fahrbahn
    /// noch bis zum nächsten ist.
    pub fn ranking(&self) -> Vec<PlayerId> {
        let Some(track) = self.layout.track() else { return Vec::new() };
        let mut ranks: Vec<_> = self
            .cars
            .iter()
            .filter(|car| car.takes_part())
            .map(|car| {
                let left = track.left(car.gates, car.body.position);
                let place = if car.place == 0 { u8::MAX } else { car.place };
                ((place, !car.drives()), u8::MAX - car.gates, left, car.id)
            })
            .collect();
        ranks.sort_by(|a, b| {
            (a.0, a.1).cmp(&(b.0, b.1)).then(a.2.total_cmp(&b.2)).then(a.3.cmp(&b.3))
        });
        ranks.into_iter().map(|(.., id)| id).collect()
    }

    /// Wovon die Fahrt dieses Autos abhängt.
    pub(crate) fn course(&self, car: &CarState) -> Course {
        Course {
            layout: self.layout,
            class: car.class,
            power: 0.6 + 0.4 * car.condition(),
            fuelled: car.nitro > 0,
            locked: matches!(self.phase, Phase::Waiting | Phase::Countdown { .. }),
        }
    }
}

pub type Snapshot = lancenter_realtime::Snapshot<State>;

// Jede Stelle der Arena muss in zwei Bytes je Achse passen.
const _: () = assert!(GRID_WIDTH < 128 && GRID_HEIGHT < 128);
