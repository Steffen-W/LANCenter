//! Zustand der Arena, wie ihn der ausrichtende Rechner verschickt.
//!
//! Alles hier kann von einem manipulierten Rechner stammen. Die Typen und ihre
//! Methoden halten deshalb jeden Wert aus; Kacheln außerhalb des Felds scheitern
//! schon beim Empfang ([`Tile`]).

use std::sync::Arc;

use serde::{Deserialize, Serialize};

use crate::{
    FUSE_TICKS, MAX_BOMBS, MAX_EXTRAS, MAX_PLAYERS, MAX_SPEED_EXTRAS, Obstacles, PLAYER_SPEED,
    Position, SPEED_PER_EXTRA, TICK_SECONDS, Tile, TileKind, TileSet,
};

/// Platznummer eines Spielers innerhalb eines Spiels.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
pub struct PlayerId(pub u8);

#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct PlayerState {
    pub id: PlayerId,
    /// Bei toten Spielern die Stelle, an der sie zuletzt standen.
    pub position: Position,
    /// `false` auch für Nachzügler, die erst in der nächsten Runde mitspielen.
    pub alive: bool,
    /// So viele Bomben darf der Spieler gleichzeitig liegen haben.
    pub bombs: u8,
    /// Reichweite seiner Bomben in Kacheln.
    pub range: u8,
    /// Gesammelte Extras [`ExtraKind::Speed`], siehe [`Self::speed`].
    pub speed_extras: u8,
    /// Gewonnene Runden, solange der Spieler auf diesem Platz sitzt.
    pub score: u16,
}

impl PlayerState {
    /// Geschwindigkeit in Kacheln pro Sekunde, passend für [`crate::step`].
    pub fn speed(&self) -> f32 {
        PLAYER_SPEED + SPEED_PER_EXTRA * f32::from(self.speed_extras.min(MAX_SPEED_EXTRAS))
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct Bomb {
    pub tile: Tile,
    /// Schritte bis zur Explosion.
    pub fuse: u8,
    /// Reichweite in Kacheln, siehe [`crate::blast`].
    pub range: u8,
    pub owner: PlayerId,
}

impl Bomb {
    /// Rest der Zündzeit: 1 frisch gelegt, 0 im Moment der Explosion.
    pub fn fuse_fraction(&self) -> f32 {
        f32::from(self.fuse.min(FUSE_TICKS)) / f32::from(FUSE_TICKS)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum ExtraKind {
    /// Eine Bombe mehr gleichzeitig.
    Bomb,
    /// Eine Kachel mehr Reichweite.
    Range,
    /// Schneller laufen.
    Speed,
}

/// Extra, das offen auf dem Boden liegt.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct Extra {
    pub tile: Tile,
    pub kind: ExtraKind,
}

/// Abschnitt des Spiels.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum Phase {
    /// Ein Spieler allein: Runden und Punkte gibt es nicht, wer stirbt, steht kurz
    /// darauf wieder am Start.
    Free,
    /// Die Runde läuft noch höchstens so viele Schritte.
    Playing { ticks_left: u16 },
    /// Die Runde ist entschieden, nach so vielen Schritten beginnt die nächste.
    /// Ohne Sieger endete sie unentschieden.
    Over { winner: Option<PlayerId>, ticks_left: u16 },
}

impl Phase {
    /// Sekunden bis zum Zeitlimit oder bis zur nächsten Runde.
    pub fn seconds_left(self) -> Option<f32> {
        match self {
            Self::Free => None,
            Self::Playing { ticks_left } | Self::Over { ticks_left, .. } => {
                Some(f32::from(ticks_left) * TICK_SECONDS)
            }
        }
    }
}

/// Alles, was für alle Mitspieler gleich ist.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct State {
    /// Zählt mit jedem neuen Feld weiter. Ändert sich der Wert, stehen alle wieder
    /// am Start und nichts vom alten Feld gilt mehr.
    pub round: u16,
    pub phase: Phase,
    /// Aufsteigend nach Platznummer.
    pub players: Vec<PlayerState>,
    pub blocks: TileSet,
    pub flames: TileSet,
    pub bombs: Vec<Bomb>,
    pub extras: Vec<Extra>,
}

impl State {
    /// Ob ein Spiel nach den Regeln je so aussehen kann. Ein Zustand aus dem Netz mit
    /// hunderten Bomben oder doppelten Spielern kostete sonst beim Zeichnen beliebig viel.
    pub fn is_plausible(&self) -> bool {
        let ids = || self.players.iter().map(|player| player.id.0);
        ids().all(|id| usize::from(id) < MAX_PLAYERS)
            && ids().zip(ids().skip(1)).all(|(id, next)| id < next)
            && self.bombs.len() <= MAX_PLAYERS * usize::from(MAX_BOMBS)
            && self.extras.len() <= MAX_EXTRAS
    }

    pub fn player(&self, id: PlayerId) -> Option<&PlayerState> {
        self.players.iter().find(|player| player.id == id)
    }

    pub fn tile(&self, tile: Tile) -> TileKind {
        if tile.is_pillar() {
            TileKind::Pillar
        } else if self.blocks.contains(tile) {
            TileKind::Block
        } else {
            TileKind::Floor
        }
    }

    /// Alle Kacheln des Felds, zeilenweise von oben links.
    pub fn tiles(&self) -> impl Iterator<Item = (Tile, TileKind)> + '_ {
        Tile::all().map(|tile| (tile, self.tile(tile)))
    }

    /// Hindernisse für [`crate::step`].
    pub fn obstacles(&self) -> Obstacles {
        Obstacles { blocks: self.blocks, bombs: self.bombs.iter().map(|bomb| bomb.tile).collect() }
    }
}

/// Zustand der Welt, wie ihn der ausrichtende Rechner regelmäßig verschickt.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Snapshot {
    pub tick: u32,
    /// Letzte ausgeführte Eingabe des Empfängers.
    pub acknowledged_input: u32,
    /// Für alle Empfänger derselbe.
    pub state: Arc<State>,
}
