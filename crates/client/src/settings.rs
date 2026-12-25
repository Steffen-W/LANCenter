//! Einstellungen, die zwischen zwei Starts erhalten bleiben.

use std::{fs, io, path::PathBuf};

use lancenter_net::{NetworkMode, PlayerName};

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Settings {
    pub name: String,
    pub visible_in_lan: bool,
    pub direct_only: bool,
}

impl Default for Settings {
    fn default() -> Self {
        Self { name: "Spieler".into(), visible_in_lan: true, direct_only: false }
    }
}

impl Settings {
    pub(crate) fn load() -> Self {
        path()
            .and_then(|path| fs::read_to_string(path).ok())
            .map_or_else(Self::default, |text| Self::parse(&text))
    }

    /// Fehler sind unkritisch: Beim nächsten Start gelten dann die alten Werte.
    pub(crate) fn save(&self) {
        let write = || {
            let path = path().ok_or(io::ErrorKind::NotFound)?;
            fs::create_dir_all(path.parent().ok_or(io::ErrorKind::NotFound)?)?;
            fs::write(path, self.serialize())
        };
        if let Err(error) = write() {
            tracing::warn!(%error, "Einstellungen nicht gespeichert");
        }
    }

    pub(crate) fn player_name(&self) -> PlayerName {
        self.name.as_str().into()
    }

    pub(crate) fn network_mode(&self) -> NetworkMode {
        if self.direct_only { NetworkMode::DirectOnly } else { NetworkMode::Automatic }
    }

    fn serialize(&self) -> String {
        format!(
            "name={}\nvisible_in_lan={}\ndirect_only={}\n",
            self.player_name(),
            self.visible_in_lan,
            self.direct_only
        )
    }

    /// Unbekannte oder ungültige Zeilen werden übergangen.
    fn parse(text: &str) -> Self {
        let mut settings = Self::default();
        for (key, value) in text.lines().filter_map(|line| line.split_once('=')) {
            match key {
                "name" => settings.name = PlayerName::from(value).to_string(),
                "visible_in_lan" => {
                    settings.visible_in_lan = value.parse().unwrap_or(settings.visible_in_lan);
                }
                "direct_only" => {
                    settings.direct_only = value.parse().unwrap_or(settings.direct_only);
                }
                _ => {}
            }
        }
        settings
    }
}

/// Ordner für alles, was dieses Programm dauerhaft speichert.
pub(crate) fn folder() -> Option<PathBuf> {
    let directories = directories::ProjectDirs::from("", "", "lancenter")?;
    Some(directories.config_dir().to_owned())
}

fn path() -> Option<PathBuf> {
    Some(folder()?.join("settings.txt"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn settings_survive_saving_and_loading() {
        let settings =
            Settings { name: "Jörg = 1".into(), visible_in_lan: false, direct_only: true };
        assert_eq!(Settings::parse(&settings.serialize()), settings);
    }

    #[test]
    fn damaged_files_fall_back_to_defaults() {
        assert_eq!(
            Settings::parse("quatsch\nvisible_in_lan=vielleicht\nname="),
            Settings::default()
        );
    }
}
