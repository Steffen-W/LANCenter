//! Vorhersage der eigenen Bewegung.

use std::collections::VecDeque;

use crate::{InputPacket, MAX_INPUTS_PER_PACKET, PlayerId, Position, Snapshot};

/// Wie sich die eigene Figur bewegt, solange kein neuer Zustand da ist, etwa ihr Tempo
/// und die Hindernisse aus dem letzten Zustand.
pub trait Motion<const W: u8, const H: u8>: Default {
    type State;
    type Input: Copy + Default;

    /// Stelle und Bewegung des Spielers in diesem Zustand; `None`, wenn er unbekannt oder
    /// ausgeschieden ist.
    fn of(state: &Self::State, me: PlayerId) -> Option<(Position<W, H>, Self)>;

    /// Führt einen Simulationsschritt genauso aus wie der ausrichtende Rechner.
    fn step(&self, position: Position<W, H>, input: Self::Input) -> Position<W, H>;
}

/// Sagt die eigene Bewegung voraus, damit die Steuerung trotz Ping sofort reagiert.
///
/// Sobald der ausrichtende Rechner einen Zustand bestätigt, wird dieser übernommen und
/// alle noch unbestätigten Eingaben werden erneut darauf angewendet. Alles außer der
/// Bewegung kommt allein vom ausrichtenden Rechner.
#[derive(Debug, Default)]
pub struct Predictor<M: Motion<W, H>, const W: u8, const H: u8> {
    /// `None`, solange die eigene Figur unbekannt oder ausgeschieden ist.
    current: Option<Position<W, H>>,
    /// Zuletzt ausgeführte Eingabe.
    input: M::Input,
    pending: VecDeque<(u32, M::Input)>,
    sequence: u32,
    /// Sichtbarer Rest einer Korrektur, der weich ausgeblendet wird.
    correction: (f32, f32),
    /// Schritt des letzten übernommenen Zustands; ältere kommen zu spät.
    confirmed: Option<u32>,
    motion: M,
}

impl<M: Motion<W, H>, const W: u8, const H: u8> Predictor<M, W, H> {
    /// Zwei Sekunden; länger ohne Bestätigung lohnt keine Vorhersage.
    const MAX_PENDING: usize = 120;
    /// Größere Abweichungen werden sofort statt weich korrigiert, etwa die Rückkehr
    /// an den Start.
    const SNAP_DISTANCE: f32 = 1.5;
    const CORRECTION_KEPT_PER_TICK: f32 = 0.85;

    /// Führt eine Eingabe lokal aus und liefert das Paket für den ausrichtenden Rechner.
    /// Auch wer ausgeschieden ist, ruft das in jedem Schritt auf, sonst reißt die Folge ab.
    ///
    /// `alpha` ist der zuletzt an [`Self::position`] übergebene Anteil.
    pub fn advance(&mut self, input: M::Input, alpha: f32) -> InputPacket<M::Input> {
        self.sequence = self.sequence.wrapping_add(1);
        if self.pending.len() == Self::MAX_PENDING {
            self.pending.pop_front();
        }
        self.pending.push_back((self.sequence, input));

        // Die Darstellung war dem letzten Schritt um `alpha` voraus. Bei einer
        // Richtungsänderung gleicht die Korrektur das ohne sichtbaren Sprung aus.
        if let Some(current) = self.current {
            let (old, new) =
                (self.ahead(current, self.input, alpha), self.ahead(current, input, alpha));
            self.correction.0 += old.x - new.x;
            self.correction.1 += old.y - new.y;
            self.current = Some(self.motion.step(current, input));
        }
        self.input = input;
        self.correction.0 *= Self::CORRECTION_KEPT_PER_TICK;
        self.correction.1 *= Self::CORRECTION_KEPT_PER_TICK;

        let skip = self.pending.len().saturating_sub(MAX_INPUTS_PER_PACKET);
        InputPacket {
            newest: self.sequence,
            inputs: self.pending.iter().skip(skip).map(|&(_, input)| input).collect(),
        }
    }

    /// Übernimmt einen Zustand des ausrichtenden Rechners; `me` ist der eigene Platz.
    /// Verspätete Zustände bleiben ohne Wirkung.
    pub fn reconcile(&mut self, me: PlayerId, snapshot: &Snapshot<M::State>) {
        if self.confirmed.is_some_and(|confirmed| snapshot.tick <= confirmed) {
            return;
        }
        self.confirmed = Some(snapshot.tick);
        let acknowledged = snapshot.acknowledged_input;
        while self.pending.front().is_some_and(|&(sequence, _)| sequence <= acknowledged) {
            self.pending.pop_front();
        }
        let Some((position, motion)) = M::of(&snapshot.state, me) else {
            (self.current, self.correction) = (None, (0.0, 0.0));
            return;
        };
        self.motion = motion;
        let corrected = self
            .pending
            .iter()
            .fold(position.clamped(), |position, &(_, input)| self.motion.step(position, input));

        if let Some(predicted) = self.current {
            let (dx, dy) = (predicted.x - corrected.x, predicted.y - corrected.y);
            if dx.hypot(dy) > Self::SNAP_DISTANCE {
                self.correction = (0.0, 0.0);
            } else {
                self.correction.0 += dx;
                self.correction.1 += dy;
            }
        }
        self.current = Some(corrected);
    }

    /// Darzustellende Position; `alpha` ist der Anteil des laufenden Schritts (0 bis 1).
    /// Sie eilt dem letzten Schritt voraus, statt ihm hinterherzulaufen. So bewegt
    /// sich die Figur schon in dem Bild, in dem die Taste gedrückt wird.
    ///
    /// `None`, solange die eigene Figur unbekannt oder ausgeschieden ist.
    pub fn position(&self, alpha: f32) -> Option<Position<W, H>> {
        let position = self.ahead(self.current?, self.input, alpha);
        Some(
            Position { x: position.x + self.correction.0, y: position.y + self.correction.1 }
                .clamped(),
        )
    }

    /// Position nach einem Teil des nächsten Schritts mit derselben Eingabe.
    fn ahead(&self, position: Position<W, H>, input: M::Input, alpha: f32) -> Position<W, H> {
        position.lerp(self.motion.step(position, input), alpha)
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use super::*;
    use crate::{TICK_SECONDS, slide};

    const ME: PlayerId = PlayerId(3);
    const SPEED: f32 = 4.0;

    type Place = Position<20, 10>;
    const START: Place = Position { x: 4.5, y: 2.5 };

    /// Freies Feld; die Eingabe ist die Laufrichtung entlang der x-Achse.
    #[derive(Debug, Default)]
    struct Plain;

    impl Motion<20, 10> for Plain {
        type State = Option<Place>;
        type Input = f32;

        fn of(state: &Option<Place>, me: PlayerId) -> Option<(Place, Self)> {
            state.filter(|_| me == ME).map(|place| (place, Self))
        }

        fn step(&self, position: Place, input: f32) -> Place {
            slide(position, (input * SPEED * TICK_SECONDS, 0.0), |_, _, _| false)
        }
    }

    fn snapshot(tick: u32, place: Option<Place>) -> Snapshot<Option<Place>> {
        Snapshot { tick, acknowledged_input: 0, state: Arc::new(place) }
    }

    fn predictor() -> Predictor<Plain, 20, 10> {
        Predictor::default()
    }

    #[test]
    fn movement_is_visible_at_once_and_never_jumps() {
        let mut predictor = predictor();
        predictor.reconcile(ME, &snapshot(1, Some(START)));
        let distance = SPEED * TICK_SECONDS;
        predictor.advance(1.0, 0.0);
        let mut shown = predictor.position(0.7).unwrap().x;
        assert!(shown - START.x >= distance, "schon im ersten Bild");
        for input in [1.0, 1.0, 0.0, 0.0, -1.0, -1.0, 1.0] {
            predictor.advance(input, 0.7);
            let next = predictor.position(0.7).unwrap().x;
            assert!((next - shown).abs() <= distance * 1.6, "{shown} -> {next}");
            assert!((next - shown) * input >= 0.0, "nicht rückwärts: {shown} -> {next}");
            shown = next;
        }
    }

    #[test]
    fn small_corrections_are_smoothed_and_large_ones_snap() {
        let mut predictor = predictor();
        predictor.reconcile(ME, &snapshot(1, Some(START)));
        predictor.reconcile(ME, &snapshot(2, Some(Position { x: START.x + 0.3, ..START })));
        assert_eq!(predictor.position(1.0), Some(START));
        let far = Position { x: 10.5, y: 2.5 };
        predictor.reconcile(ME, &snapshot(3, Some(far)));
        assert_eq!(predictor.position(1.0), Some(far));
    }

    #[test]
    fn late_snapshots_and_death_are_handled() {
        let mut predictor = predictor();
        assert_eq!(predictor.position(0.0), None);
        predictor.reconcile(ME, &snapshot(5, Some(START)));
        predictor.reconcile(ME, &snapshot(4, Some(Position { x: 10.5, y: 2.5 })));
        assert_eq!(predictor.position(0.0), Some(START), "der ältere kam zu spät");
        predictor.reconcile(ME, &snapshot(6, None));
        assert_eq!(predictor.position(0.0), None);
        // Die Eingaben laufen weiter, damit der ausrichtende Rechner sie bestätigen kann.
        assert_eq!(predictor.advance(0.0, 0.0).newest, 1);
        predictor.reconcile(PlayerId(0), &snapshot(7, Some(START)));
        assert_eq!(predictor.position(0.0), None, "ein anderer Platz");
        let back = Position { x: 0.5, y: 0.5 };
        predictor.reconcile(ME, &snapshot(8, Some(back)));
        assert_eq!(predictor.position(0.0), Some(back));
    }
}
