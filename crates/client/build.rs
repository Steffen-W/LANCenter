//! Hält fest, aus welchem Commit das Programm gebaut wurde, und stellt den Linker ein.
//!
//! Der Commit dient nur der Anzeige und der Fehlersuche. Die Versionsnummer selbst
//! entsteht in `crates/update/build.rs`.

use std::process::Command;

fn main() {
    // Jede Änderung am Quelltext kann aus dem Commit einen geänderten Stand machen.
    for path in ["..", "../../Cargo.toml", "../../Cargo.lock"] {
        println!("cargo::rerun-if-changed={path}");
    }
    if let Some(log) = git(&["rev-parse", "--path-format=absolute", "--git-path", "logs/HEAD"]) {
        println!("cargo::rerun-if-changed={log}");
    }
    println!("cargo::rustc-env=LANCENTER_COMMIT={}", commit().as_deref().unwrap_or("ohne Commit"));
    // Die libasound dieses Rechners kann eine neuere glibc verlangen als das Ziel aus
    // scripts/release.sh. Beim Spieler lädt das Programm die libasound seines Systems.
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("linux") {
        println!("cargo::rustc-link-arg-bins=-Wl,--allow-shlib-undefined");
    }
}

fn commit() -> Option<String> {
    let hash = git(&["rev-parse", "--short=7", "HEAD"])?;
    let sources = ["status", "--porcelain", "--", "..", "../../Cargo.toml", "../../Cargo.lock"];
    let changes = git(&sources)?;
    Some(if changes.is_empty() { hash } else { format!("{hash}, geändert") })
}

fn git(arguments: &[&str]) -> Option<String> {
    let output = Command::new("git")
        .arg("--no-optional-locks")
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
