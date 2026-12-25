//! Darstellung und Bedienung von „Vier gewinnt“.

use lancenter_games::{COLUMNS, ConnectFour, Move, ROWS, Side, Status};
use lancenter_net::{Group, GroupView, MatchInfo, Presence};
use macroquad::prelude::*;

use crate::ui::{Align, BACKGROUND, GOOD, MUTED, PANEL, TEXT, Ui, WARNING};

const CELL: f32 = 84.0;
const RADIUS: f32 = 34.0;
const LEFT: f32 = (1280.0 - COLUMNS as f32 * CELL) / 2.0;
const TOP: f32 = 110.0;
const BOARD: Color = Color::new(0.16, 0.30, 0.62, 1.0);
const BOARD_HOVER: Color = Color::new(0.20, 0.36, 0.72, 1.0);
/// So lange fällt ein Stein.
const FALL_SECONDS: f64 = 0.28;

const COLUMN_KEYS: [KeyCode; COLUMNS as usize] = [
    KeyCode::Key1,
    KeyCode::Key2,
    KeyCode::Key3,
    KeyCode::Key4,
    KeyCode::Key5,
    KeyCode::Key6,
    KeyCode::Key7,
];

pub(crate) struct ConnectFourScreen {
    /// Zuletzt gefallener Stein und seit wann er fällt.
    last: Option<(u8, u8)>,
    since: f64,
    /// Mit der Tastatur gewählte Spalte.
    column: u8,
}

impl Default for ConnectFourScreen {
    fn default() -> Self {
        Self { last: None, since: 0.0, column: COLUMNS / 2 }
    }
}

impl ConnectFourScreen {
    pub(crate) fn frame(
        &mut self,
        ui: &Ui,
        group: &Group,
        view: &GroupView,
        info: &MatchInfo,
        (game, status): (&ConnectFour, Status),
    ) {
        if game.last() != self.last {
            self.last = game.last();
            self.since = get_time();
            ui.animate();
        }
        let mine = info.side(view.me);
        let ready = info.is_full();
        let my_turn = ready && matches!(status, Status::Turn(side) if Some(side) == mine);

        headline(ui, view, info, status);
        for side in [Side::One, Side::Two] {
            player(ui, view, info, side, ready && status == Status::Turn(side));
        }
        let over = !matches!(status, Status::Turn(_));
        // Auch beim Warten angemeldet, damit der Fokus nicht auf „Zurück“ springt.
        let (selected, chosen) =
            if mine.is_some() && !over { self.choose(ui) } else { (None, false) };
        let settled = get_time() - self.since > FALL_SECONDS;
        let playable =
            selected.filter(|&column| my_turn && settled && game.landing_row(column).is_some());
        self.draw_board(ui, game, playable.zip(mine));
        if mine.is_some() && !over && ui.by_keyboard() {
            draw_column_numbers(ui, self.column);
        }
        if let Some(column) = playable
            && chosen
        {
            group.play(Move::ConnectFour { column });
        }
        if ready
            && mine.is_some()
            && over
            && ui.button(Rect::new(540.0, 648.0, 200.0, 46.0), "Nochmal", true)
        {
            group.rematch();
        }
    }

    /// Gewählte Spalte und ob dort ein Stein hinein soll. Mit der Tastatur geht das
    /// über Pfeiltasten und Eingabe oder direkt mit den Ziffern.
    fn choose(&mut self, ui: &Ui) -> (Option<u8>, bool) {
        let area = Rect::new(LEFT, TOP, f32::from(COLUMNS) * CELL, f32::from(ROWS) * CELL);
        let board = ui.canvas("Spielbrett", area);
        if let Some((column, _)) = (0..COLUMNS).zip(COLUMN_KEYS).find(|&(_, k)| is_key_pressed(k)) {
            self.column = column;
            return (Some(column), true);
        }
        if ui.by_keyboard() {
            if board.focused && is_key_pressed(KeyCode::Left) {
                self.column = self.column.saturating_sub(1);
            }
            if board.focused && is_key_pressed(KeyCode::Right) {
                self.column = (self.column + 1).min(COLUMNS - 1);
            }
            return (board.focused.then_some(self.column), board.activated);
        }
        let hovered = (0..COLUMNS).find(|&column| ui.hovered(column_area(column)));
        (hovered, hovered.is_some_and(|column| ui.clicked(column_area(column))))
    }

    fn draw_board(&self, ui: &Ui, game: &ConnectFour, preview: Option<(u8, Side)>) {
        let (width, height) = (f32::from(COLUMNS) * CELL, f32::from(ROWS) * CELL);
        ui.panel(Rect::new(LEFT - 8.0, TOP - 8.0, width + 16.0, height + 16.0), BOARD);
        if let Some((column, _)) = preview {
            ui.panel(Rect::new(center(column, 0).x - CELL / 2.0, TOP, CELL, height), BOARD_HOVER);
        }
        let winning = game.winning_line();
        let cells = || (0..COLUMNS).flat_map(|column| (0..ROWS).map(move |row| (column, row)));
        // Erst alle Löcher, damit keines einen fallenden Stein verdeckt.
        for (column, row) in cells() {
            ui.circle(center(column, row), RADIUS, BACKGROUND);
        }
        for (column, row) in cells() {
            let position = center(column, row);
            let Some(side) = game.disc(column, row) else { continue };
            let mut shown = position;
            if self.last == Some((column, row)) {
                let progress = ((get_time() - self.since) / FALL_SECONDS).min(1.0) as f32;
                let start = center(column, ROWS - 1).y;
                shown.y = start + (position.y - start) * progress * progress;
            }
            ui.circle(shown, RADIUS, color(side));
            if winning.is_some_and(|line| line.contains(&(column, row))) {
                ui.ring(shown, RADIUS, WHITE);
            }
        }
        if let Some((column, side)) = preview
            && let Some(row) = game.landing_row(column)
        {
            ui.circle(center(column, row), RADIUS, Color { a: 0.35, ..color(side) });
        }
    }
}

/// Die Ziffern, mit denen sich ein Stein direkt einwerfen lässt.
fn draw_column_numbers(ui: &Ui, selected: u8) {
    for column in 0..COLUMNS {
        let color = if column == selected { TEXT } else { MUTED };
        let x = center(column, 0).x;
        ui.text(&(column + 1).to_string(), x, TOP - 14.0, 16.0, color, Align::Center);
    }
}

fn headline(ui: &Ui, view: &GroupView, info: &MatchInfo, status: Status) {
    let mine = info.side(view.me);
    let name = |side| info.player(side).map_or("?", |seat| seat.name.as_str());
    let away = |side| {
        let member = info.player(side).and_then(|seat| view.member(seat.member));
        member.is_some_and(|member| !matches!(member.presence, Presence::Me | Presence::Online(_)))
    };
    let absent = [Side::One, Side::Two].into_iter().find(|&side| away(side));
    let (text, color) = match status {
        _ if !info.is_full() => ("Warte auf jemanden, der mitspielt …".into(), MUTED),
        Status::Won(side) if Some(side) == mine => ("Du hast gewonnen!".into(), GOOD),
        Status::Won(side) => (format!("{} hat gewonnen", name(side)), TEXT),
        Status::Draw => ("Unentschieden".into(), TEXT),
        Status::Turn(_) if absent.is_some() => {
            let name = absent.map_or("?", name);
            (format!("Verbindung zu {name} unterbrochen, einen Moment …"), WARNING)
        }
        Status::Turn(side) if Some(side) == mine => ("Du bist am Zug".into(), GOOD),
        Status::Turn(side) => (format!("{} ist am Zug", name(side)), TEXT),
    };
    ui.text(&text, 640.0, 64.0, 28.0, color, Align::Center);
}

/// Spieler links und rechts neben dem Brett.
fn player(ui: &Ui, view: &GroupView, info: &MatchInfo, side: Side, active: bool) {
    let x = match side {
        Side::One => 40.0,
        Side::Two => 990.0,
    };
    let area = Rect::new(x, 300.0, 250.0, 120.0);
    ui.panel(area, PANEL);
    if active {
        ui.outline(area, color(side));
    }
    let middle = x + area.w / 2.0;
    ui.circle(vec2(middle, 336.0), 18.0, color(side));
    let seat = info.player(side);
    let name = seat.map_or("noch frei", |seat| seat.name.as_str());
    ui.text(name, middle, 384.0, 18.0, if seat.is_some() { TEXT } else { MUTED }, Align::Center);
    if seat.is_some_and(|seat| seat.member == view.me) {
        ui.text("du", middle, 406.0, 14.0, MUTED, Align::Center);
    }
}

fn column_area(column: u8) -> Rect {
    Rect::new(LEFT + f32::from(column) * CELL, TOP, CELL, f32::from(ROWS) * CELL)
}

/// Mittelpunkt eines Felds; Reihe 0 liegt unten.
fn center(column: u8, row: u8) -> Vec2 {
    vec2(
        LEFT + (f32::from(column) + 0.5) * CELL,
        TOP + (f32::from(ROWS) - f32::from(row) - 0.5) * CELL,
    )
}

fn color(side: Side) -> Color {
    match side {
        Side::One => Color::new(0.95, 0.33, 0.32, 1.0),
        Side::Two => Color::new(1.00, 0.82, 0.25, 1.0),
    }
}
