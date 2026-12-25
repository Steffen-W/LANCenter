use arboard::Clipboard;
use lancenter_core::{
    Input, Interpolator, PLAYER_SIZE, PlayerId, Position, Predictor, TICK_SECONDS, WORLD_HEIGHT,
    WORLD_WIDTH,
};
use lancenter_net::{
    EndReason, HostInfo, HostUpdate, PlayerInfo, Reachability, Session, SessionState,
};
use lancenter_update::StagedUpdate;
use macroquad::prelude::*;

use crate::ui::{Align, GOOD, MUTED, PANEL, TEXT, Ui, WARNING};

/// Farbe je Platz; die Anzahl entspricht `MAX_PLAYERS`.
const COLORS: [Color; lancenter_core::MAX_PLAYERS] = [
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

pub(crate) enum Outcome {
    Left,
    Ended(EndReason),
    /// Ein Mitspieler hat dem Host eine neuere Version geschickt.
    Install(StagedUpdate),
}

/// Laufende Runde mit Darstellung und Steuerung.
pub(crate) struct Round {
    session: Session,
    predictor: Predictor,
    interpolator: Interpolator,
    epoch: u32,
    accumulator: f32,
    last_snapshot: f64,
    copy_result: Option<Result<(), String>>,
}

impl Round {
    pub(crate) fn new(session: Session) -> Self {
        Self {
            session,
            predictor: Predictor::default(),
            interpolator: Interpolator::default(),
            epoch: 0,
            accumulator: 0.0,
            last_snapshot: get_time(),
            copy_result: None,
        }
    }

    pub(crate) fn frame(&mut self, ui: &Ui, clipboard: &mut Option<Clipboard>) -> Option<Outcome> {
        match self.session.state() {
            SessionState::Ended(reason) => return Some(Outcome::Ended(reason)),
            SessionState::Connecting => waiting(ui, "Verbindung wird aufgebaut …"),
            SessionState::Reconnecting => {
                waiting(ui, "Verbindung unterbrochen, wird wiederhergestellt …");
            }
            SessionState::Active { me, roster, epoch } => {
                self.simulate(me, epoch);
                self.draw_world(ui, me, &roster.0);
                self.draw_roster(ui, me, &roster.0);
                if let Some(info) = self.session.host_info() {
                    self.draw_invite(ui, &info, clipboard);
                }
                if let Some(update) = self.draw_update(ui) {
                    return Some(Outcome::Install(update));
                }
                if get_time() - self.last_snapshot > STALLED_AFTER {
                    ui.text("Verbindung gestört …", 640.0, 700.0, 20.0, WARNING, Align::Center);
                }
            }
        }
        let leave = ui.button(Rect::new(1110.0, 664.0, 150.0, 40.0), "Verlassen", true);
        leave.then_some(Outcome::Left)
    }

    fn simulate(&mut self, me: PlayerId, epoch: u32) {
        if epoch != self.epoch {
            self.epoch = epoch;
            self.predictor = Predictor::default();
            self.interpolator = Interpolator::default();
            self.last_snapshot = get_time();
        }
        while let Some(snapshot) = self.session.poll_snapshot() {
            // Verspätete Zustände würden die Vorhersage zurückwerfen.
            if !self.interpolator.push(&snapshot) {
                continue;
            }
            self.last_snapshot = get_time();
            if let Some(player) = snapshot.players.iter().find(|player| player.id == me) {
                self.predictor.reconcile(player.position.clamped(), snapshot.acknowledged_input);
            }
        }

        let elapsed = get_frame_time();
        self.accumulator =
            (self.accumulator + elapsed).min(MAX_STEPS_PER_FRAME as f32 * TICK_SECONDS);
        while self.accumulator >= TICK_SECONDS {
            self.accumulator -= TICK_SECONDS;
            self.session.send_input(self.predictor.advance(read_input()));
        }
        self.interpolator.advance(elapsed);
    }

    fn draw_world(&self, ui: &Ui, me: PlayerId, roster: &[PlayerInfo]) {
        ui.panel(Rect::new(0.0, 0.0, WORLD_WIDTH, WORLD_HEIGHT), Color::new(0.10, 0.12, 0.16, 1.0));
        let draw = |id: PlayerId, position: Position| {
            let half = PLAYER_SIZE / 2.0;
            let area = Rect::new(position.x - half, position.y - half, PLAYER_SIZE, PLAYER_SIZE);
            ui.panel(area, color(id));
            if id == me {
                ui.outline(area, WHITE);
            }
            if let Some(player) = roster.iter().find(|player| player.id == id) {
                ui.text(player.name.as_str(), position.x, area.y - 8.0, 15.0, TEXT, Align::Center);
            }
        };
        for player in self.interpolator.players().iter().filter(|player| player.id != me) {
            draw(player.id, player.position);
        }
        if let Some(position) = self.predictor.position(self.accumulator / TICK_SECONDS) {
            draw(me, position);
        }
    }

    fn draw_roster(&self, ui: &Ui, me: PlayerId, roster: &[PlayerInfo]) {
        ui.panel(Rect::new(12.0, 12.0, 420.0, 16.0 + roster.len() as f32 * 26.0), translucent());
        for (row, player) in roster.iter().enumerate() {
            let y = 38.0 + row as f32 * 26.0;
            ui.panel(Rect::new(24.0, y - 13.0, 14.0, 14.0), color(player.id));
            ui.text(player.name.as_str(), 48.0, y, 16.0, TEXT, Align::Left);
            let (status, status_color) = match self.session.link(player.id) {
                Some(link) if link.relayed => {
                    (format!("Relay · {} ms", link.ping.as_millis()), WARNING)
                }
                Some(link) => (format!("direkt · {} ms", link.ping.as_millis()), GOOD),
                None if player.id == me => ("du".into(), MUTED),
                None => continue,
            };
            ui.text(&status, 420.0, y, 15.0, status_color, Align::Right);
        }
    }

    /// Angebot eines Mitspielers mit neuerer Version; nur beim Host.
    fn draw_update(&self, ui: &Ui) -> Option<StagedUpdate> {
        let update = self.session.update()?;
        let panel = Rect::new(340.0, 440.0, 600.0, 170.0);
        ui.panel(panel, PANEL);
        ui.outline(panel, MUTED);
        let line = |text: &str, y, size, color| ui.text(text, 640.0, y, size, color, Align::Center);
        match update {
            HostUpdate::Offered { from, version } => {
                line(&format!("{from} bietet dir Version {version} an"), 480.0, 20.0, TEXT);
                line(
                    "Signatur geprüft. Die Runde endet, das Spiel startet neu.",
                    512.0,
                    15.0,
                    MUTED,
                );
                if ui.button(Rect::new(400.0, 540.0, 230.0, 46.0), "Aktualisieren", true) {
                    self.session.answer_update(true);
                }
                if ui.button(Rect::new(650.0, 540.0, 230.0, 46.0), "Nicht jetzt", true) {
                    self.session.answer_update(false);
                }
            }
            HostUpdate::Transferring { done, total } => {
                line("Update wird geladen …", 490.0, 20.0, TEXT);
                ui.progress(Rect::new(400.0, 520.0, 480.0, 26.0), done, total);
            }
            HostUpdate::Received => return self.session.take_update(),
            HostUpdate::Failed(error) => {
                line("Update fehlgeschlagen", 490.0, 20.0, WARNING);
                line(&error.to_string(), 525.0, 15.0, MUTED);
            }
        }
        None
    }

    fn draw_invite(&mut self, ui: &Ui, info: &HostInfo, clipboard: &mut Option<Clipboard>) {
        let ready = info.reachability != Reachability::Checking;
        ui.panel(Rect::new(828.0, 12.0, 440.0, 118.0), translucent());
        if ui.button(Rect::new(844.0, 26.0, 408.0, 46.0), "Einladung kopieren", ready) {
            self.copy_result = Some(copy(clipboard, info.invite.to_string()));
        }
        let (status, status_color) = match info.reachability {
            Reachability::Checking => ("Erreichbarkeit wird geprüft …".into(), MUTED),
            Reachability::Internet => ("Beitritt über LAN und Internet möglich".into(), GOOD),
            Reachability::PublicAddress => {
                (format!("Internet nur, wenn der Router UDP {} zulässt", info.port), WARNING)
            }
            Reachability::LanOnly => ("Nur im lokalen Netzwerk erreichbar".into(), WARNING),
        };
        ui.text(&status, 844.0, 95.0, 14.0, status_color, Align::Left);
        let (hint, hint_color) = match &self.copy_result {
            None => ("Der Code enthält deine IP-Adresse: nur privat teilen", MUTED),
            Some(Ok(())) => ("Kopiert! Jetzt z. B. in Discord einfügen", GOOD),
            Some(Err(message)) => (message.as_str(), WARNING),
        };
        ui.text(hint, 844.0, 118.0, 14.0, hint_color, Align::Left);
    }
}

fn copy(clipboard: &mut Option<Clipboard>, code: String) -> Result<(), String> {
    clipboard
        .as_mut()
        .ok_or("Die Zwischenablage ist nicht verfügbar")?
        .set_text(code)
        .map_err(|error| format!("Kopieren fehlgeschlagen: {error}"))
}

fn waiting(ui: &Ui, message: &str) {
    ui.text(message, 640.0, 360.0, 24.0, TEXT, Align::Center);
}

fn read_input() -> Input {
    let down = |a, b| is_key_down(a) || is_key_down(b);
    Input::new(
        down(KeyCode::W, KeyCode::Up),
        down(KeyCode::S, KeyCode::Down),
        down(KeyCode::A, KeyCode::Left),
        down(KeyCode::D, KeyCode::Right),
    )
}

/// Platznummern kommen aus dem Netz, daher ohne Annahme über ihren Wert.
fn color(id: PlayerId) -> Color {
    COLORS.get(usize::from(id.0)).copied().unwrap_or(WHITE)
}

fn translucent() -> Color {
    Color { a: 0.85, ..PANEL }
}
