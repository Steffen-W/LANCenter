//! Neustart nach einem Update.

use std::process::Command;

use lancenter_net::SavedGroup;
use lancenter_update::Installed;

/// Die Angaben gehen über Umgebungsvariablen an die neue Version. Anders als
/// Aufrufparameter sind sie für andere Benutzer des Rechners nicht sichtbar.
const GROUP: &str = "LANCENTER_GROUP";
const UPDATED: &str = "LANCENTER_UPDATED";

pub(crate) struct Restart {
    installed: Installed,
    /// Gruppe, in die die neue Version sofort zurückkehrt.
    group: Option<SavedGroup>,
}

/// Was die vorige Version beim Neustart hinterlassen hat.
#[derive(Default)]
pub(crate) struct Handover {
    pub updated: bool,
    pub group: Option<SavedGroup>,
}

impl Restart {
    pub(crate) fn new(installed: Installed, group: Option<SavedGroup>) -> Self {
        Self { installed, group }
    }

    pub(crate) fn received() -> Handover {
        Handover {
            updated: std::env::var_os(UPDATED).is_some(),
            group: std::env::var(GROUP).ok().and_then(|text| SavedGroup::parse(&text)),
        }
    }

    pub(crate) fn launch(self) {
        let mut command = Command::new(&self.installed.executable);
        command.env(UPDATED, "1").env_remove(GROUP);
        if let Some(group) = self.group {
            command.env(GROUP, group.to_string());
        }
        if let Err(error) = command.spawn() {
            // Die Installation ist abgeschlossen, ein Start von Hand genügt.
            tracing::error!(%error, version = %self.installed.version, "Neue Version startet nicht");
        }
    }
}
