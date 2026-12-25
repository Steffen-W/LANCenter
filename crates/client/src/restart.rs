//! Neustart nach einem Update.

use std::process::Command;

use lancenter_net::Invite;
use lancenter_update::Installed;

/// Die Angaben gehen über Umgebungsvariablen an die neue Version. Anders als
/// Aufrufparameter sind sie für andere Benutzer des Rechners nicht sichtbar.
const JOIN: &str = "LANCENTER_JOIN";
const UPDATED: &str = "LANCENTER_UPDATED";

pub(crate) struct Restart {
    installed: Installed,
    /// Runde, der die neue Version sofort beitritt.
    join: Option<Invite>,
}

/// Was die vorige Version beim Neustart hinterlassen hat.
#[derive(Default)]
pub(crate) struct Handover {
    pub updated: bool,
    pub join: Option<Invite>,
}

impl Restart {
    pub(crate) fn new(installed: Installed, join: Option<Invite>) -> Self {
        Self { installed, join }
    }

    pub(crate) fn received() -> Handover {
        Handover {
            updated: std::env::var_os(UPDATED).is_some(),
            join: std::env::var(JOIN).ok().and_then(|code| Invite::find_in(&code).ok()),
        }
    }

    pub(crate) fn launch(self) {
        let mut command = Command::new(&self.installed.executable);
        command.env(UPDATED, "1").env_remove(JOIN);
        if let Some(invite) = self.join {
            command.env(JOIN, invite.to_string());
        }
        if let Err(error) = command.spawn() {
            // Die Installation ist abgeschlossen, ein Start von Hand genügt.
            eprintln!("Version {} ließ sich nicht starten: {error}", self.installed.version);
        }
    }
}
