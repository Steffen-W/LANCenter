//! Geglättete Darstellung der Welt.

use std::{collections::VecDeque, sync::Arc};

use crate::{PlayerState, Snapshot, State, TICK_RATE};

/// Zeigt die Welt leicht verzögert und dafür flüssig an.
///
/// [`Self::state`] liefert Feld, Bomben, Flammen, Extras und den Stand der Runde,
/// [`Self::players`] die Figuren dazu mit geglätteter Position. Die eigene Figur
/// zeichnet man stattdessen an der Stelle aus [`crate::Predictor::position`], solange
/// es dort eine gibt.
///
/// Ein Puffer gleicht schwankende Laufzeiten aus, siehe
/// <https://gafferongames.com/post/snapshot_interpolation/>. Er passt sich der
/// Verbindung an: Im LAN bleibt er winzig, bei unruhigen Leitungen wächst er.
#[derive(Debug, Default)]
pub struct Interpolator {
    snapshots: VecDeque<(u32, Arc<State>)>,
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

    /// Nimmt einen Zustand auf. `false`, wenn er veraltet oder unmöglich ist.
    pub fn push(&mut self, snapshot: &Snapshot) -> bool {
        if self.snapshots.back().is_some_and(|&(newest, _)| snapshot.tick <= newest)
            || !snapshot.state.is_plausible()
        {
            return false;
        }
        let offset = f64::from(snapshot.tick) - self.clock;
        let lateness = self.offset - Self::OFFSET_DRIFT - offset;
        if self.snapshots.is_empty() || lateness.abs() > Self::RESYNC_TICKS {
            (self.offset, self.lateness) = (offset, 0.0);
            self.forget_past();
            self.playback = self.target();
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
        while self.snapshots.get(1).is_some_and(|&(tick, _)| f64::from(tick) <= self.playback) {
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
        let error = self.target() - (self.playback + elapsed);
        if error.abs() > Self::RESYNC_TICKS {
            self.forget_past();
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

    /// Die beiden Zustände um den dargestellten Zeitpunkt und der Anteil des Wegs
    /// vom ersten zum zweiten.
    fn frame(&self) -> Option<(&State, &State, f32)> {
        let first = self.snapshots.front()?;
        let (from_tick, from) = first;
        let (to_tick, to) = self.snapshots.get(1).unwrap_or(first);
        let span = f64::from(to_tick.saturating_sub(*from_tick)).max(1.0);
        let t = ((self.playback - f64::from(*from_tick)) / span).clamp(0.0, 1.0) as f32;
        Some((from, to, t))
    }

    /// Zustand zum dargestellten Zeitpunkt; `None` vor dem ersten Zustand.
    ///
    /// Die Positionen darin sind die ungeglätteten des ausrichtenden Rechners, zum
    /// Zeichnen der Figuren dient [`Self::players`].
    pub fn state(&self) -> Option<&State> {
        let (from, to, t) = self.frame()?;
        Some(if t < 1.0 { from } else { to })
    }

    /// Alle Figuren zum dargestellten Zeitpunkt, aufsteigend nach Platznummer.
    /// Die Positionen sind geglättet, alles andere stammt aus [`Self::state`].
    pub fn players(&self) -> Vec<PlayerState> {
        let Some((from, to, t)) = self.frame() else {
            return Vec::new();
        };
        let shown = if t < 1.0 { from } else { to };
        shown
            .players
            .iter()
            .map(|player| {
                // Nur wer in derselben Runde lebt, ist gelaufen. Alles andere ist ein
                // Sprung an den Start, und der soll nicht quer übers Feld gleiten.
                let target = to
                    .player(player.id)
                    .filter(|target| from.round == to.round && player.alive && target.alive);
                let position = target
                    .map_or(player.position, |target| player.position.lerp(target.position, t));
                PlayerState { position: position.clamped(), ..*player }
            })
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Bomb, Phase, PlayerId, Position, Tile, TileSet};

    /// So weit läuft die Figur der Tests je Schritt.
    const PACE: f32 = 0.01;

    fn player(x: f32, alive: bool) -> PlayerState {
        let position = Position { x, y: 2.5 };
        PlayerState {
            id: PlayerId(1),
            position,
            alive,
            bombs: 1,
            range: 2,
            speed_extras: 0,
            score: 0,
        }
    }

    fn state(round: u16, player: PlayerState) -> State {
        State {
            round,
            phase: Phase::Free,
            players: vec![player],
            blocks: TileSet::EMPTY,
            flames: TileSet::EMPTY,
            bombs: Vec::new(),
            extras: Vec::new(),
        }
    }

    fn snapshot(tick: u32) -> Snapshot {
        let state = state(1, player(1.0 + tick as f32 * PACE, true));
        Snapshot { tick, acknowledged_input: 0, state: Arc::new(state) }
    }

    /// Zwei Zustände im Abstand von zehn Schritten, dargestellt auf halbem Weg.
    fn halfway(from: State, to: State) -> Interpolator {
        let mut interpolator = Interpolator::default();
        for (tick, state) in [(10, from), (20, to)] {
            let state = Arc::new(state);
            assert!(interpolator.push(&Snapshot { tick, acknowledged_input: 0, state }));
        }
        interpolator.playback = 15.0;
        interpolator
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
                worst = worst.max((moved / PACE - 1.0).abs());
            }
            last = x;
        }
        (worst, interpolator.delay())
    }

    #[test]
    fn impossible_states_are_refused() {
        let mut crowded = state(1, player(1.0, true));
        crowded.players.push(player(2.0, true));
        let mut mined = state(1, player(1.0, true));
        let bomb = Bomb { tile: Tile::new(0, 0).unwrap(), fuse: 9, range: 2, owner: PlayerId(1) };
        mined.bombs = vec![bomb; 500];
        for state in [crowded, mined] {
            let snapshot = Snapshot { tick: 1, acknowledged_input: 0, state: Arc::new(state) };
            assert!(!Interpolator::default().push(&snapshot));
        }
    }

    #[test]
    fn the_display_never_runs_backwards_after_a_stall() {
        // Der ausrichtende Rechner stand still: Seine Uhr hat die Pause nicht mitgezählt.
        let mut interpolator = Interpolator::default();
        let mut shown = Vec::new();
        let mut frame = |interpolator: &mut Interpolator| {
            interpolator.advance(1.0 / 144.0);
            shown.extend(interpolator.state().map(|state| state.players[0].position.x));
        };
        for tick in 1..=30 {
            interpolator.push(&snapshot(tick));
            frame(&mut interpolator);
            frame(&mut interpolator);
        }
        for _ in 0..144 {
            frame(&mut interpolator);
        }
        for tick in 31..=60 {
            interpolator.push(&snapshot(tick));
            frame(&mut interpolator);
            frame(&mut interpolator);
        }
        assert!(shown.windows(2).all(|pair| pair[0] <= pair[1]), "{shown:?}");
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

    #[test]
    fn the_world_is_shown_as_it_was_at_that_moment() {
        assert_eq!(Interpolator::default().state(), None);
        assert_eq!(Interpolator::default().players(), []);

        let tile = Tile::new(4, 2).unwrap();
        let later = State {
            flames: [tile].into_iter().collect(),
            bombs: vec![Bomb { tile, fuse: 9, range: 2, owner: PlayerId(1) }],
            ..state(1, player(3.0, true))
        };
        let mut interpolator = halfway(state(1, player(2.0, true)), later.clone());
        // Die Figur ist auf halbem Weg, die Bombe liegt noch nicht.
        assert_eq!(interpolator.players(), [player(2.5, true)]);
        assert_eq!(interpolator.state().unwrap().bombs, []);
        interpolator.playback = 20.0;
        assert_eq!(interpolator.state(), Some(&later));
        assert_eq!(interpolator.players(), later.players);
    }

    #[test]
    fn a_return_to_the_start_is_a_jump() {
        let shown = |from, to| halfway(from, to).players();
        let (here, there) = (player(2.0, true), player(12.0, true));
        let dead = player(2.0, false);
        assert_eq!(shown(state(1, here), state(2, there)), [here], "neue Runde");
        assert_eq!(shown(state(1, dead), state(1, there)), [dead], "zurück am Start");
        assert_eq!(shown(state(1, here), state(1, dead)), [here], "gerade gestorben");
        let mut gone = state(1, here);
        gone.players.clear();
        assert_eq!(shown(state(1, here), gone.clone()), [here], "gegangen");
        assert!(shown(gone, state(1, here)).is_empty(), "noch nicht da");
        let nowhere = player(f32::NAN, true);
        assert_eq!(
            shown(state(1, nowhere), state(1, nowhere))[0].position,
            Position { x: 0.5, y: 2.5 }
        );
    }
}
