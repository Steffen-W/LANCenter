//! Werkzeug des Entwicklers: Schlüssel erzeugen und Update-Pakete signieren.

use std::{
    fs,
    io::Write,
    path::{Path, PathBuf},
    process::ExitCode,
};

use data_encoding::HEXLOWER;
use lancenter_update::{
    Bundle, SigningKey, Trust, Version, platform, reports_version, write_bundle,
};

const USAGE: &str = "\
Aufruf:
  lancenter-release keygen DATEI                  Signaturschlüssel erzeugen und den
                                                  öffentlichen Schlüssel nach DATEI schreiben
  lancenter-release pack ZIEL PLATTFORM=PROGRAMM…  signiertes Update-Paket erstellen
  lancenter-release verify PAKET                  Signatur und Inhalt anzeigen
  lancenter-release version                       Version dieses Quelltexts anzeigen

PLATTFORM ist zum Beispiel linux-x86_64, windows-x86_64 oder macos-aarch64.";

type Result<T> = std::result::Result<T, Box<dyn std::error::Error>>;

fn main() -> ExitCode {
    let arguments: Vec<_> = std::env::args().skip(1).collect();
    let arguments: Vec<_> = arguments.iter().map(String::as_str).collect();
    let result = match arguments.as_slice() {
        ["keygen", public] => keygen(Path::new(public)),
        ["pack", target, programs @ ..] if !programs.is_empty() => {
            pack(Path::new(target), programs)
        }
        ["verify", bundle] => verify(Path::new(bundle)),
        ["version"] => {
            println!("{}", Version::current());
            Ok(())
        }
        _ => Err(USAGE.into()),
    };
    match result {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            eprintln!("{error}");
            ExitCode::FAILURE
        }
    }
}

/// Der private Schlüssel liegt absichtlich außerhalb des Projektordners.
fn key_path() -> Result<PathBuf> {
    let directories = directories::ProjectDirs::from("", "", "lancenter-release")
        .ok_or("Benutzerverzeichnis nicht gefunden")?;
    Ok(directories.config_dir().join("signing.key"))
}

fn keygen(public: &Path) -> Result<()> {
    let path = key_path()?;
    if path.exists() {
        return Err(format!("{} existiert bereits und wird nicht ersetzt", path.display()).into());
    }
    fs::create_dir_all(path.parent().ok_or("ungültiger Pfad")?)?;
    let key = SigningKey::from_bytes(&rand::random());
    let mut options = fs::OpenOptions::new();
    options.write(true).create_new(true);
    #[cfg(unix)]
    std::os::unix::fs::OpenOptionsExt::mode(&mut options, 0o600);
    writeln!(options.open(&path)?, "{}", HEXLOWER.encode(&key.to_bytes()))?;
    fs::write(public, format!("{}\n", HEXLOWER.encode(key.verifying_key().as_bytes())))?;
    println!("Privater Schlüssel: {} (sichern und nie weitergeben!)", path.display());
    Ok(())
}

fn load_key() -> Result<SigningKey> {
    let path = key_path()?;
    let text = fs::read_to_string(&path).map_err(|error| format!("{}: {error}", path.display()))?;
    let bytes = HEXLOWER.decode(text.trim().as_bytes())?;
    let bytes: [u8; 32] = bytes.try_into().map_err(|_| "Schlüsseldatei ist beschädigt")?;
    Ok(SigningKey::from_bytes(&bytes))
}

fn pack(target: &Path, programs: &[&str]) -> Result<()> {
    let version = Version::current();
    let mut contents = Vec::new();
    for argument in programs {
        let (name, path) = argument.split_once('=').ok_or(USAGE)?;
        if name == platform() && !reports_version(Path::new(path), version) {
            return Err(format!("{path} meldet nicht Version {version}").into());
        }
        contents
            .push((name.to_owned(), fs::read(path).map_err(|error| format!("{path}: {error}"))?));
    }
    let mut bundle = Vec::new();
    write_bundle(&mut bundle, version, &contents, &load_key()?)?;
    fs::write(target, bundle)?;
    // Schlägt fehl, wenn der eingebaute öffentliche Schlüssel nicht dazu passt.
    verify(target)
}

fn verify(path: &Path) -> Result<()> {
    let bundle = Bundle::open(path, &Trust::developer())?;
    let platforms: Vec<_> = bundle.platforms().collect();
    println!(
        "{}: Version {}, {}, {:.1} MB, Signatur gültig",
        path.display(),
        bundle.version(),
        platforms.join(", "),
        bundle.size() as f64 / 1e6
    );
    Ok(())
}
