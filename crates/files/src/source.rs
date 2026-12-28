//! Was ein Mitglied anbietet. Die Dateien bleiben, wo sie sind.

use std::{
    collections::HashSet,
    fs::{self, File, Metadata},
    io,
    path::{Path, PathBuf},
    time::UNIX_EPOCH,
};

use crate::{
    manifest::{ContentId, Entry, FileInfo, Kind, MAX_ENTRIES, Manifest, ManifestError},
    path,
};

#[derive(Debug, thiserror::Error)]
pub enum ScanError {
    #[error("Darin ist nichts, was sich weitergeben lässt")]
    Empty,
    #[error("Mehr als {MAX_ENTRIES} Dateien sind zu viel, pack sie vorher in ein Archiv")]
    TooLarge,
    #[error("Lesen fehlgeschlagen: {0}")]
    Read(#[from] io::Error),
}

impl From<ManifestError> for ScanError {
    fn from(error: ManifestError) -> Self {
        match error {
            ManifestError::TooLarge => Self::TooLarge,
            // Unzulässige Pfade sind beim Einlesen schon aussortiert.
            ManifestError::Damaged | ManifestError::Path => Self::Empty,
        }
    }
}

/// Eingelesene Dateien und Ordner.
#[derive(Debug)]
pub struct Source {
    manifest: Manifest,
    /// Was abgelegt wurde, mit seinem Namen im Verzeichnis.
    roots: Vec<(String, PathBuf)>,
    skipped: u32,
}

impl Source {
    /// Liest ein, was zu den abgelegten Pfaden gehört. Das kann bei großen Ordnern dauern.
    ///
    /// Ausgelassen werden Verknüpfungen, denn sie könnten aus dem Ordner hinausführen, alles, was
    /// keine gewöhnliche Datei ist, was sich nicht lesen lässt, und Namen, die es nicht überall
    /// geben kann.
    pub fn scan(paths: &[PathBuf]) -> Result<Self, ScanError> {
        let mut scan = Scan::default();
        let mut roots = Vec::new();
        for path in paths {
            // Bei Laufwerken und `/` gibt es keinen Namen.
            let name = path.file_name().and_then(|name| name.to_str());
            let Some(name) = name.filter(|name| path::is_valid_name(name)) else {
                scan.skipped += 1;
                continue;
            };
            // Eine selbst abgelegte Verknüpfung ist dagegen so gemeint.
            if scan.add(name.to_owned(), path, &fs::metadata(path)?)? {
                roots.push((name.to_owned(), path.clone()));
            }
        }
        Ok(Self { manifest: Manifest::new(scan.entries)?, roots, skipped: scan.skipped })
    }

    pub fn manifest(&self) -> &Manifest {
        &self.manifest
    }

    pub fn id(&self) -> ContentId {
        self.manifest.id()
    }

    /// So vieles ließ sich nicht aufnehmen.
    pub fn skipped(&self) -> u32 {
        self.skipped
    }

    /// Öffnet eine Datei, sofern sie noch dieselbe ist wie beim Einlesen.
    pub(crate) fn open(&self, path: &str, info: FileInfo) -> io::Result<Option<File>> {
        let (root, rest) = path.split_once('/').unwrap_or((path, ""));
        let Some((_, start)) = self.roots.iter().find(|(name, _)| name == root) else {
            return Ok(None);
        };
        let mut full = start.clone();
        full.extend(rest.split('/').filter(|part| !part.is_empty()));
        let file = match File::open(&full) {
            Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(None),
            result => result?,
        };
        Ok(is_unchanged(&file, info)?.then_some(file))
    }
}

/// Ob eine geöffnete Datei noch dieselbe ist wie beim Einlesen.
pub(crate) fn is_unchanged(file: &File, info: FileInfo) -> io::Result<bool> {
    let metadata = file.metadata()?;
    Ok(metadata.is_file() && file_info(&metadata) == info)
}

#[derive(Default)]
struct Scan {
    entries: Vec<Entry>,
    /// Zum Erkennen von Namen, die anderswo derselbe wären.
    seen: HashSet<String>,
    skipped: u32,
}

impl Scan {
    /// Nimmt eine Datei oder einen Ordner mit allem darin auf. `false`, wenn das nicht geht.
    fn add(&mut self, name: String, path: &Path, metadata: &Metadata) -> Result<bool, ScanError> {
        let regular = metadata.is_file() || metadata.is_dir();
        if !regular || !path::is_valid(&name) || !self.seen.insert(path::folded(&name)) {
            tracing::info!(path = %path.display(), "Nicht im Angebot");
            self.skipped += 1;
            return Ok(false);
        }
        if self.entries.len() >= MAX_ENTRIES {
            return Err(ScanError::TooLarge);
        }
        if metadata.is_file() {
            // Sonst fiele es erst auf, wenn jemand lädt, und dann ginge das ganze Angebot nicht.
            if let Err(error) = File::open(path) {
                tracing::info!(path = %path.display(), %error, "Datei nicht lesbar");
                self.skipped += 1;
                return Ok(false);
            }
            self.entries.push(Entry { path: name, kind: Kind::File(file_info(metadata)) });
            return Ok(true);
        }
        self.entries.push(Entry { path: name.clone(), kind: Kind::Folder });
        let mut children = match fs::read_dir(path) {
            Ok(entries) => entries.collect::<Result<Vec<_>, _>>()?,
            Err(error) => {
                tracing::info!(path = %path.display(), %error, "Ordner nicht lesbar");
                self.skipped += 1;
                return Ok(true);
            }
        };
        // Immer dieselbe Reihenfolge, sonst hätte derselbe Ordner jedes Mal eine andere Kennung.
        children.sort_by_key(fs::DirEntry::file_name);
        for child in children {
            // Folgt Verknüpfungen nicht.
            let (Some(own), Ok(metadata)) =
                (child.file_name().to_str().map(str::to_owned), child.metadata())
            else {
                self.skipped += 1;
                continue;
            };
            self.add(format!("{name}/{own}"), &child.path(), &metadata)?;
        }
        Ok(true)
    }
}

fn file_info(metadata: &Metadata) -> FileInfo {
    let modified = metadata.modified().ok().and_then(|time| time.duration_since(UNIX_EPOCH).ok());
    FileInfo {
        size: metadata.len(),
        modified: modified.map_or(0, |age| u64::try_from(age.as_nanos()).unwrap_or(0)),
        executable: is_executable(metadata),
    }
}

#[cfg(unix)]
fn is_executable(metadata: &Metadata) -> bool {
    use std::os::unix::fs::PermissionsExt;
    metadata.permissions().mode() & 0o100 != 0
}

#[cfg(not(unix))]
fn is_executable(_metadata: &Metadata) -> bool {
    false
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_same_folder_always_has_the_same_id() {
        let folder = tempfile::tempdir().unwrap();
        let root = folder.path().join("Mods");
        fs::create_dir_all(root.join("leer")).unwrap();
        fs::write(root.join("b"), "zwei").unwrap();
        fs::write(root.join("a"), "").unwrap();
        let source = Source::scan(std::slice::from_ref(&root)).unwrap();
        let paths: Vec<_> = source.manifest().entries().iter().map(|e| e.path.as_str()).collect();
        assert_eq!(paths, ["Mods", "Mods/a", "Mods/b", "Mods/leer"]);
        assert_eq!(source.id(), Source::scan(std::slice::from_ref(&root)).unwrap().id());

        fs::write(root.join("b"), "drei!").unwrap();
        assert_ne!(source.id(), Source::scan(&[root]).unwrap().id());
    }

    #[cfg(unix)]
    #[test]
    fn links_impossible_names_and_unreadable_files_are_left_out() {
        use std::os::unix::fs::PermissionsExt;
        let folder = tempfile::tempdir().unwrap();
        let root = folder.path().join("Mods");
        fs::create_dir(&root).unwrap();
        std::os::unix::fs::symlink("/etc", root.join("hinaus")).unwrap();
        for name in ["gut", "a:b", "Doppelt", "doppelt"] {
            fs::write(root.join(name), name).unwrap();
        }
        let source = Source::scan(std::slice::from_ref(&root)).unwrap();
        assert_eq!((source.manifest().files(), source.skipped()), (2, 3));

        let secret = root.join("gut");
        fs::set_permissions(&secret, fs::Permissions::from_mode(0o000)).unwrap();
        // Als Administrator ist alles lesbar.
        if File::open(&secret).is_err() {
            let source = Source::scan(&[root]).unwrap();
            assert_eq!((source.manifest().files(), source.skipped()), (1, 4));
        }
        assert!(matches!(Source::scan(&["/".into()]), Err(ScanError::Empty)));
        assert!(matches!(Source::scan(&["/gibt/es/nicht".into()]), Err(ScanError::Read(_))));
    }
}
