use std::collections::{BTreeMap, VecDeque};

use crate::{PlayerId, PlayerState, Position, Snapshot, TICK_RATE, TICKS_PER_SNAPSHOT};

/// Zeigt die anderen Spieler leicht verzögert und dafür flüssig an.
///
/// Der Puffer von drei Zuständen gleicht einzelne Paketverluste und Jitter aus,
/// siehe <https://gafferongames.com/post/snapshot_interpolation/>.
#[derive(Debug, Default)]
pub struct Interpolator {
    snapshots: VecDeque<(u32, BTreeMap<PlayerId, Position>)>,
    /// Aktuell dargestellter Zeitpunkt in Simulationsschritten des ausrichtenden Rechners.
    playback: f64,
}

impl Interpolator {
    const DELAY_TICKS: f64 = (3 * TICKS_PER_SNAPSHOT) as f64;
    const MAX_SNAPSHOTS: usize = 32;
    /// Ab dieser Abweichung (0,5 s) wird gesprungen statt angeglichen.
    const RESYNC_TICKS: f64 = TICK_RATE as f64 / 2.0;

    /// Nimmt einen Zustand auf. `false`, wenn er veraltet ist.
    pub fn push(&mut self, snapshot: &Snapshot) -> bool {
        if self.snapshots.back().is_some_and(|&(newest, _)| snapshot.tick <= newest) {
            return false;
        }
        let players = snapshot
            .players
            .iter()
            .map(|&PlayerState { id, position }| (id, position.clamped()))
            .collect();
        if self.snapshots.is_empty() {
            self.playback = f64::from(snapshot.tick) - Self::DELAY_TICKS;
        }
        if self.snapshots.len() == Self::MAX_SNAPSHOTS {
            self.snapshots.pop_front();
        }
        self.snapshots.push_back((snapshot.tick, players));
        true
    }

    /// Lässt die Darstellung um die vergangene Zeit weiterlaufen.
    pub fn advance(&mut self, seconds: f32) {
        let Some(&(newest, _)) = self.snapshots.back() else {
            return;
        };
        let elapsed = f64::from(seconds) * f64::from(TICK_RATE);
        let target = f64::from(newest) - Self::DELAY_TICKS;
        let error = target - (self.playback + elapsed);
        if error.abs() > Self::RESYNC_TICKS {
            self.playback = target;
        } else {
            // Minimal schneller oder langsamer abspielen, das bleibt unsichtbar.
            let speed = 1.0 + (error * 0.02).clamp(-0.1, 0.1);
            self.playback += elapsed * speed;
        }
        while self.snapshots.len() > 2
            && self.snapshots.get(1).is_some_and(|&(tick, _)| f64::from(tick) <= self.playback)
        {
            self.snapshots.pop_front();
        }
    }

    /// Positionen zum dargestellten Zeitpunkt.
    pub fn players(&self) -> Vec<PlayerState> {
        let Some(first) = self.snapshots.front() else {
            return Vec::new();
        };
        let (from_tick, from) = first;
        let (to_tick, to) = self.snapshots.get(1).unwrap_or(first);
        let span = f64::from(to_tick.saturating_sub(*from_tick)).max(1.0);
        let t = ((self.playback - f64::from(*from_tick)) / span).clamp(0.0, 1.0) as f32;
        to.iter()
            .map(|(&id, &target)| {
                let position = from.get(&id).map_or(target, |start| start.lerp(target, t));
                PlayerState { id, position }
            })
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn snapshot(tick: u32) -> Snapshot {
        let position = Position { x: 100.0 + tick as f32, y: 100.0 };
        Snapshot {
            tick,
            acknowledged_input: 0,
            players: vec![PlayerState { id: PlayerId(1), position }],
        }
    }

    #[test]
    fn outdated_snapshots_are_discarded() {
        let mut interpolator = Interpolator::default();
        assert!(interpolator.push(&snapshot(10)));
        assert!(!interpolator.push(&snapshot(8)));
        assert!(!interpolator.push(&snapshot(10)));
    }

    #[test]
    fn movement_stays_smooth_with_packet_loss() {
        let mut interpolator = Interpolator::default();
        let mut last = None;
        for tick in 0..600u32 {
            // Zustände alle zwei Schritte, davon geht jeder fünfte verloren.
            if tick % 2 == 0 && tick % 10 != 4 {
                interpolator.push(&snapshot(tick));
            }
            interpolator.advance(1.0 / 60.0);
            let x = interpolator.players()[0].position.x;
            if tick > 60 {
                let moved: f32 = x - last.unwrap();
                assert!((0.5..1.5).contains(&moved), "Sprung von {moved} bei Schritt {tick}");
            }
            last = Some(x);
        }
    }
}
