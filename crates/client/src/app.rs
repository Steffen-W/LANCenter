//! Ablauf des Programms: Startmenü, Gruppe und Installation eines Updates.

use std::{path::PathBuf, thread::JoinHandle};

use arboard::Clipboard;
use lancenter_net::{
    Entry, GroupConfig, Invite, InviteError, LanBrowser, LanGroup, Net, Profile, SavedGroup,
};
use lancenter_update::{BundleError, Installed, Release, StagedUpdate};
use macroquad::prelude::*;

use crate::{
    Start, dialog, graphics,
    group::{GroupScreen, Outcome},
    log,
    restart::Restart,
    scene::palette::{MUTED, TEXT, WARNING},
    settings::Settings,
    sound::Sound,
    ui::{Align, Ui, shortcut},
    version_label,
};

/// So viele LAN-Gruppen passen in die Liste.
const VISIBLE_GROUPS: usize = 6;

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
    /// Gruppe endgültig verlassen und zurück ins Menü.
    Leave,
}

struct Menu {
    browser: LanBrowser,
    /// Frühere Gruppe, in die man zurückkehren kann.
    saved: Option<SavedGroup>,
    notice: Option<String>,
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
            screen: menu(net, &profile, notice),
            restart: None,
            profile,
            logs,
            release,
        };
        if let Some(group) = handover.group {
            app.enter(net, Entry::Resume(group), false);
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
    pub(crate) fn into_restart(self) -> Option<Restart> {
        self.restart
    }

    pub(crate) fn frame(&mut self, net: &Net, ui: &Ui) {
        let following = match &mut self.screen {
            Screen::Menu(state) => {
                let entry = state.frame(ui, &mut self.settings, &self.release, &mut self.clipboard);
                if let Some(entry) = entry {
                    let keep_previous = state.saved.is_some();
                    self.settings.name = self.settings.player_name().to_string();
                    self.enter(net, entry, keep_previous);
                }
                Following::Stay
            }
            Screen::Group(group) => {
                match group.frame(ui, &mut self.settings, &mut self.clipboard, &self.profile) {
                    None => Following::Stay,
                    Some(Outcome::Left) => Following::Leave,
                    Some(Outcome::Ended(reason)) => {
                        Following::Show(menu(net, &self.profile, Some(reason.to_string())))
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
                        Following::Show(menu(net, &self.profile, Some(error)))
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
            Following::Leave => self.leave(net),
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

    fn leave(&mut self, net: &Net) {
        if matches!(&self.screen, Screen::Group(group) if group.is_saved()) {
            self.profile.forget_group();
        }
        let previous = std::mem::replace(&mut self.screen, menu(net, &self.profile, None));
        if let Screen::Group(group) = previous {
            group.leave();
        }
    }

    fn enter(&mut self, net: &Net, entry: Entry, keep_previous: bool) {
        // Wer zurückkehrt, ersetzt nichts.
        let keep_previous = keep_previous && !matches!(entry, Entry::Resume(_));
        let group = net.enter(GroupConfig {
            identity: self.profile.identity().clone(),
            name: self.settings.player_name(),
            mode: self.settings.network_mode(),
            visible_in_lan: self.settings.visible_in_lan,
            entry,
        });
        let screen = GroupScreen::new(group, self.release.version, keep_previous);
        self.screen = Screen::Group(Box::new(screen));
    }
}

impl Menu {
    /// Liefert, wie es in eine Gruppe gehen soll.
    fn frame(
        &mut self,
        ui: &Ui,
        settings: &mut Settings,
        release: &Release,
        clipboard: &mut Option<Clipboard>,
    ) -> Option<Entry> {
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
        let nearby = self.nearby(ui, release);
        own.or(nearby)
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
        ui.name_field(Rect::new(LEFT, 192.0, 490.0, 44.0), &mut settings.name);

        let mut y = 252.0;
        if let Some(saved) = &self.saved {
            if ui.button(Rect::new(LEFT, y, 490.0, 52.0), "Wieder verbinden", true) {
                entry = Some(Entry::Resume(saved.clone()));
            }
            let mut names: Vec<_> = saved.names().map(ToString::to_string).collect();
            if names.len() > 3 {
                let more = names.split_off(3).len();
                names.push(format!("{more} weiteren"));
            }
            let hint = if names.is_empty() {
                "Zuletzt erstellte Gruppe, noch ohne Mitglieder".into()
            } else {
                format!("Gruppe mit {}", names.join(", "))
            };
            ui.text(&hint, LEFT, y + 72.0, 14.0, MUTED, Align::Left);
            y += 88.0;
        }
        if ui.button(Rect::new(LEFT, y, 490.0, 52.0), "Neue Gruppe erstellen", true) {
            entry = Some(Entry::Create);
        }
        let hint = "Dort kopierst du die Einladung und schickst sie den anderen";
        ui.text(hint, LEFT, y + 72.0, 14.0, MUTED, Align::Left);
        let join = Rect::new(LEFT, y + 88.0, 490.0, 52.0);
        if ui.button(join, "Mit kopiertem Code beitreten", true) || shortcut(KeyCode::V) {
            match invite_from(clipboard) {
                Ok(invite) => entry = Some(Entry::Join(invite)),
                Err(message) => self.notice = Some(message),
            }
        }
        let hint = "Zuerst die Einladung kopieren, die dir jemand geschickt hat";
        ui.text(hint, LEFT, y + 160.0, 14.0, MUTED, Align::Left);

        let hint = |text, y| ui.text(text, 134.0, y, 14.0, MUTED, Align::Left);
        ui.checkbox(LEFT, 518.0, "Im LAN anzeigen", &mut settings.visible_in_lan);
        hint("Dort kann dann jeder beitreten", 554.0);
        let label = "Nur Direktverbindung, keine Hilfsserver";
        ui.checkbox(LEFT, 566.0, label, &mut settings.direct_only);
        hint("Internet klappt dann nur, wenn jemand direkt erreichbar ist", 602.0);
        ui.checkbox(LEFT, 614.0, "Einfache Grafik", &mut settings.simple_graphics);
        hint("Für ältere Rechner. Wirkt ganz erst nach dem nächsten Start", 650.0);
        entry
    }

    /// Rechte Seite: Gruppen im lokalen Netzwerk.
    fn nearby(&self, ui: &Ui, release: &Release) -> Option<Entry> {
        let mut entry = None;
        ui.card(Rect::new(660.0, 150.0, 550.0, 514.0));
        ui.text("Gruppen im lokalen Netzwerk", 690.0, 184.0, 17.0, MUTED, Align::Left);
        let groups = self.browser.groups();
        if groups.is_empty() {
            ui.text("Suche läuft …", 690.0, 232.0, 18.0, MUTED, Align::Left);
        }
        for (row, group) in groups.iter().take(VISIBLE_GROUPS).enumerate() {
            let y = 210.0 + row as f32 * 64.0;
            ui.text(&title(group), 690.0, y + 32.0, 18.0, TEXT, Align::Left);
            if group.invite.version() != release.version {
                let version = format!("Version {}", group.invite.version());
                ui.text(&version, 690.0, y + 52.0, 13.0, WARNING, Align::Left);
            }
            if ui.button(Rect::new(1040.0, y + 4.0, 140.0, 46.0), "Beitreten", true) {
                entry = Some(Entry::Join(group.invite.clone()));
            }
        }
        if groups.len() > VISIBLE_GROUPS {
            let more = format!("und {} weitere", groups.len() - VISIBLE_GROUPS);
            ui.text(&more, 690.0, 640.0, 15.0, MUTED, Align::Left);
        }
        entry
    }
}

fn title(group: &LanGroup) -> String {
    let first = group.names.first().map_or("?", |name| name.as_str());
    match group.names.len() {
        0 | 1 => first.into(),
        count => format!("{first} und {} weitere", count - 1),
    }
}

fn menu(net: &Net, profile: &Profile, notice: Option<String>) -> Screen {
    Screen::Menu(Menu { browser: net.browse_lan(), saved: profile.load_group(), notice })
}

fn invite_from(clipboard: &mut Option<Clipboard>) -> Result<Invite, String> {
    let text = clipboard
        .as_mut()
        .ok_or("Die Zwischenablage ist nicht verfügbar")?
        .get_text()
        .map_err(|_| "In der Zwischenablage ist kein Text")?;
    Invite::find_in(&text).map_err(|error| {
        let advice = match error {
            InviteError::NotFound => {
                "Kopiere die Einladung, die dir jemand geschickt hat, oder erstelle selbst eine Gruppe"
            }
            InviteError::Damaged => "Kopiere die Nachricht mit der Einladung noch einmal vollständig",
            InviteError::UnknownFormat => "Installiert beide die aktuelle Version und kopiert die Einladung dann neu",
        };
        format!("{error}\n{advice}")
    })
}
