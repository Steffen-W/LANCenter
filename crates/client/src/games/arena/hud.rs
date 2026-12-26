//! Tafeln und Texte über dem Spielfeld: Spielstand, Zeit, Ergebnis einer Runde.

use lancenter_arena::{
    ExtraKind, Level, PAUSE_TICKS, Phase, PlayerId, PlayerState, State, TICK_SECONDS,
};
use lancenter_net::{GroupView, MatchInfo, MatchKey, Presence};
use macroquad::prelude::*;

use super::{
    effects::{Effects, NOTE_SECONDS, extra_color, seat},
    layout::{FIELD_MIDDLE, SIDEBAR},
    render::Scenery,
};
use crate::{
    scene::{
        Stage, ease_out,
        palette::{self, FIELD, GOOD, MUTED, SHADOW, TEXT, WARNING},
    },
    ui::{Align, Ui, presence_text},
};

/// Höhe einer Zeile des Spielstands. Acht Mitspieler passen so samt allem anderen in die Spalte.
const ROW: f32 = 38.0;
/// Höhe einer Zeile, mit der der Starter Bots holt oder wegschickt.
const CONTROL: f32 = 26.0;
/// Abstand zwischen den Tafeln und vom Rand einer Tafel zu ihrem Inhalt.
const GAP: f32 = 12.0;
const PADDING: f32 = 14.0;
/// In den letzten Sekunden einer Runde warnt die Uhr.
const HURRY_SECONDS: f32 = 30.0;

/// Wer spielt und wie es steht.
pub(super) struct Table<'a> {
    pub view: &'a GroupView,
    pub key: MatchKey,
    pub info: &'a MatchInfo,
    /// `None` vor dem ersten Zustand.
    pub state: Option<&'a State>,
    /// Der eigene Platz; `None` für Zuschauer.
    pub me: Option<PlayerId>,
}

impl Table<'_> {
    fn mine(&self) -> Option<&PlayerState> {
        self.state?.player(self.me?)
    }

    fn name(&self, id: PlayerId) -> &str {
        self.info.players.iter().find(|seat| seat.id == id).map_or("?", |seat| seat.name.as_str())
    }
}

/// Was der Starter mit einem Klick an den Bots ändern will.
#[derive(Debug, Clone, Copy)]
pub(super) enum Wish {
    AddBot(Level),
    RemoveBot,
}

fn level_name(level: Level) -> &'static str {
    match level {
        Level::Easy => "leicht",
        Level::Medium => "mittel",
        Level::Hard => "schwer",
    }
}

/// Die Spalte rechts neben dem Feld: Zeit, Spielstand, eigene Ausstattung.
pub(super) fn sidebar(ui: &Ui, table: &Table) -> Option<Wish> {
    let mut top = SIDEBAR.y;
    top = clock(ui, table, top) + GAP;
    let (bottom, wish) = scores(ui, table, top);
    top = bottom + GAP;
    let Some(mine) = table.mine() else {
        // Vor dem ersten Zustand ist noch offen, ob man mitspielt.
        if table.me.is_none() && table.state.is_some() {
            let middle = SIDEBAR.x + SIDEBAR.w / 2.0;
            ui.text("Du siehst zu", middle, top + 22.0, 15.0, MUTED, Align::Center);
        }
        return wish;
    };
    equipment(ui, mine, top);
    let hint = |text, y| ui.text(text, SIDEBAR.x + PADDING, y, 13.0, MUTED, Align::Left);
    hint("WASD, Pfeile oder Maus halten: laufen", SIDEBAR.bottom() - 26.0);
    hint("Leertaste oder Rechtsklick: Bombe", SIDEBAR.bottom() - 6.0);
    wish
}

/// Restzeit der Runde. Liefert wie alle Tafeln die Höhe ihrer Unterkante.
fn clock(ui: &Ui, table: &Table, top: f32) -> f32 {
    let area = Rect::new(SIDEBAR.x, top, SIDEBAR.w, 96.0);
    let middle = area.x + area.w / 2.0;
    ui.card(area);
    let title = |text: &str| ui.text(text, middle, top + 28.0, 14.0, MUTED, Align::Center);
    let large = |text: &str, color| ui.text(text, middle, top + 72.0, 36.0, color, Align::Center);
    let small = |text: &str| ui.text(text, middle, top + 76.0, 13.0, MUTED, Align::Center);
    let medium = |text: &str| ui.text(text, middle, top + 54.0, 22.0, TEXT, Align::Center);
    match table.state.map(|state| state.phase) {
        None => {
            title("Bombenarena");
            medium("Einen Moment …");
        }
        Some(Phase::Free) => {
            title("Bombenarena");
            medium("Freies Spiel");
            small("Ab zwei Spielern geht es um Punkte");
        }
        Some(phase @ Phase::Playing { .. }) => {
            title("Bombenarena");
            let seconds = phase.seconds_left().unwrap_or_default();
            let whole = seconds.ceil() as u32;
            let color = if seconds <= HURRY_SECONDS { WARNING } else { TEXT };
            large(&format!("{}:{:02}", whole / 60, whole % 60), color);
        }
        Some(Phase::Over { .. }) => {
            title("Bombenarena");
            medium("Runde vorbei");
            small("Gleich geht es weiter");
        }
    }
    area.bottom()
}

/// Spielstand und darunter, nur beim Starter, die Zeilen für Bots.
fn scores(ui: &Ui, table: &Table, top: f32) -> (f32, Option<Wish>) {
    let rows = table.info.players.len() as f32;
    let hosting = table.key.starter == table.view.me;
    let add = hosting && !table.info.is_crowded();
    let remove = hosting && table.info.players.iter().any(|seat| seat.bot().is_some());
    let controls = f32::from(u8::from(add) + u8::from(remove)) * CONTROL;
    let area = Rect::new(SIDEBAR.x, top, SIDEBAR.w, 40.0 + rows * ROW + 8.0 + controls);
    ui.card(area);
    ui.text("Spieler", area.x + PADDING, top + 27.0, 14.0, MUTED, Align::Left);
    let counted = table.state.is_some_and(|state| state.phase != Phase::Free);
    if counted {
        ui.text("Siege", area.right() - PADDING, top + 27.0, 14.0, MUTED, Align::Right);
    }
    let winner = table.state.and_then(|state| match state.phase {
        Phase::Over { winner, .. } => winner,
        _ => None,
    });
    for (row, place) in table.info.players.iter().enumerate() {
        let y = top + 40.0 + row as f32 * ROW;
        let player = table.state.and_then(|state| state.player(place.id));
        let own = Some(place.id) == table.me;
        if own {
            ui.panel(Rect::new(area.x + 6.0, y, area.w - 12.0, ROW - 4.0), FIELD);
        }
        // Wer raus ist oder erst zur nächsten Runde dazukommt, tritt zurück.
        let out = counted && player.is_some_and(|player| !player.alive);
        let color = palette::seat(seat(place.id));
        let swatch = Rect::new(area.x + PADDING, y + 6.0, 14.0, 14.0);
        ui.panel(swatch, if out { palette::mix(color, FIELD, 0.75) } else { color });
        let left = swatch.right() + 10.0;
        let tone = if out { MUTED } else { TEXT };
        ui.text(place.name.as_str(), left, y + 18.0, 15.0, tone, Align::Left);
        // Fürs Spielgefühl zählt nur der Weg zu dem, der das Spiel ausrichtet.
        let member = place.member();
        let presence = member.and_then(|id| table.view.member(id)).map(|member| member.presence);
        let relevant = hosting || member == Some(table.key.starter);
        let status = if let Some(level) = place.bot() {
            Some((format!("Computer, {}", level_name(level)), MUTED))
        } else if out {
            Some(("wartet auf die nächste Runde".into(), MUTED))
        } else {
            presence.filter(|&p| relevant || p == Presence::Me).map(presence_text)
        };
        if let Some((status, color)) = status {
            ui.text(&status, left, y + 32.0, 11.0, color, Align::Left);
        }
        if let Some(player) = player.filter(|_| counted) {
            let tone = match winner {
                Some(winner) if winner == place.id => GOOD,
                _ if out => MUTED,
                _ => TEXT,
            };
            let score = player.score.to_string();
            ui.text(&score, area.right() - PADDING - 4.0, y + 25.0, 20.0, tone, Align::Right);
        }
    }

    let mut wish = None;
    let mut line = top + 40.0 + rows * ROW + 20.0;
    if add {
        ui.text("Bot hinzufügen:", area.x + PADDING, line, 12.0, MUTED, Align::Left);
        // Ein Klick auf die Stufe holt ihn; so braucht die Wahl keinen eigenen Schalter.
        for (level, x) in Level::ALL.into_iter().zip([113.0, 158.0, 206.0]) {
            if ui.link(area.x + x, line, level_name(level)) {
                wish = Some(Wish::AddBot(level));
            }
        }
        line += CONTROL;
    }
    if remove && ui.link(area.x + PADDING, line, "Bot entfernen") {
        wish = Some(Wish::RemoveBot);
    }
    (area.bottom(), wish)
}

/// Was die eigene Figur gesammelt hat, in den Farben der Extras auf dem Feld.
fn equipment(ui: &Ui, mine: &PlayerState, top: f32) {
    let area = Rect::new(SIDEBAR.x, top, SIDEBAR.w, 78.0);
    ui.card(area);
    let items = [
        (ExtraKind::Bomb, "Bomben", mine.bombs),
        (ExtraKind::Range, "Reichweite", mine.range),
        (ExtraKind::Speed, "Tempo", mine.speed_extras.saturating_add(1)),
    ];
    let width = (area.w - 2.0 * PADDING) / items.len() as f32;
    for (column, (kind, label, value)) in items.into_iter().enumerate() {
        let middle = area.x + PADDING + (column as f32 + 0.5) * width;
        ui.dot(vec2(middle - 16.0, top + 28.0), extra_color(kind));
        ui.text(&value.to_string(), middle - 4.0, top + 36.0, 22.0, TEXT, Align::Left);
        ui.text(label, middle, top + 60.0, 12.0, MUTED, Align::Center);
    }
}

/// Namen über den Figuren und Texte, die von aufgesammelten Extras aufsteigen.
pub(super) fn labels(ui: &Ui, stage: &Stage, table: &Table, scenery: &Scenery, effects: &Effects) {
    for place in &table.info.players {
        let Some(figure) = scenery.figure(place.id).filter(|figure| figure.shown) else { continue };
        let Some(at) = stage.project(figure.place + Vec3::Y * 1.3) else { continue };
        let own = Some(place.id) == table.me;
        let color = palette::mix(palette::seat(seat(place.id)), TEXT, if own { 1.0 } else { 0.5 });
        outlined(ui, place.name.as_str(), at, 14.0, color);
    }
    for note in effects.notes() {
        let progress = note.age / NOTE_SECONDS;
        let rise = Vec3::Y * 0.8 * ease_out(progress);
        let Some(at) = stage.project(note.position + rise) else { continue };
        let fade = 1.0 - progress * progress;
        outlined(ui, note.text, at, 16.0, palette::with_alpha(note.color, fade));
    }
}

/// Text mit dunklem Saum, damit er vor jedem Hintergrund lesbar bleibt.
fn outlined(ui: &Ui, text: &str, at: Vec2, size: f32, color: Color) {
    let dark = palette::with_alpha(SHADOW, 0.75 * color.a);
    for (dx, dy) in [(-1.0, 0.0), (1.0, 0.0), (0.0, 1.5)] {
        ui.text(text, at.x + dx, at.y + dy, size, dark, Align::Center);
    }
    ui.text(text, at.x, at.y, size, color, Align::Center);
}

/// Ergebnis einer Runde, groß über dem Feld, bis die nächste beginnt.
pub(super) fn banner(ui: &Ui, table: &Table) {
    let Some(Phase::Over { winner, ticks_left }) = table.state.map(|state| state.phase) else {
        return;
    };
    let shown = f32::from(PAUSE_TICKS.saturating_sub(ticks_left)) * TICK_SECONDS;
    // Die Tafel rutscht von oben an ihren Platz.
    let top = 262.0 - 30.0 * (1.0 - ease_out(shown / 0.3));
    let area = Rect::new(FIELD_MIDDLE - 270.0, top, 540.0, 124.0);
    ui.card(area);
    let (text, color) = match winner {
        Some(winner) if Some(winner) == table.me => ("Du gewinnst die Runde!".into(), GOOD),
        Some(winner) => {
            let color = palette::mix(palette::seat(seat(winner)), TEXT, 0.25);
            (format!("{} gewinnt die Runde", table.name(winner)), color)
        }
        None => ("Unentschieden".into(), TEXT),
    };
    if winner.is_some() {
        ui.outline(area, color);
    }
    ui.text(&text, FIELD_MIDDLE, top + 56.0, 30.0, color, Align::Center);
    let seconds = (f32::from(ticks_left) * TICK_SECONDS).ceil() as u32;
    let next = format!("Nächste Runde in {seconds} …");
    ui.text(&next, FIELD_MIDDLE, top + 94.0, 16.0, MUTED, Align::Center);
}

/// Schmale Tafel am oberen Rand des Felds für das, was man sonst übersähe.
pub(super) fn notice(ui: &Ui, table: &Table, stalled: bool) {
    let waiting = table.state.is_some_and(|state| matches!(state.phase, Phase::Playing { .. }))
        && table.mine().is_some_and(|mine| !mine.alive);
    let (text, color, width) = if stalled {
        ("Verbindung gestört …", WARNING, 250.0)
    } else if table.state.is_none() {
        ("Warte auf das Spiel …", MUTED, 250.0)
    } else if waiting {
        ("Du bist raus. In der nächsten Runde spielst du wieder mit.", TEXT, 500.0)
    } else {
        return;
    };
    ui.card(Rect::new(FIELD_MIDDLE - width / 2.0, 14.0, width, 38.0));
    ui.text(text, FIELD_MIDDLE, 39.0, 16.0, color, Align::Center);
}
