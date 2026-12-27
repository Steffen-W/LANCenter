//! Einstellungen, die zwischen zwei Starts erhalten bleiben.

use std::{
    fs,
    path::{Path, PathBuf},
};

use lancenter_net::{NetworkMode, PlayerName};

use crate::sound::MAX_VOLUME;

const MAIN_FILE: &str = "settings.txt";

#[derive(Debug, Clone, PartialEq, Eq)]
#[expect(clippy::struct_excessive_bools, reason = "voneinander unabhängige Schalter")]
pub(crate) struct Settings {
    pub name: String,
    pub visible_in_lan: bool,
    pub direct_only: bool,
    /// Für alte Rechner: keine Kantenglättung und weniger Teilchen.
    pub simple_graphics: bool,
    /// Von 0 bis [`MAX_VOLUME`].
    pub volume: u8,
    /// Ob die Kamera in Blechschaden und Blechrennen dem eigenen Auto folgt.
    pub chase_camera: bool,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            name: "Spieler".into(),
            visible_in_lan: true,
            direct_only: false,
            simple_graphics: false,
            volume: MAX_VOLUME,
            chase_camera: false,
        }
    }
}

impl Settings {
    /// Ein zweites gleichzeitig laufendes Programm merkt sich eigene Werte.
    pub(crate) fn file(folder: &Path, first: bool) -> PathBuf {
        folder.join(if first { MAIN_FILE } else { "settings-2.txt" })
    }

    /// Fehlt die Datei, gelten die Werte des ersten Programms oder die Vorgaben.
    pub(crate) fn load(file: &Path, folder: &Path) -> Self {
        fs::read_to_string(file)
            .or_else(|_| fs::read_to_string(folder.join(MAIN_FILE)))
            .map_or_else(|_| Self::default(), |text| Self::parse(&text))
    }

    /// Fehler sind unkritisch: Beim nächsten Start gelten dann die alten Werte.
    pub(crate) fn save(&self, file: &Path) {
        if let Err(error) = fs::write(file, self.serialize()) {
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
            "name={}\nvisible_in_lan={}\ndirect_only={}\nsimple_graphics={}\nvolume={}\nchase_camera={}\n",
            self.player_name(),
            self.visible_in_lan,
            self.direct_only,
            self.simple_graphics,
            self.volume,
            self.chase_camera
        )
    }

    /// Unbekannte oder ungültige Zeilen werden übergangen, und was fehlt, behält seine
    /// Vorgabe. So bleiben Dateien älterer und neuerer Versionen lesbar.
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
                "simple_graphics" => {
                    settings.simple_graphics = value.parse().unwrap_or(settings.simple_graphics);
                }
                "volume" => {
                    settings.volume = value.parse().unwrap_or(settings.volume).min(MAX_VOLUME);
                }
                "chase_camera" => {
                    settings.chase_camera = value.parse().unwrap_or(settings.chase_camera);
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn settings_survive_saving_and_loading() {
        let settings = Settings {
            name: "Jörg = 1".into(),
            visible_in_lan: false,
            direct_only: true,
            simple_graphics: true,
            volume: 3,
            chase_camera: true,
        };
        assert_eq!(Settings::parse(&settings.serialize()), settings);
    }

    #[test]
    fn files_of_older_versions_stay_readable() {
        let settings = Settings::parse("name=Anna\nvisible_in_lan=false\ndirect_only=true\n");
        let expected = Settings {
            name: "Anna".into(),
            visible_in_lan: false,
            direct_only: true,
            ..Settings::default()
        };
        assert_eq!(settings, expected);
    }

    #[test]
    fn a_second_program_keeps_its_own_name() {
        let folder = tempfile::tempdir().unwrap();
        let [first, second] = [true, false].map(|first| Settings::file(folder.path(), first));
        let load = |file| Settings::load(file, folder.path()).name;
        Settings { name: "Anna".into(), ..Settings::default() }.save(&first);
        assert_eq!(load(&second), "Anna");
        Settings { name: "Ben".into(), ..Settings::default() }.save(&second);
        assert_eq!([load(&first), load(&second)], ["Anna", "Ben"]);
    }

    #[test]
    fn damaged_files_fall_back_to_defaults() {
        assert_eq!(
            Settings::parse("quatsch\nvisible_in_lan=vielleicht\nvolume=200\nname="),
            Settings::default()
        );
    }
}
