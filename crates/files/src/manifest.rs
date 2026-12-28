//! Verzeichnis eines Angebots: welche Dateien und Ordner dazugehören.

use std::{collections::HashMap, fmt};

use data_encoding::HEXLOWER;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use crate::path;

/// Größtes Verzeichnis, gepackt und ungepackt.
pub const MAX_MANIFEST: usize = 32 * 1024 * 1024;
/// So viele Dateien und Ordner darf ein Angebot umfassen.
pub(crate) const MAX_ENTRIES: usize = 200_000;

/// Kennung des Inhalts: Prüfsumme über das Verzeichnis mit Größe und Änderungszeit aller Dateien.
/// Gleiche Kennung heißt, dass sich ein abgebrochener Download fortsetzen lässt.
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
pub struct ContentId([u8; 32]);

impl ContentId {
    fn of(encoded: &[u8]) -> Self {
        Self(Sha256::digest(encoded).into())
    }
}

/// Der Anfang genügt, um Angebote auseinanderzuhalten.
impl fmt::Display for ContentId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let (start, _) = self.0.split_at(10);
        f.write_str(&HEXLOWER.encode(start))
    }
}

impl fmt::Debug for ContentId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        fmt::Display::fmt(self, f)
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct Entry {
    /// Relativ, mit `/` als Trenner. Der erste Teil ist, was abgelegt wurde.
    pub path: String,
    pub kind: Kind,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) enum Kind {
    Folder,
    File(FileInfo),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct FileInfo {
    pub size: u64,
    /// Nanosekunden seit 1970.
    pub modified: u64,
    pub executable: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
pub enum ManifestError {
    #[error("Das Verzeichnis ist beschädigt")]
    Damaged,
    #[error("Das Angebot enthält einen unzulässigen Dateinamen")]
    Path,
    #[error("Zu viele Dateien")]
    TooLarge,
}

/// Geprüftes Verzeichnis: Alle Pfade sind harmlos, und keiner steht einem anderen im Weg.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Manifest {
    entries: Vec<Entry>,
    bytes: u64,
    files: u32,
    id: ContentId,
    encoded: Vec<u8>,
}

impl Manifest {
    pub(crate) fn new(entries: Vec<Entry>) -> Result<Self, ManifestError> {
        let encoded = postcard::to_stdvec(&entries).map_err(|_| ManifestError::Damaged)?;
        Self::checked(entries, encoded)
    }

    fn checked(entries: Vec<Entry>, encoded: Vec<u8>) -> Result<Self, ManifestError> {
        if entries.len() > MAX_ENTRIES || encoded.len() > MAX_MANIFEST {
            return Err(ManifestError::TooLarge);
        }
        if entries.is_empty() {
            return Err(ManifestError::Damaged);
        }
        check_paths(&entries)?;
        let mut bytes = 0u64;
        let mut files = 0;
        for entry in &entries {
            if let Kind::File(info) = entry.kind {
                bytes = bytes.checked_add(info.size).ok_or(ManifestError::Damaged)?;
                files += 1;
            }
        }
        let id = ContentId::of(&encoded);
        Ok(Self { entries, bytes, files, id, encoded })
    }

    /// Unveränderte Darstellung, über die auch die Kennung berechnet ist.
    pub(crate) fn encoded(&self) -> &[u8] {
        &self.encoded
    }

    pub(crate) fn decode(encoded: Vec<u8>) -> Result<Self, ManifestError> {
        let (entries, rest) =
            postcard::take_from_bytes(&encoded).map_err(|_| ManifestError::Damaged)?;
        if !rest.is_empty() {
            return Err(ManifestError::Damaged);
        }
        Self::checked(entries, encoded)
    }

    /// Zum Verschicken.
    pub fn pack(&self) -> std::io::Result<Vec<u8>> {
        zstd::bulk::compress(&self.encoded, 1)
    }

    /// Liest, was [`Self::pack`] geliefert hat. Es muss zum gewünschten Inhalt gehören.
    pub fn unpack(packed: &[u8], id: ContentId) -> Result<Self, ManifestError> {
        let encoded =
            zstd::bulk::decompress(packed, MAX_MANIFEST).map_err(|_| ManifestError::Damaged)?;
        let manifest = Self::decode(encoded)?;
        if manifest.id == id { Ok(manifest) } else { Err(ManifestError::Damaged) }
    }

    pub fn id(&self) -> ContentId {
        self.id
    }

    /// Größe aller Dateien zusammen.
    pub fn bytes(&self) -> u64 {
        self.bytes
    }

    pub fn files(&self) -> u32 {
        self.files
    }

    pub(crate) fn entries(&self) -> &[Entry] {
        &self.entries
    }

    /// Einzelne Datei oder einzelner Ordner, falls nicht mehreres nebeneinander liegt.
    pub(crate) fn only_root(&self) -> Option<&str> {
        let mut roots = self.roots();
        let first = roots.next()?;
        roots.next().is_none().then_some(first)
    }

    fn roots(&self) -> impl Iterator<Item = &str> {
        let mut previous = None;
        self.entries.iter().filter_map(move |entry| {
            let root = entry.path.split('/').next()?;
            (previous.replace(root) != Some(root)).then_some(root)
        })
    }

    /// Name des Ganzen, zugleich der Name auf der Festplatte des Empfängers.
    pub fn name(&self) -> String {
        /// Dahinter muss noch Platz für die Zahl der weiteren und für „(2)“ sein.
        const MAX_CHARS: usize = 50;
        let mut roots = self.roots();
        let first = roots.next().unwrap_or_default();
        match roots.count() {
            0 => first.into(),
            more => {
                let start: String = first.chars().take(MAX_CHARS).collect();
                format!("{start} und {more} weitere")
            }
        }
    }
}

/// Jeder Pfad muss harmlos und eindeutig sein, auch ohne Rücksicht auf Groß- und Kleinschreibung,
/// und keine Datei darf zugleich Ordner sein.
fn check_paths(entries: &[Entry]) -> Result<(), ManifestError> {
    // Zu jedem Pfad, ob er ausdrücklich genannt ist und ob er ein Ordner ist.
    let mut seen: HashMap<String, (bool, bool)> = HashMap::with_capacity(entries.len());
    for entry in entries {
        if !path::is_valid(&entry.path) {
            return Err(ManifestError::Path);
        }
        let key = path::folded(&entry.path);
        for (index, _) in key.match_indices('/') {
            let parent = key.get(..index).ok_or(ManifestError::Path)?;
            match seen.get(parent) {
                Some((_, true)) => {}
                Some((_, false)) => return Err(ManifestError::Path),
                None => {
                    seen.insert(parent.to_owned(), (false, true));
                }
            }
        }
        let folder = entry.kind == Kind::Folder;
        match seen.insert(key, (true, folder)) {
            None => {}
            Some((false, true)) if folder => {}
            Some(_) => return Err(ManifestError::Path),
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn file(path: &str, size: u64) -> Entry {
        let info = FileInfo { size, modified: 1, executable: false };
        Entry { path: path.into(), kind: Kind::File(info) }
    }

    fn folder(path: &str) -> Entry {
        Entry { path: path.into(), kind: Kind::Folder }
    }

    #[test]
    fn survives_the_network() {
        let entries = vec![folder("Mods"), file("Mods/a", 3), file("Mods/b", 4)];
        let manifest = Manifest::new(entries).unwrap();
        assert_eq!((manifest.bytes(), manifest.files()), (7, 2));
        let packed = manifest.pack().unwrap();
        assert_eq!(Manifest::unpack(&packed, manifest.id()).unwrap(), manifest);

        let other = Manifest::new(vec![file("a", 3)]).unwrap();
        assert_eq!(Manifest::unpack(&packed, other.id()), Err(ManifestError::Damaged));
        assert_eq!(Manifest::unpack(b"Unsinn", manifest.id()), Err(ManifestError::Damaged));
    }

    #[test]
    fn names_what_was_dropped() {
        let name = |entries| Manifest::new(entries).unwrap().name();
        assert_eq!(name(vec![folder("Mods"), file("Mods/a", 1)]), "Mods");
        assert_eq!(name(vec![file("a.txt", 1), file("b", 1), file("c", 1)]), "a.txt und 2 weitere");
    }

    #[test]
    fn dangerous_or_contradictory_paths_are_refused() {
        for entries in [
            vec![file("../a", 1)],
            vec![folder("/")],
            vec![file("a", 1), file("a", 1)],
            vec![file("Datei", 1), file("DATEI", 1)],
            vec![file("a", 1), file("a/b", 1)],
            vec![file("a/b", 1), file("A", 1)],
            vec![folder("a"), folder("a")],
        ] {
            assert_eq!(Manifest::new(entries), Err(ManifestError::Path));
        }
        assert_eq!(Manifest::new(vec![]), Err(ManifestError::Damaged));
        let huge = vec![file("a", u64::MAX), file("b", 1)];
        assert_eq!(Manifest::new(huge), Err(ManifestError::Damaged));
    }
}
