//! Geglättete Darstellung der Welt.

use lancenter_realtime::{Frame, Playback};

use crate::{PlayerState, Snapshot, State, TICKS_PER_SNAPSHOT};

/// Zeigt die Welt leicht verzögert und dafür flüssig an.
///
/// [`Self::state`] liefert Feld, Bomben, Flammen, Extras und den Stand der Runde,
/// [`Self::players`] die Figuren dazu mit geglätteter Position. Die eigene Figur
/// zeichnet man stattdessen an der Stelle aus [`crate::Predictor::position`], solange
/// es dort eine gibt.
#[derive(Debug, Default)]
pub struct Interpolator {
    playback: Playback<State, TICKS_PER_SNAPSHOT>,
}

impl Interpolator {
    /// Nimmt einen Zustand auf. `false`, wenn er veraltet oder unmöglich ist.
    pub fn push(&mut self, snapshot: &Snapshot) -> bool {
        snapshot.state.is_plausible() && self.playback.push(snapshot)
    }

    /// Lässt die Darstellung um die vergangene Zeit weiterlaufen.
    pub fn advance(&mut self, seconds: f32) {
        self.playback.advance(seconds);
    }

    /// Zustand zum dargestellten Zeitpunkt; `None` vor dem ersten Zustand.
    ///
    /// Die Positionen darin sind die ungeglätteten des ausrichtenden Rechners, zum
    /// Zeichnen der Figuren dient [`Self::players`].
    pub fn state(&self) -> Option<&State> {
        self.playback.frame().map(|frame| frame.shown())
    }

    /// Alle Figuren zum dargestellten Zeitpunkt, aufsteigend nach Platznummer.
    /// Die Positionen sind geglättet, alles andere stammt aus [`Self::state`].
    pub fn players(&self) -> Vec<PlayerState> {
        self.playback.frame().map(|frame| players(&frame)).unwrap_or_default()
    }
}

fn players(frame: &Frame<State>) -> Vec<PlayerState> {
    let &Frame { from, to, t, .. } = frame;
    frame
        .shown()
        .players
        .iter()
        .map(|player| {
            // Nur wer in derselben Runde lebt, ist gelaufen. Alles andere ist ein
            // Sprung an den Start, und der soll nicht quer übers Feld gleiten.
            let target = to
                .player(player.id)
                .filter(|target| from.round == to.round && player.alive && target.alive);
            let position =
                target.map_or(player.position, |target| player.position.lerp(target.position, t));
            PlayerState { position: position.clamped(), ..*player }
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use super::*;
    use crate::{Bomb, Phase, PlayerId, Position, Tile, TileSet};

    fn player(x: f32, alive: bool) -> PlayerState {
        let position = Position { x, y: 2.5 };
        PlayerState {
            id: PlayerId(1),
            ready: false,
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
    fn figures_glide_between_two_states() {
        let (from, to) = (state(1, player(2.0, true)), state(1, player(3.0, true)));
        let at = |t| players(&Frame { from: &from, to: &to, t, span: 10.0 });
        assert_eq!(at(0.5), [player(2.5, true)]);
        assert_eq!(at(1.0), to.players);
        assert_eq!(Interpolator::default().players(), []);
    }

    #[test]
    fn a_return_to_the_start_is_a_jump() {
        let shown = |from, to| players(&Frame { from: &from, to: &to, t: 0.5, span: 10.0 });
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
