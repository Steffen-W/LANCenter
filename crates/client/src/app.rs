use arboard::Clipboard;
use lancenter_net::{HostConfig, Invite, LanBrowser, Net};
use lancenter_update::{Release, StagedUpdate};
use macroquad::prelude::*;

use crate::{
    restart::{Handover, Restart},
    round::{self, Round},
    settings::Settings,
    ui::{Align, MUTED, PANEL, TEXT, Ui, WARNING},
    update::{self, UpdateScreen},
};

/// So viele LAN-Runden passen in die Liste.
const VISIBLE_GAMES: usize = 6;

pub(crate) struct App {
    settings: Settings,
    /// Bleibt geöffnet, weil der Inhalt unter Linux sonst verloren ginge.
    clipboard: Option<Clipboard>,
    release: Release,
    screen: Screen,
    restart: Option<Restart>,
}

enum Screen {
    Menu { browser: LanBrowser, notice: Option<String> },
    Round(Box<Round>),
    Update(UpdateScreen),
    Installing(Box<Installation>),
}

struct Installation {
    /// Wird erst nach dem ersten Bild entnommen, damit die Meldung sichtbar ist.
    update: Option<StagedUpdate>,
    announced: bool,
    join: Option<Invite>,
}

enum Action {
    Host,
    Join(Invite),
    Fail(String),
}

impl App {
    pub(crate) fn new(net: &Net, release: Release, handover: Handover) -> Self {
        let mut app = Self {
            settings: Settings::load(),
            clipboard: Clipboard::new()
                .inspect_err(|error| eprintln!("Zwischenablage nicht verfügbar: {error}"))
                .ok(),
            screen: menu(net, None),
            restart: None,
            release,
        };
        if let Some(invite) = handover.join {
            app.join(net, invite);
        } else if handover.updated {
            let notice = format!("Auf Version {} aktualisiert", app.release.version);
            app.screen = menu(net, Some(notice));
        }
        app
    }

    pub(crate) fn wants_restart(&self) -> bool {
        self.restart.is_some()
    }

    /// Beendet alle Verbindungen und liefert den gewünschten Neustart.
    pub(crate) fn into_restart(self) -> Option<Restart> {
        self.restart
    }

    pub(crate) fn frame(&mut self, net: &Net, ui: &Ui) {
        let following = match &mut self.screen {
            Screen::Menu { .. } => {
                self.menu(net, ui);
                None
            }
            Screen::Round(round) => {
                round.frame(ui, &mut self.clipboard).map(|outcome| match outcome {
                    round::Outcome::Left => menu(net, None),
                    round::Outcome::Ended(reason) => menu(net, Some(reason.to_string())),
                    round::Outcome::Install(update) => installing(update, None),
                })
            }
            Screen::Update(update) => {
                update.frame(net, ui, &self.settings).map(|outcome| match outcome {
                    update::Outcome::Cancelled => menu(net, None),
                    update::Outcome::Finished(notice) => menu(net, Some(notice)),
                    update::Outcome::Install(update, invite) => installing(update, Some(invite)),
                })
            }
            Screen::Installing(installation) => {
                ui.text("Update wird installiert …", 640.0, 360.0, 24.0, TEXT, Align::Center);
                if !installation.announced {
                    installation.announced = true;
                    return;
                }
                let Some(update) = installation.update.take() else { return };
                match update.install(&self.release) {
                    Ok(installed) => {
                        self.restart = Some(Restart::new(installed, installation.join.take()));
                        None
                    }
                    Err(error) => Some(menu(net, Some(error.to_string()))),
                }
            }
        };
        if let Some(screen) = following {
            // Übrig gebliebene Tastendrücke gehören nicht ins Namensfeld.
            clear_input_queue();
            self.screen = screen;
        }
    }

    /// Tritt bei oder gleicht zuerst die Versionen an.
    fn join(&mut self, net: &Net, invite: Invite) {
        self.screen = if invite.version() == self.release.version {
            let (name, mode) = (self.settings.player_name(), self.settings.network_mode());
            Screen::Round(Box::new(Round::new(net.join(invite, name, mode))))
        } else {
            match UpdateScreen::new(invite, &self.release) {
                Ok(update) => Screen::Update(update),
                Err(notice) => menu(net, Some(notice)),
            }
        };
    }

    fn menu(&mut self, net: &Net, ui: &Ui) {
        let Screen::Menu { browser, notice } = &mut self.screen else { return };
        let mut action = None;

        ui.text("LANCenter", 640.0, 100.0, 52.0, TEXT, Align::Center);
        ui.text(
            "Zusammen spielen – im LAN und übers Internet",
            640.0,
            138.0,
            18.0,
            MUTED,
            Align::Center,
        );

        ui.panel(Rect::new(70.0, 180.0, 550.0, 440.0), PANEL);
        ui.text("Dein Name", 100.0, 220.0, 17.0, MUTED, Align::Left);
        ui.name_field(Rect::new(100.0, 232.0, 490.0, 46.0), &mut self.settings.name);
        if ui.button(Rect::new(100.0, 304.0, 490.0, 58.0), "Spiel erstellen", true) {
            action = Some(Action::Host);
        }
        let paste = (is_key_down(KeyCode::LeftControl) || is_key_down(KeyCode::LeftSuper))
            && is_key_pressed(KeyCode::V);
        if ui.button(Rect::new(100.0, 378.0, 490.0, 58.0), "Mit kopiertem Code beitreten", true)
            || paste
        {
            action = Some(match invite_from(&mut self.clipboard) {
                Ok(invite) => Action::Join(invite),
                Err(message) => Action::Fail(message),
            });
        }
        ui.text(
            "Einladung in Discord kopieren, dann hier klicken",
            100.0,
            460.0,
            15.0,
            MUTED,
            Align::Left,
        );
        ui.checkbox(100.0, 494.0, "Mein Spiel im LAN anzeigen", &mut self.settings.visible_in_lan);
        ui.checkbox(
            100.0,
            532.0,
            "Nur Direktverbindung, keine Hilfsserver",
            &mut self.settings.direct_only,
        );
        ui.text(
            "Internet klappt dann nur, wenn der Host direkt erreichbar ist",
            134.0,
            574.0,
            14.0,
            MUTED,
            Align::Left,
        );

        ui.panel(Rect::new(660.0, 180.0, 550.0, 440.0), PANEL);
        ui.text("Spiele im lokalen Netzwerk", 690.0, 220.0, 17.0, MUTED, Align::Left);
        let games = browser.games();
        if games.is_empty() {
            ui.text("Suche läuft …", 690.0, 262.0, 18.0, MUTED, Align::Left);
        }
        for (row, game) in games.iter().take(VISIBLE_GAMES).enumerate() {
            let y = 236.0 + row as f32 * 60.0;
            ui.text(game.host_name.as_str(), 690.0, y + 32.0, 20.0, TEXT, Align::Left);
            if game.invite.version() != self.release.version {
                let version = format!("Version {}", game.invite.version());
                ui.text(&version, 1024.0, y + 31.0, 14.0, WARNING, Align::Right);
            }
            if ui.button(Rect::new(1040.0, y, 140.0, 48.0), "Beitreten", true) {
                action = Some(Action::Join(game.invite.clone()));
            }
        }
        if games.len() > VISIBLE_GAMES {
            let more = format!("und {} weitere", games.len() - VISIBLE_GAMES);
            ui.text(&more, 690.0, 610.0, 15.0, MUTED, Align::Left);
        }
        if let Some(notice) = notice {
            ui.text(notice, 640.0, 668.0, 20.0, WARNING, Align::Center);
        }

        let version = format!("Version {}", self.release.version);
        ui.text(&version, 1210.0, 700.0, 14.0, MUTED, Align::Right);

        if let Some(Action::Fail(message)) = action {
            *notice = Some(message);
            return;
        }
        let Some(action) = action else { return };
        self.settings.name = self.settings.player_name().to_string();
        self.settings.save();
        match action {
            Action::Fail(_) => {}
            Action::Join(invite) => self.join(net, invite),
            Action::Host => {
                let session = net.host(HostConfig {
                    name: self.settings.player_name(),
                    mode: self.settings.network_mode(),
                    visible_in_lan: self.settings.visible_in_lan,
                });
                self.screen = Screen::Round(Box::new(Round::new(session)));
            }
        }
    }
}

fn menu(net: &Net, notice: Option<String>) -> Screen {
    Screen::Menu { browser: net.browse_lan(), notice }
}

fn installing(update: StagedUpdate, join: Option<Invite>) -> Screen {
    Screen::Installing(Box::new(Installation { update: Some(update), announced: false, join }))
}

fn invite_from(clipboard: &mut Option<Clipboard>) -> Result<Invite, String> {
    let text = clipboard
        .as_mut()
        .ok_or("Die Zwischenablage ist nicht verfügbar")?
        .get_text()
        .map_err(|_| "In der Zwischenablage ist kein Text")?;
    Invite::find_in(&text).map_err(|error| error.to_string())
}
