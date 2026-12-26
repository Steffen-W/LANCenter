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

use lancenter_arena::{Input, Interpolator, PlayerId, Position, Predictor, TICK_SECONDS};
use lancenter_net::{Group, GroupView, MatchId, MatchInfo, MatchKey};
use macroquad::prelude::*;

use self::{
    effects::Effects,
    hud::{Table, Wish},
    render::{Scenery, Shot},
};
use crate::{scene::Stage, ui::Ui};

/// Ohne neue Daten über diese Zeit wird die Verbindung als gestört angezeigt.
const STALLED_AFTER: f64 = 1.5;
/// Nach einem Ruckler werden höchstens so viele Schritte nachgeholt.
const MAX_STEPS_PER_FRAME: u32 = 6;

pub(crate) struct Arena {
    id: MatchId,
    predictor: Predictor,
    interpolator: Interpolator,
    accumulator: f32,
    /// Angefangener Anteil des nächsten Schritts, wie zuletzt dargestellt.
    alpha: f32,
    last_snapshot: f64,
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
            interpolator: Interpolator::default(),
            accumulator: 0.0,
            alpha: 0.0,
            last_snapshot: get_time(),
            bomb_wanted: false,
            goal: None,
            effects: Effects::default(),
            scenery: Scenery::default(),
        }
    }

    pub(crate) fn id(&self) -> MatchId {
        self.id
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
        self.simulate(group, me);

        let world = self.interpolator.state();
        if let Some(world) = world {
            let players = self.interpolator.players();
            let own = self.predictor.position(self.alpha);
            let seconds = get_frame_time();
            let near = own.filter(|_| me.is_some()).map(layout::ground);
            self.effects.observe(&mut stage, world, me, near, seconds);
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

        let table = Table { view, key, info, state: world, me };
        hud::labels(ui, &stage, &table, &self.scenery, &self.effects);
        drop(stage);
        match hud::sidebar(ui, &table) {
            Some(Wish::AddBot(level)) => group.add_bot(level),
            Some(Wish::RemoveBot) => group.remove_bot(),
            None => {}
        }
        hud::banner(ui, &table);
        hud::notice(ui, &table, get_time() - self.last_snapshot > STALLED_AFTER);
    }

    /// Merkt sich, was Tastatur und Maus in diesem Bild verlangen. Zuschauer steuern nichts.
    fn read_controls(&mut self, ui: &Ui, stage: &Stage, me: Option<PlayerId>) {
        if me.is_none() {
            (self.bomb_wanted, self.goal) = (false, None);
            return;
        }
        self.bomb_wanted |=
            is_key_pressed(KeyCode::Space) || is_mouse_button_pressed(MouseButton::Right);
        // Ein Klick auf die Tafeln daneben gilt den Schaltflächen dort.
        self.goal = (is_mouse_button_down(MouseButton::Left)
            && layout::field_area(stage).contains(ui.pointer()))
        .then(|| stage.pick_ground(ui.pointer()))
        .flatten()
        .map(layout::position);
    }

    fn simulate(&mut self, group: &mut Group, me: Option<PlayerId>) {
        while let Some((id, snapshot)) = group.poll_snapshot() {
            // Verspätete Zustände würden die Vorhersage zurückwerfen.
            if id != self.id || !self.interpolator.push(&snapshot) {
                continue;
            }
            self.last_snapshot = get_time();
            if let Some(me) = me {
                self.predictor.reconcile(me, &snapshot);
            }
        }

        let elapsed = get_frame_time();
        self.accumulator =
            (self.accumulator + elapsed).min(MAX_STEPS_PER_FRAME as f32 * TICK_SECONDS);
        while self.accumulator >= TICK_SECONDS {
            self.accumulator -= TICK_SECONDS;
            if me.is_some() {
                // Nur die erste Eingabe nach dem Druck legt die Bombe.
                let input = self.read_input().with_bomb(std::mem::take(&mut self.bomb_wanted));
                group.send_input(self.id, self.predictor.advance(input, self.alpha));
            }
            self.alpha = 0.0;
        }
        self.alpha = self.accumulator / TICK_SECONDS;
        self.interpolator.advance(elapsed);
    }

    /// Tasten haben Vorrang. Sonst läuft die Figur zum Mauszeiger, solange die linke
    /// Maustaste gedrückt ist.
    fn read_input(&self) -> Input {
        let down = |a, b| is_key_down(a) || is_key_down(b);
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
