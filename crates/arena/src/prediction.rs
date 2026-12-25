//! Vorhersage der eigenen Bewegung.

use std::collections::VecDeque;

use crate::{
    Input, InputPacket, MAX_INPUTS_PER_PACKET, Obstacles, PlayerId, Position, Snapshot, step,
};

/// Sagt die eigene Bewegung voraus, damit die Steuerung trotz Ping sofort reagiert.
///
/// Sobald der ausrichtende Rechner einen Zustand bestätigt, wird dieser übernommen und alle noch
/// unbestätigten Eingaben werden erneut darauf angewendet. Vorhergesagt wird nur die
/// Bewegung, mit den Hindernissen aus dem letzten Zustand. Bomben, Extras und der
/// eigene Tod kommen allein vom ausrichtenden Rechner.
#[derive(Debug, Default)]
pub struct Predictor {
    /// `None`, solange die eigene Figur unbekannt oder tot ist.
    current: Option<Position>,
    /// Zuletzt ausgeführte Eingabe.
    input: Input,
    pending: VecDeque<(u32, Input)>,
    sequence: u32,
    /// Sichtbarer Rest einer Korrektur, der weich ausgeblendet wird.
    correction: (f32, f32),
    /// Schritt des letzten übernommenen Zustands; ältere kommen zu spät.
    confirmed: Option<u32>,
    /// Eigene Geschwindigkeit und Hindernisse aus diesem Zustand.
    speed: f32,
    obstacles: Obstacles,
}

impl Predictor {
    /// Zwei Sekunden; länger ohne Bestätigung lohnt keine Vorhersage.
    const MAX_PENDING: usize = 120;
    /// Größere Abweichungen werden sofort statt weich korrigiert, etwa die Rückkehr
    /// an den Start.
    const SNAP_DISTANCE: f32 = 1.5;
    const CORRECTION_KEPT_PER_TICK: f32 = 0.85;

    /// Führt eine Eingabe lokal aus und liefert das Paket für den ausrichtenden Rechner.
    /// Auch wer tot ist, ruft das in jedem Schritt auf, sonst reißt die Folge ab.
    ///
    /// `alpha` ist der zuletzt an [`Self::position`] übergebene Anteil.
    pub fn advance(&mut self, input: Input, alpha: f32) -> InputPacket {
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
            self.current = Some(self.step(current, input));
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
    pub fn reconcile(&mut self, me: PlayerId, snapshot: &Snapshot) {
        if self.confirmed.is_some_and(|confirmed| snapshot.tick <= confirmed) {
            return;
        }
        self.confirmed = Some(snapshot.tick);
        let acknowledged = snapshot.acknowledged_input;
        while self.pending.front().is_some_and(|&(sequence, _)| sequence <= acknowledged) {
            self.pending.pop_front();
        }
        let Some(player) = snapshot.state.player(me).filter(|player| player.alive) else {
            (self.current, self.correction) = (None, (0.0, 0.0));
            return;
        };
        (self.speed, self.obstacles) = (player.speed(), snapshot.state.obstacles());
        let corrected = self
            .pending
            .iter()
            .fold(player.position.clamped(), |position, &(_, input)| self.step(position, input));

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
    /// `None`, solange die eigene Figur unbekannt oder tot ist. Wo sie dann liegt,
    /// weiß [`crate::Interpolator::players`].
    pub fn position(&self, alpha: f32) -> Option<Position> {
        let position = self.ahead(self.current?, self.input, alpha);
        Some(
            Position { x: position.x + self.correction.0, y: position.y + self.correction.1 }
                .clamped(),
        )
    }

    fn step(&self, position: Position, input: Input) -> Position {
        step(position, input, self.speed, &self.obstacles)
    }

    /// Position nach einem Teil des nächsten Schritts mit derselben Eingabe.
    fn ahead(&self, position: Position, input: Input, alpha: f32) -> Position {
        position.lerp(self.step(position, input), alpha)
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use super::*;
    use crate::{
        InputQueue, PLAYER_SPEED, Phase, PlayerState, State, TICK_SECONDS, TileSet, World,
    };

    const ME: PlayerId = PlayerId(3);
    /// Mitten in einem langen Gang.
    const START: Position = Position { x: 4.5, y: 2.5 };

    /// Zustand ohne Blöcke, in dem nur die eigene Figur steht.
    fn snapshot(tick: u32, position: Position, alive: bool) -> Snapshot {
        let me =
            PlayerState { id: ME, position, alive, bombs: 1, range: 2, speed_extras: 0, score: 0 };
        let state = State {
            round: 1,
            phase: Phase::Free,
            players: vec![me],
            blocks: TileSet::EMPTY,
            flames: TileSet::EMPTY,
            bombs: Vec::new(),
            extras: Vec::new(),
        };
        Snapshot { tick, acknowledged_input: 0, state: Arc::new(state) }
    }

    #[test]
    fn prediction_matches_host_despite_delay_and_loss() {
        let mut world = World::new(11);
        let me = world.spawn().unwrap();
        let before = world.state();
        let mut predictor = Predictor::default();
        let mut queue = InputQueue::default();
        let mut in_flight = VecDeque::new();
        let (mut deaths, mut alive) = (0, true);

        for tick in 1..=1500u32 {
            // Kreuz und quer durch Gänge und gegen Blöcke, ab und zu eine Bombe.
            let input = if tick < 1200 {
                let turn = tick / 23;
                Input::new(turn % 5 == 3, turn % 3 == 0, turn % 7 == 5, turn % 2 == 0)
                    .with_bomb(tick < 900 && tick % 97 == 0)
            } else {
                Input::default()
            };
            in_flight.push_back(predictor.advance(input, 0.5));
            // 6 Schritte Verzögerung, jedes vierte Paket geht verloren.
            if in_flight.len() > 6 {
                let packet = in_flight.pop_front().unwrap();
                if tick % 4 != 0 {
                    queue.push(&packet);
                }
            }
            for input in queue.take_for_tick() {
                world.apply(me, input);
            }
            world.advance();
            let state = Arc::new(world.state());
            let host = state.players[0];
            deaths += u32::from(alive && !host.alive);
            alive = host.alive;
            let acknowledged_input = queue.last_applied();
            predictor.reconcile(me, &Snapshot { tick, acknowledged_input, state });
            assert_eq!(predictor.position(0.0).is_some(), alive, "Tote werden nicht vorhergesagt");
        }

        let (host, shown) = (world.state().players[0].position, predictor.position(0.0).unwrap());
        assert!((shown.x - host.x).abs() < 1e-3 && (shown.y - host.y).abs() < 1e-3);
        // Der Lauf hat wirklich etwas erlebt.
        assert!(world.state().blocks.len() < before.blocks.len(), "Blöcke gesprengt");
        assert!(deaths > 0, "gestorben und zurückgekehrt");
        assert!(host != before.players[0].position, "unterwegs");
    }

    #[test]
    fn movement_is_visible_at_once_and_never_jumps() {
        let mut predictor = Predictor::default();
        predictor.reconcile(ME, &snapshot(1, START, true));
        let right = Input::new(false, false, false, true);
        let left = Input::new(false, false, true, false);
        let distance = PLAYER_SPEED * TICK_SECONDS;
        predictor.advance(right, 0.0);
        let mut shown = predictor.position(0.7).unwrap().x;
        assert!(shown - START.x >= distance, "schon im ersten Bild");
        for input in [right, right, Input::default(), Input::default(), left, left, right] {
            predictor.advance(input, 0.7);
            let next = predictor.position(0.7).unwrap().x;
            assert!((next - shown).abs() <= distance * 1.6, "{shown} -> {next}");
            let (direction, _) = input.direction();
            assert!((next - shown) * direction >= 0.0, "nicht rückwärts: {shown} -> {next}");
            shown = next;
        }
    }

    #[test]
    fn small_corrections_are_smoothed_and_large_ones_snap() {
        let mut predictor = Predictor::default();
        predictor.reconcile(ME, &snapshot(1, START, true));
        predictor.reconcile(ME, &snapshot(2, Position { x: START.x + 0.3, ..START }, true));
        assert_eq!(predictor.position(1.0), Some(START));
        let far = Position { x: 10.5, y: 2.5 };
        predictor.reconcile(ME, &snapshot(3, far, true));
        assert_eq!(predictor.position(1.0), Some(far));
    }

    #[test]
    fn late_snapshots_and_death_are_handled() {
        let mut predictor = Predictor::default();
        assert_eq!(predictor.position(0.0), None);
        predictor.reconcile(ME, &snapshot(5, START, true));
        predictor.reconcile(ME, &snapshot(4, Position { x: 10.5, y: 2.5 }, true));
        assert_eq!(predictor.position(0.0), Some(START), "der ältere kam zu spät");
        predictor.reconcile(ME, &snapshot(6, START, false));
        assert_eq!(predictor.position(0.0), None);
        // Die Eingaben laufen weiter, damit der ausrichtende Rechner sie bestätigen kann.
        assert_eq!(predictor.advance(Input::default(), 0.0).newest, 1);
        predictor.reconcile(PlayerId(0), &snapshot(7, START, true));
        assert_eq!(predictor.position(0.0), None, "ein anderer Platz");
        let back = Position { x: 0.5, y: 0.5 };
        predictor.reconcile(ME, &snapshot(8, back, true));
        assert_eq!(predictor.position(0.0), Some(back));
    }
}
