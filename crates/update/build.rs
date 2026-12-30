//! Bildet die Version aus `Cargo.toml` und dem Zeitpunkt des Commits, etwa
//! `0.2.202612251935`.
//!
//! So ist jeder Commit von selbst neuer als seine Vorgänger. Fallen zwei in dieselbe Minute
//! oder ging die Uhr falsch, zählt die Zahl einfach um eins weiter.
//!
//! Das braucht die ganze Historie. Ohne sie, also ohne Git oder im flachen Klon, bleibt die
//! letzte Stelle 0; ein solcher Stand gilt als der älteste und wird nie versehentlich als
//! Update angeboten. Entwicklungsstände aus `scripts/dev.sh` tragen den Zeitpunkt des Bauens.

use std::{env, fs, path::Path, process::Command};

fn main() {
    println!("cargo::rerun-if-changed=build.rs");
    println!("cargo::rerun-if-env-changed=LANCENTER_DEV_BUILD");
    let build = env::var("LANCENTER_DEV_BUILD")
        .map_or_else(|_| commit_time().unwrap_or(0).to_string(), |time| format!("{time}-dev"));
    let (major, minor) = (env!("CARGO_PKG_VERSION_MAJOR"), env!("CARGO_PKG_VERSION_MINOR"));
    println!("cargo::rustc-env=LANCENTER_VERSION={major}.{minor}.{build}");
    // Für die Dateieigenschaften unter Windows, siehe `crates/client/build.rs`.
    println!("cargo::metadata=VERSION={major}.{minor}.{build}");
}

fn commit_time() -> Option<u64> {
    // Liegt der Quelltext nur zufällig in einem fremden Repository, zählt es nicht.
    let project = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let repository = git(&["rev-parse", "--show-toplevel"])?;
    if fs::canonicalize(project).ok()? != fs::canonicalize(repository).ok()? {
        return None;
    }
    // Das Protokoll ändert sich mit jedem Commit und jedem Wechsel des Stands.
    let log = git(&["rev-parse", "--path-format=absolute", "--git-path", "logs/HEAD"])?;
    println!("cargo::rerun-if-changed={log}");
    // Die Datei gibt es nur im flachen Klon. Mit gekürzter Historie käme derselbe Commit
    // womöglich auf eine andere Zahl.
    let shallow = git(&["rev-parse", "--path-format=absolute", "--git-path", "shallow"])?;
    if Path::new(&shallow).exists() {
        println!("cargo::rerun-if-changed={shallow}");
        return None;
    }
    // In der Zeitzone des Commits, damit jeder Rechner dieselbe Version baut.
    let times = git(&[
        "log",
        "--first-parent",
        "--reverse",
        "--no-show-signature",
        "--format=%cd",
        "--date=format:%Y%m%d%H%M",
    ])?;
    // Vom ältesten zum neuesten Commit, damit jeder Rechner auf dieselbe Zahl kommt.
    times.lines().try_fold(0, |previous, time| Some((previous + 1).max(time.parse().ok()?)))
}

fn git(arguments: &[&str]) -> Option<String> {
    let output = Command::new("git")
        .args(arguments)
        // Git setzt sie in Hooks; hier zählt nur der Projektordner.
        .env_remove("GIT_DIR")
        .env_remove("GIT_WORK_TREE")
        .env_remove("GIT_INDEX_FILE")
        .output()
        .ok()?;
    let text = String::from_utf8(output.stdout).ok()?;
    output.status.success().then(|| text.trim().to_owned())
}
