//! Die Bombenarena: Ablauf eines Bildes und Steuerung der eigenen Figur.
//!
//! - [`layout`]: Kamera und Umrechnung zwischen Kacheln und Welt
//! - [`render`]: Feld, Figuren, Bomben, Flammen und Extras als Körper
//! - [`effects`]: was aus dem Vergleich zweier Zustände folgt, etwa Explosionen
//! - [`hud`]: Tafeln und Texte darüber
//! - [`steer`]: der Weg der Figur, wenn die Maus sie führt

mod effects;
mod hud;
mod layout;
mod render;
mod steer;

use lancenter_arena::{Input, Interpolator, Phase, PlayerId, Position, Predictor, TICK_SECONDS};
use lancenter_net::{Group, GroupView, MatchId, MatchInfo, MatchKey};
use macroquad::prelude::*;

use self::{
    effects::Effects,
    hud::{Call, Table},
    render::{Scenery, Shot},
};
use crate::{
    games::realtime::{Pace, Wish},
    scene::Stage,
    ui::Ui,
};

pub(crate) struct Arena {
    id: MatchId,
    predictor: Predictor,
    /// Runde des letzten Zustands.
    round: u16,
    /// Ob man für die nächste Runde bereit ist.
    ready: bool,
    interpolator: Interpolator,
    pace: Pace,
    /// Die Bombe wurde verlangt, steht aber noch in keiner Eingabe. So geht ein
    /// Tastendruck zwischen zwei Schritten nicht verloren und zählt genau einmal.
    bomb_wanted: bool,
    /// Wohin die Maus die Figur schickt, solange ihre linke Taste gehalten wird.
    goal: Option<Position>,
    effects: Effects,
    scenery: Scenery,
}

impl Arena {
    pub(crate) fn new(id: MatchId) -> Self {
        Self {
            id,
            predictor: Predictor::default(),
            round: 0,
            ready: false,
            interpolator: Interpolator::default(),
            pace: Pace::new(),
            bomb_wanted: false,
            goal: None,
            effects: Effects::default(),
            scenery: Scenery::default(),
        }
    }

    pub(crate) fn id(&self) -> MatchId {
        self.id
    }

    /// Ob gerade eine Runde läuft.
    pub(crate) fn in_round(&self) -> bool {
        self.interpolator.state().is_some_and(|state| state.phase.is_running())
    }

    pub(crate) fn frame(
        &mut self,
        ui: &Ui,
        group: &mut Group,
        view: &GroupView,
        (key, info): (MatchKey, &MatchInfo),
    ) {
        ui.animate();
        let me = info.seat(view.me).map(|seat| seat.id);
        let mut stage = ui.stage();
        stage.begin(&layout::VIEW);
        // Pfeiltasten und Leertaste steuern hier die Figur und nicht den Fokus.
        ui.arcade("Arena", layout::field_area(&stage));
        self.read_controls(ui, &stage, me);
        self.simulate(ui, group, me);

        let world = self.interpolator.state();
        if let Some(world) = world {
            let players = self.interpolator.players();
            let own = self.predictor.position(self.pace.alpha());
            let seconds = get_frame_time();
            let near = own.filter(|_| me.is_some()).map(layout::ground);
            self.effects.observe(&mut stage, world, me, near, ui.speaker(), seconds);
            let shot = Shot {
                state: world,
                players: &players,
                me,
                own,
                effects: &self.effects,
                seconds,
                time: get_time(),
            };
            self.scenery.draw(&mut stage, &shot);
        }
        stage.end();

        let table = Table { view, key, info, state: world, me, ready: self.ready };
        hud::labels(ui, &stage, &table, &self.scenery, &self.effects);
        drop(stage);
        match hud::sidebar(ui, &table) {
            Some(Wish::AddBot(level)) => group.add_bot(level),
            Some(Wish::RemoveBot) => group.remove_bot(),
            None => {}
        }
        let call = hud::banner(ui, &table);
        hud::notice(ui, &table, self.pace.is_stalled());
        match call {
            Some(Call::Ready) => self.ready = !self.ready,
            Some(Call::Begin) => group.begin_match(),
            None => {}
        }
    }

    /// Merkt sich, was Tastatur und Maus in diesem Bild verlangen. Zuschauer steuern nichts.
    fn read_controls(&mut self, ui: &Ui, stage: &Stage, me: Option<PlayerId>) {
        if me.is_none() {
            (self.bomb_wanted, self.goal) = (false, None);
            return;
        }
        if self.is_waiting() && ui.key_pressed(KeyCode::B) {
            self.ready = !self.ready;
        }
        self.bomb_wanted |= ui.key_pressed(KeyCode::Space) || ui.mouse_pressed(MouseButton::Right);
        // Ein Klick auf die Tafeln daneben gilt den Schaltflächen dort.
        self.goal = (ui.mouse_down(MouseButton::Left)
            && layout::field_area(stage).contains(ui.pointer()))
        .then(|| stage.pick_ground(ui.pointer()))
        .flatten()
        .map(layout::position);
    }

    fn is_waiting(&self) -> bool {
        self.interpolator.state().is_some_and(|state| state.phase == Phase::Waiting)
    }

    fn simulate(&mut self, ui: &Ui, group: &mut Group, me: Option<PlayerId>) {
        while let Some((id, snapshot)) = group.poll_arena_snapshot() {
            // Verspätete Zustände würden die Vorhersage zurückwerfen.
            if id != self.id || !self.interpolator.push(&snapshot) {
                continue;
            }
            self.pace.hear();
            // Bereit ist man immer nur für eine Runde.
            if snapshot.state.phase != Phase::Waiting || snapshot.state.round != self.round {
                self.ready = false;
            }
            self.round = snapshot.state.round;
            if let Some(me) = me {
                self.predictor.reconcile(me, &snapshot);
            }
        }

        let elapsed = get_frame_time();
        for alpha in self.pace.steps(elapsed, TICK_SECONDS) {
            if me.is_some() {
                // Nur die erste Eingabe nach dem Druck legt die Bombe.
                let bomb = std::mem::take(&mut self.bomb_wanted);
                let input = self.read_input(ui).with_bomb(bomb).with_ready(self.ready);
                group.send_arena_input(self.id, self.predictor.advance(input, alpha));
            }
        }
        self.interpolator.advance(elapsed);
    }

    /// Tasten haben Vorrang. Sonst läuft die Figur zum Mauszeiger, solange die linke
    /// Maustaste gedrückt ist.
    fn read_input(&self, ui: &Ui) -> Input {
        let down = |a, b| ui.key_down(a) || ui.key_down(b);
        let keys = Input::new(
            down(KeyCode::W, KeyCode::Up),
            down(KeyCode::S, KeyCode::Down),
            down(KeyCode::A, KeyCode::Left),
            down(KeyCode::D, KeyCode::Right),
        );
        if keys != Input::default() {
            return keys;
        }
        match (self.goal, self.predictor.position(0.0), self.interpolator.state()) {
            (Some(goal), Some(position), Some(state)) => steer::towards(state, position, goal),
            _ => keys,
        }
    }
}
