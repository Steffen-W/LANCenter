//! Ablauf des Programms: Startmenü, Gruppe und Installation eines Updates.

use std::{path::PathBuf, thread::JoinHandle};

use arboard::Clipboard;
use lancenter_net::{
    EndReason, Entry, Group, GroupConfig, GroupStatus, Invite, InviteError, LanBrowser, LanGroup,
    MAX_NAME_CHARS, MAX_PASSWORD_CHARS, Net, Presence, Profile, SavedGroup,
};
use lancenter_update::{BundleError, Installed, Release, StagedUpdate};
use macroquad::prelude::*;

use crate::{
    Start, dialog, graphics,
    group::{GroupScreen, Outcome},
    log,
    restart::Restart,
    scene::palette::{GOOD, MUTED, TEXT, WARNING},
    settings::Settings,
    sound::Sound,
    ui::{Align, Ui, shortcut},
    version_label,
};

/// So lange steht im Feld für die Einladung, warum sie nicht angenommen wurde.
const REFUSED_SECONDS: f64 = 5.0;
/// Beschriftung des Felds für das Passwort einer Gruppe.
const PASSWORD: &str = "Passwort";
/// So viele eigene Gruppen stehen auf einer Seite.
const OWN_GROUPS: usize = 4;
/// So viele Zeilen haben eigene und LAN-Gruppen zusammen.
const GROUP_ROWS: usize = 7;

pub(crate) struct App {
    settings: Settings,
    /// Zuletzt gespeicherter Stand der Einstellungen.
    stored: Settings,
    settings_file: PathBuf,
    profile: Profile,
    /// Ordner der Protokolle.
    logs: PathBuf,
    /// Bleibt geöffnet, weil der Inhalt unter Linux sonst verloren ginge.
    clipboard: Option<Clipboard>,
    release: Release,
    screen: Screen,
    farewells: Farewells,
    /// Verschlossene Gruppe, in die es zuletzt gehen sollte.
    unlocked: Option<Invite>,
    restart: Option<Restart>,
}

enum Screen {
    Menu(Menu),
    Group(Box<GroupScreen>),
    Installing(Installation),
}

/// Wie es nach einem Bild weitergeht.
enum Following {
    Stay,
    Show(Screen),
    Enter(Entry),
    /// Beitritt abbrechen und zurück ins Menü.
    Cancel,
}

/// Eingabe des Passworts für eine Gruppe aus dem LAN.
struct Unlocking {
    invite: Invite,
    password: String,
    /// Das vorige Passwort war falsch.
    wrong: bool,
}

/// Was im Menü ausgelöst wurde.
enum Action {
    Enter(Entry),
    /// Eine gespeicherte Gruppe endgültig verlassen.
    Leave(SavedGroup),
}

struct Menu {
    browser: LanBrowser,
    /// Seite der eigenen Gruppen.
    page: usize,
    /// Gruppe, bei der gerade nachgefragt wird, ob man sie verlassen will.
    leaving: Option<SavedGroup>,
    notice: Option<String>,
    /// Warum das Einfügen einer Einladung nicht geklappt hat und seit wann es im Feld steht.
    refused: Option<(&'static str, f64)>,
    unlocking: Option<Unlocking>,
}

/// Meldet dieses Gerät bei Gruppen ab, die auf der Startseite verlassen wurden. Dort besteht
/// keine Verbindung, also kehrt es dafür im Hintergrund kurz zurück. Wer in der Zeit nicht
/// erreichbar ist, sieht es weiter als offline.
#[derive(Default)]
struct Farewells {
    waiting: Vec<SavedGroup>,
    /// Gruppe, bei der die Abmeldung läuft, und seit wann.
    current: Option<(Group, f64)>,
}

impl Farewells {
    /// So lange wird auf die anderen Mitglieder gewartet.
    const PATIENCE: f64 = 8.0;

    /// `enter` kehrt in eine Gruppe zurück.
    fn advance(&mut self, enter: impl FnOnce(SavedGroup) -> Group) {
        if let Some((group, since)) = &self.current {
            let view = group.view();
            let everyone = view.status == GroupStatus::Active
                && view
                    .members
                    .iter()
                    .all(|member| matches!(member.presence, Presence::Me | Presence::Online(_)));
            if everyone || get_time() - since > Self::PATIENCE {
                self.finish_current();
            }
        } else if let Some(saved) = self.waiting.pop() {
            self.current = Some((enter(saved), get_time()));
        }
    }

    /// Verabschiedet sich von allen, die schon erreicht sind.
    fn finish_current(&mut self) {
        if let Some((group, _)) = self.current.take() {
            group.leave();
        }
    }
}

/// Läuft in einem eigenen Thread: Die neue Version muss erst zeigen, dass sie startet,
/// und so lange soll das Fenster nicht als abgestürzt gelten.
struct Installation {
    /// `None`, sobald das Ergebnis abgeholt ist.
    work: Option<JoinHandle<Result<Installed, BundleError>>>,
    group: Option<SavedGroup>,
}

impl Installation {
    fn start(update: StagedUpdate, release: Release, group: Option<SavedGroup>) -> Self {
        let work = std::thread::spawn(move || update.install(&release));
        Self { work: Some(work), group }
    }

    /// Einmalig das Ergebnis, sobald es feststeht.
    fn poll(&mut self) -> Option<Result<Restart, String>> {
        let work = self.work.take_if(|work| work.is_finished())?;
        Some(match work.join() {
            Ok(Ok(installed)) => Ok(Restart::new(installed, self.group.take())),
            Ok(Err(error)) => Err(error.to_string()),
            // Den Grund hat schon der Absturzbericht protokolliert.
            Err(_) => Err("Das Update ließ sich nicht installieren".into()),
        })
    }
}

/// Wird das Fenster währenddessen geschlossen, muss der Austausch des Programms trotzdem
/// zu Ende laufen. Mittendrin abgebrochen, könnte es ganz fehlen.
impl Drop for Installation {
    fn drop(&mut self) {
        if let Some(work) = self.work.take()
            && !matches!(work.join(), Ok(Ok(_)))
        {
            tracing::error!("Update beim Beenden nicht installiert");
        }
    }
}

impl App {
    pub(crate) fn new(net: &Net, release: Release, start: Start) -> Self {
        let Start { handover, profile, logs, settings, settings_file } = start;
        let updated = || format!("Auf Version {} aktualisiert", release.version);
        let notice = handover.notice.map(Into::into).or_else(|| handover.updated.then(updated));
        let mut app = Self {
            stored: settings.clone(),
            settings,
            settings_file,
            clipboard: Clipboard::new()
                .inspect_err(|error| tracing::warn!(%error, "Zwischenablage nicht verfügbar"))
                .ok(),
            screen: menu(net, notice),
            farewells: Farewells::default(),
            unlocked: None,
            restart: None,
            profile,
            logs,
            release,
        };
        if let Some(group) = handover.group {
            app.enter(net, Entry::Resume(group));
        }
        app
    }

    pub(crate) fn wants_restart(&self) -> bool {
        self.restart.is_some()
    }

    /// Das Fenster zeigt kein Bild: fragt, ob es mit einfacher Grafik weitergehen soll,
    /// und liefert, ob dafür neu zu starten ist. Von selbst geschieht nichts, denn die
    /// Ursache kann auch eine andere sein.
    pub(crate) fn fall_back_to_simple_graphics(&mut self) -> bool {
        tracing::error!(einfach = self.settings.simple_graphics, "Das Fenster zeigt kein Bild");
        if self.settings.simple_graphics {
            dialog::show(&graphics::dead_end(&self.logs));
            return false;
        }
        if !dialog::ask(graphics::question()) {
            return false;
        }
        self.settings.simple_graphics = true;
        self.settings.save(&self.settings_file);
        true
    }

    /// Beendet alle Verbindungen, gibt das Profil frei und liefert den
    /// gewünschten Neustart.
    pub(crate) fn into_restart(mut self) -> Option<Restart> {
        self.farewells.finish_current();
        self.restart
    }

    pub(crate) fn frame(&mut self, net: &Net, ui: &Ui) {
        let following = match &mut self.screen {
            Screen::Menu(state) => {
                let action = state.frame(
                    ui,
                    &mut self.settings,
                    &self.release,
                    &mut self.clipboard,
                    self.profile.groups(),
                );
                match action {
                    None => Following::Stay,
                    Some(Action::Enter(entry)) => Following::Enter(entry),
                    Some(Action::Leave(group)) => {
                        self.profile.forget_group(&group);
                        self.farewells.waiting.push(group);
                        Following::Stay
                    }
                }
            }
            Screen::Group(group) => {
                match group.frame(ui, &mut self.settings, &mut self.clipboard, &mut self.profile) {
                    None => Following::Stay,
                    Some(Outcome::Home) => Following::Show(menu(net, None)),
                    Some(Outcome::Cancelled) => Following::Cancel,
                    Some(Outcome::Ended(reason)) => {
                        let unlocked = self.unlocked.take();
                        Following::Show(Screen::Menu(Menu::after(net, ui, &reason, unlocked)))
                    }
                    Some(Outcome::Install(update, group)) => Following::Show(Screen::Installing(
                        Installation::start(update, self.release.clone(), group),
                    )),
                }
            }
            Screen::Installing(installation) => {
                ui.text("Update wird installiert …", 640.0, 360.0, 24.0, TEXT, Align::Center);
                match installation.poll() {
                    None => Following::Stay,
                    Some(Ok(restart)) => {
                        self.restart = Some(restart);
                        Following::Stay
                    }
                    Some(Err(error)) => {
                        tracing::error!(%error, "Update nicht installiert");
                        Following::Show(menu(net, Some(error)))
                    }
                }
            }
        };
        let logs_at = match &self.screen {
            Screen::Group(group) if group.is_playing() => None,
            Screen::Group(_) => Some(290.0),
            _ => Some(70.0),
        };
        // Im Spiel steht die Lautstärke im Menü.
        if let Some(x) = logs_at {
            if ui.link(x, 687.0, "Protokolle öffnen") {
                log::show_folder(&self.logs);
            }
            let row = Rect::new(x + 146.0, 670.0, 278.0, 26.0);
            ui.volume(row, "Ton", 14.0, &mut self.settings.volume);
        }
        match following {
            Following::Stay => {}
            Following::Show(screen) => self.screen = screen,
            Following::Enter(entry) => {
                self.settings.name = self.settings.player_name().to_string();
                self.enter(net, entry);
            }
            Following::Cancel => {
                let previous = std::mem::replace(&mut self.screen, menu(net, None));
                if let Screen::Group(group) = previous {
                    group.leave();
                }
            }
        }
        // Nur im Menü, denn dieses Gerät kann immer nur in einer Gruppe online sein.
        if matches!(self.screen, Screen::Menu(_)) {
            let (identity, settings) = (self.profile.identity(), &self.settings);
            self.farewells.advance(|saved| {
                net.enter(GroupConfig {
                    identity: identity.clone(),
                    name: settings.player_name(),
                    mode: settings.network_mode(),
                    visible_in_lan: false,
                    entry: Entry::Resume(saved),
                })
            });
        }
        // Sofort, damit auch beim Schließen nichts verloren geht.
        if self.settings != self.stored {
            ui.stage().set_simple(self.settings.simple_graphics);
            if self.settings.volume != self.stored.volume {
                ui.speaker().set_volume(self.settings.volume);
                // Zum Einschätzen der neuen Lautstärke.
                ui.speaker().play(Sound::Pickup, 1.0);
            }
            self.settings.save(&self.settings_file);
            self.stored = self.settings.clone();
        }
    }

    fn enter(&mut self, net: &Net, entry: Entry) {
        self.farewells.finish_current();
        // Wer in eine Gruppe zurückkehrt, will sich dort nicht mehr abmelden.
        self.farewells.waiting.retain(|left| match &entry {
            Entry::Create => true,
            Entry::Join(invite) | Entry::Unlock(invite, _) => !left.is_reached_by(invite),
            Entry::Resume(saved) => !left.same_group(saved),
        });
        self.unlocked = match &entry {
            Entry::Unlock(invite, _) => Some(invite.clone()),
            _ => None,
        };
        let group = net.enter(GroupConfig {
            identity: self.profile.identity().clone(),
            name: self.settings.player_name(),
            mode: self.settings.network_mode(),
            visible_in_lan: true,
            entry,
        });
        let screen = GroupScreen::new(group, self.release.version);
        self.screen = Screen::Group(Box::new(screen));
    }
}

impl Menu {
    fn new(net: &Net, notice: Option<String>) -> Self {
        Self {
            browser: net.browse_lan(),
            page: 0,
            leaving: None,
            notice,
            refused: None,
            unlocking: None,
        }
    }

    /// Nachdem es mit einer Gruppe nicht geklappt hat. `unlocked` ist die, für die zuletzt ein
    /// Passwort eingegeben wurde: War es falsch, wird gleich noch einmal danach gefragt.
    fn after(net: &Net, ui: &Ui, reason: &EndReason, unlocked: Option<Invite>) -> Self {
        let Some(invite) = unlocked.filter(|_| *reason == EndReason::WrongPassword) else {
            return Self::new(net, Some(reason.to_string()));
        };
        ui.focus_field(PASSWORD);
        let unlocking = Some(Unlocking { invite, password: String::new(), wrong: true });
        Self { unlocking, ..Self::new(net, None) }
    }

    fn frame(
        &mut self,
        ui: &Ui,
        settings: &mut Settings,
        release: &Release,
        clipboard: &mut Option<Clipboard>,
        saved: &[SavedGroup],
    ) -> Option<Action> {
        ui.scene("Menü");
        ui.text("LANCenter", 640.0, 90.0, 52.0, TEXT, Align::Center);
        let subtitle = "Zusammen spielen – im LAN und übers Internet";
        ui.text(subtitle, 640.0, 126.0, 18.0, MUTED, Align::Center);
        if let Some(notice) = &self.notice {
            let (problem, advice) = notice.split_once('\n').unwrap_or((notice, ""));
            ui.text(problem, 640.0, 682.0, 20.0, WARNING, Align::Center);
            ui.text(advice, 640.0, 706.0, 16.0, TEXT, Align::Center);
        }
        let version = format!("Version {}", version_label());
        ui.text(&version, 1210.0, 700.0, 14.0, MUTED, Align::Right);

        let own = self.own(ui, settings, clipboard);
        let groups = self.groups(ui, release, saved);
        own.map(Action::Enter).or(groups)
    }

    /// Linke Seite: Name, Einstieg und Einstellungen.
    fn own(
        &mut self,
        ui: &Ui,
        settings: &mut Settings,
        clipboard: &mut Option<Clipboard>,
    ) -> Option<Entry> {
        const LEFT: f32 = 100.0;
        let mut entry = None;
        ui.card(Rect::new(70.0, 150.0, 550.0, 514.0));
        ui.text("Dein Name", LEFT, 182.0, 17.0, MUTED, Align::Left);
        let field = Rect::new(LEFT, 192.0, 490.0, 44.0);
        ui.text_field(field, "Name", &mut settings.name, MAX_NAME_CHARS);

        if ui.button(Rect::new(LEFT, 264.0, 490.0, 52.0), "Neue Gruppe / Spiel starten", true) {
            entry = Some(Entry::Create);
        }

        let field = Rect::new(LEFT, 340.0, 490.0, 52.0);
        let refused = self.refused.filter(|(_, since)| get_time() - since < REFUSED_SECONDS);
        let problem = refused.map(|(problem, _)| problem);
        if ui.paste_field(field, "Einladung hier einfügen", problem) || shortcut(KeyCode::V) {
            match invite_from(clipboard) {
                Ok(invite) => entry = Some(Entry::Join(invite)),
                Err(problem) => self.refused = Some((problem, get_time())),
            }
        }
        let hint = |text, y| ui.text(text, 134.0, y, 14.0, MUTED, Align::Left);
        let label = "Nur Direktverbindung, keine Hilfsserver";
        ui.checkbox(LEFT, 570.0, label, &mut settings.direct_only);
        hint("Internet klappt dann nur, wenn jemand direkt erreichbar ist", 604.0);
        ui.checkbox(LEFT, 616.0, "Einfache Grafik", &mut settings.simple_graphics);
        hint("Gegen Ruckeln: weniger Effekte, ab Neustart kantiger", 650.0);
        entry
    }

    /// Rechte Seite: eigene Gruppen und darunter andere im lokalen Netzwerk.
    fn groups(&mut self, ui: &Ui, release: &Release, saved: &[SavedGroup]) -> Option<Action> {
        const LEFT: f32 = 690.0;
        const RIGHT: f32 = 1180.0;
        const ROW: f32 = 56.0;
        ui.card(Rect::new(660.0, 150.0, 550.0, 514.0));
        let nearby = self.browser.groups();
        let mut action = None;

        ui.text("Deine Gruppen", LEFT, 182.0, 17.0, MUTED, Align::Left);
        let pages = saved.len().div_ceil(OWN_GROUPS).max(1);
        self.page = self.page.min(pages - 1);
        if pages > 1 {
            let label = format!("Seite {} von {pages}", self.page + 1);
            ui.text(&label, 1105.0, 182.0, 14.0, MUTED, Align::Center);
            if ui.small_button(Rect::new(1030.0, 164.0, 28.0, 26.0), "◀") {
                self.page = self.page.saturating_sub(1);
            }
            if ui.small_button(Rect::new(1152.0, 164.0, 28.0, 26.0), "▶") {
                self.page = (self.page + 1).min(pages - 1);
            }
        }
        if saved.is_empty() {
            let hint = "Noch keine. Erstelle eine oder tritt einer bei.";
            ui.text(hint, LEFT, 222.0, 16.0, MUTED, Align::Left);
        }
        let mut y = 194.0;
        for group in saved.iter().skip(self.page * OWN_GROUPS).take(OWN_GROUPS) {
            let online = nearby.iter().any(|other| group.is_reached_by(&other.invite));
            action =
                self.own_group(ui, Rect::new(LEFT, y, RIGHT - LEFT, ROW), group, online).or(action);
            y += ROW;
        }
        // Beim Blättern soll darunter nichts springen.
        let rows = if pages > 1 { OWN_GROUPS } else { saved.len().max(1) };
        let top = 194.0 + rows as f32 * ROW;

        ui.text("Andere im lokalen Netzwerk", LEFT, top + 30.0, 17.0, MUTED, Align::Left);
        let others: Vec<_> = nearby
            .iter()
            .filter(|other| !saved.iter().any(|group| group.is_reached_by(&other.invite)))
            .collect();
        if others.is_empty() {
            ui.text("Suche läuft …", LEFT, top + 68.0, 16.0, MUTED, Align::Left);
        }
        let visible = GROUP_ROWS - rows;
        for (row, group) in others.iter().take(visible).enumerate() {
            let y = top + 42.0 + row as f32 * ROW;
            action = self
                .nearby_group(ui, Rect::new(LEFT, y, RIGHT - LEFT, ROW), group, release)
                .or(action);
        }
        if others.len() > visible {
            let more = format!("und {} weitere", others.len() - visible);
            ui.text(&more, RIGHT, top + 30.0, 15.0, MUTED, Align::Right);
        }
        action
    }

    /// Eine Gruppe aus dem LAN. Hat sie ein Passwort, wird es an Ort und Stelle eingegeben.
    fn nearby_group(
        &mut self,
        ui: &Ui,
        area: Rect,
        group: &LanGroup,
        release: &Release,
    ) -> Option<Action> {
        let button = Rect::new(area.right() - 140.0, area.y + 4.0, 140.0, 44.0);
        let unlocking = self
            .unlocking
            .as_mut()
            .filter(|unlocking| group.locked && unlocking.invite.same_group(&group.invite));
        if let Some(unlocking) = unlocking {
            let field = Rect::new(area.x, area.y + 4.0, 336.0, 44.0);
            let password = &mut unlocking.password;
            let done =
                ui.prompt((field, PASSWORD), (button, "Beitreten"), password, MAX_PASSWORD_CHARS);
            if password.is_empty() {
                let (hint, color) = if unlocking.wrong {
                    ("Falsches Passwort".to_owned(), WARNING)
                } else {
                    (format!("Passwort von {}", title(group)), MUTED)
                };
                let hint = ui.shortened(&hint, 300.0, 16.0);
                ui.text(&hint, field.x + 24.0, field.y + 28.0, 16.0, color, Align::Left);
            }
            let password = std::mem::take(password);
            return match done {
                // Ohne Eingabe gibt es nichts zu prüfen.
                Some(true) if !password.is_empty() => {
                    Some(Action::Enter(Entry::Unlock(group.invite.clone(), password.into())))
                }
                Some(false) => {
                    self.unlocking = None;
                    None
                }
                _ => {
                    unlocking.password = password;
                    None
                }
            };
        }
        let name = ui.shortened(&title(group), 330.0, 18.0);
        ui.text(&name, area.x, area.y + 24.0, 18.0, TEXT, Align::Left);
        let other_version = group.invite.version() != release.version;
        let note = match (group.locked, other_version) {
            (true, true) => format!("Mit Passwort, Version {}", group.invite.version()),
            (false, true) => format!("Version {}", group.invite.version()),
            (true, false) => "Mit Passwort".into(),
            (false, false) => String::new(),
        };
        let color = if other_version { WARNING } else { MUTED };
        ui.text(&note, area.x, area.y + 44.0, 13.0, color, Align::Left);
        if !ui.button(button, "Beitreten", true) {
            return None;
        }
        if group.locked {
            let invite = group.invite.clone();
            self.unlocking = Some(Unlocking { invite, password: String::new(), wrong: false });
            ui.focus_field(PASSWORD);
            return None;
        }
        Some(Action::Enter(Entry::Join(group.invite.clone())))
    }

    /// Eine eigene Gruppe. Das × fragt nach, bevor man sie verlässt.
    fn own_group(
        &mut self,
        ui: &Ui,
        area: Rect,
        group: &SavedGroup,
        online: bool,
    ) -> Option<Action> {
        let right = area.x + area.w;
        let button = Rect::new(right - 176.0, area.y + 4.0, 140.0, 44.0);
        let cross = Rect::new(right - 28.0, area.y + 12.0, 28.0, 28.0);
        let line = |text: &str, y, size, color| {
            let text = ui.shortened(text, button.x - area.x - 12.0, size);
            ui.text(&text, area.x, area.y + y, size, color, Align::Left);
        };
        let asked = self.leaving.as_ref().is_some_and(|other| other.same_group(group));
        let named = !group.name().is_empty();
        let members = members(group);
        line(if named { group.name().as_str() } else { &members }, 24.0, 18.0, TEXT);
        if asked {
            line("Zurück nur mit neuer Einladung", 44.0, 13.0, WARNING);
            // Wer das × versehentlich doppelt anklickt, bricht damit nur ab.
            if ui.small_button(cross, "×") {
                self.leaving = None;
            }
            return ui.button(button, "Verlassen", true).then(|| {
                self.leaving = None;
                Action::Leave(group.clone())
            });
        }
        if online {
            line("Gerade im LAN online", 44.0, 13.0, GOOD);
        } else if named {
            line(&members, 44.0, 13.0, MUTED);
        }
        if ui.small_button(cross, "×") {
            self.leaving = Some(group.clone());
        }
        ui.button(button, "Öffnen", true).then(|| Action::Enter(Entry::Resume(group.clone())))
    }
}

/// Woran man eine eigene Gruppe erkennt.
fn members(group: &SavedGroup) -> String {
    let names: Vec<_> = group.names().map(ToString::to_string).collect();
    match names.as_slice() {
        [] => String::new(),
        [all @ .., last] if (1..3).contains(&all.len()) => format!("{} und {last}", all.join(", ")),
        [only] => only.clone(),
        [first, second, rest @ ..] => format!("{first}, {second} und {} weitere", rest.len()),
    }
}

fn title(group: &LanGroup) -> String {
    let first = group.names.first().map_or("?", |name| name.as_str());
    match group.names.len() {
        0 | 1 => first.into(),
        count => format!("{first} und {} weitere", count - 1),
    }
}

fn menu(net: &Net, notice: Option<String>) -> Screen {
    Screen::Menu(Menu::new(net, notice))
}

/// Der Fehler muss in das Feld für die Einladung passen.
fn invite_from(clipboard: &mut Option<Clipboard>) -> Result<Invite, &'static str> {
    const NOTHING: &str = "Kein Einladungscode in der Zwischenablage";
    let clipboard = clipboard.as_mut().ok_or("Zwischenablage nicht verfügbar")?;
    let text = clipboard.get_text().map_err(|_| NOTHING)?;
    Invite::find_in(&text).map_err(|error| match error {
        InviteError::NotFound => NOTHING,
        InviteError::Damaged => "Code unvollständig, bitte neu kopieren",
        InviteError::UnknownFormat => "Andere Version, bitte beide aktualisieren",
    })
}
