//! Hält fest, aus welchem Commit das Programm gebaut wurde, stellt den Linker ein und gibt
//! dem Windows-Programm Symbol, Manifest und die Angaben in den Dateieigenschaften.
//!
//! Der Commit dient nur der Anzeige und der Fehlersuche. Die Versionsnummer selbst
//! entsteht in `crates/update/build.rs`.

use std::{env, fs, path::Path, process::Command};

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
    match env::var("CARGO_CFG_TARGET_OS").as_deref() {
        Ok("linux") => println!("cargo::rustc-link-arg-bins=-Wl,--allow-shlib-undefined"),
        Ok("windows") => windows_resources(),
        _ => {}
    }
}

/// Übersetzt Symbol, Manifest und Dateieigenschaften mit `windres` aus mingw-w64.
fn windows_resources() {
    let assets = Path::new(env!("CARGO_MANIFEST_DIR")).join("assets");
    let version =
        env::var("DEP_LANCENTER_UPDATE_VERSION").expect("Version aus crates/update fehlt");
    let output = env::var("OUT_DIR").expect("Cargo setzt OUT_DIR");
    let (script, object) = (format!("{output}/windows.rc"), format!("{output}/windows.o"));
    fs::write(&script, resource_script(&version)).expect("windows.rc lässt sich nicht schreiben");
    let status = Command::new("x86_64-w64-mingw32-windres")
        .arg("--codepage=65001")
        .arg("--include-dir")
        .arg(assets)
        .args([&script, &object])
        .status()
        .expect("windres fehlt, es gehört zum Paket gcc-mingw-w64-x86-64");
    assert!(status.success(), "windres kann {script} nicht übersetzen");
    println!("cargo::rustc-link-arg-bins={object}");
}

fn resource_script(version: &str) -> String {
    let numbers = file_version(version);
    format!(
        r#"1 ICON "icon/icon.ico"
1 24 "lancenter.manifest"
1 VERSIONINFO
FILEVERSION {numbers}
PRODUCTVERSION {numbers}
FILEOS 0x40004
FILETYPE 1
BEGIN
  BLOCK "StringFileInfo"
  BEGIN
    BLOCK "040704B0"
    BEGIN
      VALUE "CompanyName", "LANCenter"
      VALUE "FileDescription", "LANCenter – Spiele für die Gruppe"
      VALUE "FileVersion", "{version}"
      VALUE "InternalName", "lancenter"
      VALUE "OriginalFilename", "lancenter.exe"
      VALUE "ProductName", "LANCenter"
      VALUE "ProductVersion", "{version}"
    END
  END
  BLOCK "VarFileInfo"
  BEGIN
    VALUE "Translation", 0x0407, 0x04B0
  END
END
"#
    )
}

/// Windows erlaubt vier Zahlen bis 65535. Aus `0.2.202612251935` wird deshalb
/// `0,2,2026,1225`; die vollständige Version steht als Text daneben.
fn file_version(version: &str) -> String {
    let mut parts = version.split(['.', '-']);
    let mut next = || parts.next().and_then(|part| part.parse::<u64>().ok()).unwrap_or(0);
    let (major, minor, time) = (next(), next(), next());
    let day = time / 10_000;
    format!("{major},{minor},{},{}", day / 10_000, day % 10_000)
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
