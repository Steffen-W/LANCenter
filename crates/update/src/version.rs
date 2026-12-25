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
    pub patch: u16,
}

impl Version {
    /// Version dieses Programms: die ersten beiden Stellen aus dem `Cargo.toml` des
    /// Projekts, dahinter die Anzahl der Commits.
    pub fn current() -> Self {
        env!("LANCENTER_VERSION").parse().expect("Projektversion hat die Form 1.2.3")
    }
}

impl fmt::Display for Version {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}.{}.{}", self.major, self.minor, self.patch)
    }
}

impl FromStr for Version {
    type Err = &'static str;

    fn from_str(text: &str) -> Result<Self, Self::Err> {
        const ERROR: &str = "keine Version der Form 1.2.3";
        let mut parts = text.split('.').map(|part| part.parse().map_err(|_| ERROR));
        let mut next = || parts.next().ok_or(ERROR)?;
        let version = Self { major: next()?, minor: next()?, patch: next()? };
        if parts.next().is_some() { Err(ERROR) } else { Ok(version) }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn versions_are_parsed_and_ordered_numerically() {
        let parse = |text: &str| text.parse::<Version>();
        assert!(parse("0.10.0").unwrap() > parse("0.9.9").unwrap());
        assert_eq!(parse("1.2.3").unwrap().to_string(), "1.2.3");
        for invalid in ["", "1", "1.2", "1.2.3.4", "1.2.x", "1.2.99999"] {
            assert!(parse(invalid).is_err(), "{invalid}");
        }
        Version::current();
    }
}
