//! Darstellung und Steuerung der Arena.

use lancenter_arena::{
    Input, Interpolator, PLAYER_SIZE, PlayerId, Position, Predictor, TICK_SECONDS, WORLD_HEIGHT,
    WORLD_WIDTH,
};
use lancenter_net::{Group, GroupView, MatchId, MatchInfo, MatchKey, Presence};
use macroquad::prelude::*;

use crate::ui::{Align, PANEL, TEXT, Ui, WARNING, presence_text};

/// Farbe je Platz; die Anzahl entspricht `MAX_PLAYERS`.
const COLORS: [Color; lancenter_arena::MAX_PLAYERS] = [
    Color::new(0.35, 0.62, 1.00, 1.0),
    Color::new(1.00, 0.45, 0.42, 1.0),
    Color::new(0.42, 0.85, 0.50, 1.0),
    Color::new(1.00, 0.80, 0.32, 1.0),
    Color::new(0.78, 0.52, 1.00, 1.0),
    Color::new(0.30, 0.85, 0.87, 1.0),
    Color::new(1.00, 0.58, 0.82, 1.0),
    Color::new(0.75, 0.78, 0.84, 1.0),
];

/// Ohne neue Daten über diese Zeit wird die Verbindung als gestört angezeigt.
const STALLED_AFTER: f64 = 1.5;
/// Nach einem Ruckler werden höchstens so viele Schritte nachgeholt.
const MAX_STEPS_PER_FRAME: u32 = 6;
/// Ab diesem Abstand zum Mauszeiger läuft die Figur mit vollem Tempo.
const BRAKING_DISTANCE: f32 = 40.0;

pub(crate) struct Arena {
    id: MatchId,
    predictor: Predictor,
    interpolator: Interpolator,
    accumulator: f32,
    /// Angefangener Anteil des nächsten Schritts, wie zuletzt dargestellt.
    alpha: f32,
    last_snapshot: f64,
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
        // Pfeiltasten steuern hier die Figur und nicht den Fokus.
        ui.canvas("Arena", Rect::new(0.0, 0.0, WORLD_WIDTH, WORLD_HEIGHT));
        let me = info.seat(view.me).map(|seat| seat.id);
        self.simulate(ui, group, me);
        self.draw_world(ui, me, info);
        draw_players(ui, view, key, info);
        if get_time() - self.last_snapshot > STALLED_AFTER {
            ui.text("Verbindung gestört …", 640.0, 700.0, 20.0, WARNING, Align::Center);
        }
    }

    fn simulate(&mut self, ui: &Ui, group: &mut Group, me: Option<PlayerId>) {
        while let Some((id, snapshot)) = group.poll_snapshot() {
            // Verspätete Zustände würden die Vorhersage zurückwerfen.
            if id != self.id || !self.interpolator.push(&snapshot) {
                continue;
            }
            self.last_snapshot = get_time();
            if let Some(player) = snapshot.players.iter().find(|player| Some(player.id) == me) {
                self.predictor.reconcile(player.position.clamped(), snapshot.acknowledged_input);
            }
        }

        let elapsed = get_frame_time();
        self.accumulator =
            (self.accumulator + elapsed).min(MAX_STEPS_PER_FRAME as f32 * TICK_SECONDS);
        while self.accumulator >= TICK_SECONDS {
            self.accumulator -= TICK_SECONDS;
            let packet = self.predictor.advance(self.read_input(ui), self.alpha);
            group.send_input(self.id, packet);
            self.alpha = 0.0;
        }
        self.alpha = self.accumulator / TICK_SECONDS;
        self.interpolator.advance(elapsed);
    }

    /// Tasten haben Vorrang. Sonst läuft die Figur zum Mauszeiger, solange die linke
    /// Maustaste gedrückt ist.
    fn read_input(&self, ui: &Ui) -> Input {
        let down = |a, b| is_key_down(a) || is_key_down(b);
        let keys = Input::new(
            down(KeyCode::W, KeyCode::Up),
            down(KeyCode::S, KeyCode::Down),
            down(KeyCode::A, KeyCode::Left),
            down(KeyCode::D, KeyCode::Right),
        );
        if keys != Input::default() || !is_mouse_button_down(MouseButton::Left) {
            return keys;
        }
        let Some(position) = self.predictor.position(0.0) else { return keys };
        let way = ui.pointer() - vec2(position.x, position.y);
        // Kurz vor dem Ziel wird sie langsamer, statt darüber hinauszuschießen.
        let input = way / BRAKING_DISTANCE;
        Input::towards(input.x, input.y)
    }

    fn draw_world(&self, ui: &Ui, me: Option<PlayerId>, info: &MatchInfo) {
        ui.panel(Rect::new(0.0, 0.0, WORLD_WIDTH, WORLD_HEIGHT), Color::new(0.10, 0.12, 0.16, 1.0));
        let draw = |id: PlayerId, position: Position| {
            let half = PLAYER_SIZE / 2.0;
            let area = Rect::new(position.x - half, position.y - half, PLAYER_SIZE, PLAYER_SIZE);
            ui.panel(area, color(id));
            if Some(id) == me {
                ui.outline(area, WHITE);
            }
            if let Some(seat) = info.players.iter().find(|seat| seat.id == id) {
                ui.text(seat.name.as_str(), position.x, area.y - 8.0, 15.0, TEXT, Align::Center);
            }
        };
        for player in self.interpolator.players().iter().filter(|player| Some(player.id) != me) {
            draw(player.id, player.position);
        }
        if let Some(me) = me
            && let Some(position) = self.predictor.position(self.alpha)
        {
            draw(me, position);
        }
    }
}

fn draw_players(ui: &Ui, view: &GroupView, key: MatchKey, info: &MatchInfo) {
    let height = 16.0 + info.players.len() as f32 * 26.0;
    ui.panel(Rect::new(12.0, 12.0, 420.0, height), Color { a: 0.85, ..PANEL });
    for (row, seat) in info.players.iter().enumerate() {
        let y = 38.0 + row as f32 * 26.0;
        ui.panel(Rect::new(24.0, y - 13.0, 14.0, 14.0), color(seat.id));
        ui.text(seat.name.as_str(), 48.0, y, 16.0, TEXT, Align::Left);
        // Fürs Spielgefühl zählt nur der Weg zu dem, der das Spiel ausrichtet.
        let presence = view.member(seat.member).map(|member| member.presence);
        let relevant = key.starter == view.me || seat.member == key.starter;
        if let Some(presence) = presence.filter(|&p| relevant || p == Presence::Me) {
            let (status, color) = presence_text(presence);
            ui.text(&status, 420.0, y, 15.0, color, Align::Right);
        }
    }
}

/// Platznummern kommen aus dem Netz, daher ohne Annahme über ihren Wert.
fn color(id: PlayerId) -> Color {
    COLORS.get(usize::from(id.0)).copied().unwrap_or(WHITE)
}
