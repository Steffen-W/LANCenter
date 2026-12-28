//! Dateien der Gruppe: anbieten, laden und dabei zusehen, wie gut die Verbindung ist.

use std::path::{Path, PathBuf};

use lancenter_files::{Store, text};
use lancenter_net::{
    ContentId, Download, DownloadState, Group, GroupView, HISTORY, MemberId, Offer, Presence,
    Progress, Speed, Steadiness,
};
use macroquad::prelude::*;

use crate::{
    log,
    scene::palette::{self, ACCENT, FIELD, GOOD, MUTED, TEXT, WARNING},
    ui::{Align, CONFIRM_SECONDS, Ui, presence_text},
};

/// Tafel mit den Angeboten. Sie reicht bis nach unten, wenn darunter nichts steht.
const LIST: Rect = Rect::new(40.0, 96.0, 1200.0, 548.0);
const ROW: f32 = 60.0;
/// Höhe der Tafel darunter: Verlauf eines Downloads oder nur der Ordner.
const DETAILS: f32 = 158.0;
const FOLDER: f32 = 50.0;
const GAP: f32 = 14.0;

type Key = (MemberId, ContentId);

pub(crate) struct Files {
    /// Hierhin kommt alles Geladene.
    folder: Option<PathBuf>,
    downloads: Vec<Loading>,
    /// Fremde Angebote, die schon da waren.
    known: Vec<Key>,
    page: usize,
    /// Download, dessen Verlauf zu sehen ist. Sonst der erste, der läuft.
    shown: Option<Key>,
    /// Nachfrage vor dem Abbrechen und wann sie gestellt wurde.
    asked: Option<(Key, f64)>,
}

struct Loading {
    key: Key,
    /// Beides bleibt sichtbar, auch wenn das Angebot verschwindet.
    offer: Offer,
    owner: String,
    download: Download,
}

/// Eine Zeile der Liste.
struct Row {
    key: Key,
    offer: Offer,
    owner: String,
    /// Ob es noch angeboten wird.
    offered: bool,
    /// Beim eigenen Angebot die Zahl derer, die es gerade laden.
    takers: Option<usize>,
    progress: Option<Progress>,
}

/// Was in einer Zeile ausgelöst wurde.
enum Action {
    Load,
    Cancel,
    Dismiss,
    Withdraw,
    Open(PathBuf),
    Show,
}

/// Ordner für Downloads.
fn target() -> Option<PathBuf> {
    let directories = directories::UserDirs::new()?;
    let downloads = directories.download_dir().unwrap_or(directories.home_dir());
    Some(downloads.join("LANCenter"))
}

impl Files {
    pub(crate) fn new() -> Self {
        Self {
            folder: target(),
            downloads: Vec::new(),
            known: Vec::new(),
            page: 0,
            shown: None,
            asked: None,
        }
    }

    /// Ob gerade etwas ankommt. Ein Download, der auf seine Verbindung wartet, zählt nicht.
    pub(crate) fn is_loading(&self) -> bool {
        self.downloads.iter().any(|loading| {
            let state = loading.download.progress().state;
            matches!(state, DownloadState::Loading | DownloadState::Finishing)
        })
    }

    /// Setzt fort, was früher angefangen und nicht abgebrochen wurde, sobald es wieder jemand
    /// anbietet: nach einem Neustart des Programms oder wenn der Anbieter kurz weg war.
    pub(crate) fn resume(&mut self, group: &Group, view: &GroupView) {
        let offered = |&(owner, id): &Key| view.offer(owner, id).is_some();
        self.known.retain(offered);
        for info in view.offers.iter().filter(|info| info.owner != view.me) {
            let key = (info.owner, info.offer.id);
            if self.known.contains(&key) {
                continue;
            }
            self.known.push(key);
            // Dasselbe können auch zwei Mitglieder anbieten.
            let running = self
                .downloads
                .iter()
                .any(|loading| loading.key.1 == key.1 && loading.download.is_running());
            if !running && self.is_stopped(key.1) {
                let owner = view.member(info.owner).map(|member| member.name.to_string());
                self.load(group, key, info.offer.clone(), owner.unwrap_or_default());
            }
        }
    }

    fn is_stopped(&self, id: ContentId) -> bool {
        self.folder.as_ref().is_some_and(|folder| Store::is_stopped(folder, id))
    }

    fn load(&mut self, group: &Group, key: Key, offer: Offer, owner: String) {
        let Some(folder) = self.folder.clone() else {
            return tracing::error!("Kein Ordner für Downloads vorhanden");
        };
        // Ein gescheiterter Versuch macht dem neuen Platz.
        self.downloads.retain(|loading| loading.key != key);
        let download = group.download(key.0, key.1, folder);
        self.downloads.push(Loading { key, offer, owner, download });
    }

    /// Eine Zeile für die Kachel in der Gruppe und ob es etwas zu sehen gibt.
    pub(crate) fn summary(&self, view: &GroupView) -> (String, bool) {
        let running: Vec<_> = self.downloads.iter().filter(|l| l.download.is_running()).collect();
        if !running.is_empty() {
            let (done, total) = running.iter().fold((0, 0), |(done, total), loading| {
                let progress = loading.download.progress();
                (done + progress.done, total + progress.total)
            });
            return (format!("Lädt, {} %", percent(done, total)), true);
        }
        match view.offers.iter().filter(|info| info.owner != view.me).count() {
            0 => ("Dateien und Ordner teilen".into(), false),
            1 => ("1 Angebot".into(), true),
            count => (format!("{count} Angebote"), true),
        }
    }

    /// Zeigt die Ansicht; `true`, sobald man sie verlässt.
    pub(crate) fn show(
        &mut self,
        ui: &Ui,
        group: &Group,
        view: &GroupView,
        visible_in_lan: bool,
        notice: Option<&str>,
    ) -> bool {
        ui.scene("Dateien");
        ui.text("Dateien", 40.0, 66.0, 34.0, TEXT, Align::Left);
        let (news, color) = if view.scanning {
            ("Abgelegte Dateien werden gelesen …", MUTED)
        } else {
            (notice.unwrap_or_default(), WARNING)
        };
        ui.text(&ui.shortened(news, 480.0, 16.0), 200.0, 66.0, 16.0, color, Align::Left);
        let hint = "Dateien oder Ordner ins Fenster ziehen oder mit Strg+V einfügen";
        ui.text(hint, 1240.0, 50.0, 16.0, TEXT, Align::Right);
        let (note, color) = if visible_in_lan {
            ("Die Gruppe ist im LAN sichtbar: Jeder dort kann beitreten und laden", WARNING)
        } else {
            (
                "Laden können alle, die in der Gruppe sind. Der Inhalt bleibt auf deinem Rechner",
                MUTED,
            )
        };
        ui.text(note, 1240.0, 74.0, 14.0, color, Align::Right);

        let rows = self.rows(view);
        let below = |height| Rect::new(LIST.x, LIST.bottom() - height, LIST.w, height);
        // Den Ordner gibt es erst, wenn schon einmal etwas geladen wurde.
        let folder = self.folder.as_ref().filter(|folder| folder.is_dir());
        let used = if let Some(loading) = self.shown() {
            details(ui, below(DETAILS), view, loading);
            DETAILS + GAP
        } else if let Some(folder) = folder {
            folder_line(ui, below(FOLDER), folder);
            FOLDER + GAP
        } else {
            0.0
        };
        self.list(ui, Rect { h: LIST.h - used, ..LIST }, group, &rows);
        ui.button(Rect::new(40.0, 660.0, 230.0, 42.0), "Zurück", true)
            || ui.key_pressed(KeyCode::Escape)
    }

    /// Erst was andere anbieten, dann die eigenen Angebote, dann Downloads ohne Angebot.
    fn rows(&self, view: &GroupView) -> Vec<Row> {
        let progress = |key| {
            let loading = self.downloads.iter().find(|loading| loading.key == key);
            loading.map(|loading| loading.download.progress())
        };
        let (own, others): (Vec<_>, Vec<_>) =
            view.offers.iter().partition(|info| info.owner == view.me);
        let offered = others.into_iter().chain(own).map(|info| {
            let key = (info.owner, info.offer.id);
            let owner = view.member(info.owner).map(|member| member.name.to_string());
            Row {
                key,
                offer: info.offer.clone(),
                owner: owner.unwrap_or_default(),
                offered: true,
                takers: (info.owner == view.me).then_some(info.takers),
                progress: progress(key),
            }
        });
        let gone = self.downloads.iter().filter(|loading| {
            let (owner, id) = loading.key;
            view.offer(owner, id).is_none()
        });
        let gone = gone.map(|loading| Row {
            key: loading.key,
            offer: loading.offer.clone(),
            owner: loading.owner.clone(),
            offered: false,
            takers: None,
            progress: Some(loading.download.progress()),
        });
        offered.chain(gone).collect()
    }

    fn list(&mut self, ui: &Ui, card: Rect, group: &Group, rows: &[Row]) {
        const PADDING: f32 = 11.0;
        ui.card(card);
        if rows.is_empty() {
            let center = card.center();
            ui.text("Noch bietet niemand etwas an", center.x, center.y, 20.0, MUTED, Align::Center);
        }
        let fitting = ((card.h - PADDING) / ROW) as usize;
        let pages = rows.len().div_ceil(fitting).max(1);
        self.turn_pages(ui, pages);
        let visible = rows.iter().skip(self.page * fitting).take(fitting);
        for (index, row) in visible.enumerate() {
            let area = Rect::new(
                card.x + 14.0,
                card.y + PADDING + index as f32 * ROW,
                card.w - 28.0,
                ROW - 6.0,
            );
            if let Some(action) = self.row(ui, area, row) {
                self.act(group, row, action);
            }
        }
    }

    fn turn_pages(&mut self, ui: &Ui, pages: usize) {
        if pages > 1 {
            let label = format!("Seite {} von {pages}", self.page + 1);
            ui.text(&label, 1160.0, 687.0, 15.0, MUTED, Align::Center);
            let wheel = ui.wheel();
            if ui.small_button(Rect::new(1070.0, 670.0, 28.0, 26.0), "◀") || wheel > 0.0 {
                self.page = self.page.saturating_sub(1);
            }
            if ui.small_button(Rect::new(1222.0, 670.0, 28.0, 26.0), "▶") || wheel < 0.0 {
                self.page += 1;
            }
        }
        self.page = self.page.min(pages - 1);
    }

    fn row(&self, ui: &Ui, area: Rect, row: &Row) -> Option<Action> {
        const MIDDLE: f32 = 500.0;
        ui.panel(area, FIELD);
        let (left, middle) = (area.x + 16.0, area.x + MIDDLE);
        let name = ui.shortened(row.offer.name.as_str(), MIDDLE - 40.0, 18.0);
        ui.text(&name, left, area.y + 23.0, 18.0, TEXT, Align::Left);
        let owner = if row.takers.is_some() { "Du" } else { &row.owner };
        let (files, size) = (text::files(row.offer.files), text::size(row.offer.bytes));
        let about = format!("{owner} · {files} · {size}");
        ui.text(&about, left, area.y + 43.0, 13.0, MUTED, Align::Left);

        let button = Rect::new(area.right() - 156.0, area.y + 10.0, 144.0, 34.0);
        let line = |text: &str, color| {
            let text = ui.shortened(text, button.x - middle - 20.0, 15.0);
            ui.text(&text, middle, area.y + 32.0, 15.0, color, Align::Left);
        };
        if let Some(takers) = row.takers {
            match takers {
                0 => line("Wird angeboten", MUTED),
                1 => line("Ein Mitglied lädt gerade", GOOD),
                _ => line(&format!("{takers} Mitglieder laden gerade"), GOOD),
            }
            return ui.button(button, "Entfernen", true).then_some(Action::Withdraw);
        }
        let Some(progress) = &row.progress else {
            return ui.button(button, "Laden", true).then_some(Action::Load);
        };
        match &progress.state {
            DownloadState::Done(path) => {
                line("Fertig geladen", GOOD);
                return ui.button(button, "Öffnen", true).then(|| Action::Open(path.clone()));
            }
            DownloadState::Failed(error) => {
                line(&error.to_string(), WARNING);
                if row.offered {
                    let discard = Rect::new(button.x - 34.0, button.y + 4.0, 26.0, 26.0);
                    if ui.small_button(discard, "×") {
                        return Some(Action::Dismiss);
                    }
                    return ui.button(button, "Nochmal", true).then_some(Action::Load);
                }
                return ui.button(button, "Verwerfen", true).then_some(Action::Dismiss);
            }
            DownloadState::Connecting | DownloadState::Loading | DownloadState::Finishing => {}
        }
        let bar = Rect::new(middle, area.y + 11.0, button.x - middle - 24.0, 13.0);
        ui.bar(bar, progress.done, progress.total);
        let (status, color) = status(progress, &row.owner);
        let status = ui.shortened(&status, bar.w - 60.0, 13.0);
        ui.text(&status, middle, area.y + 43.0, 13.0, color, Align::Left);
        // Nur nötig, wenn es mehrere Verläufe gibt.
        let several = self.downloads.iter().filter(|l| l.download.is_running()).count() > 1;
        let shown = self.shown().is_some_and(|loading| loading.key == row.key);
        if several && !shown && ui.link(bar.right() - 46.0, area.y + 43.0, "Verlauf") {
            return Some(Action::Show);
        }
        let label = if self.is_asked(row.key) { "Wirklich?" } else { "Abbrechen" };
        ui.button(button, label, true).then_some(Action::Cancel)
    }

    fn is_asked(&self, key: Key) -> bool {
        self.asked
            .is_some_and(|(asked, since)| asked == key && get_time() - since < CONFIRM_SECONDS)
    }

    fn act(&mut self, group: &Group, row: &Row, action: Action) {
        match action {
            Action::Load => {
                self.load(group, row.key, row.offer.clone(), row.owner.clone());
                self.shown = Some(row.key);
            }
            Action::Cancel if !self.is_asked(row.key) => {
                self.asked = Some((row.key, get_time()));
            }
            Action::Cancel | Action::Dismiss => {
                self.asked = None;
                let position = self.downloads.iter().position(|loading| loading.key == row.key);
                if let Some(position) = position {
                    self.downloads.remove(position).download.discard();
                }
            }
            Action::Withdraw => group.withdraw(row.key.1),
            Action::Open(path) => {
                let folder = if path.is_dir() { Some(path.as_path()) } else { path.parent() };
                if let Some(folder) = folder {
                    log::show_folder(folder);
                }
            }
            Action::Show => self.shown = Some(row.key),
        }
    }

    /// Laufender Download, dessen Verlauf zu sehen ist.
    fn shown(&self) -> Option<&Loading> {
        let mut running = self.downloads.iter().filter(|loading| loading.download.is_running());
        let chosen = running.clone().find(|loading| Some(loading.key) == self.shown);
        chosen.or_else(|| running.next())
    }
}

/// Wo alles Geladene liegt, auch das von früher.
fn folder_line(ui: &Ui, card: Rect, folder: &Path) {
    const LINK: &str = "Ordner öffnen";
    ui.card(card);
    let (left, base) = (card.x + 20.0, card.center().y + 5.0);
    let link = card.right() - 20.0 - ui.width(LINK, 14.0);
    let text = format!("Deine Downloads: {}", folder.display());
    ui.text(&ui.shortened(&text, link - left - 20.0, 15.0), left, base, 15.0, MUTED, Align::Left);
    if ui.link(link, base, LINK) {
        log::show_folder(folder);
    }
}

/// Geschwindigkeit, Verbindung und Verlauf eines laufenden Downloads.
fn details(ui: &Ui, card: Rect, view: &GroupView, loading: &Loading) {
    const COLUMN: f32 = 330.0;
    ui.card(card);
    let left = card.x + 20.0;
    let progress = loading.download.progress();
    let speed = &progress.speed;
    let line = |text: &str, y, size, color| {
        let text = ui.shortened(text, COLUMN, size);
        ui.text(&text, left, card.y + y, size, color, Align::Left);
    };
    line(loading.offer.name.as_str(), 28.0, 16.0, TEXT);
    line(&text::rate(speed.current), 64.0, 28.0, TEXT);
    line(&format!("Spitze {}", text::rate(speed.peak)), 86.0, 14.0, MUTED);
    let (steadiness, color) = steadiness(speed);
    line(&steadiness, 110.0, 14.0, color);
    if let Some(member) = view.member(loading.key.0) {
        let relayed = matches!(member.presence, Presence::Online(Some(route)) if route.relayed);
        let (path, color) = presence_text(member.presence);
        let hint = if relayed { ", das kann langsam sein" } else { "" };
        line(&format!("{path}{hint}"), 134.0, 14.0, color);
    }
    let graph = Rect::new(left + COLUMN + 20.0, card.y + 34.0, 810.0, 94.0);
    draw_history(ui, graph, speed);
}

/// Fortschritt in Worten, unter dem Balken.
fn status(progress: &Progress, owner: &str) -> (String, Color) {
    let speed = &progress.speed;
    let percent = percent(progress.done, progress.total);
    let silent = is_silent(speed);
    match progress.state {
        DownloadState::Finishing => ("Wird abgeschlossen …".into(), MUTED),
        DownloadState::Connecting if speed.history.is_empty() => {
            (format!("Verbindung zu {owner} wird aufgebaut …"), MUTED)
        }
        // Eine neue Verbindung steht meist sofort wieder.
        DownloadState::Loading | DownloadState::Connecting if !silent => {
            let remaining = speed.remaining.map(|time| format!(" · {}", text::remaining(time)));
            let rate = text::rate(speed.current);
            (format!("{percent} % · {rate}{}", remaining.unwrap_or_default()), TEXT)
        }
        _ => (format!("{percent} % · Wartet auf {owner}, geht von selbst weiter"), WARNING),
    }
}

/// Ob gerade nichts ankommt. Das gibt es im Funkloch auch, während die Verbindung noch besteht.
fn is_silent(speed: &Speed) -> bool {
    speed.history.last() == Some(&None)
}

/// Erst wenn wirklich alles da ist, steht dort 100.
fn percent(done: u64, total: u64) -> u64 {
    if total == 0 { 0 } else { (u128::from(done) * 100 / u128::from(total)) as u64 }
}

/// Wie gleichmäßig die Verbindung ist.
fn steadiness(speed: &Speed) -> (String, Color) {
    let silent = is_silent(speed);
    let (text, color) = match speed.steadiness {
        None => return ("Wird gemessen …".into(), MUTED),
        Some(Steadiness::Steady) => ("Stabil", GOOD),
        Some(Steadiness::Unsteady) => ("Schwankend", WARNING),
        Some(Steadiness::Interrupted) if silent => ("Unterbrochen", WARNING),
        // Es läuft wieder, nur verlassen kann man sich darauf nicht.
        Some(Steadiness::Interrupted) => ("Instabil", WARNING),
    };
    let interruptions = match speed.interruptions {
        0 => String::new(),
        1 => " · 1 Unterbrechung bisher".into(),
        count => format!(" · {count} Unterbrechungen bisher"),
    };
    (format!("{text}{interruptions}"), color)
}

/// Ein Balken je Sekunde, der neueste rechts. Lücken ohne Verbindung sind markiert.
fn draw_history(ui: &Ui, area: Rect, speed: &Speed) {
    const BASE: f32 = 2.0;
    let width = area.w / HISTORY as f32;
    let highest = speed.history.iter().copied().flatten().max().unwrap_or(0).max(1);
    let line = |y, alpha| {
        let color = palette::with_alpha(MUTED, alpha);
        ui.line(vec2(area.x, y), vec2(area.right(), y), 1.0, color);
    };
    line(area.y, 0.2);
    line(area.center().y, 0.12);
    line(area.bottom(), 0.4);
    if !speed.history.is_empty() {
        let scale = text::rate(highest);
        ui.text(&scale, area.right(), area.y - 7.0, 12.0, MUTED, Align::Right);
    }
    let first = HISTORY - speed.history.len().min(HISTORY);
    for (index, sample) in speed.history.iter().enumerate() {
        let x = area.x + (first + index) as f32 * width;
        let (height, color) = match sample {
            Some(received) => {
                let share = (*received as f64 / highest as f64) as f32;
                (BASE + share * (area.h - BASE), ACCENT)
            }
            None => (BASE + 2.0, WARNING),
        };
        ui.panel(Rect::new(x + 0.5, area.bottom() - height, width - 1.0, height), color);
    }
    let label = |text, x, align| ui.text(text, x, area.bottom() + 17.0, 12.0, MUTED, align);
    label("vor 2 Minuten", area.x, Align::Left);
    label("jetzt", area.right(), Align::Right);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_download_is_only_complete_with_the_last_byte() {
        assert_eq!(percent(0, 0), 0);
        assert_eq!(percent(999, 1000), 99);
        assert_eq!(percent(1000, 1000), 100);
        assert_eq!(percent(u64::MAX, u64::MAX), 100);
    }
}
