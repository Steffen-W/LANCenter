//! Spielwelt der Arena und ihre Bewegungsregeln.

use std::{collections::BTreeMap, sync::Arc};

use serde::{Deserialize, Serialize};

use crate::{
    Input, MAX_PLAYERS, PLAYER_SIZE, PLAYER_SPEED, TICK_SECONDS, WORLD_HEIGHT, WORLD_WIDTH,
};

/// Platznummer eines Spielers innerhalb einer Runde.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
pub struct PlayerId(pub u8);

/// Mittelpunkt einer Spielfigur.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct Position {
    pub x: f32,
    pub y: f32,
}

impl Position {
    /// Verschiebt den Punkt in die Spielwelt. NaN wird zur Weltmitte, damit
    /// auch ungültige Werte aus dem Netz keinen Schaden anrichten.
    pub fn clamped(self) -> Self {
        let clamp = |value: f32, size: f32| {
            let half = PLAYER_SIZE / 2.0;
            if value.is_nan() { size / 2.0 } else { value.clamp(half, size - half) }
        };
        Self { x: clamp(self.x, WORLD_WIDTH), y: clamp(self.y, WORLD_HEIGHT) }
    }

    pub fn lerp(self, other: Self, t: f32) -> Self {
        Self { x: self.x + (other.x - self.x) * t, y: self.y + (other.y - self.y) * t }
    }
}

/// Bewegt eine Figur um einen Simulationsschritt.
pub fn step(position: Position, input: Input) -> Position {
    let (dx, dy) = input.direction();
    let distance = PLAYER_SPEED * TICK_SECONDS;
    Position { x: position.x + dx * distance, y: position.y + dy * distance }.clamped()
}

#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct PlayerState {
    pub id: PlayerId,
    pub position: Position,
}

/// Zustand der Welt, wie ihn der ausrichtende Rechner regelmäßig verschickt.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Snapshot {
    pub tick: u32,
    /// Letzte ausgeführte Eingabe des Empfängers.
    pub acknowledged_input: u32,
    pub players: Arc<[PlayerState]>,
}

/// Verbindlicher Spielzustand beim ausrichtenden Rechner.
#[derive(Debug, Default)]
pub struct World {
    players: BTreeMap<PlayerId, Position>,
}

impl World {
    /// Setzt einen neuen Spieler auf den ersten freien Platz.
    /// `None`, wenn die Runde voll ist.
    pub fn spawn(&mut self) -> Option<PlayerId> {
        let id = (0..MAX_PLAYERS as u8).map(PlayerId).find(|id| !self.players.contains_key(id))?;
        self.players.insert(id, Self::spawn_position(id));
        Some(id)
    }

    pub fn remove(&mut self, id: PlayerId) {
        self.players.remove(&id);
    }

    pub fn apply(&mut self, id: PlayerId, input: Input) {
        if let Some(position) = self.players.get_mut(&id) {
            *position = step(*position, input);
        }
    }

    pub fn players(&self) -> impl Iterator<Item = PlayerState> {
        self.players.iter().map(|(&id, &position)| PlayerState { id, position })
    }

    /// Verteilt die Startplätze gleichmäßig in zwei Reihen.
    fn spawn_position(id: PlayerId) -> Position {
        let per_row = MAX_PLAYERS.div_ceil(2);
        let (row, column) = (usize::from(id.0) / per_row, usize::from(id.0) % per_row);
        Position {
            x: WORLD_WIDTH * (column + 1) as f32 / (per_row + 1) as f32,
            y: WORLD_HEIGHT * (row + 1) as f32 / 3.0,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn world_is_limited_and_reuses_free_slots() {
        let mut world = World::default();
        let ids: Vec<_> = (0..MAX_PLAYERS).map(|_| world.spawn().unwrap()).collect();
        assert_eq!(world.spawn(), None);
        world.remove(ids[2]);
        assert_eq!(world.spawn(), Some(ids[2]));
    }

    #[test]
    fn players_stay_inside_the_world() {
        let mut position = Position { x: 100.0, y: 100.0 };
        for _ in 0..1000 {
            position = step(position, Input::new(true, false, true, false));
        }
        assert_eq!(position, Position { x: PLAYER_SIZE / 2.0, y: PLAYER_SIZE / 2.0 });
    }

    #[test]
    fn invalid_coordinates_are_repaired() {
        let position = Position { x: f32::NAN, y: f32::INFINITY }.clamped();
        assert_eq!(
            position,
            Position { x: WORLD_WIDTH / 2.0, y: WORLD_HEIGHT - PLAYER_SIZE / 2.0 }
        );
    }
}
