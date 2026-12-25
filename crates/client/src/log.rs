//! Protokolldatei für die Fehlersuche.
//!
//! Sie enthält Namen, IP-Adressen und den Verlauf der Verbindungen, aber niemals
//! Einladungscodes oder Schlüssel. Man kann sie also privat weitergeben.

use std::{
    fs::{self, File, OpenOptions},
    io::{self, Write},
    panic,
    path::{Path, PathBuf},
    process::Command,
    sync::Mutex,
    thread,
};

use crate::crash;
use tracing_subscriber::{EnvFilter, fmt::writer::MakeWriterExt};

/// Mit `RUST_LOG` lässt sich mehr anzeigen, etwa `RUST_LOG=info,iroh=debug`.
const DEFAULT_FILTER: &str = "warn,lancenter=info";
/// Ab dieser Größe beginnt beim Start eine neue Datei, die vorige bleibt erhalten.
const ROTATE_ABOVE: u64 = 1_000_000;
/// Mehr schreibt ein einzelner Lauf nicht, damit nie die Festplatte vollläuft.
const MAX_PER_RUN: usize = 10_000_000;

/// Eigener Ordner, damit niemand versehentlich den Schlüssel mitverschickt.
pub(crate) fn folder(profile: &Path) -> PathBuf {
    profile.join("logs")
}

/// Beginnt das Protokoll. Ohne Schreibrechte bleibt nur die Ausgabe im Terminal.
/// `name` unterscheidet mehrere gleichzeitig laufende Programme.
pub(crate) fn start(folder: &Path, name: &str) {
    let filter =
        EnvFilter::try_from_default_env().unwrap_or_else(|_| EnvFilter::new(DEFAULT_FILTER));
    let subscriber = tracing_subscriber::fmt().with_env_filter(filter).with_ansi(false);
    match open(folder, name) {
        Ok(file) => {
            let file = Mutex::new(Limited { inner: file, left: MAX_PER_RUN });
            subscriber.with_writer(file.and(io::stderr)).init();
        }
        Err(error) => {
            subscriber.with_writer(io::stderr).init();
            tracing::warn!(%error, "Protokolldatei nicht verfügbar");
        }
    }
    // Unter Windows gibt es kein Terminal, ein Absturz bliebe sonst unerklärt.
    let previous = panic::take_hook();
    let main = thread::current().id();
    let folder = folder.to_owned();
    panic::set_hook(Box::new(move |info| {
        let trace = std::backtrace::Backtrace::force_capture();
        tracing::error!("Absturz: {info}\n{trace}");
        previous(info);
        // Fehler in Hintergrundaufgaben beenden das Programm nicht.
        if thread::current().id() == main {
            crash::report(info.payload_as_str().unwrap_or("unbekannt"), &folder);
        }
    }));
}

fn open(folder: &Path, name: &str) -> io::Result<File> {
    fs::create_dir_all(folder)?;
    let path = folder.join(format!("{name}.log"));
    if fs::metadata(&path).is_ok_and(|metadata| metadata.len() > ROTATE_ABOVE) {
        fs::rename(&path, folder.join(format!("{name}.alt.log")))?;
    }
    OpenOptions::new().create(true).append(true).open(path)
}

/// Öffnet den Ordner mit den Protokollen im Dateimanager.
pub(crate) fn show_folder(folder: &Path) {
    let program = if cfg!(windows) {
        "explorer"
    } else if cfg!(target_os = "macos") {
        "open"
    } else {
        "xdg-open"
    };
    if let Err(error) = Command::new(program).arg(folder).spawn() {
        tracing::warn!(%error, "Ordner lässt sich nicht öffnen");
    }
}

/// Verwirft alles, was über die erlaubte Menge hinausgeht.
struct Limited<W> {
    inner: W,
    left: usize,
}

impl<W: Write> Write for Limited<W> {
    fn write(&mut self, data: &[u8]) -> io::Result<usize> {
        if data.len() > self.left {
            self.left = 0;
        } else {
            self.inner.write_all(data)?;
            self.left -= data.len();
        }
        Ok(data.len())
    }

    fn flush(&mut self) -> io::Result<()> {
        self.inner.flush()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn large_logs_are_rotated_once() {
        let folder = tempfile::tempdir().unwrap();
        let path = folder.path().join("x.log");
        fs::write(&path, vec![b'a'; ROTATE_ABOVE as usize + 1]).unwrap();
        open(folder.path(), "x").unwrap().write_all(b"neu").unwrap();
        open(folder.path(), "x").unwrap().write_all(b"er").unwrap();
        assert_eq!(fs::read(&path).unwrap(), b"neuer");
        let previous = fs::metadata(folder.path().join("x.alt.log")).unwrap();
        assert_eq!(previous.len(), ROTATE_ABOVE + 1);
    }

    #[test]
    fn a_single_run_cannot_fill_the_disk() {
        let mut log = Limited { inner: Vec::new(), left: 5 };
        for text in ["abc", "zu lang", "d"] {
            log.write_all(text.as_bytes()).unwrap();
        }
        assert_eq!(log.inner, b"abc");
    }
}
