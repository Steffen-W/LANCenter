//! Die laufende Version und der Schlüssel, dem sie vertraut.

use std::{io, path::PathBuf};

use data_encoding::HEXLOWER;
use ed25519_dalek::{Signature, VerifyingKey};

use crate::{Bundle, Version};

/// Öffentlicher Schlüssel des Entwicklers, erzeugt mit `lancenter-release keygen`.
const RELEASE_KEY: &str = include_str!("../release-key.pub");
/// Trennt diese Signaturen von allen anderen Verwendungen des Schlüssels.
pub(crate) const SIGNATURE_CONTEXT: &[u8] = b"lancenter-release-v1\0";

/// Dateiname des Update-Pakets neben dem Programm.
const BUNDLE_FILE: &str = "lancenter.update";

/// Kennung der Plattform, für die dieses Programm gebaut wurde.
pub fn platform() -> String {
    format!("{}-{}", std::env::consts::OS, std::env::consts::ARCH)
}

/// Schlüssel, dessen Signaturen anerkannt werden.
#[derive(Debug, Clone)]
pub struct Trust(VerifyingKey);

impl Trust {
    pub fn new(key: VerifyingKey) -> Self {
        Self(key)
    }

    /// Fest eingebauter Schlüssel des Entwicklers.
    pub fn developer() -> Self {
        let bytes = HEXLOWER.decode(RELEASE_KEY.trim().as_bytes()).ok();
        let key = bytes
            .and_then(|bytes| <[u8; 32]>::try_from(bytes).ok())
            .and_then(|bytes| VerifyingKey::from_bytes(&bytes).ok())
            .expect("release-key.pub enthält einen gültigen Schlüssel");
        Self(key)
    }

    pub(crate) fn verify(&self, manifest: &[u8], signature: &[u8]) -> bool {
        let message = [SIGNATURE_CONTEXT, manifest].concat();
        Signature::from_slice(signature)
            .is_ok_and(|signature| self.0.verify_strict(&message, &signature).is_ok())
    }
}

/// Die laufende Spielversion und was sie über Updates wissen muss.
#[derive(Debug, Clone)]
pub struct Release {
    pub version: Version,
    pub trust: Trust,
    /// Das laufende Programm. Beim Start ermittelt, weil Linux nach dem
    /// Austausch der Datei keinen brauchbaren Pfad mehr liefert.
    pub executable: PathBuf,
}

impl Release {
    /// Angaben zum gerade laufenden Programm.
    pub fn running() -> io::Result<Self> {
        Ok(Self {
            version: Version::current(),
            trust: Trust::developer(),
            executable: std::env::current_exe()?,
        })
    }

    pub fn bundle_path(&self) -> PathBuf {
        self.executable.with_file_name(BUNDLE_FILE)
    }

    /// Paket zum Weitergeben. Nur wenn es zur laufenden Version gehört; bei
    /// selbst gebauten Programmen fehlt es normalerweise.
    pub fn bundle(&self) -> Option<Bundle> {
        Bundle::open(&self.bundle_path(), &self.trust)
            .ok()
            .filter(|bundle| bundle.version() == self.version)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn embedded_key_is_valid() {
        Trust::developer();
    }
}
