//! Zeitpuffer für die geglättete Darstellung.

use std::{collections::VecDeque, sync::Arc};

use crate::{Snapshot, TICK_RATE};

/// Spielt Zustände leicht verzögert und dafür flüssig ab.
///
/// Ein Puffer gleicht schwankende Laufzeiten aus, siehe
/// <https://gafferongames.com/post/snapshot_interpolation/>. Er passt sich der
/// Verbindung an: Im LAN bleibt er winzig, bei unruhigen Leitungen wächst er.
#[derive(Debug)]
pub struct Playback<S, const TICKS_PER_SNAPSHOT: u32> {
    snapshots: VecDeque<(u32, Arc<S>)>,
    /// Aktuell dargestellter Zeitpunkt in Simulationsschritten des ausrichtenden Rechners.
    now: f64,
    /// Eigene Uhr in Simulationsschritten.
    clock: f64,
    /// Vorsprung der fremden Uhr, gemessen an den schnellsten Paketen.
    offset: f64,
    /// Wie viele Schritte Pakete zuletzt höchstens zu spät kamen.
    lateness: f64,
}

// Von Hand, denn `derive` verlangte unnötig `S: Default`.
impl<S, const TICKS_PER_SNAPSHOT: u32> Default for Playback<S, TICKS_PER_SNAPSHOT> {
    fn default() -> Self {
        Self { snapshots: VecDeque::new(), now: 0.0, clock: 0.0, offset: 0.0, lateness: 0.0 }
    }
}

/// Die beiden Zustände um den dargestellten Zeitpunkt.
#[derive(Debug)]
pub struct Frame<'a, S> {
    pub from: &'a S,
    pub to: &'a S,
    /// Anteil des Wegs von `from` nach `to`.
    pub t: f32,
    /// Schritte zwischen beiden, mindestens 1.
    pub span: f32,
}

impl<'a, S> Frame<'a, S> {
    /// Zustand, der zum dargestellten Zeitpunkt gilt.
    pub fn shown(&self) -> &'a S {
        if self.t < 1.0 { self.from } else { self.to }
    }
}

impl<S, const TICKS_PER_SNAPSHOT: u32> Playback<S, TICKS_PER_SNAPSHOT> {
    const MAX_SNAPSHOTS: usize = 64;
    /// Ab dieser Abweichung (0,5 s) wird gesprungen statt angeglichen.
    const RESYNC_TICKS: f64 = TICK_RATE as f64 / 2.0;
    /// Puffer zusätzlich zur gemessenen Schwankung: der Abstand zweier Zustände und
    /// etwas Reserve.
    const MARGIN_TICKS: f64 = TICKS_PER_SNAPSHOT as f64 + 0.5;
    const MAX_DELAY_TICKS: f64 = 15.0;
    /// So viel der gemessenen Verspätung bleibt je Zustand erhalten. Nach einer
    /// Störung schrumpft der Puffer damit nach rund 350 Zuständen auf die Hälfte.
    const LATENESS_KEPT: f64 = 0.998;
    /// Folgt langsam, falls die Uhren verschieden schnell gehen oder der Weg sich ändert.
    const OFFSET_DRIFT: f64 = 0.002;

    /// Nimmt einen Zustand auf. `false`, wenn er veraltet ist.
    pub fn push(&mut self, snapshot: &Snapshot<S>) -> bool {
        if self.snapshots.back().is_some_and(|&(newest, _)| snapshot.tick <= newest) {
            return false;
        }
        let offset = f64::from(snapshot.tick) - self.clock;
        let lateness = self.offset - Self::OFFSET_DRIFT - offset;
        if self.snapshots.is_empty() || lateness.abs() > Self::RESYNC_TICKS {
            (self.offset, self.lateness) = (offset, 0.0);
            self.forget_past();
            self.now = self.target();
        } else {
            self.offset = offset.max(self.offset - Self::OFFSET_DRIFT);
            self.lateness = (self.lateness * Self::LATENESS_KEPT).max(lateness);
        }
        if self.snapshots.len() == Self::MAX_SNAPSHOTS {
            self.snapshots.pop_front();
        }
        self.snapshots.push_back((snapshot.tick, snapshot.state.clone()));
        true
    }

    /// Verwirft, was vor dem gerade Gezeigten liegt. Nach einem Sprung der Uhr liefe die
    /// Darstellung sonst kurz rückwärts: Gesprengtes stünde wieder da und flöge erneut
    /// in die Luft.
    fn forget_past(&mut self) {
        while self.snapshots.get(1).is_some_and(|&(tick, _)| f64::from(tick) <= self.now) {
            self.snapshots.pop_front();
        }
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
        let error = self.target() - (self.now + elapsed);
        if error.abs() > Self::RESYNC_TICKS {
            self.forget_past();
            self.now = self.target();
        } else {
            // Minimal schneller oder langsamer abspielen, das bleibt unsichtbar.
            let speed = 1.0 + (error * 0.02).clamp(-0.1, 0.1);
            self.now += elapsed * speed;
        }
        while self.snapshots.len() > 2
            && self.snapshots.get(1).is_some_and(|&(tick, _)| f64::from(tick) <= self.now)
        {
            self.snapshots.pop_front();
        }
    }

    /// Um so viele Schritte liegt das Gezeigte hinter dem neuesten Zustand zurück.
    pub fn lag(&self) -> f32 {
        let newest = self.snapshots.back().map_or(self.now, |&(tick, _)| f64::from(tick));
        (newest - self.now).max(0.0) as f32
    }

    /// `None` vor dem ersten Zustand.
    pub fn frame(&self) -> Option<Frame<'_, S>> {
        let first = self.snapshots.front()?;
        let (from_tick, from) = first;
        let (to_tick, to) = self.snapshots.get(1).unwrap_or(first);
        let span = f64::from(to_tick.saturating_sub(*from_tick)).max(1.0);
        let t = ((self.now - f64::from(*from_tick)) / span).clamp(0.0, 1.0) as f32;
        Some(Frame { from, to, t, span: span as f32 })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Der Zustand der Tests ist der Weg eines Körpers mit gleichmäßigem Tempo.
    const PACE: f32 = 0.02;

    fn snapshot(tick: u32) -> Snapshot<f32> {
        Snapshot { tick, acknowledged_input: 0, state: Arc::new(tick as f32 * PACE) }
    }

    fn place<const N: u32>(playback: &Playback<f32, N>) -> Option<f32> {
        playback.frame().map(|frame| frame.from + (frame.to - frame.from) * frame.t)
    }

    #[test]
    fn outdated_snapshots_are_discarded() {
        let mut playback = Playback::<_, 1>::default();
        assert!(playback.frame().is_none());
        assert!(playback.push(&snapshot(10)));
        assert!(!playback.push(&snapshot(8)));
        assert!(!playback.push(&snapshot(10)));
    }

    #[test]
    fn a_state_is_shown_from_its_own_moment_on() {
        let frame = |t| Frame { from: &"vorher", to: &"danach", t, span: 1.0 };
        assert_eq!([0.0, 0.99, 1.0].map(|t| *frame(t).shown()), ["vorher", "vorher", "danach"]);
    }

    /// Spielt 20 Sekunden ab; `delays` nennt die Laufzeit je Zustand in Schritten.
    /// Liefert die größte Abweichung vom gleichmäßigen Lauf und die Verzögerung.
    fn play<const N: u32>(delays: impl Fn(u32) -> Option<u32>) -> (f32, f64) {
        let mut playback = Playback::<_, N>::default();
        let mut under_way: Vec<(u32, u32)> = Vec::new();
        let (mut last, mut worst) = (None, 0.0f32);
        for now in 0..1200u32 {
            if now.is_multiple_of(N) {
                under_way.extend(delays(now).map(|delay| (now + delay, now)));
            }
            under_way.sort_unstable();
            while under_way.first().is_some_and(|&(arrival, _)| arrival <= now) {
                playback.push(&snapshot(under_way.remove(0).1));
            }
            playback.advance(1.0 / 60.0);
            let shown = place(&playback);
            if let (Some(shown), Some(last)) = (shown, last)
                && now > 600
            {
                let moved: f32 = shown - last;
                worst = worst.max((moved / PACE - 1.0).abs());
            }
            last = shown;
        }
        (worst, playback.delay())
    }

    #[test]
    fn a_steady_connection_is_shown_almost_immediately() {
        let (worst, delay) = play::<1>(|_| Some(1));
        assert!(worst < 0.05 && delay < 2.0, "{worst} {delay}");
        let (worst, delay) = play::<2>(|_| Some(1));
        assert!(worst < 0.05 && delay < 3.0, "{worst} {delay}");
    }

    #[test]
    fn jitter_and_loss_stay_invisible() {
        // Bis zu 4 Schritte (67 ms) Schwankung, dazu geht jeder zehnte Zustand verloren.
        let (worst, delay) = play::<1>(|tick| (tick % 10 != 4).then_some(3 + tick * 7 % 5));
        assert!(worst < 0.3 && delay < 7.0, "{worst} {delay}");
        let (worst, delay) = play::<2>(|tick| (tick % 20 != 4).then_some(3 + tick * 7 % 5));
        assert!(worst < 0.3 && delay < 9.0, "{worst} {delay}");
    }

    #[test]
    fn the_buffer_shrinks_after_a_disturbance() {
        let (_, delay) = play::<1>(|tick| Some(if tick < 120 { 2 + tick % 9 } else { 2 }));
        assert!(delay < 3.5, "{delay}");
    }

    #[test]
    fn the_display_never_runs_backwards_after_a_stall() {
        // Der ausrichtende Rechner stand still: Seine Uhr hat die Pause nicht mitgezählt.
        let mut playback = Playback::<_, 1>::default();
        let mut shown = Vec::new();
        let mut frame = |playback: &mut Playback<f32, 1>| {
            playback.advance(1.0 / 144.0);
            shown.extend(playback.frame().map(|frame| *frame.shown()));
        };
        for tick in 1..=30 {
            playback.push(&snapshot(tick));
            frame(&mut playback);
            frame(&mut playback);
        }
        for _ in 0..144 {
            frame(&mut playback);
        }
        for tick in 31..=60 {
            playback.push(&snapshot(tick));
            frame(&mut playback);
            frame(&mut playback);
        }
        assert!(shown.windows(2).all(|pair| pair[0] <= pair[1]), "{shown:?}");
    }
}
