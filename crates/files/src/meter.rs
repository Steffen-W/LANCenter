//! Tempo eines Downloads: Verlauf, Gleichmäßigkeit und voraussichtliche Restzeit.

use std::{collections::VecDeque, time::Duration};

/// So viele Sekunden reicht der Verlauf zurück.
pub const HISTORY: usize = 120;

/// So träge folgen das angezeigte Tempo und die Restzeit neuen Messwerten, in Sekunden.
const SPEED_INERTIA: f64 = 4.0;
const FORECAST_INERTIA: f64 = 20.0;
/// Vorher wäre eine Prognose geraten.
const MIN_SAMPLES: usize = 4;
/// Nach dieser Zeit in Sekunden zählt eine Unterbrechung nicht mehr für die Einstufung.
const RECENT: usize = 30;
/// Ab dieser Streuung im Verhältnis zum Mittel gilt das Tempo als schwankend.
const UNSTEADY: f64 = 0.35;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Steadiness {
    Steady,
    Unsteady,
    /// Die Verbindung war gerade noch weg oder ist es noch.
    Interrupted,
}

/// Momentaufnahme zum Anzeigen.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Speed {
    /// Bytes pro Sekunde auf der Leitung, geglättet.
    pub current: u64,
    pub peak: u64,
    /// Ein Wert je Sekunde, der neueste zuletzt; `None` ohne Verbindung.
    pub history: Vec<Option<u64>>,
    /// `None`, solange noch zu wenig bekannt ist.
    pub remaining: Option<Duration>,
    pub steadiness: Option<Steadiness>,
    pub interruptions: u32,
}

/// Mittelwert, in dem ältere Werte allmählich an Gewicht verlieren.
#[derive(Debug, Clone, Copy, Default)]
struct Average {
    sum: f64,
    weight: f64,
}

impl Average {
    fn add(&mut self, value: f64, inertia: f64) {
        let keep = (-1.0 / inertia).exp();
        self.sum = self.sum * keep + value;
        self.weight = self.weight * keep + 1.0;
    }

    fn value(self) -> f64 {
        if self.weight > 0.0 { self.sum / self.weight } else { 0.0 }
    }
}

/// Bekommt jede Sekunde einen Messwert.
#[derive(Debug, Clone, Default)]
pub struct Meter {
    history: VecDeque<Option<u64>>,
    speed: Average,
    /// Fortschritt am Inhalt. Er ist schneller als die Leitung, wenn sich etwas packen lässt.
    progress: Average,
    peak: u64,
    connected: u32,
    seconds: u32,
    interruptions: u32,
}

impl Meter {
    /// `received` sind die Bytes der letzten Sekunde auf der Leitung und `content` die, um die
    /// der Download vorankam. `None` heißt, dass es keine Verbindung gab.
    pub fn record(&mut self, sample: Option<(u64, u64)>) {
        // Der erste Verbindungsaufbau ist keine Unterbrechung.
        if self.connected == 0 && sample.is_none() {
            return;
        }
        if sample.is_none() && self.history.back().is_some_and(Option::is_some) {
            self.interruptions += 1;
        }
        self.seconds = self.seconds.saturating_add(1);
        if let Some((received, content)) = sample {
            self.connected = self.connected.saturating_add(1);
            // Nach einem Funkloch zählt das alte Tempo nicht mehr.
            if self.history.back() == Some(&None) {
                self.speed = Average::default();
            }
            self.speed.add(received as f64, SPEED_INERTIA);
            self.progress.add(content as f64, FORECAST_INERTIA);
            self.peak = self.peak.max(received);
        }
        if self.history.len() == HISTORY {
            self.history.pop_front();
        }
        self.history.push_back(sample.map(|(received, _)| received));
    }

    /// `left` ist, was vom Inhalt noch fehlt.
    pub fn speed(&self, left: u64) -> Speed {
        let connected = matches!(self.history.back(), Some(Some(_)));
        Speed {
            current: if connected { self.speed.value() as u64 } else { 0 },
            peak: self.peak,
            history: self.history.iter().copied().collect(),
            remaining: self.remaining(left),
            steadiness: self.steadiness(),
            interruptions: self.interruptions,
        }
    }

    /// Rechnet mit dem Tempo der letzten Zeit und damit, dass die Verbindung auch weiterhin so
    /// oft weg ist wie bisher.
    fn remaining(&self, left: u64) -> Option<Duration> {
        let progress = self.progress.value();
        if (self.connected as usize) < MIN_SAMPLES || progress < 1.0 {
            return None;
        }
        let availability = f64::from(self.connected) / f64::from(self.seconds);
        Duration::try_from_secs_f64(left as f64 / (progress * availability)).ok()
    }

    fn steadiness(&self) -> Option<Steadiness> {
        // In der ersten Sekunde kommt die Übertragung erst in Gang.
        let settled = self.seconds.saturating_sub(1) as usize;
        let recent: Vec<_> = self.history.iter().rev().take(RECENT.min(settled)).collect();
        let values: Vec<f64> = recent.iter().filter_map(|s| s.map(|value| value as f64)).collect();
        if values.len() < recent.len() {
            return Some(Steadiness::Interrupted);
        }
        if values.len() < MIN_SAMPLES {
            return None;
        }
        let count = values.len() as f64;
        let mean = values.iter().sum::<f64>() / count;
        let variance = values.iter().map(|value| (value - mean).powi(2)).sum::<f64>() / count;
        let steady = variance.sqrt() <= UNSTEADY * mean;
        Some(if steady { Steadiness::Steady } else { Steadiness::Unsteady })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const MB: u64 = 1_000_000;

    fn seconds(speed: &Speed) -> f64 {
        speed.remaining.unwrap().as_secs_f64()
    }

    #[test]
    fn a_steady_connection_is_predicted_exactly() {
        let mut meter = Meter::default();
        meter.record(None);
        assert_eq!(meter.speed(MB), Speed::default());
        for _ in 0..3 {
            meter.record(Some((MB, 2 * MB)));
        }
        assert_eq!(meter.speed(100 * MB).remaining, None);
        for _ in 0..200 {
            meter.record(Some((MB, 2 * MB)));
        }
        let speed = meter.speed(100 * MB);
        assert_eq!((speed.current, speed.peak, speed.history.len()), (MB, MB, HISTORY));
        // Der Inhalt lässt sich auf die Hälfte packen.
        assert!((seconds(&speed) - 50.0).abs() < 0.1);
        assert_eq!(speed.steadiness, Some(Steadiness::Steady));
    }

    #[test]
    fn tunnels_lengthen_the_forecast_without_ruining_it() {
        let mut meter = Meter::default();
        for _ in 0..4 {
            (0..30).for_each(|_| meter.record(Some((MB, MB))));
            (0..10).for_each(|_| meter.record(None));
        }
        let speed = meter.speed(90 * MB);
        // Dreiviertel der Zeit besteht Verbindung.
        assert!((seconds(&speed) - 120.0).abs() < 1.0, "{}", seconds(&speed));
        assert_eq!((speed.current, speed.interruptions), (0, 4));
        assert_eq!(speed.steadiness, Some(Steadiness::Interrupted));
        (0..RECENT).for_each(|_| meter.record(Some((MB, MB))));
        assert_eq!(meter.speed(MB).steadiness, Some(Steadiness::Steady));
    }

    #[test]
    fn a_slow_first_second_is_not_unsteady() {
        let mut meter = Meter::default();
        meter.record(Some((1000, 0)));
        (0..MIN_SAMPLES).for_each(|_| meter.record(Some((MB, MB))));
        assert_eq!(meter.speed(MB).steadiness, Some(Steadiness::Steady));
    }

    #[test]
    fn changing_speed_is_noticed() {
        let mut meter = Meter::default();
        for second in 0..60 {
            let received = if second % 10 < 5 { 4 * MB } else { MB / 2 };
            meter.record(Some((received, received)));
        }
        let speed = meter.speed(225 * MB);
        assert_eq!(speed.steadiness, Some(Steadiness::Unsteady));
        assert!((70.0..150.0).contains(&seconds(&speed)), "{}", seconds(&speed));
        // Dauerhaft langsamer: Die Prognose zieht nach.
        (0..60).for_each(|_| meter.record(Some((MB / 2, MB / 2))));
        assert!(seconds(&meter.speed(225 * MB)) > 350.0);
    }
}
