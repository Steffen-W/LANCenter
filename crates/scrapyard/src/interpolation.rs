//! Geglättete Darstellung.

use lancenter_realtime::{Frame, Playback};

use crate::{Enemy, PlayerState, Position, Snapshot, Spark, State, TICKS_PER_SNAPSHOT};

/// Weiter bewegt sich nichts je Schritt (in Kacheln). Größere Abstände sind Sprünge,
/// etwa weil eine Nummer neu vergeben wurde, und sollen nicht übers Feld gleiten.
const LEAP_PER_TICK: f32 = 0.4;

/// Zeigt die Welt leicht verzögert und dafür flüssig an.
///
/// [`Self::state`] liefert den Stand der Runde und alles, was still steht,
/// [`Self::players`], [`Self::enemies`] und [`Self::sparks`] das Bewegte dazu mit
/// geglätteter Position. Die eigene Figur zeichnet man stattdessen an der Stelle aus
/// [`crate::Predictor::position`], solange es dort eine gibt.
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
    /// Die Positionen darin sind die ungeglätteten des ausrichtenden Rechners.
    pub fn state(&self) -> Option<&State> {
        self.playback.frame().map(|frame| frame.shown())
    }

    /// Figuren mit geglätteter Position und Blickrichtung, aufsteigend nach Platznummer.
    pub fn players(&self) -> Vec<PlayerState> {
        self.playback.frame().map(|frame| players(&frame)).unwrap_or_default()
    }

    /// Maschinen mit geglätteter Position, zugeordnet über ihre Nummer.
    pub fn enemies(&self) -> Vec<Enemy> {
        self.playback.frame().map(|frame| enemies(&frame)).unwrap_or_default()
    }

    /// Funkenkugeln mit geglätteter Position.
    pub fn sparks(&self) -> Vec<Spark> {
        self.playback.frame().map(|frame| sparks(&frame)).unwrap_or_default()
    }
}

fn players(frame: &Frame<State>) -> Vec<PlayerState> {
    let smooth = |player: &PlayerState| {
        let target = frame.to.player(player.id).filter(|to| player.alive() && to.alive());
        let position = glide(frame, player.position, target.map(|to| to.position));
        let aim = target.map_or(player.aim, |to| {
            // Den kürzeren Weg herum.
            let turn = f32::from(to.aim.wrapping_sub(player.aim).cast_signed()) * frame.t;
            player.aim.wrapping_add_signed(turn.round() as i8)
        });
        PlayerState { position: position.clamped(), aim, ..*player }
    };
    frame.shown().players.iter().map(smooth).collect()
}

fn enemies(frame: &Frame<State>) -> Vec<Enemy> {
    let smooth = |enemy: &Enemy| {
        let same = |to: &&Enemy| to.id == enemy.id && to.kind() == enemy.kind();
        let target = frame.to.enemies.iter().find(same).map(Enemy::position);
        enemy.with_position(glide(frame, enemy.position(), target))
    };
    frame.shown().enemies.iter().map(smooth).collect()
}

fn sparks(frame: &Frame<State>) -> Vec<Spark> {
    let smooth = |spark: &Spark| {
        let target = frame.to.sparks.iter().find(|to| to.id == spark.id).map(Spark::position);
        Spark::new(spark.id, glide(frame, spark.position(), target))
    };
    frame.shown().sparks.iter().map(smooth).collect()
}

/// Stelle auf dem Weg zum nächsten Zustand; ohne Ziel und bei Sprüngen die alte.
fn glide(frame: &Frame<State>, from: Position, to: Option<Position>) -> Position {
    match to {
        Some(to)
            if frame.from.round == frame.to.round
                && from.distance(to) <= LEAP_PER_TICK * frame.span =>
        {
            from.lerp(to, frame.t)
        }
        _ => from,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{EnemyKind, Layout, Phase, PlayerId, Upgrades, Weapon};

    fn player(x: f32, alive: bool) -> PlayerState {
        PlayerState {
            id: PlayerId(1),
            position: Position { x, y: 2.5 },
            aim: 0,
            health: if alive { 100 } else { 0 },
            weapon: Weapon::Riveter,
            ammo: 0,
            unlocked: Weapon::Riveter,
            streak: 0,
            streak_ticks: 0,
            score: 0,
            wrecks: 0,
            rescues: 0,
            rescue: 0,
            grenades: 0,
            turret: false,
            upgrades: Upgrades::default(),
            chosen: true,
        }
    }

    fn state(round: u16, player: PlayerState) -> State {
        State {
            round,
            layout: Layout::Yard,
            wave: 1,
            phase: Phase::Wave { remaining: 1 },
            players: vec![player],
            enemies: Vec::new(),
            sparks: Vec::new(),
            props: Vec::new(),
            crates: Vec::new(),
            bonus: None,
            strikes: Vec::new(),
            events: Vec::new(),
        }
    }

    /// Zwei Zustände im Abstand von vier Schritten, dargestellt auf halbem Weg.
    fn halfway<'a>(from: &'a State, to: &'a State) -> Frame<'a, State> {
        Frame { from, to, t: 0.5, span: 4.0 }
    }

    #[test]
    fn impossible_states_are_refused() {
        let mut crowded = state(1, player(1.0, true));
        crowded.players.push(player(2.0, true));
        for (state, accepted) in [(state(1, player(1.0, true)), true), (crowded, false)] {
            let snapshot =
                Snapshot { tick: 1, acknowledged_input: 0, state: std::sync::Arc::new(state) };
            assert_eq!(Interpolator::default().push(&snapshot), accepted);
        }
    }

    #[test]
    fn everything_that_moves_glides_by_its_number() {
        let at = |x| Position { x, y: 4.5 };
        let machine = |id, x| Enemy::new(id, EnemyKind::Runner, 1.0, at(x));
        let mut from = state(1, player(2.0, true));
        from.enemies = vec![machine(7, 5.0), machine(8, 9.0), machine(9, 3.0)];
        from.sparks = vec![Spark::new(1, at(6.0))];
        let mut to = state(1, PlayerState { aim: 246, ..player(2.5, true) });
        to.enemies = vec![machine(8, 8.0), machine(7, 5.5), machine(3, 1.0)];
        to.enemies.push(Enemy::new(9, EnemyKind::Press, 1.0, at(3.5)));
        to.sparks = vec![Spark::new(1, at(6.5))];
        let shown = halfway(&from, &to);
        assert_eq!(players(&shown), [PlayerState { aim: 251, ..player(2.25, true) }]);
        let expected = [machine(7, 5.25), machine(8, 8.5), machine(9, 3.0)];
        assert_eq!(enemies(&shown), expected, "die dritte ist jetzt eine andere");
        assert_eq!(sparks(&shown), [Spark::new(1, at(6.25))]);
        assert_eq!(enemies(&Frame { t: 1.0, ..shown }), to.enemies);
    }

    #[test]
    fn leaps_do_not_glide() {
        let shown = |from, to| players(&halfway(&from, &to));
        let (here, near, far) = (player(2.0, true), player(2.5, true), player(12.0, true));
        let out = player(2.0, false);
        assert_eq!(shown(state(1, here), state(2, near)), [here], "neue Runde");
        assert_eq!(shown(state(1, here), state(1, far)), [here], "Sprung");
        assert_eq!(shown(state(1, out), state(1, near)), [out], "kehrt zurück");
        let mut gone = state(1, here);
        gone.players.clear();
        assert_eq!(shown(state(1, here), gone), [here], "gegangen");
        let mut from = state(1, here);
        from.enemies = vec![Enemy::new(4, EnemyKind::Collector, 1.0, here.position)];
        let mut to = state(1, here);
        to.enemies = vec![Enemy::new(4, EnemyKind::Collector, 1.0, far.position)];
        assert_eq!(enemies(&halfway(&from, &to)), from.enemies, "Nummer neu vergeben");
        let nowhere = player(f32::NAN, true);
        let shown = shown(state(1, nowhere), state(1, nowhere));
        assert_eq!(shown[0].position, Position { x: 0.5, y: 2.5 });
        assert_eq!(Interpolator::default().state(), None);
    }
}
