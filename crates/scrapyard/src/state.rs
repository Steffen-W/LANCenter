//! Zustand des Spiels, wie ihn der ausrichtende Rechner verschickt.
//!
//! Alles hier kann von einem manipulierten Rechner stammen. Die Typen und ihre
//! Methoden halten deshalb jeden Wert aus.

use serde::{Deserialize, Serialize};

use crate::{
    GRID_HEIGHT, GRID_WIDTH, Layout, MAX_CRATES, MAX_ENEMIES, MAX_EVENTS, MAX_PLAYERS, MAX_PROPS,
    MAX_SPARKS, Obstacles, PlayerId, Position, Tile,
};

/// Waffen in der Reihenfolge ihrer Freischaltung.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
pub enum Weapon {
    /// Nietpistole, ohne Munitionsgrenze.
    Riveter,
    /// Schnellnieter.
    RapidRiveter,
    /// Streuwerfer mit sechs Schrotteilen je Schuss.
    Scatter,
    /// Druckfass zum Hinstellen.
    Barrel,
    /// Barrikade zum Hinstellen.
    Barricade,
    /// Haftmine zum Hinlegen.
    Mine,
    /// Werfer mit Flächenschaden.
    Launcher,
}

impl Weapon {
    pub const ALL: [Self; 7] = [
        Self::Riveter,
        Self::RapidRiveter,
        Self::Scatter,
        Self::Barrel,
        Self::Barricade,
        Self::Mine,
        Self::Launcher,
    ];

    /// Ab dieser Serie ist die Waffe bis zum Ende der Runde frei.
    pub fn unlocked_at(self) -> u16 {
        match self {
            Self::Riveter => 0,
            Self::RapidRiveter => 5,
            Self::Scatter => 10,
            Self::Barrel => 15,
            Self::Barricade => 20,
            Self::Mine => 30,
            Self::Launcher => 40,
        }
    }

    /// Volle Munition; `None` heißt unbegrenzt.
    pub fn capacity(self) -> Option<u8> {
        match self {
            Self::Riveter => None,
            Self::RapidRiveter => Some(120),
            Self::Scatter => Some(30),
            Self::Barrel | Self::Mine => Some(6),
            Self::Barricade => Some(8),
            Self::Launcher => Some(10),
        }
    }

    /// Abweichung jedes Geschosses von der Blickrichtung im Bogenmaß.
    pub fn fan(self) -> &'static [f32] {
        match self {
            Self::Scatter => &[-0.24, -0.144, -0.048, 0.048, 0.144, 0.24],
            Self::Riveter | Self::RapidRiveter | Self::Launcher => &[0.0],
            Self::Barrel | Self::Barricade | Self::Mine => &[],
        }
    }

    /// Schritte zwischen zwei Schüssen oder Handgriffen.
    pub fn pause_ticks(self) -> u8 {
        match self {
            Self::Riveter => 20,
            Self::RapidRiveter => 6,
            Self::Scatter => 50,
            Self::Barrel | Self::Barricade | Self::Mine => 24,
            Self::Launcher => 75,
        }
    }

    /// Was die Waffe auf die Kachel vor der Figur stellt; `None`, wenn sie schießt.
    pub(crate) fn prop(self) -> Option<PropKind> {
        match self {
            Self::Barrel => Some(PropKind::Barrel),
            Self::Barricade => Some(PropKind::Barricade),
            Self::Mine => Some(PropKind::Mine),
            Self::Riveter | Self::RapidRiveter | Self::Scatter | Self::Launcher => None,
        }
    }

    /// Ob die Waffe etwas hinstellt, statt zu schießen.
    pub fn places_prop(self) -> bool {
        self.prop().is_some()
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct PlayerState {
    pub id: PlayerId,
    /// Bei Ausgefallenen die Stelle, an der sie zuletzt standen.
    pub position: Position,
    /// Blickrichtung, siehe [`Self::facing`].
    pub aim: u8,
    /// 0 heißt ausgefallen; zurück geht es mit der nächsten Welle.
    pub health: u8,
    pub weapon: Weapon,
    /// Munition der gewählten Waffe; bei der Nietpistole ohne Bedeutung.
    pub ammo: u8,
    /// Höchste freigeschaltete Waffe; alle davor sind ebenfalls frei.
    pub unlocked: Weapon,
    /// Serie und damit Multiplikator, und wie viele Schritte sie noch hält.
    pub streak: u16,
    pub streak_ticks: u8,
    pub score: u32,
}

impl PlayerState {
    pub fn alive(&self) -> bool {
        self.health > 0
    }

    /// Blickrichtung im Bogenmaß: 0 zeigt nach rechts (+x), ein Viertelkreis nach unten (+y).
    pub fn facing(&self) -> f32 {
        angle(self.aim)
    }
}

/// Winkel im Bogenmaß aus einem Schritt von 1/256 Umdrehung.
pub fn angle(step: u8) -> f32 {
    f32::from(step) / 256.0 * std::f32::consts::TAU
}

/// Position in drei Bytes, auf 1/128 Kachel genau. Nur für Dinge, die niemand vorhersagt.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
struct Packed([u8; 3]);

impl Packed {
    fn new(position: Position) -> Self {
        let quantize = |value: f32, size: u8| {
            ((value * 128.0).round().clamp(0.0, f32::from(size) * 128.0 - 1.0)) as u16
        };
        let (x, y) = (quantize(position.x, GRID_WIDTH), quantize(position.y, GRID_HEIGHT));
        Self([x as u8, y as u8, ((x >> 8) << 4 | (y >> 8)) as u8])
    }

    fn position(self) -> Position {
        let [x, y, high] = self.0;
        let join = |low: u8, high: u8| f32::from(u16::from(high) << 8 | u16::from(low)) / 128.0;
        Position { x: join(x, high >> 4), y: join(y, high & 15) }.clamped()
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum EnemyKind {
    /// Läuft geradewegs auf den nächsten Spieler zu.
    Collector,
    /// Schnell und schwach.
    Runner,
    /// Wirft langsame Funkenkugeln.
    Welder,
    /// Groß, langsam, zermalmt Barrikaden.
    Press,
}

/// Maschine in fünf Bytes.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct Enemy {
    /// Bleibt über die Lebenszeit gleich und wird frühestens nach dem Tod neu vergeben.
    pub id: u8,
    status: u8,
    place: Packed,
}

impl Enemy {
    /// `health` ist der Anteil von 0 bis 1.
    pub fn new(id: u8, kind: EnemyKind, health: f32, position: Position) -> Self {
        let kind = match kind {
            EnemyKind::Collector => 0,
            EnemyKind::Runner => 1,
            EnemyKind::Welder => 2,
            EnemyKind::Press => 3,
        };
        let health = (health.clamp(0.0, 1.0) * 63.0).ceil() as u8;
        Self { id, status: kind << 6 | health, place: Packed::new(position) }
    }

    pub fn kind(&self) -> EnemyKind {
        match self.status >> 6 {
            0 => EnemyKind::Collector,
            1 => EnemyKind::Runner,
            2 => EnemyKind::Welder,
            _ => EnemyKind::Press,
        }
    }

    pub fn health(&self) -> f32 {
        f32::from(self.status & 63) / 63.0
    }

    pub fn position(&self) -> Position {
        self.place.position()
    }

    pub fn with_position(self, position: Position) -> Self {
        Self { place: Packed::new(position), ..self }
    }
}

/// Funkenkugel eines Schweißers.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct Spark {
    pub id: u8,
    place: Packed,
}

impl Spark {
    pub fn new(id: u8, position: Position) -> Self {
        Self { id, place: Packed::new(position) }
    }

    pub fn position(&self) -> Position {
        self.place.position()
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum PropKind {
    Barrel,
    Barricade,
    Mine,
}

/// Von Spielern Hingestelltes. Fässer und Barrikaden versperren den Weg, Minen nicht.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct Prop {
    pub tile: Tile,
    pub kind: PropKind,
    /// Rest der Haltbarkeit, 255 ist unbeschädigt.
    pub health: u8,
}

/// Kurzes Ereignis nur für die Darstellung. Es steht in mehreren Zuständen
/// hintereinander, damit es Paketverluste übersteht; `number` sortiert Wiederholungen aus.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct Event {
    pub number: u8,
    pub kind: EventKind,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum EventKind {
    /// Schuss des Spielers in Richtung `aim` (wie [`PlayerState::aim`]); `reach` ist
    /// die Strecke bis zum Treffer in Vierteln einer Kachel.
    Shot {
        by: PlayerId,
        aim: u8,
        reach: u8,
        weapon: Weapon,
    },
    Explosion {
        tile: Tile,
    },
    /// Maschine zerstört.
    Wrecked {
        tile: Tile,
    },
    /// Munition aufgenommen.
    Refill {
        by: PlayerId,
        weapon: Weapon,
    },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum Phase {
    /// Pause vor der Welle [`State::wave`].
    Break { ticks_left: u16 },
    /// So viele Maschinen fehlen noch, lebende und noch nicht erschienene.
    Wave { remaining: u16 },
    /// Alle sind ausgefallen, danach beginnt eine neue Runde.
    Over { ticks_left: u16 },
}

/// Alles, was für alle Mitspieler gleich ist.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct State {
    /// Zählt mit jeder neuen Runde weiter; dann gilt nichts Altes mehr.
    pub round: u16,
    pub layout: Layout,
    /// Ab 1.
    pub wave: u16,
    pub phase: Phase,
    /// Aufsteigend nach Platznummer.
    pub players: Vec<PlayerState>,
    pub enemies: Vec<Enemy>,
    pub sparks: Vec<Spark>,
    pub props: Vec<Prop>,
    /// Munitionskisten.
    pub crates: Vec<Tile>,
    /// Die jüngsten Ereignisse, das neueste zuletzt.
    pub events: Vec<Event>,
}

impl State {
    /// Ob ein Spiel nach den Regeln je so aussehen kann. Ein Zustand aus dem Netz mit
    /// tausenden Einträgen kostete sonst beim Zeichnen beliebig viel.
    pub fn is_plausible(&self) -> bool {
        self.players.iter().all(|player| usize::from(player.id.0) < MAX_PLAYERS)
            && self.players.is_sorted_by(|player, next| player.id < next.id)
            && self.enemies.len() <= MAX_ENEMIES
            && self.sparks.len() <= MAX_SPARKS
            && self.props.len() <= MAX_PROPS
            && self.crates.len() <= MAX_CRATES
            && self.events.len() <= MAX_EVENTS
    }

    pub fn player(&self, id: PlayerId) -> Option<&PlayerState> {
        self.players.iter().find(|player| player.id == id)
    }

    /// Hindernisse für [`crate::step`].
    pub(crate) fn obstacles(&self) -> Obstacles {
        let solid = self.props.iter().filter(|prop| prop.kind != PropKind::Mine);
        Obstacles::new(self.layout, solid.map(|prop| prop.tile))
    }
}

pub type Snapshot = lancenter_realtime::Snapshot<State>;

#[cfg(test)]
mod tests {
    use lancenter_realtime::World as _;

    use super::*;
    use crate::World;

    #[test]
    fn impossible_states_are_recognised() {
        let mut world = World::new(1);
        for _ in 0..MAX_PLAYERS {
            world.spawn().unwrap();
        }
        let state = world.state();
        assert!(state.is_plausible());
        let broken = |change: fn(&mut State)| {
            let mut state = state.clone();
            change(&mut state);
            !state.is_plausible()
        };
        let tile = Tile::containing(Position { x: 0.5, y: 0.5 });
        assert!(broken(|state| state.players.swap(0, 1)));
        assert!(broken(|state| state.players[1].id = state.players[0].id));
        assert!(broken(|state| state.players[7].id = PlayerId(MAX_PLAYERS as u8)));
        let enemy = Enemy::new(0, EnemyKind::Press, 1.0, tile.center());
        let mut crowded = state.clone();
        crowded.enemies = vec![enemy; MAX_ENEMIES];
        assert!(crowded.is_plausible());
        crowded.enemies.push(enemy);
        assert!(!crowded.is_plausible());
        let mut littered = state.clone();
        littered.crates = vec![tile; MAX_CRATES + 1];
        assert!(!littered.is_plausible());
    }

    #[test]
    fn machines_survive_packing() {
        for kind in [EnemyKind::Collector, EnemyKind::Runner, EnemyKind::Welder, EnemyKind::Press] {
            for position in [Position { x: 0.35, y: 19.65 }, Position { x: 31.65, y: 7.3 }] {
                let enemy = Enemy::new(9, kind, 0.01, position);
                assert_eq!(enemy.kind(), kind);
                assert!(enemy.health() > 0.0, "wer steht, hat noch Leben");
                assert!(enemy.position().distance(position) < 0.01);
            }
        }
    }
}
