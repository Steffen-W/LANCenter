//! Versionsnummern und wann eine die andere ersetzen darf.

use std::{fmt, str::FromStr};

use serde::{Deserialize, Serialize};

/// Spielversion. Nur gleiche Versionen spielen zusammen.
///
/// Reihenfolge und Typen der Felder sind Teil des Einladungs- und des
/// Paketformats und dürfen sich nie ändern.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
pub struct Version {
    pub major: u16,
    pub minor: u16,
    /// Datum und Uhrzeit als Zahl, etwa `202612251935`.
    pub build: u64,
    /// Von `scripts/dev.sh` zum Ausprobieren gebaut.
    pub dev: bool,
}

const DEV_SUFFIX: &str = "-dev";

impl Version {
    /// Fertige Version, kein Entwicklungsstand.
    pub const fn new(major: u16, minor: u16, build: u64) -> Self {
        Self { major, minor, build, dev: false }
    }

    /// Version dieses Programms: die ersten beiden Stellen aus dem `Cargo.toml` des
    /// Projekts, dahinter der Zeitpunkt des Commits.
    pub fn current() -> Self {
        env!("LANCENTER_VERSION").parse().expect("Projektversion hat die Form 1.2.3")
    }

    /// Ob diese Version die laufende ersetzen darf.
    ///
    /// Ein Release nimmt nie einen Entwicklungsstand an, damit er nicht bei Mitspielern
    /// landet. Umgekehrt führt von dort jedes Release zurück.
    pub fn updates(self, running: Self) -> bool {
        match (self.dev, running.dev) {
            (true, false) => false,
            (false, true) => true,
            _ => self > running,
        }
    }

    /// Ob das ohne Nachfrage geschehen soll: nur zwischen Entwicklungsständen.
    pub fn updates_unasked(self, running: Self) -> bool {
        self.dev && running.dev && self.updates(running)
    }
}

impl fmt::Display for Version {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let suffix = if self.dev { DEV_SUFFIX } else { "" };
        write!(f, "{}.{}.{}{suffix}", self.major, self.minor, self.build)
    }
}

impl FromStr for Version {
    type Err = &'static str;

    fn from_str(text: &str) -> Result<Self, Self::Err> {
        const ERROR: &str = "keine Version der Form 1.2.3 oder 1.2.3-dev";
        let numbers = text.strip_suffix(DEV_SUFFIX);
        let mut parts = numbers.unwrap_or(text).split('.');
        let mut next = || parts.next().ok_or(ERROR);
        let (major, minor, build) = (next()?, next()?, next()?);
        if parts.next().is_some() {
            return Err(ERROR);
        }
        Ok(Self {
            major: major.parse().map_err(|_| ERROR)?,
            minor: minor.parse().map_err(|_| ERROR)?,
            build: build.parse().map_err(|_| ERROR)?,
            dev: numbers.is_some(),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn versions_are_parsed_and_ordered_numerically() {
        let parse = |text: &str| text.parse::<Version>();
        assert!(parse("0.10.0").unwrap() > parse("0.9.9").unwrap());
        for text in ["1.2.3", "0.2.202612251935", "0.2.202612251935-dev"] {
            assert_eq!(parse(text).unwrap().to_string(), text);
        }
        for invalid in ["", "1", "1.2", "1.2.3.4", "1.2.x", "1.99999.3", "1.2.3-neu", "1.2-dev"] {
            assert!(parse(invalid).is_err(), "{invalid}");
        }
        Version::current();
    }

    #[test]
    fn dev_builds_never_reach_releases_and_replace_each_other_unasked() {
        let [old, new, dev, next] =
            ["0.2.9", "0.2.202612251935", "0.2.202612251940-dev", "0.2.202612251941-dev"]
                .map(|text| text.parse().unwrap());
        let cases: [(Version, Version, bool, bool); 8] = [
            (new, old, true, false),
            (old, new, false, false),
            (old, old, false, false),
            (dev, old, false, false),
            (old, dev, true, false),
            (next, dev, true, true),
            (dev, next, false, false),
            (dev, dev, false, false),
        ];
        for (offered, running, updates, unasked) in cases {
            let result = (offered.updates(running), offered.updates_unasked(running));
            assert_eq!(result, (updates, unasked), "{offered} statt {running}");
        }
    }
}
