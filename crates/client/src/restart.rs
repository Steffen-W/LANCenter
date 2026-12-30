//! Neustart nach einem Update und Start anderer Programme.

use std::{ffi::OsStr, process::Command};

use lancenter_net::{Profile, SavedGroup};
use lancenter_update::Installed;

/// Die Angaben gehen über Umgebungsvariablen an die neue Version. Anders als
/// Aufrufparameter sind sie für andere Benutzer des Rechners nicht sichtbar.
const GROUP: &str = "LANCENTER_GROUP";
const UPDATED: &str = "LANCENTER_UPDATED";
const AGAIN: &str = "LANCENTER_AGAIN";

/// Startet ein anderes Programm. Ohne die Angaben der vorigen Version, denn das
/// Geheimnis der Gruppe geht außer der neuen Version niemanden etwas an.
pub(crate) fn command(program: impl AsRef<OsStr>) -> Command {
    let mut command = Command::new(program);
    command.env_remove(GROUP).env_remove(UPDATED).env_remove(AGAIN);
    command
}

pub(crate) struct Restart {
    installed: Installed,
    /// Gruppe, in die die neue Version sofort zurückkehrt.
    group: Option<SavedGroup>,
}

/// Was die vorige Version beim Neustart hinterlassen hat.
#[derive(Default)]
pub(crate) struct Handover {
    pub updated: bool,
    /// Dasselbe Programm hat sich selbst noch einmal gestartet.
    pub again: bool,
    pub group: Option<SavedGroup>,
    pub notice: Option<&'static str>,
}

impl Handover {
    /// Kehrt mit `--resume` sofort in die zuletzt benutzte Gruppe zurück.
    pub(crate) fn resume(&mut self, profile: &Profile) {
        if profile.is_first() {
            self.group = self.group.take().or_else(|| profile.groups().first().cloned());
        } else {
            self.notice =
                Some("LANCenter läuft schon\nSchließe es, um in deine Gruppe zurückzukehren");
        }
    }
}

/// Startet dasselbe Programm mit denselben Angaben noch einmal, damit eine Einstellung
/// gilt, die beim Öffnen des Fensters feststehen muss.
pub(crate) fn again() {
    let started = std::env::current_exe().and_then(|program| {
        command(program).args(std::env::args_os().skip(1)).env(AGAIN, "1").spawn()
    });
    if let Err(error) = started {
        tracing::error!(%error, "Neustart gelingt nicht");
    }
}

impl Restart {
    pub(crate) fn new(installed: Installed, group: Option<SavedGroup>) -> Self {
        Self { installed, group }
    }

    pub(crate) fn received() -> Handover {
        Handover {
            updated: std::env::var_os(UPDATED).is_some(),
            again: std::env::var_os(AGAIN).is_some(),
            group: std::env::var(GROUP).ok().and_then(|text| SavedGroup::parse(&text)),
            notice: None,
        }
    }

    pub(crate) fn launch(self) {
        let mut command = command(&self.installed.executable);
        command.env(UPDATED, "1");
        if let Some(group) = self.group {
            command.env(GROUP, group.to_string());
        }
        if let Err(error) = command.spawn() {
            // Die Installation ist abgeschlossen, ein Start von Hand genügt.
            tracing::error!(%error, version = %self.installed.version, "Neue Version startet nicht");
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn other_programs_never_inherit_the_secret_of_the_group() {
        let command = command("programm");
        for name in [GROUP, UPDATED, AGAIN] {
            assert!(command.get_envs().any(|entry| entry == (OsStr::new(name), None)), "{name}");
        }
    }
}
