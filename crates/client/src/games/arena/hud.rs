//! Tafeln und Texte über dem Spielfeld: Spielstand, Zeit, Ergebnis einer Runde.

use lancenter_arena::{ExtraKind, PAUSE_TICKS, Phase, PlayerId, PlayerState, State, TICK_SECONDS};
use lancenter_net::{GroupView, MatchInfo, MatchKey};
use macroquad::prelude::*;

use super::{
    effects::{Effects, NOTE_SECONDS, extra_color, seat},
    render::Scenery,
};
use crate::{
    games::realtime::{BotControls, FIELD_MIDDLE, SIDEBAR, Wish, connection, level_name},
    scene::{
        Stage, ease_out,
        palette::{self, FIELD, GOOD, MUTED, TEXT, WARNING},
    },
    ui::{Align, Ui},
};

/// Höhe einer Zeile des Spielstands. Acht Mitspieler passen so samt allem anderen in die Spalte.
const ROW: f32 = 38.0;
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
    /// Ob man für die Runde bereit ist, wie zuletzt gedrückt.
    pub ready: bool,
}

/// Was vor dem Start gedrückt wurde.
pub(super) enum Call {
    /// Bereit oder doch nicht.
    Ready,
    /// Nur vom Starter: nicht länger warten.
    Begin,
}

impl Table<'_> {
    fn mine(&self) -> Option<&PlayerState> {
        self.state?.player(self.me?)
    }

    fn name(&self, id: PlayerId) -> &str {
        self.info.players.iter().find(|seat| seat.id == id).map_or("?", |seat| seat.name.as_str())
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
        Some(Phase::Waiting) => {
            title("Bombenarena");
            medium("Alle bereit?");
            small("Wer als Letzter übrig bleibt, gewinnt");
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

/// Spielstand und darunter, nur beim Starter und zwischen den Runden, die Zeilen für Bots.
fn scores(ui: &Ui, table: &Table, top: f32) -> (f32, Option<Wish>) {
    let rows = table.info.players.len() as f32;
    let running = table.state.is_some_and(|state| state.phase.is_running());
    let waiting = table.state.is_some_and(|state| state.phase == Phase::Waiting);
    let controls = BotControls::new(table.view, table.key, table.info, running);
    let area = Rect::new(SIDEBAR.x, top, SIDEBAR.w, 40.0 + rows * ROW + 8.0 + controls.height());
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
        let status = if let Some(player) = player.filter(|_| waiting) {
            let ready = ("bereit".into(), GOOD);
            Some(if player.ready { ready } else { ("noch nicht bereit".into(), WARNING) })
        } else if let Some(level) = place.bot() {
            Some((format!("Computer, {}", level_name(level)), MUTED))
        } else if out {
            Some(("wartet auf die nächste Runde".into(), MUTED))
        } else {
            connection(table.view, table.key, place)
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

    let wish = controls.show(ui, top + 40.0 + rows * ROW);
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
        ui.outlined_text(place.name.as_str(), at, 14.0, color);
    }
    for note in effects.notes() {
        let progress = note.age / NOTE_SECONDS;
        let rise = Vec3::Y * 0.8 * ease_out(progress);
        let Some(at) = stage.project(note.position + rise) else { continue };
        let fade = 1.0 - progress * progress;
        ui.outlined_text(note.text, at, 16.0, palette::with_alpha(note.color, fade));
    }
}

/// Bereitschaft vor und Ergebnis nach einer Runde, groß über dem Feld.
pub(super) fn banner(ui: &Ui, table: &Table) -> Option<Call> {
    let state = table.state?;
    match state.phase {
        Phase::Waiting => return muster(ui, table, state),
        Phase::Over { winner, ticks_left } => result(ui, table, winner, ticks_left),
        Phase::Free | Phase::Playing { .. } => {}
    }
    None
}

/// Tafel vor dem Start: wer noch fehlt, und der Knopf, mit dem man sich bereit meldet. Sie
/// steht mitten im Feld, wo sie keinen Startplatz verdeckt.
fn muster(ui: &Ui, table: &Table, state: &State) -> Option<Call> {
    let area = Rect::new(FIELD_MIDDLE - 190.0, 254.0, 380.0, 190.0);
    ui.card(area);
    ui.text("Alle bereit?", FIELD_MIDDLE, area.y + 38.0, 26.0, TEXT, Align::Center);
    let all = state.players.len();
    let ready = state.players.iter().filter(|player| player.ready).count();
    let count = format!("{ready} von {all} sind bereit");
    ui.text(&count, FIELD_MIDDLE, area.y + 62.0, 15.0, MUTED, Align::Center);
    table.mine()?;
    let label = if table.ready { "Doch nicht (B)" } else { "Bereit (B)" };
    let button = Rect::new(FIELD_MIDDLE - 110.0, area.y + 78.0, 220.0, 44.0);
    let pressed = ui.button(button, label, true).then_some(Call::Ready);
    let missing = state.players.iter().filter(|player| !player.ready);
    let others: Vec<_> =
        missing.filter(|p| Some(p.id) != table.me).map(|p| table.name(p.id)).collect();
    if ready < all {
        let whom = if others.is_empty() { "dich".into() } else { others.join(", ") };
        let line = ui.shortened(&format!("Warten auf {whom}"), area.w - 40.0, 14.0);
        ui.text(&line, FIELD_MIDDLE, area.y + 146.0, 14.0, MUTED, Align::Center);
    }
    // Damit jemand, der gerade nicht da ist, nicht alle aufhält.
    let begin = table.key.starter == table.view.me && table.ready && ready < all;
    let begin = begin && ui.link(FIELD_MIDDLE - 78.0, area.y + 172.0, "Nicht länger warten");
    pressed.or(begin.then_some(Call::Begin))
}

/// Sieger einer Runde, bis die Pause vorbei ist.
fn result(ui: &Ui, table: &Table, winner: Option<PlayerId>, ticks_left: u16) {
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
