use std::collections::VecDeque;

use crate::{Input, InputPacket, MAX_INPUTS_PER_PACKET, Position, step};

/// Sagt die eigene Bewegung voraus, damit die Steuerung trotz Ping sofort reagiert.
///
/// Sobald der ausrichtende Rechner einen Zustand bestätigt, wird dieser übernommen und alle noch
/// unbestätigten Eingaben werden erneut darauf angewendet.
#[derive(Debug, Default)]
pub struct Predictor {
    current: Option<Position>,
    previous: Option<Position>,
    pending: VecDeque<(u32, Input)>,
    sequence: u32,
    /// Sichtbarer Rest einer Korrektur, der weich ausgeblendet wird.
    correction: (f32, f32),
}

impl Predictor {
    /// Zwei Sekunden; länger ohne Bestätigung lohnt keine Vorhersage.
    const MAX_PENDING: usize = 120;
    /// Größere Abweichungen werden sofort statt weich korrigiert.
    const SNAP_DISTANCE: f32 = 120.0;
    const CORRECTION_KEPT_PER_TICK: f32 = 0.85;

    /// Führt eine Eingabe lokal aus und liefert das Paket für den ausrichtenden Rechner.
    pub fn advance(&mut self, input: Input) -> InputPacket {
        self.sequence = self.sequence.wrapping_add(1);
        if self.pending.len() == Self::MAX_PENDING {
            self.pending.pop_front();
        }
        self.pending.push_back((self.sequence, input));

        self.previous = self.current;
        self.current = self.current.map(|position| step(position, input));
        self.correction.0 *= Self::CORRECTION_KEPT_PER_TICK;
        self.correction.1 *= Self::CORRECTION_KEPT_PER_TICK;

        let skip = self.pending.len().saturating_sub(MAX_INPUTS_PER_PACKET);
        InputPacket {
            newest: self.sequence,
            inputs: self.pending.iter().skip(skip).map(|&(_, input)| input).collect(),
        }
    }

    /// Übernimmt einen bestätigten Zustand.
    pub fn reconcile(&mut self, confirmed: Position, acknowledged_input: u32) {
        while self.pending.front().is_some_and(|&(sequence, _)| sequence <= acknowledged_input) {
            self.pending.pop_front();
        }
        let corrected =
            self.pending.iter().fold(confirmed, |position, &(_, input)| step(position, input));

        if let Some(predicted) = self.current {
            let (dx, dy) = (predicted.x - corrected.x, predicted.y - corrected.y);
            if dx.hypot(dy) > Self::SNAP_DISTANCE {
                self.correction = (0.0, 0.0);
                self.previous = None;
            } else {
                self.correction.0 += dx;
                self.correction.1 += dy;
                self.previous = self.previous.map(|p| Position { x: p.x - dx, y: p.y - dy });
            }
        }
        self.current = Some(corrected);
    }

    /// Darzustellende Position; `alpha` ist der Anteil des laufenden Schritts (0 bis 1).
    pub fn position(&self, alpha: f32) -> Option<Position> {
        let current = self.current?;
        let position = self.previous.unwrap_or(current).lerp(current, alpha);
        Some(
            Position { x: position.x + self.correction.0, y: position.y + self.correction.1 }
                .clamped(),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::InputQueue;

    const START: Position = Position { x: 200.0, y: 200.0 };

    #[test]
    fn prediction_matches_host_despite_delay_and_loss() {
        let mut predictor = Predictor::default();
        predictor.reconcile(START, 0);
        let (mut host, mut queue) = (START, InputQueue::default());
        let mut in_flight = VecDeque::new();

        for tick in 0..300u32 {
            let input = if tick < 280 {
                Input::new(false, tick % 50 < 25, false, tick % 90 < 60)
            } else {
                Input::default()
            };
            in_flight.push_back(predictor.advance(input));
            // 6 Schritte Verzögerung, jedes vierte Paket geht verloren.
            if in_flight.len() > 6 {
                let packet = in_flight.pop_front().unwrap();
                if tick % 4 != 0 {
                    queue.push(&packet);
                }
            }
            for input in queue.take_for_tick() {
                host = step(host, input);
            }
            predictor.reconcile(host, queue.last_applied());
        }

        let shown = predictor.position(1.0).unwrap();
        assert!((shown.x - host.x).abs() < 0.5 && (shown.y - host.y).abs() < 0.5);
    }

    #[test]
    fn small_corrections_are_smoothed_and_large_ones_snap() {
        let mut predictor = Predictor::default();
        predictor.reconcile(START, 0);
        predictor.reconcile(Position { x: 220.0, y: 200.0 }, 0);
        assert_eq!(predictor.position(1.0), Some(START));
        let far = Position { x: 900.0, y: 200.0 };
        predictor.reconcile(far, 0);
        assert_eq!(predictor.position(1.0), Some(far));
    }
}
