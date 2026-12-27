//! Tafeln und Texte über Arena und Strecke: Zeit, Spielstand, eigenes Auto, Ergebnis einer Runde.

use std::cmp::Reverse;

use lancenter_derby::{
    CHASERS_TICKS, COUNTDOWN_TICKS, CarClass, CarState, FULL_NITRO, PAUSE_TICKS, Phase, PlayerId,
    RACE_TICKS, ROUND_TICKS, State, TICK_SECONDS, Track,
};
use lancenter_net::{GroupView, MatchInfo, MatchKey, Seat};
use macroquad::prelude::*;

use super::{
    cars::Exhibit,
    effects::{Effects, NOTE_SECONDS},
    laps::{Laps, Trouble, time},
    layout::{FIELD_AREA, ground},
};
use crate::{
    games::realtime::{
        BotControls, FIELD_MIDDLE, SIDEBAR, Wish, bar, connection, health_color, level_name,
    },
    guide::guide,
    scene::{
        Stage, ease_out,
        palette::{self, ACCENT, ACCENT_HOVER, FIELD, GOOD, MUTED, TEXT, WARNING},
    },
    ui::{Align, Ui},
};

/// Höhe einer Zeile des Spielstands. Acht Mitspieler passen so samt allem anderen in die Spalte.
const ROW: f32 = 32.0;
/// Abstand zwischen den Tafeln und vom Rand einer Tafel zu ihrem Inhalt.
const GAP: f32 = 12.0;
const PADDING: f32 = 14.0;
/// In den letzten Sekunden einer Runde warnt die Uhr.
const HURRY_SECONDS: f32 = 20.0;
/// So lange steht „Los!“ nach dem Start über der Arena.
const START_SECONDS: f32 = 0.9;

/// Wer spielt und wie es steht.
pub(super) struct Table<'a> {
    pub view: &'a GroupView,
    pub key: MatchKey,
    pub info: &'a MatchInfo,
    /// `None` vor dem ersten Zustand.
    pub state: Option<&'a State>,
    /// Autos, wie sie gezeichnet sind.
    pub cars: &'a [CarState],
    /// Der eigene Platz; `None` für Zuschauer.
    pub me: Option<PlayerId>,
    /// Eigene Wahl für den nächsten Start.
    pub class: Option<CarClass>,
    /// Ob die Kamera mitfährt.
    pub chase: bool,
    pub laps: &'a Laps,
    /// Was im Rennen gerade schiefläuft.
    pub trouble: Option<Trouble>,
}

impl Table<'_> {
    fn car(&self, id: PlayerId) -> Option<&CarState> {
        self.state?.car(id)
    }

    fn mine(&self) -> Option<&CarState> {
        self.car(self.me?)
    }

    /// Die Strecke; `None` im Derby.
    fn track(&self) -> Option<&'static Track> {
        self.state?.layout.track()
    }

    /// Mitspieler auf der Strecke in ihrer Reihenfolge, dahinter alle übrigen.
    fn seats(&self) -> Vec<&Seat> {
        let ranking = self.state.map(State::ranking).unwrap_or_default();
        let mut seats: Vec<_> = self.info.players.iter().collect();
        // Im Derby ist die Rangliste leer, und jeder behält seine Zeile.
        seats.sort_by_key(|seat| {
            ranking.iter().position(|&id| id == seat.id).unwrap_or(ranking.len())
        });
        seats
    }

    fn name(&self, id: PlayerId) -> &str {
        self.info.players.iter().find(|seat| seat.id == id).map_or("?", |seat| seat.name.as_str())
    }
}

fn color(id: PlayerId) -> Color {
    palette::seat(usize::from(id.0))
}

/// Was in der Spalte angeklickt wurde.
pub(super) struct Clicks {
    pub wish: Option<Wish>,
    /// Auto für den nächsten Start.
    pub class: Option<CarClass>,
    /// Was über den Knöpfen dafür zu zeigen ist.
    pub exhibits: Vec<Exhibit>,
}

/// Die Spalte rechts neben der Arena.
pub(super) fn sidebar(ui: &Ui, table: &Table) -> Clicks {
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
        return Clicks { wish, class: None, exhibits: Vec::new() };
    };
    let (class, exhibits) = equipment(ui, table, mine, top);
    Clicks { wish, class, exhibits }
}

/// Arena und Restzeit der Runde. Liefert wie alle Tafeln die Höhe ihrer Unterkante.
fn clock(ui: &Ui, table: &Table, top: f32) -> f32 {
    let area = Rect::new(SIDEBAR.x, top, SIDEBAR.w, 90.0);
    let middle = area.x + area.w / 2.0;
    ui.card(area);
    let title = table.state.map_or(guide(table.info.kind()).name, |state| state.layout.name());
    ui.text(title, middle, top + 25.0, 14.0, MUTED, Align::Center);
    let medium = |text: &str| ui.text(text, middle, top + 52.0, 22.0, TEXT, Align::Center);
    let small = |text: &str| ui.text(text, middle, top + 74.0, 13.0, MUTED, Align::Center);
    if let (Some(state), Some(track)) = (table.state, table.track()) {
        let (head, detail, color) = race_clock(table, state, track);
        medium(&head);
        ui.text(&detail, middle, top + 74.0, 13.0, color, Align::Center);
        return area.bottom();
    }
    match table.state.map(|state| state.phase) {
        None => medium("Einen Moment …"),
        Some(Phase::Free) => {
            medium("Freies Fahren");
            small("Ab zwei Spielern geht es um Punkte");
        }
        Some(Phase::Countdown { .. }) => {
            medium("Gleich geht es los");
            small("Die meisten Punkte gewinnen");
        }
        Some(Phase::Playing { ticks_left }) => {
            let left = f32::from(ticks_left) * TICK_SECONDS;
            let whole = seconds(ticks_left);
            let color = if left <= HURRY_SECONDS { WARNING } else { TEXT };
            let text = format!("{}:{:02}", whole / 60, whole % 60);
            ui.text(&text, middle, top + 67.0, 36.0, color, Align::Center);
        }
        Some(Phase::Over { .. }) => {
            medium("Runde vorbei");
            small("Gleich geht es weiter");
        }
    }
    area.bottom()
}

/// Zwei Zeilen zum Stand des Rennens und die Farbe der zweiten.
fn race_clock(table: &Table, state: &State, track: &Track) -> (String, String, Color) {
    let ranking = state.ranking();
    // Wer zusieht, erfährt, wie weit der Führende ist.
    let shown = table.me.or_else(|| ranking.first().copied());
    let car = shown.and_then(|id| state.car(id));
    let lap = track.lap(car.map_or(0, |car| car.gates));
    let laps = || {
        let time_of = |label, lap: Option<f32>| lap.map(|lap| format!("{label} {}", time(lap)));
        let times = [time_of("Letzte", table.laps.last), time_of("Beste", table.laps.best)];
        times.into_iter().flatten().collect::<Vec<_>>().join(", ")
    };
    match state.phase {
        Phase::Free => {
            let laps = laps();
            let hint =
                if laps.is_empty() { "Ab zwei Spielern ist es ein Rennen".into() } else { laps };
            ("Freies Fahren".into(), hint, MUTED)
        }
        Phase::Countdown { .. } => {
            let detail = format!("{} Runden, der Erste gewinnt", track.laps);
            ("Gleich geht es los".into(), detail, MUTED)
        }
        Phase::Playing { ticks_left } => {
            let rank = ranking.iter().position(|&id| Some(id) == table.me);
            let head = match rank {
                Some(rank) => format!("Platz {} von {}", rank + 1, ranking.len()),
                None => format!("Runde {lap} von {}", track.laps),
            };
            if ticks_left < CHASERS_TICKS {
                return (head, format!("Noch {} s", seconds(ticks_left)), WARNING);
            }
            let best = table.laps.best.map(|best| format!(", beste {}", time(best)));
            let detail = format!("Runde {lap} von {}{}", track.laps, best.unwrap_or_default());
            (head, detail, MUTED)
        }
        Phase::Over { .. } => ("Rennen vorbei".into(), "Gleich geht es weiter".into(), MUTED),
    }
}

/// Spielstand und darunter, nur beim Starter, die Zeilen für Bots.
fn scores(ui: &Ui, table: &Table, top: f32) -> (f32, Option<Wish>) {
    const HEAD: f32 = 34.0;
    let rows = table.info.players.len() as f32;
    let controls = BotControls::new(table.view, table.key, table.info);
    let area = Rect::new(SIDEBAR.x, top, SIDEBAR.w, HEAD + rows * ROW + 6.0 + controls.height());
    ui.card(area);
    let counted = table.state.is_some_and(|state| state.phase != Phase::Free);
    let (points, wins) = (area.right() - 58.0, area.right() - PADDING);
    let head = |text, x, align| ui.text(text, x, top + 23.0, 13.0, MUTED, align);
    head("Fahrer", area.x + PADDING, Align::Left);
    if counted {
        head(if table.track().is_some() { "Platz" } else { "Punkte" }, points, Align::Right);
        head("Siege", wins, Align::Right);
    }
    let winner = table.state.and_then(|state| match state.phase {
        Phase::Over { winner, .. } => winner,
        _ => None,
    });
    for (row, place) in table.seats().into_iter().enumerate() {
        let y = top + HEAD + row as f32 * ROW;
        let car = table.car(place.id);
        if Some(place.id) == table.me {
            ui.panel(Rect::new(area.x + 6.0, y, area.w - 12.0, ROW - 3.0), FIELD);
        }
        // Wer raus ist oder erst zur nächsten Runde dazukommt, tritt zurück.
        let out = car.is_some_and(|car| !car.drives());
        let swatch = Rect::new(area.x + PADDING, y + 7.0, 14.0, 14.0);
        let paint = color(place.id);
        ui.panel(swatch, if out { palette::mix(paint, FIELD, 0.75) } else { paint });
        let left = swatch.right() + 10.0;
        let tone = if out { MUTED } else { TEXT };
        let name = ui.shortened(place.name.as_str(), 126.0, 14.0);
        ui.text(&name, left, y + 14.0, 14.0, tone, Align::Left);
        status(ui, table, place, car, vec2(left, y + 25.0));
        if let Some(car) = car.filter(|_| counted) {
            let tone = if winner == Some(place.id) { GOOD } else { tone };
            let number = |value: u16, x, size, color| {
                ui.text(&value.to_string(), x, y + 20.0, size, color, Align::Right);
            };
            if table.track().is_none() {
                number(car.points, points, 17.0, tone);
            } else if car.present {
                number(row as u16 + 1, points, 17.0, tone);
            }
            number(car.wins, wins, 14.0, if winner == Some(place.id) { GOOD } else { MUTED });
        }
    }
    (area.bottom(), controls.show(ui, top + HEAD + rows * ROW - 2.0))
}

/// Zweite Zeile unter einem Namen: Zustand des Autos, dahinter Verbindung oder Stufe.
fn status(ui: &Ui, table: &Table, place: &Seat, car: Option<&CarState>, at: Vec2) {
    const BAR: f32 = 38.0;
    const SIZE: f32 = 10.0;
    let mut left = at.x;
    match car {
        Some(car) if !car.present => {
            ui.text("wartet auf die Runde", left, at.y, SIZE, MUTED, Align::Left);
            return;
        }
        Some(car) if !car.drives() => {
            // Im Rennen geht es gleich weiter.
            let text = if table.track().is_some() { "Totalschaden" } else { "ausgeschieden" };
            ui.text(text, left, at.y, SIZE, MUTED, Align::Left);
            return;
        }
        Some(car) if car.place > 0 => {
            ui.text("im Ziel", left, at.y, SIZE, GOOD, Align::Left);
            return;
        }
        Some(car) => {
            let share = car.condition();
            // Vor dem Hintergrund der eigenen Zeile wäre die leere Hälfte sonst unsichtbar.
            let frame = Rect::new(left, at.y - 6.0, BAR, 5.0);
            ui.panel(frame, palette::shade(FIELD, 0.6));
            let filled = Rect::new(frame.x, frame.y, BAR * share, frame.h);
            ui.panel(filled, health_color(share));
            left += BAR + 7.0;
        }
        None => {}
    }
    let (text, color) = match place.bot() {
        Some(level) => (format!("Computer, {}", level_name(level)), MUTED),
        None => match connection(table.view, table.key, place) {
            Some(status) => status,
            None => return,
        },
    };
    ui.text(&text, left, at.y, SIZE, color, Align::Left);
}

/// Zustand, Nitro und Fahrzeugwahl des eigenen Autos, darunter die Tasten. Sie stehen mit auf
/// der Tafel, weil der Boden dahinter bei mitfahrender Kamera zu hell für sie wäre. Liefert
/// das angeklickte Auto und die Vorschau, die der Aufrufer darüber zeichnet.
fn equipment(
    ui: &Ui,
    table: &Table,
    mine: &CarState,
    top: f32,
) -> (Option<CarClass>, Vec<Exhibit>) {
    let chosen = table.class.unwrap_or(mine.next_class);
    let area = Rect::new(SIDEBAR.x, top, SIDEBAR.w, 190.0);
    ui.card(area);
    let (left, right, width) = (area.x + PADDING, area.right() - PADDING, area.w - 2.0 * PADDING);
    let half = (width - 16.0) / 2.0;
    let gauge = |label, x, share: f32, color| {
        ui.text(label, x, top + 20.0, 13.0, MUTED, Align::Left);
        let value = format!("{:.0} %", share * 100.0);
        ui.text(&value, x + half, top + 20.0, 13.0, TEXT, Align::Right);
        bar(ui, Rect::new(x, top + 26.0, half, 9.0), share, color);
    };
    let health = if mine.present { mine.condition() } else { 0.0 };
    gauge("Zustand", left, health, health_color(health));
    let nitro = f32::from(mine.nitro.min(FULL_NITRO)) / f32::from(FULL_NITRO);
    let color = if mine.boosting { palette::FLAME } else { ACCENT_HOVER };
    gauge("Nitro", right - half, nitro, color);

    ui.text(chosen.name(), left, top + 58.0, 15.0, TEXT, Align::Left);
    // Allein kommt das neue Auto sofort.
    let waits = table.state.is_some_and(|state| state.phase != Phase::Free);
    if waits && chosen != mine.class {
        ui.text("ab dem nächsten Start", right, top + 58.0, 12.0, WARNING, Align::Right);
    }
    let mut clicked = None;
    let mut exhibits = Vec::new();
    let slot = width / CarClass::ALL.len() as f32;
    for (index, class) in CarClass::ALL.into_iter().enumerate() {
        let place = Rect::new(left + index as f32 * slot, top + 122.0, slot - 4.0, 24.0);
        ui.panel(place, if class == chosen { ACCENT } else { FIELD });
        let weight = match class {
            CarClass::Light => "leicht",
            CarClass::Medium => "mittel",
            CarClass::Heavy => "schwer",
            CarClass::Jet => "Düse",
        };
        let label = format!("{} {weight}", index + 1);
        let tone = if class == chosen || ui.hovered(place) { TEXT } else { MUTED };
        // Auch das Auto selbst lässt sich anklicken.
        let window = Rect::new(place.x, top + 64.0, place.w, 56.0);
        if ui.clicked(place) || ui.clicked(window) {
            clicked = Some(class);
        }
        let middle = place.x + place.w / 2.0;
        let scale = if class == chosen { 33.0 } else { 27.0 };
        exhibits.push(Exhibit { class, at: vec2(middle, top + 94.0), scale });
        ui.text(&label, middle, place.y + 16.5, 12.0, tone, Align::Center);
    }

    let hint = |text, y| ui.text(text, left, top + y, 12.0, MUTED, Align::Left);
    hint("WASD oder Pfeile: fahren, C: Kamera", 164.0);
    hint("Leertaste: Handbremse, Umschalt: Nitro", 180.0);
    (clicked, exhibits)
}

/// Namen und Zustand über den Autos, dazu Texte, die von Treffern aufsteigen.
pub(super) fn labels(ui: &Ui, stage: &Stage, table: &Table, effects: &Effects) {
    // Die mitfahrende Kamera sieht auch, was hinter der Spalte läge.
    let project = |place: Vec3| stage.project(place).filter(|&at| FIELD_AREA.contains(at));
    for car in table.cars.iter().filter(|car| car.drives()) {
        let own = Some(car.id) == table.me;
        // Dicht hinter dem eigenen Auto verdeckte sein Name nur die Sicht nach vorn.
        if own && table.chase {
            continue;
        }
        let Some(at) = project(ground(car.body.position) + Vec3::Y * 1.8) else { continue };
        let color = palette::mix(color(car.id), TEXT, if own { 1.0 } else { 0.5 });
        ui.outlined_text(table.name(car.id), at - vec2(0.0, 5.0), 13.0, color);
        let share = car.condition();
        bar(ui, Rect::new(at.x - 17.0, at.y, 34.0, 5.0), share, health_color(share));
    }
    for note in effects.notes() {
        let progress = note.age / NOTE_SECONDS;
        let rise = Vec3::Y * 1.2 * ease_out(progress);
        let Some(at) = project(note.position + rise) else { continue };
        let fade = 1.0 - progress * progress;
        ui.outlined_text(&note.text, at, 16.0, palette::with_alpha(note.color, fade));
    }
}

/// Countdown und Ergebnis einer Runde, groß über der Arena.
pub(super) fn banner(ui: &Ui, table: &Table) {
    let Some(state) = table.state else { return };
    let large = |text: &str, color| {
        ui.outlined_text(text, vec2(FIELD_MIDDLE, 330.0), 110.0, color);
    };
    match state.phase {
        Phase::Countdown { ticks_left } => {
            large(&seconds(ticks_left.min(COUNTDOWN_TICKS)).max(1).to_string(), TEXT);
            if table.mine().is_some() {
                let hint = "1 bis 4: Auto wählen";
                ui.outlined_text(hint, vec2(FIELD_MIDDLE, 376.0), 18.0, TEXT);
            }
        }
        Phase::Playing { ticks_left } => {
            let limit = if table.track().is_some() { RACE_TICKS } else { ROUND_TICKS };
            let shown = f32::from(limit.saturating_sub(ticks_left)) * TICK_SECONDS;
            if shown < START_SECONDS {
                let progress = shown / START_SECONDS;
                large("Los!", palette::with_alpha(GOOD, 1.0 - progress * progress));
            }
        }
        Phase::Over { winner, ticks_left } => result(ui, table, state, winner, ticks_left),
        Phase::Free => {}
    }
}

/// Sieger und Stand einer Runde, bis die nächste beginnt.
fn result(ui: &Ui, table: &Table, state: &State, winner: Option<PlayerId>, ticks_left: u16) {
    const LINE: f32 = 27.0;
    let mut cars: Vec<_> = state.cars.iter().filter(|car| car.present).collect();
    let race = table.track().is_some();
    if race {
        let ranking = state.ranking();
        cars.sort_by_key(|car| ranking.iter().position(|&id| id == car.id));
    } else {
        cars.sort_by_key(|car| (winner != Some(car.id), Reverse((car.points, car.wrecks))));
    }
    let height = 150.0 + cars.len() as f32 * LINE;
    let shown = f32::from(PAUSE_TICKS.saturating_sub(ticks_left)) * TICK_SECONDS;
    // Die Tafel rutscht von oben an ihren Platz.
    let top = 350.0 - height / 2.0 - 30.0 * (1.0 - ease_out(shown / 0.3));
    let area = Rect::new(FIELD_MIDDLE - 270.0, top, 540.0, height);
    ui.card(area);
    let what = if race { "das Rennen" } else { "die Runde" };
    let (text, tone) = match winner {
        Some(winner) if Some(winner) == table.me => (format!("Du gewinnst {what}!"), GOOD),
        Some(winner) => {
            let tone = palette::mix(color(winner), TEXT, 0.25);
            (format!("{} gewinnt {what}", table.name(winner)), tone)
        }
        None if race => ("Niemand ist losgefahren".into(), TEXT),
        None => ("Unentschieden".into(), TEXT),
    };
    if winner.is_some() {
        ui.outline(area, tone);
    }
    let text = ui.shortened(&text, area.w - 40.0, 28.0);
    ui.text(&text, FIELD_MIDDLE, top + 48.0, 28.0, tone, Align::Center);
    let next = if race { "Nächstes Rennen" } else { "Nächste Runde" };
    let next = format!("{next} in {} …", seconds(ticks_left));
    ui.text(&next, FIELD_MIDDLE, top + 76.0, 16.0, MUTED, Align::Center);

    let head = top + 112.0;
    let left = area.x + 40.0;
    let columns = [area.right() - 220.0, area.right() - 120.0, area.right() - 40.0];
    ui.text("Fahrer", left, head, 13.0, MUTED, Align::Left);
    let first = if race { "Platz" } else { "Punkte" };
    for (title, x) in [first, "Abschüsse", "Siege"].into_iter().zip(columns) {
        ui.text(title, x, head, 13.0, MUTED, Align::Right);
    }
    for (index, car) in cars.into_iter().enumerate() {
        let y = head + (index + 1) as f32 * LINE;
        if Some(car.id) == table.me {
            ui.panel(Rect::new(area.x + 28.0, y - 19.0, area.w - 56.0, LINE - 1.0), FIELD);
        }
        let name = ui.shortened(table.name(car.id), 220.0, 16.0);
        let tone = palette::mix(color(car.id), TEXT, 0.4);
        ui.text(&name, left, y, 16.0, tone, Align::Left);
        let first = if race { index as u16 + 1 } else { car.points };
        let values = [first, car.wrecks.into(), car.wins];
        for (value, x) in values.into_iter().zip(columns) {
            ui.text(&value.to_string(), x, y, 16.0, TEXT, Align::Right);
        }
    }
}

/// Schmale Tafel am oberen Rand für das, was man sonst übersähe.
pub(super) fn notice(ui: &Ui, table: &Table, stalled: bool) {
    let mine = table.mine();
    let (text, color, width) = match table.state.map(|state| state.phase) {
        _ if stalled => ("Verbindung gestört …".into(), WARNING, 250.0),
        None => ("Warte auf das Spiel …".into(), MUTED, 250.0),
        Some(Phase::Playing { .. }) if mine.is_some_and(|mine| !mine.present) => {
            ("In der nächsten Runde bekommst du ein Auto.".into(), TEXT, 410.0)
        }
        Some(Phase::Playing { .. } | Phase::Free)
            if table.track().is_some() && mine.is_some_and(|mine| !mine.drives()) =>
        {
            ("Totalschaden! Gleich geht es am letzten Tor weiter.".into(), TEXT, 470.0)
        }
        Some(Phase::Playing { .. } | Phase::Free) if table.trouble.is_some() => {
            match table.trouble {
                Some(Trouble::MissedGate) => {
                    ("Tor verpasst! Zurück zum grünen Tor.".into(), WARNING, 350.0)
                }
                _ => ("Falsche Richtung!".into(), WARNING, 210.0),
            }
        }
        Some(Phase::Playing { .. }) if mine.is_some_and(|mine| mine.place > 0) => {
            let place = mine.map_or(0, |mine| mine.place);
            (format!("Im Ziel als {place}.! Die anderen fahren noch."), GOOD, 390.0)
        }
        Some(Phase::Playing { .. }) if mine.is_some_and(|mine| !mine.drives()) => {
            let text = "Totalschaden! In der nächsten Runde fährst du wieder mit.";
            (text.into(), TEXT, 510.0)
        }
        Some(Phase::Free) if mine.is_some_and(|mine| !mine.drives()) => {
            ("Totalschaden! Gleich steht ein neues Auto bereit.".into(), TEXT, 450.0)
        }
        Some(Phase::Playing { .. }) if table.track().is_none() => {
            match mine.and_then(CarState::idle_warning) {
                Some(left) if left > 0.0 => {
                    (format!("Ramm jemanden! {:.0} s", left.ceil()), WARNING, 250.0)
                }
                Some(_) => ("Ramm jemanden! Dein Auto zerfällt.".into(), WARNING, 350.0),
                None => return,
            }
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
