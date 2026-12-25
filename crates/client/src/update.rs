//! Bildschirm für den Abgleich verschiedener Spielversionen.

use lancenter_net::{Invite, Net, Transfer, TransferState};
use lancenter_update::{Bundle, Release, StagedUpdate, Version};
use macroquad::prelude::*;

use crate::{
    settings::Settings,
    ui::{Align, MUTED, PANEL, TEXT, Ui},
};

pub(crate) enum Outcome {
    Cancelled,
    /// Meldung für das Menü.
    Finished(String),
    /// Paket ist da; nach der Installation dieser Runde beitreten.
    Install(StagedUpdate, Invite),
}

/// Der Host spielt eine andere Version als dieser Rechner.
pub(crate) struct UpdateScreen {
    invite: Invite,
    own: Version,
    /// Eigenes, neueres Paket für den Host. Ohne Paket wird beim Host geladen.
    bundle: Option<Bundle>,
    transfer: Option<Transfer>,
}

impl UpdateScreen {
    /// `Err` mit einer Erklärung, wenn sich die Versionen nicht angleichen lassen.
    pub(crate) fn new(invite: Invite, release: &Release) -> Result<Self, String> {
        let bundle = if invite.version() < release.version {
            let explain = || {
                format!(
                    "Der Host spielt Version {}, du hast {}. Er muss von Hand aktualisieren.",
                    invite.version(),
                    release.version
                )
            };
            Some(release.bundle().ok_or_else(explain)?)
        } else {
            None
        };
        Ok(Self { invite, own: release.version, bundle, transfer: None })
    }

    pub(crate) fn frame(&mut self, net: &Net, ui: &Ui, settings: &Settings) -> Option<Outcome> {
        ui.panel(Rect::new(240.0, 200.0, 800.0, 320.0), PANEL);
        let versions = format!("Host: {}   ·   Du: {}", self.invite.version(), self.own);
        ui.text(&versions, 640.0, 300.0, 18.0, MUTED, Align::Center);

        match self.transfer.as_ref().map(Transfer::state) {
            None => {
                let (title, action) = if self.bundle.is_some() {
                    ("Der Host hat eine ältere Version", "Dem Host das Update anbieten")
                } else {
                    ("Der Host hat eine neuere Version", "Vom Host laden und neu starten")
                };
                ui.text(title, 640.0, 260.0, 26.0, TEXT, Align::Center);
                ui.text(
                    "Installiert werden nur Versionen, die der Entwickler signiert hat.",
                    640.0,
                    345.0,
                    15.0,
                    MUTED,
                    Align::Center,
                );
                if ui.button(Rect::new(460.0, 380.0, 360.0, 50.0), action, true) {
                    let (invite, name) = (self.invite.clone(), settings.player_name());
                    let mode = settings.network_mode();
                    self.transfer = Some(match self.bundle.clone() {
                        Some(bundle) => net.offer_update(bundle, invite, name, mode),
                        None => net.fetch_update(invite, name, mode),
                    });
                }
            }
            Some(TransferState::Connecting) => title(ui, "Verbindung wird aufgebaut …"),
            Some(TransferState::WaitingForAnswer) => title(ui, "Warte auf Zustimmung des Hosts …"),
            Some(TransferState::Transferring { done, total }) => {
                title(ui, "Update wird übertragen …");
                ui.progress(Rect::new(340.0, 360.0, 600.0, 26.0), done, total);
            }
            Some(TransferState::Received) => {
                let update = self.transfer.as_ref().and_then(Transfer::take_update)?;
                return Some(Outcome::Install(update, self.invite.clone()));
            }
            Some(TransferState::Delivered) => {
                return Some(Outcome::Finished(
                    "Der Host startet neu und braucht dann eine neue Einladung".into(),
                ));
            }
            Some(TransferState::Failed(error)) => {
                return Some(Outcome::Finished(error.to_string()));
            }
        }
        let cancel = ui.button(Rect::new(540.0, 446.0, 200.0, 44.0), "Abbrechen", true);
        cancel.then_some(Outcome::Cancelled)
    }
}

fn title(ui: &Ui, text: &str) {
    ui.text(text, 640.0, 260.0, 26.0, TEXT, Align::Center);
}
