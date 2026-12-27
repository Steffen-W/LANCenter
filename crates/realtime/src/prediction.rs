//! Vorhersage der eigenen Bewegung.

use std::{collections::VecDeque, fmt::Debug};

use crate::{InputPacket, MAX_INPUTS_PER_PACKET, PlayerId, Position, Snapshot};

/// Was vorhergesagt wird: bei Figuren die Stelle, bei Fahrzeugen auch Richtung und Tempo.
pub trait Body: Copy + Debug {
    /// Sichtbarer Abstand zweier Körper, etwa entlang beider Achsen.
    type Offset: Copy + Debug + Default;

    /// Macht ungültige Werte aus dem Netz harmlos.
    fn clamped(self) -> Self;

    fn lerp(self, other: Self, t: f32) -> Self;

    /// Abstand von `other` zu diesem Körper; [`Self::shifted`] macht ihn rückgängig.
    fn offset(self, other: Self) -> Self::Offset;

    fn shifted(self, offset: Self::Offset) -> Self;

    /// Beide Abstände zusammen.
    fn sum(a: Self::Offset, b: Self::Offset) -> Self::Offset;

    fn scaled(offset: Self::Offset, factor: f32) -> Self::Offset;

    /// Ob der Abstand ein Sprung ist, etwa die Rückkehr an den Start. Dann wird sofort statt
    /// weich korrigiert.
    fn is_leap(offset: Self::Offset) -> bool;
}

impl<const W: u8, const H: u8> Body for Position<W, H> {
    type Offset = (f32, f32);

    fn clamped(self) -> Self {
        self.clamped()
    }

    fn lerp(self, other: Self, t: f32) -> Self {
        self.lerp(other, t)
    }

    fn offset(self, other: Self) -> (f32, f32) {
        (self.x - other.x, self.y - other.y)
    }

    fn shifted(self, (dx, dy): (f32, f32)) -> Self {
        Self { x: self.x + dx, y: self.y + dy }
    }

    fn sum(a: (f32, f32), b: (f32, f32)) -> (f32, f32) {
        (a.0 + b.0, a.1 + b.1)
    }

    fn scaled((dx, dy): (f32, f32), factor: f32) -> (f32, f32) {
        (dx * factor, dy * factor)
    }

    fn is_leap((dx, dy): (f32, f32)) -> bool {
        const LEAP: f32 = 1.5;
        dx.hypot(dy) > LEAP
    }
}

/// Wie sich die eigene Figur bewegt, solange kein neuer Zustand da ist, etwa ihr Tempo
/// und die Hindernisse aus dem letzten Zustand.
pub trait Motion: Default {
    type Body: Body;
    type State;
    type Input: Copy + Default;

    /// Körper und Bewegung des Spielers in diesem Zustand; `None`, wenn er unbekannt oder
    /// ausgeschieden ist.
    fn of(state: &Self::State, me: PlayerId) -> Option<(Self::Body, Self)>;

    /// Führt einen Simulationsschritt genauso aus wie der ausrichtende Rechner.
    fn step(&self, body: Self::Body, input: Self::Input) -> Self::Body;
}

type Offset<M> = <<M as Motion>::Body as Body>::Offset;

/// Sagt die eigene Bewegung voraus, damit die Steuerung trotz Ping sofort reagiert.
///
/// Sobald der ausrichtende Rechner einen Zustand bestätigt, wird dieser übernommen und
/// alle noch unbestätigten Eingaben werden erneut darauf angewendet. Alles außer der
/// Bewegung kommt allein vom ausrichtenden Rechner.
#[derive(Debug)]
pub struct Predictor<M: Motion> {
    /// `None`, solange die eigene Figur unbekannt oder ausgeschieden ist.
    current: Option<M::Body>,
    /// Zuletzt ausgeführte Eingabe.
    input: M::Input,
    pending: VecDeque<(u32, M::Input)>,
    sequence: u32,
    /// Sichtbarer Rest einer Korrektur, der weich ausgeblendet wird.
    correction: Offset<M>,
    /// Schritt des letzten übernommenen Zustands; ältere kommen zu spät.
    confirmed: Option<u32>,
    motion: M,
}

// Von Hand, denn `derive` verlangte unnötig `M::Body: Default`.
impl<M: Motion> Default for Predictor<M> {
    fn default() -> Self {
        Self {
            current: None,
            input: M::Input::default(),
            pending: VecDeque::new(),
            sequence: 0,
            correction: Offset::<M>::default(),
            confirmed: None,
            motion: M::default(),
        }
    }
}

impl<M: Motion> Predictor<M> {
    /// Zwei Sekunden; länger ohne Bestätigung lohnt keine Vorhersage.
    const MAX_PENDING: usize = 120;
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
            self.correction = M::Body::sum(self.correction, old.offset(new));
            self.current = Some(self.motion.step(current, input));
        }
        self.input = input;
        self.correction = M::Body::scaled(self.correction, Self::CORRECTION_KEPT_PER_TICK);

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
        let Some((body, motion)) = M::of(&snapshot.state, me) else {
            (self.current, self.correction) = (None, Offset::<M>::default());
            return;
        };
        self.motion = motion;
        let corrected = self
            .pending
            .iter()
            .fold(body.clamped(), |body, &(_, input)| self.motion.step(body, input));

        if let Some(predicted) = self.current {
            let offset = predicted.offset(corrected);
            self.correction = if M::Body::is_leap(offset) {
                Offset::<M>::default()
            } else {
                M::Body::sum(self.correction, offset)
            };
        }
        self.current = Some(corrected);
    }

    /// Zeigt den Körper sofort dort, wo er ist, statt weich dorthin zu gleiten: nach einem
    /// Neubeginn, der zu nah liegt, um als Sprung aufzufallen.
    pub fn snap(&mut self) {
        self.correction = Offset::<M>::default();
    }

    /// Darzustellender Körper; `alpha` ist der Anteil des laufenden Schritts (0 bis 1).
    /// Er eilt dem letzten Schritt voraus, statt ihm hinterherzulaufen. So bewegt
    /// sich die Figur schon in dem Bild, in dem die Taste gedrückt wird.
    ///
    /// `None`, solange die eigene Figur unbekannt oder ausgeschieden ist.
    pub fn position(&self, alpha: f32) -> Option<M::Body> {
        let body = self.ahead(self.current?, self.input, alpha);
        Some(body.shifted(self.correction).clamped())
    }

    /// Um so viele Schritte ist die Vorhersage dem letzten übernommenen Zustand voraus.
    pub fn lead(&self) -> f32 {
        self.pending.len() as f32
    }

    /// Körper nach einem Teil des nächsten Schritts mit derselben Eingabe.
    fn ahead(&self, body: M::Body, input: M::Input, alpha: f32) -> M::Body {
        body.lerp(self.motion.step(body, input), alpha)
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

    impl Motion for Plain {
        type Body = Place;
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

    fn predictor() -> Predictor<Plain> {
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
        predictor.snap();
        assert_eq!(predictor.position(1.0), Some(Position { x: START.x + 0.3, ..START }));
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
