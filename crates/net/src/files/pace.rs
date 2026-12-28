//! Rücksicht auf laufende Spiele.
//!
//! Wie schnell die Leitung ist, weiß niemand. Ist sie voll, stauen sich aber die Pakete, und der
//! Ping des Spiels steigt. Daran tastet sich die Übertragung heran: Sie wird allmählich schneller
//! und halbiert ihr Tempo, sobald das Spiel sie spürt.

use std::{
    sync::{Mutex, MutexGuard, PoisonError},
    time::Duration,
};

use tokio::time::Instant;

/// Bytes pro Sekunde für alle Downloads und Weitergaben zusammen, solange gespielt wird.
const FIRST_RATE: f64 = 50_000.0;
const MIN_RATE: f64 = 10_000.0;
const MAX_RATE: f64 = 2_000_000.0;
/// So oft wird das Tempo angepasst, nach einer Halbierung erst später: Der Stau muss sich
/// auflösen, und der Ping ist ein Mittelwert, der nachhinkt.
const STEP: Duration = Duration::from_millis(500);
const RECOVERY: Duration = Duration::from_millis(1500);
const GROWTH: f64 = 1.15;
/// Um so viel darf der Ping steigen, bevor die Übertragung zurücksteckt.
const TOLERANCE: Duration = Duration::from_millis(40);

#[derive(Default)]
pub(crate) struct Pace(Mutex<Option<Limit>>);

struct Limit {
    rate: f64,
    /// Ab wann das nächste Stück an der Reihe ist.
    next: Instant,
    /// Wann das Tempo das nächste Mal angepasst wird.
    adjust: Instant,
}

impl Pace {
    fn limit(&self) -> MutexGuard<'_, Option<Limit>> {
        self.0.lock().unwrap_or_else(PoisonError::into_inner)
    }

    pub(crate) fn is_limited(&self) -> bool {
        self.limit().is_some()
    }

    /// Ob das Tempo schon so niedrig ist, wie es geht.
    pub(crate) fn is_lowest(&self) -> bool {
        self.limit().as_ref().is_some_and(|limit| limit.rate <= MIN_RATE)
    }

    /// Folgt dem Spiel. `delay` ist, um wie viel dessen Ping gerade erhöht ist, oder `None`, wenn
    /// niemand spielt. `true`, wenn die Rücksicht damit beginnt oder endet.
    pub(crate) fn follow(&self, delay: Option<Duration>) -> bool {
        let mut limit = self.limit();
        let Some(delay) = delay else { return limit.take().is_some() };
        let now = Instant::now();
        let Some(limit) = &mut *limit else {
            *limit = Some(Limit { rate: FIRST_RATE, next: now, adjust: now + STEP });
            return true;
        };
        if now >= limit.adjust {
            let (factor, pause) = if delay > TOLERANCE { (0.5, RECOVERY) } else { (GROWTH, STEP) };
            limit.rate = (limit.rate * factor).clamp(MIN_RATE, MAX_RATE);
            limit.adjust = now + pause;
        }
        false
    }

    /// Wartet, bis so viele Bytes übertragen werden dürfen.
    pub(crate) async fn wait(&self, bytes: usize) {
        let turn = {
            let mut limit = self.limit();
            let Some(limit) = &mut *limit else { return };
            let turn = limit.next.max(Instant::now());
            limit.next = turn + Duration::from_secs_f64(bytes as f64 / limit.rate);
            turn
        };
        tokio::time::sleep_until(turn).await;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test(start_paused = true)]
    async fn transfers_share_the_rate_only_while_someone_plays() {
        let pace = Pace::default();
        let started = Instant::now();
        pace.wait(usize::MAX).await;
        assert!(started.elapsed().is_zero());

        assert!(pace.follow(Some(Duration::ZERO)));
        let transfer = async || {
            for _ in 0..3 {
                pace.wait(10_000).await;
            }
        };
        tokio::join!(transfer(), transfer());
        // Sechs Stücke zu je 200 ms; auf das letzte wartet niemand mehr.
        let elapsed = started.elapsed().as_millis();
        assert!((1000..1010).contains(&elapsed), "{elapsed}");
        assert!(pace.follow(None) && !pace.follow(None));
    }

    /// Eine Leitung, in der sich staut, was sie nicht schafft.
    #[tokio::test(start_paused = true)]
    async fn the_game_stays_playable_on_any_line() {
        for line in [30_000.0, 120_000.0, 1_000_000.0, 100_000_000.0] {
            const TICK: Duration = Duration::from_millis(250);
            let pace = Pace::default();
            let (mut queued, mut sent, mut late) = (0.0f64, 0.0, 0);
            pace.follow(Some(Duration::ZERO));
            for _ in 0..240 {
                tokio::time::advance(TICK).await;
                let rate = pace.limit().as_ref().unwrap().rate;
                sent += rate / 4.0;
                queued = (queued + (rate - line) / 4.0).max(0.0);
                let delay = Duration::from_secs_f64(queued / line);
                late += u32::from(delay > Duration::from_millis(300));
                pace.follow(Some(delay));
            }
            // Die Leitung wird trotzdem gut genutzt, und nur anfangs dauert es einmal länger.
            assert!(sent / 60.0 > 0.4 * line.min(MAX_RATE), "{line}: {sent}");
            assert!(late < 20, "{line}: {late}");
        }
    }
}
