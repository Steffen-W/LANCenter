//! Geglättete Darstellung der anderen Mitspieler.

use std::collections::{BTreeMap, VecDeque};

use crate::{PlayerId, PlayerState, Position, Snapshot, TICK_RATE};

/// Zeigt die anderen Spieler leicht verzögert und dafür flüssig an.
///
/// Ein Puffer gleicht schwankende Laufzeiten aus, siehe
/// <https://gafferongames.com/post/snapshot_interpolation/>. Er passt sich der
/// Verbindung an: Im LAN bleibt er winzig, bei unruhigen Leitungen wächst er.
#[derive(Debug, Default)]
pub struct Interpolator {
    snapshots: VecDeque<(u32, BTreeMap<PlayerId, Position>)>,
    /// Aktuell dargestellter Zeitpunkt in Simulationsschritten des ausrichtenden Rechners.
    playback: f64,
    /// Eigene Uhr in Simulationsschritten.
    clock: f64,
    /// Vorsprung der fremden Uhr, gemessen an den schnellsten Paketen.
    offset: f64,
    /// Wie viele Schritte Pakete zuletzt höchstens zu spät kamen.
    lateness: f64,
}

impl Interpolator {
    const MAX_SNAPSHOTS: usize = 64;
    /// Ab dieser Abweichung (0,5 s) wird gesprungen statt angeglichen.
    const RESYNC_TICKS: f64 = TICK_RATE as f64 / 2.0;
    /// Puffer zusätzlich zur gemessenen Schwankung.
    const MARGIN_TICKS: f64 = 1.5;
    const MAX_DELAY_TICKS: f64 = 15.0;
    /// So viel der gemessenen Verspätung bleibt je Zustand erhalten. Nach einer
    /// Störung schrumpft der Puffer damit in etwa sechs Sekunden auf die Hälfte.
    const LATENESS_KEPT: f64 = 0.998;
    /// Folgt langsam, falls die Uhren verschieden schnell gehen oder der Weg sich ändert.
    const OFFSET_DRIFT: f64 = 0.002;

    /// Nimmt einen Zustand auf. `false`, wenn er veraltet ist.
    pub fn push(&mut self, snapshot: &Snapshot) -> bool {
        if self.snapshots.back().is_some_and(|&(newest, _)| snapshot.tick <= newest) {
            return false;
        }
        let offset = f64::from(snapshot.tick) - self.clock;
        let lateness = self.offset - Self::OFFSET_DRIFT - offset;
        if self.snapshots.is_empty() || lateness.abs() > Self::RESYNC_TICKS {
            (self.offset, self.lateness) = (offset, 0.0);
            self.playback = self.target();
        } else {
            self.offset = offset.max(self.offset - Self::OFFSET_DRIFT);
            self.lateness = (self.lateness * Self::LATENESS_KEPT).max(lateness);
        }
        let players = snapshot
            .players
            .iter()
            .map(|&PlayerState { id, position }| (id, position.clamped()))
            .collect();
        if self.snapshots.len() == Self::MAX_SNAPSHOTS {
            self.snapshots.pop_front();
        }
        self.snapshots.push_back((snapshot.tick, players));
        true
    }

    /// Aktuelle Verzögerung in Simulationsschritten.
    fn delay(&self) -> f64 {
        (self.lateness + Self::MARGIN_TICKS).min(Self::MAX_DELAY_TICKS)
    }

    /// Zeitpunkt, der jetzt dargestellt werden soll.
    fn target(&self) -> f64 {
        self.clock + self.offset - self.delay()
    }

    /// Lässt die Darstellung um die vergangene Zeit weiterlaufen.
    pub fn advance(&mut self, seconds: f32) {
        let elapsed = f64::from(seconds) * f64::from(TICK_RATE);
        self.clock += elapsed;
        if self.snapshots.is_empty() {
            return;
        }
        let error = self.target() - (self.playback + elapsed);
        if error.abs() > Self::RESYNC_TICKS {
            self.playback = self.target();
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
        let position = Position { x: 20.0 + tick as f32, y: 100.0 };
        Snapshot {
            tick,
            acknowledged_input: 0,
            players: vec![PlayerState { id: PlayerId(1), position }].into(),
        }
    }

    #[test]
    fn outdated_snapshots_are_discarded() {
        let mut interpolator = Interpolator::default();
        assert!(interpolator.push(&snapshot(10)));
        assert!(!interpolator.push(&snapshot(8)));
        assert!(!interpolator.push(&snapshot(10)));
    }

    /// Spielt 20 Sekunden ab; `delays` nennt die Laufzeit je Zustand in Schritten.
    /// Liefert die größte Abweichung vom gleichmäßigen Lauf und die Verzögerung.
    fn play(delays: impl Fn(u32) -> Option<u32>) -> (f32, f64) {
        let mut interpolator = Interpolator::default();
        let mut under_way: Vec<(u32, u32)> = Vec::new();
        let (mut last, mut worst) = (None, 0.0f32);
        for now in 0..1200u32 {
            under_way.extend(delays(now).map(|delay| (now + delay, now)));
            under_way.sort_unstable();
            while under_way.first().is_some_and(|&(arrival, _)| arrival <= now) {
                interpolator.push(&snapshot(under_way.remove(0).1));
            }
            interpolator.advance(1.0 / 60.0);
            let x = interpolator.players().first().map(|player| player.position.x);
            if let (Some(x), Some(last)) = (x, last)
                && now > 600
            {
                let moved: f32 = x - last;
                worst = worst.max((moved - 1.0).abs());
            }
            last = x;
        }
        (worst, interpolator.delay())
    }

    #[test]
    fn a_steady_connection_is_shown_almost_immediately() {
        let (worst, delay) = play(|_| Some(1));
        assert!(worst < 0.05 && delay < 2.0, "{worst} {delay}");
    }

    #[test]
    fn jitter_and_loss_stay_invisible() {
        // Bis zu 4 Schritte (67 ms) Schwankung, dazu geht jeder zehnte Zustand verloren.
        let (worst, delay) = play(|tick| (tick % 10 != 4).then_some(3 + tick * 7 % 5));
        assert!(worst < 0.3 && delay < 7.0, "{worst} {delay}");
    }

    #[test]
    fn the_buffer_shrinks_after_a_disturbance() {
        let (_, delay) = play(|tick| Some(if tick < 120 { 2 + tick % 9 } else { 2 }));
        assert!(delay < 3.5, "{delay}");
    }
}
