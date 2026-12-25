//! Installation eines geprüften Pakets über das laufende Programm.

use std::{
    fs, io,
    path::{Path, PathBuf},
    process::{Command, Stdio},
    time::{Duration, Instant},
};

use crate::{BundleError, Release, StagedUpdate, Version};

/// Erfolgreich installierte Version, bereit zum Neustart.
#[derive(Debug, Clone)]
pub struct Installed {
    pub version: Version,
    pub executable: PathBuf,
}

const CANDIDATE_PREFIX: &str = ".lancenter-neu-";

impl StagedUpdate {
    /// Ersetzt das laufende Programm. Vorher muss die neue Version bewiesen haben,
    /// dass sie auf diesem Rechner startet; sonst bleibt alles beim Alten.
    pub fn install(self, release: &Release) -> Result<Installed, BundleError> {
        let version = self.version();
        let folder = release.executable.parent().ok_or(BundleError::Damaged)?;
        let mut candidate = tempfile::Builder::new()
            .prefix(CANDIDATE_PREFIX)
            .suffix(std::env::consts::EXE_SUFFIX)
            .tempfile_in(folder)
            .map_err(BundleError::NotWritable)?;
        self.unpack(candidate.as_file_mut())?;
        make_executable(candidate.path())?;
        candidate.as_file().sync_all()?;
        // Schließen, denn eine zum Schreiben geöffnete Datei lässt sich nicht starten.
        let candidate = candidate.into_temp_path();
        if !reports_version(&candidate, version) {
            return Err(BundleError::DoesNotStart);
        }

        self_replace::self_replace(&candidate)?;
        // Ohne das Paket funktioniert das Spiel, es kann nur nicht weitergegeben
        // werden. Das darf die gelungene Installation nicht scheitern lassen.
        if let Err(error) = self.file.persist(release.bundle_path()) {
            tracing::warn!(%error, "Update-Paket nicht gespeichert");
        }
        Ok(Installed { version, executable: release.executable.clone() })
    }
}

/// Startet ein Programm mit `--version` und vergleicht die Ausgabe.
pub fn reports_version(program: &Path, version: Version) -> bool {
    const TIMEOUT: Duration = Duration::from_secs(20);

    let child = Command::new(program)
        .arg("--version")
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn();
    let Ok(mut child) = child else { return false };
    let started = Instant::now();
    while matches!(child.try_wait(), Ok(None)) {
        if started.elapsed() > TIMEOUT {
            child.kill().ok();
            break;
        }
        std::thread::sleep(Duration::from_millis(20));
    }
    child.wait_with_output().is_ok_and(|output| {
        output.status.success()
            && String::from_utf8_lossy(&output.stdout).trim() == version.to_string()
    })
}

/// Entfernt Reste einer Installation, die durch einen Absturz unterbrochen wurde.
pub fn cleanup(release: &Release) {
    /// Jüngere Dateien könnten zu einer gerade laufenden Installation gehören.
    const MIN_AGE: Duration = Duration::from_secs(3600);

    let entries = release.executable.parent().and_then(|folder| fs::read_dir(folder).ok());
    for entry in entries.into_iter().flatten().flatten() {
        let ours = entry.file_name().to_string_lossy().starts_with(".lancenter-");
        let old = entry
            .metadata()
            .and_then(|metadata| metadata.modified())
            .is_ok_and(|modified| modified.elapsed().is_ok_and(|age| age > MIN_AGE));
        if ours && old {
            fs::remove_file(entry.path()).ok();
        }
    }
}

#[cfg(unix)]
fn make_executable(path: &Path) -> io::Result<()> {
    use std::os::unix::fs::PermissionsExt;
    fs::set_permissions(path, fs::Permissions::from_mode(0o755))
}

#[cfg(not(unix))]
#[expect(clippy::unnecessary_wraps, reason = "gleiche Signatur wie unter Unix")]
fn make_executable(_path: &Path) -> io::Result<()> {
    Ok(())
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;

    #[test]
    fn program_must_start_and_report_the_expected_version() {
        let folder = tempfile::tempdir().unwrap();
        let program = folder.path().join("program");
        let version = Version::new(1, 2, 3);
        for (script, expected) in [
            ("#!/bin/sh\necho 1.2.3\n", true),
            ("#!/bin/sh\necho 1.2.4\n", false),
            ("#!/bin/sh\necho 1.2.3\nexit 1\n", false),
            ("kein Programm", false),
        ] {
            fs::write(&program, script).unwrap();
            make_executable(&program).unwrap();
            assert_eq!(reports_version(&program, version), expected, "{script}");
        }
    }
}
