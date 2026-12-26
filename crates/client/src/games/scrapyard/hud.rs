//! Tafeln und Texte über dem Hof: Welle, Spielstand, eigene Ausrüstung, Hinweise.

use lancenter_net::{GroupView, MatchInfo, MatchKey};
use lancenter_scrapyard::{
    EnemyKind, GRENADES, PLAYER_HEALTH, Phase, PlayerId, PlayerState, STREAK_TICKS, State,
    TICK_SECONDS, Upgrade, Weapon,
};
use macroquad::prelude::*;

use super::{
    effects::{Effects, NOTE_SECONDS, seat, weapon_name},
    records::Records,
    render::Scenery,
};
use crate::{
    games::realtime::{FIELD_MIDDLE, SIDEBAR, connection},
    scene::{
        Stage, ease_out,
        palette::{self, ACCENT, EMBER, FIELD, GOOD, MUTED, TEXT, WARNING},
    },
    ui::{Align, Ui},
};

const ROW: f32 = 32.0;
const GAP: f32 = 12.0;
const PADDING: f32 = 14.0;

/// Wer spielt und wie es steht.
pub(super) struct Table<'a> {
    pub view: &'a GroupView,
    pub key: MatchKey,
    pub info: &'a MatchInfo,
    /// `None` vor dem ersten Zustand.
    pub state: Option<&'a State>,
    /// Der eigene Platz; `None` für Zuschauer.
    pub me: Option<PlayerId>,
    /// Gewählte Waffe; der Zustand hinkt ihr kurz hinterher.
    pub selected: Weapon,
}

impl Table<'_> {
    fn mine(&self) -> Option<&PlayerState> {
        self.state?.player(self.me?)
    }
}

/// Die Spalte rechts neben dem Feld.
pub(super) fn sidebar(ui: &Ui, table: &Table) {
    let mut top = SIDEBAR.y;
    top = wave(ui, table, top) + GAP;
    top = scores(ui, table, top) + GAP;
    let Some(mine) = table.mine() else {
        if table.me.is_none() && table.state.is_some() {
            let middle = SIDEBAR.x + SIDEBAR.w / 2.0;
            ui.text("Du siehst zu", middle, top + 22.0, 15.0, MUTED, Align::Center);
        }
        return;
    };
    equipment(ui, mine, table.selected, top);
    let hint = |text, y| ui.text(text, SIDEBAR.x + PADDING, y, 12.0, MUTED, Align::Left);
    hint("WASD: fahren, Maus oder Pfeile: feuern", SIDEBAR.bottom() - 20.0);
    hint("1 bis 7: Waffe, E: aufstellen, Q: Granate", SIDEBAR.bottom() - 4.0);
}

/// Welle und verbleibende Maschinen. Liefert wie alle Tafeln ihre Unterkante.
fn wave(ui: &Ui, table: &Table, top: f32) -> f32 {
    let area = Rect::new(SIDEBAR.x, top, SIDEBAR.w, 90.0);
    let middle = area.x + area.w / 2.0;
    ui.card(area);
    let line = |text: &str, y, size, color| {
        ui.text(text, middle, top + y, size, color, Align::Center);
    };
    let Some(state) = table.state else {
        line("Schrottwache", 26.0, 14.0, MUTED);
        line("Einen Moment …", 54.0, 22.0, TEXT);
        return area.bottom();
    };
    line(state.layout.name(), 24.0, 14.0, MUTED);
    line(&format!("Welle {}", state.wave), 54.0, 26.0, TEXT);
    match state.phase {
        Phase::Break { ticks_left } => {
            line(&format!("beginnt in {}", seconds(ticks_left)), 77.0, 14.0, WARNING);
        }
        Phase::Wave { remaining: 1 } => line("noch 1 Maschine", 77.0, 14.0, TEXT),
        Phase::Wave { remaining } => {
            line(&format!("noch {remaining} Maschinen"), 77.0, 14.0, TEXT);
        }
        Phase::Over { .. } => line("Der Hof ist gefallen", 77.0, 14.0, WARNING),
    }
    area.bottom()
}

fn scores(ui: &Ui, table: &Table, top: f32) -> f32 {
    let rows = table.info.players.len() as f32;
    let area = Rect::new(SIDEBAR.x, top, SIDEBAR.w, 36.0 + rows * ROW + 6.0);
    ui.card(area);
    ui.text("Wachroboter", area.x + PADDING, top + 24.0, 14.0, MUTED, Align::Left);
    ui.text("Punkte", area.right() - PADDING, top + 24.0, 14.0, MUTED, Align::Right);
    for (row, place) in table.info.players.iter().enumerate() {
        let id = place.id;
        let y = top + 36.0 + row as f32 * ROW;
        let player = table.state.and_then(|state| state.player(id));
        if Some(id) == table.me {
            ui.panel(Rect::new(area.x + 6.0, y, area.w - 12.0, ROW - 3.0), FIELD);
        }
        let out = player.is_some_and(|player| !player.alive());
        let color = palette::seat(seat(id));
        let swatch = Rect::new(area.x + PADDING, y + 7.0, 14.0, 14.0);
        ui.panel(swatch, if out { palette::mix(color, FIELD, 0.75) } else { color });
        let left = swatch.right() + 10.0;
        let tone = if out { MUTED } else { TEXT };
        ui.text(place.name.as_str(), left, y + 14.0, 14.0, tone, Align::Left);
        let status = if out {
            Some(("ausgefallen".into(), MUTED))
        } else {
            connection(table.view, table.key, place)
        };
        if let Some((status, color)) = status {
            ui.text(&status, left, y + 25.0, 10.0, color, Align::Left);
        }
        if let Some(player) = player {
            let score = player.score.to_string();
            ui.text(&score, area.right() - PADDING, y + 20.0, 16.0, tone, Align::Right);
        }
    }
    area.bottom()
}

/// Leben, Waffe, Munition und Serie der eigenen Figur.
fn equipment(ui: &Ui, mine: &PlayerState, selected: Weapon, top: f32) {
    let area = Rect::new(SIDEBAR.x, top, SIDEBAR.w, 180.0);
    ui.card(area);
    let (left, right, width) = (area.x + PADDING, area.right() - PADDING, area.w - 2.0 * PADDING);
    let health = f32::from(mine.health) / f32::from(PLAYER_HEALTH);
    ui.text("Leben", left, top + 22.0, 13.0, MUTED, Align::Left);
    ui.text(&mine.health.to_string(), right, top + 22.0, 14.0, TEXT, Align::Right);
    bar(ui, Rect::new(left, top + 28.0, width, 10.0), health, health_color(health));

    ui.text(weapon_name(selected), left, top + 62.0, 17.0, TEXT, Align::Left);
    let ammo = match selected.capacity() {
        None => "unbegrenzt".into(),
        // Bis der Wechsel bestätigt ist, gehört die Zahl noch zur vorigen Waffe.
        Some(_) if mine.weapon != selected => "…".into(),
        Some(capacity) => format!("{} / {capacity}", mine.ammo),
    };
    let low = selected.capacity().is_some_and(|capacity| mine.ammo <= capacity / 5);
    let tone = if low && mine.weapon == selected { WARNING } else { TEXT };
    ui.text(&ammo, right, top + 62.0, 15.0, tone, Align::Right);
    let slot = width / Weapon::ALL.len() as f32;
    for (index, weapon) in Weapon::ALL.into_iter().enumerate() {
        let place = Rect::new(left + index as f32 * slot, top + 72.0, slot - 4.0, 24.0);
        let free = weapon <= mine.unlocked;
        ui.panel(place, if weapon == selected { ACCENT } else { FIELD });
        let tone = if free { TEXT } else { palette::mix(MUTED, FIELD, 0.65) };
        let middle = place.x + place.w / 2.0;
        ui.text(&(index + 1).to_string(), middle, place.y + 17.0, 13.0, tone, Align::Center);
    }

    let streak = format!("Serie ×{}", mine.streak.max(1));
    ui.text(&streak, left, top + 122.0, 17.0, TEXT, Align::Left);
    let next = Weapon::ALL.into_iter().find(|&weapon| weapon > mine.unlocked);
    if let Some(next) = next {
        let text = format!("{} ab {}", weapon_name(next), next.unlocked_at());
        ui.text(&text, right, top + 121.0, 12.0, MUTED, Align::Right);
    }
    let rest = f32::from(mine.streak_ticks) / f32::from(STREAK_TICKS);
    bar(ui, Rect::new(left, top + 132.0, width, 8.0), rest, WARNING);

    let grenades = format!("Granaten {} / {GRENADES}", mine.grenades);
    let tone = if mine.grenades > 0 { TEXT } else { MUTED };
    ui.text(&grenades, left, top + 164.0, 13.0, tone, Align::Left);
    if mine.turret {
        ui.text("Geschütz bereit: E", right, top + 164.0, 13.0, WARNING, Align::Right);
    }
}

fn bar(ui: &Ui, area: Rect, share: f32, color: Color) {
    ui.panel(area, FIELD);
    let width = area.w * share.clamp(0.0, 1.0);
    if width >= 1.0 {
        ui.panel(Rect::new(area.x, area.y, width, area.h), color);
    }
}

fn health_color(share: f32) -> Color {
    if share > 0.6 {
        GOOD
    } else if share > 0.3 {
        WARNING
    } else {
        EMBER
    }
}

/// Namen und Leben über den Figuren, dazu aufsteigende Texte.
pub(super) fn labels(ui: &Ui, stage: &Stage, table: &Table, scenery: &Scenery, effects: &Effects) {
    for place in &table.info.players {
        let id = place.id;
        let Some(figure) = scenery.figure(id).filter(|figure| figure.shown) else { continue };
        let Some(at) = stage.project(figure.place + Vec3::Y * 1.35) else { continue };
        let own = Some(id) == table.me;
        let color = palette::mix(palette::seat(seat(id)), TEXT, if own { 1.0 } else { 0.5 });
        ui.outlined_text(place.name.as_str(), at - vec2(0.0, 5.0), 12.0, color);
        if let Some(player) = table.state.and_then(|state| state.player(id)) {
            let share = f32::from(player.health) / f32::from(PLAYER_HEALTH);
            bar(ui, Rect::new(at.x - 17.0, at.y, 34.0, 5.0), share, health_color(share));
        }
    }
    for note in effects.notes() {
        let progress = note.age / NOTE_SECONDS;
        let rise = Vec3::Y * 1.2 * ease_out(progress);
        let Some(at) = stage.project(note.position + rise) else { continue };
        let fade = 1.0 - progress * progress;
        ui.outlined_text(&note.text, at, 16.0, palette::with_alpha(note.color, fade));
    }
}

/// Punkte aller Mitspieler zusammen.
pub(super) fn total_score(state: &State) -> u64 {
    state.players.iter().map(|player| u64::from(player.score)).sum()
}

fn upgrade_text(upgrade: Upgrade) -> (&'static str, &'static str) {
    match upgrade {
        Upgrade::Damage => ("Schaden", "Schüsse treffen härter"),
        Upgrade::FireRate => ("Feuerrate", "Schüsse folgen schneller"),
        Upgrade::Armor => ("Panzerung", "Treffer schaden weniger"),
        Upgrade::Speed => ("Tempo", "Du fährst schneller"),
        Upgrade::Repair => ("Reparatur", "Leben kommt früher zurück"),
    }
}

/// Verbesserungen zur Auswahl in der Pause. Liefert die Nummer einer angeklickten Karte.
pub(super) fn cards(ui: &Ui, table: &Table) -> Option<u8> {
    const CARD: Vec2 = Vec2::new(212.0, 122.0);
    let mine = table.mine()?;
    let offer = table.state?.offer(mine.id);
    let left = FIELD_MIDDLE - (offer.len() as f32 * (CARD.x + GAP) - GAP) / 2.0;
    let mut chosen = None;
    for (index, upgrade) in offer.into_iter().enumerate() {
        let area = Rect::new(left + index as f32 * (CARD.x + GAP), 64.0, CARD.x, CARD.y);
        let middle = area.x + area.w / 2.0;
        let (name, effect) = upgrade_text(upgrade);
        ui.card(area);
        ui.text(name, middle, area.y + 28.0, 19.0, TEXT, Align::Center);
        ui.text(effect, middle, area.y + 48.0, 13.0, MUTED, Align::Center);
        let level = mine.upgrades.level(upgrade) + 1;
        let label = format!("{}: Stufe {level}", index + 1);
        let button = Rect::new(area.x + 16.0, area.y + 66.0, area.w - 32.0, 42.0);
        if ui.button(button, &label, true) {
            chosen = Some(index as u8);
        }
    }
    chosen
}

/// Bilanz einer verlorenen Runde, daneben die Bestenliste dieses Rechners.
fn summary(ui: &Ui, table: &Table, state: &State, records: &Records, ticks_left: u16) {
    const LINE: f32 = 26.0;
    let height = 176.0 + table.info.players.len().max(records.best.len()) as f32 * LINE;
    let area = Rect::new(FIELD_MIDDLE - 400.0, 330.0 - height / 2.0, 800.0, height);
    ui.card(area);
    let title = format!("Der Hof ist in Welle {} gefallen", state.wave);
    ui.text(&title, FIELD_MIDDLE, area.y + 46.0, 26.0, WARNING, Align::Center);
    let next =
        format!("Zusammen {} Punkte. Neue Runde in {} …", total_score(state), seconds(ticks_left));
    ui.text(&next, FIELD_MIDDLE, area.y + 74.0, 16.0, MUTED, Align::Center);

    let head = area.y + 116.0;
    let row = |index: usize| head + (index + 1) as f32 * LINE;
    let left = area.x + 28.0;
    let columns = [left + 260.0, left + 350.0, left + 440.0];
    ui.text("Wachroboter", left, head, 13.0, MUTED, Align::Left);
    for (title, x) in ["Punkte", "Abschüsse", "Rettungen"].into_iter().zip(columns) {
        ui.text(title, x, head, 13.0, MUTED, Align::Right);
    }
    for (index, place) in table.info.players.iter().enumerate() {
        let name = ui.shortened(place.name.as_str(), 180.0, 15.0);
        let color = palette::mix(palette::seat(seat(place.id)), TEXT, 0.4);
        ui.text(&name, left, row(index), 15.0, color, Align::Left);
        let Some(player) = state.player(place.id) else { continue };
        let values = [player.score, player.wrecks.into(), player.rescues.into()];
        for (value, x) in values.into_iter().zip(columns) {
            ui.text(&value.to_string(), x, row(index), 15.0, TEXT, Align::Right);
        }
    }

    let (left, right) = (left + 474.0, area.right() - 28.0);
    ui.text("Beste Runden", left, head, 13.0, MUTED, Align::Left);
    for (index, record) in records.best.iter().enumerate() {
        let color = if records.latest == Some(index) { WARNING } else { TEXT };
        let result = format!("Welle {}, {} P.", record.wave, record.score);
        ui.text(&result, left, row(index), 14.0, color, Align::Left);
        let crew = ui.shortened(&record.crew, 118.0, 12.0);
        ui.text(&crew, right, row(index), 12.0, MUTED, Align::Right);
    }
}

/// Hinweise über dem Feld: Pause, Endgegner, Ausfall, Ende der Runde, gestörte Verbindung.
pub(super) fn notice(ui: &Ui, table: &Table, records: &Records, stalled: bool) {
    if let Some(state) = table.state {
        if let Phase::Over { ticks_left } = state.phase {
            summary(ui, table, state, records, ticks_left);
        }
        if let Some(boss) = state.enemies.iter().find(|enemy| enemy.kind() == EnemyKind::Shredder) {
            let area = Rect::new(FIELD_MIDDLE - 190.0, 58.0, 380.0, 12.0);
            ui.outlined_text("Schredder", vec2(FIELD_MIDDLE, 88.0), 15.0, EMBER);
            bar(ui, area, boss.health(), EMBER);
        }
    }
    let out = table.mine().is_some_and(|mine| !mine.alive());
    let (text, color, width) = match table.state.map(|state| state.phase) {
        _ if stalled => ("Verbindung gestört …".into(), WARNING, 250.0),
        None => ("Warte auf das Spiel …".into(), MUTED, 250.0),
        Some(Phase::Wave { .. }) if out => {
            let text = "Ausgefallen. Dich rettet ein Mitspieler oder die nächste Welle.";
            (text.into(), TEXT, 530.0)
        }
        Some(Phase::Break { ticks_left }) => {
            (format!("Nächste Welle in {} …", seconds(ticks_left)), TEXT, 270.0)
        }
        _ => return,
    };
    ui.card(Rect::new(FIELD_MIDDLE - width / 2.0, 14.0, width, 38.0));
    ui.text(&text, FIELD_MIDDLE, 39.0, 16.0, color, Align::Center);
}

/// Angefangene Sekunden zu einer Zahl von Schritten.
fn seconds(ticks: u16) -> u32 {
    (f32::from(ticks) * TICK_SECONDS).ceil() as u32
}
