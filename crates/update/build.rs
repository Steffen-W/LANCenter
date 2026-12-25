//! Bildet die Version aus `Cargo.toml` und der Anzahl der Commits.
//!
//! So ist jeder Commit von selbst neuer als seine Vorgänger. Ohne vollständige
//! Git-Historie bleibt die letzte Stelle 0; ein solcher Stand gilt als der älteste
//! und wird nie versehentlich als Update angeboten.

use std::{fs, path::Path, process::Command};

fn main() {
    println!("cargo::rerun-if-changed=build.rs");
    let patch = commit_count().unwrap_or(0);
    let (major, minor) = (env!("CARGO_PKG_VERSION_MAJOR"), env!("CARGO_PKG_VERSION_MINOR"));
    println!("cargo::rustc-env=LANCENTER_VERSION={major}.{minor}.{patch}");
}

fn commit_count() -> Option<u16> {
    // Liegt der Quelltext nur zufällig in einem fremden Repository, zählt es nicht.
    let project = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let repository = git(&["rev-parse", "--show-toplevel"])?;
    if fs::canonicalize(project).ok()? != fs::canonicalize(repository).ok()? {
        return None;
    }
    // Das Protokoll ändert sich mit jedem Commit und jedem Wechsel des Stands.
    let log = git(&["rev-parse", "--path-format=absolute", "--git-path", "logs/HEAD"])?;
    println!("cargo::rerun-if-changed={log}");
    if git(&["rev-parse", "--is-shallow-repository"])? != "false" {
        println!("cargo::warning=Unvollständige Git-Historie, Version endet auf 0");
        return None;
    }
    let count = git(&["rev-list", "--count", "HEAD"])?;
    Some(count.parse().expect("Commit-Zahl passt in die Version"))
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
