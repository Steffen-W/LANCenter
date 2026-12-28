//! Ablage beim Empfänger.
//!
//! Geschrieben wird in einen versteckten Ordner neben dem Ziel. Erst wenn alles da ist, bekommt
//! es seinen richtigen Namen, halbe Dateien sieht also niemand. Darin steht auch, wie weit der
//! Download ist, deshalb geht es selbst nach einem Neustart an derselben Stelle weiter.

use std::{
    fs::{self, File, OpenOptions, TryLockError},
    io::{self, Seek, SeekFrom, Write},
    path::{Path, PathBuf},
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};

use crate::{
    block::{BlockError, BlockHeader},
    manifest::{ContentId, FileInfo, Kind, Manifest},
};

const PREFIX: &str = ".lancenter-";
const SUFFIX: &str = ".part";
/// Verworfen, aber vielleicht noch nicht ganz gelöscht.
const DISCARDED: &str = ".weg";
/// Verzeichnis des Angebots, zugleich Sperre gegen ein zweites Programm.
const MANIFEST: &str = "verzeichnis";
/// Bis zu diesem Byte ist alles sicher auf der Festplatte.
const POSITION: &str = "stand";
const CONTENT: &str = "inhalt";

/// So oft wird der Stand gesichert.
const SAVE_INTERVAL: Duration = Duration::from_secs(5);
/// So lange darf das dauern. Bei sehr vielen kleinen Dateien bleibt der gesicherte Stand sonst
/// lieber zurück, als dass er den Download aufhält.
const SAVE_BUDGET: Duration = Duration::from_millis(500);
/// Beim Anhalten ist mehr Zeit, aber nicht viel: Das Programm wartet beim Beenden nur kurz.
const FINAL_BUDGET: Duration = Duration::from_secs(1);
/// Danach gilt ein abgebrochener Download als vergessen.
const FORGOTTEN: Duration = Duration::from_hours(14 * 24);

#[derive(Debug, thiserror::Error)]
pub enum StoreError {
    #[error("Auf dem Datenträger ist zu wenig Platz")]
    Full,
    #[error("Das wird gerade schon geladen")]
    Busy,
    #[error("Die empfangenen Daten sind beschädigt")]
    Damaged,
    #[error("Speichern fehlgeschlagen: {0}")]
    Io(io::Error),
}

impl From<io::Error> for StoreError {
    fn from(error: io::Error) -> Self {
        match error.kind() {
            io::ErrorKind::StorageFull | io::ErrorKind::QuotaExceeded => Self::Full,
            _ => Self::Io(error),
        }
    }
}

/// Ein laufender Download auf der Festplatte.
#[derive(Debug)]
pub struct Store {
    folder: PathBuf,
    staging: PathBuf,
    manifest: Manifest,
    lock: File,
    /// Nächster Eintrag des Verzeichnisses.
    next: usize,
    open: Option<Open>,
    position: u64,
    /// Erster Eintrag, der vielleicht noch nicht ganz auf der Festplatte ist, und wo er im Inhalt
    /// beginnt.
    unsynced: usize,
    unsynced_from: u64,
    saved: Instant,
}

#[derive(Debug)]
struct Open {
    file: File,
    path: PathBuf,
    info: FileInfo,
    left: u64,
}

impl Store {
    /// Setzt einen früheren Download desselben Inhalts fort, falls es einen gibt.
    pub fn resume(folder: &Path, id: ContentId) -> Result<Option<Self>, StoreError> {
        let staging = staging(folder, id);
        let mut lock = match File::open(staging.join(MANIFEST)) {
            Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(None),
            result => result?,
        };
        acquire(&lock)?;
        let mut encoded = Vec::new();
        io::Read::read_to_end(&mut lock, &mut encoded)?;
        let Some(manifest) = Manifest::decode(encoded).ok().filter(|found| found.id() == id) else {
            // Beim Anlegen unterbrochen.
            Discarded::staging(&staging, lock).delete();
            return Ok(None);
        };
        let secured = fs::read_to_string(staging.join(POSITION)).ok();
        let secured = secured.and_then(|text| text.trim().parse().ok()).unwrap_or(0);
        let mut store = Self::new(folder, staging, manifest, lock);
        store.skip_to(secured)?;
        store.check_space()?;
        Ok(Some(store))
    }

    /// Beginnt einen neuen Download.
    pub fn create(folder: &Path, manifest: Manifest) -> Result<Self, StoreError> {
        let staging = staging(folder, manifest.id());
        fs::create_dir_all(staging.join(CONTENT))?;
        let mut lock = OpenOptions::new()
            .write(true)
            .create(true)
            .truncate(false)
            .open(staging.join(MANIFEST))?;
        acquire(&lock)?;
        lock.set_len(0)?;
        lock.write_all(manifest.encoded())?;
        lock.sync_data()?;
        let store = Self::new(folder, staging, manifest, lock);
        if let Err(error) = store.check_space() {
            store.discard().delete();
            return Err(error);
        }
        Ok(store)
    }

    fn new(folder: &Path, staging: PathBuf, manifest: Manifest, lock: File) -> Self {
        Self {
            folder: folder.to_owned(),
            staging,
            manifest,
            lock,
            next: 0,
            open: None,
            position: 0,
            unsynced: 0,
            unsynced_from: 0,
            saved: Instant::now(),
        }
    }

    pub fn manifest(&self) -> &Manifest {
        &self.manifest
    }

    /// Ab diesem Byte fehlt noch etwas.
    pub fn position(&self) -> u64 {
        self.position
    }

    fn check_space(&self) -> Result<(), StoreError> {
        // Manche Netzlaufwerke nennen keinen Wert. Dann zeigt es sich beim Schreiben.
        let available = fs4::available_space(&self.folder).unwrap_or(u64::MAX);
        if self.manifest.bytes() - self.position > available {
            Err(StoreError::Full)
        } else {
            Ok(())
        }
    }

    /// Schreibt einen Block an die aktuelle Stelle.
    pub fn write(&mut self, header: BlockHeader, packed: Vec<u8>) -> Result<(), StoreError> {
        let content = header.unpack(packed).map_err(|error| match error {
            BlockError::Io(error) => error.into(),
            _ => StoreError::Damaged,
        })?;
        let mut rest = content.as_slice();
        while !rest.is_empty() {
            if self.open.is_none() && !self.open_next()? {
                return Err(StoreError::Damaged);
            }
            let Some(open) = &mut self.open else { continue };
            let length = usize::try_from(open.left).map_or(rest.len(), |left| left.min(rest.len()));
            let (now, later) = rest.split_at(length);
            open.file.write_all(now)?;
            open.left -= length as u64;
            self.position += length as u64;
            rest = later;
            if open.left == 0 {
                self.close()?;
            }
        }
        if self.saved.elapsed() > SAVE_INTERVAL {
            self.secure(SAVE_BUDGET)?;
        }
        Ok(())
    }

    /// Hält fest, wie weit der Download ist. Erst die Daten, dann der Stand.
    pub fn save(&mut self) -> io::Result<()> {
        self.secure(FINAL_BUDGET)
    }

    fn secure(&mut self, budget: Duration) -> io::Result<()> {
        let started = Instant::now();
        let content = self.staging.join(CONTENT);
        let finished = self.next - usize::from(self.open.is_some());
        while self.unsynced < finished && started.elapsed() < budget {
            let Some(entry) = self.manifest.entries().get(self.unsynced) else { break };
            if let Kind::File(info) = entry.kind
                && info.size > 0
            {
                // Unter Windows kann ein Virenscanner die Datei gerade festhalten. Dann eben später.
                let path = content.join(&entry.path);
                let Ok(file) = OpenOptions::new().write(true).open(path) else { break };
                file.sync_data()?;
                self.unsynced_from += info.size;
            }
            self.unsynced += 1;
        }
        let secured = if self.unsynced == finished {
            if let Some(open) = &self.open {
                open.file.sync_data()?;
            }
            self.position
        } else {
            self.unsynced_from
        };
        let fresh = self.staging.join("stand.neu");
        let mut file = File::create(&fresh)?;
        file.write_all(secured.to_string().as_bytes())?;
        file.sync_data()?;
        drop(file);
        fs::rename(fresh, self.staging.join(POSITION))?;
        self.saved = Instant::now();
        Ok(())
    }

    /// Gibt dem fertigen Download seinen Namen und liefert, wo er liegt.
    pub fn finish(mut self) -> Result<PathBuf, StoreError> {
        // Am Ende können noch Ordner und leere Dateien stehen.
        if self.open.is_some() || self.open_next()? {
            return Err(StoreError::Damaged);
        }
        let content = self.staging.join(CONTENT);
        let (from, is_file) = match self.manifest.only_root() {
            Some(root) => {
                let single = self.manifest.entries().first();
                let is_file = single
                    .is_some_and(|entry| entry.path == root && matches!(entry.kind, Kind::File(_)));
                (content.join(root), is_file)
            }
            None => (content, false),
        };
        // Windows verschiebt nichts, worin noch eine Datei geöffnet ist.
        drop(self.lock);
        let target = place(&from, &self.folder, &self.manifest.name(), is_file)?;
        Discarded::rename(&self.staging, &self.staging).delete();
        Ok(target)
    }

    /// Verwirft alles bisher Geladene. Derselbe Download kann danach sofort neu beginnen.
    pub fn discard(self) -> Discarded {
        drop(self.open);
        Discarded::staging(&self.staging, self.lock)
    }

    /// Ob hier ein angefangener Download liegt, den gerade niemand fortsetzt.
    pub fn is_stopped(folder: &Path, id: ContentId) -> bool {
        File::open(staging(folder, id).join(MANIFEST)).is_ok_and(|lock| acquire(&lock).is_ok())
    }

    /// Verwirft einen Download, der gerade nicht läuft.
    pub fn discard_stopped(folder: &Path, id: ContentId) -> Discarded {
        match Self::resume(folder, id) {
            Ok(Some(store)) => store.discard(),
            _ => Discarded(None),
        }
    }

    /// Verwirft einen Download, der schon an seinem Platz liegt.
    pub fn discard_finished(folder: &Path, id: ContentId, path: &Path) -> Discarded {
        Discarded::rename(path, &staging(folder, id))
    }

    /// Entfernt Downloads, die seit Wochen niemand fortgesetzt hat, und Reste von verworfenen.
    pub fn clean_up(folder: &Path) {
        for entry in fs::read_dir(folder).into_iter().flatten().flatten() {
            let name = entry.file_name();
            let Some(name) = name.to_str().filter(|name| name.starts_with(PREFIX)) else {
                continue;
            };
            let path = entry.path();
            if name.ends_with(DISCARDED) {
                Discarded(Some(path)).delete();
                continue;
            }
            // Ordner ohne eigene Dateien darin sind keine von hier.
            let Ok(lock) = File::open(path.join(MANIFEST)) else { continue };
            let touched = [MANIFEST, POSITION]
                .iter()
                .filter_map(|file| fs::metadata(path.join(file)).ok()?.modified().ok())
                .max();
            let old = touched
                .and_then(|touched| touched.elapsed().ok())
                .is_some_and(|age| age > FORGOTTEN);
            if name.ends_with(SUFFIX) && old && acquire(&lock).is_ok() {
                Discarded::staging(&path, lock).delete();
            }
        }
    }

    /// Überspringt, was schon auf der Festplatte liegt, höchstens bis `secured`.
    fn skip_to(&mut self, secured: u64) -> Result<(), StoreError> {
        let content = self.staging.join(CONTENT);
        for entry in self.manifest.entries() {
            let path = content.join(&entry.path);
            let length = fs::metadata(&path).map(|metadata| metadata.len()).ok();
            match entry.kind {
                Kind::Folder => fs::create_dir_all(path)?,
                Kind::File(info) => {
                    let left = secured - self.position;
                    if length == Some(info.size) && info.size <= left {
                        self.position += info.size;
                    } else {
                        // Die Datei, in der es abgebrochen ist. Fehlt schon vorher etwas, ging
                        // es verloren; dann beginnt diese Datei von vorn.
                        let offset =
                            if left < info.size && length >= Some(left) { left } else { 0 };
                        if offset > 0 {
                            let mut file = OpenOptions::new().write(true).open(&path)?;
                            file.set_len(offset)?;
                            file.seek(SeekFrom::Start(offset))?;
                            self.open = Some(Open { file, path, info, left: info.size - offset });
                            self.unsynced = self.next;
                            self.unsynced_from = self.position;
                            self.position += offset;
                            self.next += 1;
                            return Ok(());
                        }
                        break;
                    }
                }
            }
            self.next += 1;
        }
        self.unsynced = self.next;
        self.unsynced_from = self.position;
        Ok(())
    }

    /// Legt Ordner und leere Dateien an, bis zur nächsten Datei mit Inhalt. `false`, wenn es
    /// keine mehr gibt.
    fn open_next(&mut self) -> Result<bool, StoreError> {
        let content = self.staging.join(CONTENT);
        while let Some(entry) = self.manifest.entries().get(self.next) {
            self.next += 1;
            let path = content.join(&entry.path);
            let Kind::File(info) = entry.kind else {
                fs::create_dir_all(path)?;
                continue;
            };
            let file = match File::create(&path) {
                Err(error) if error.kind() == io::ErrorKind::NotFound => {
                    fs::create_dir_all(path.parent().unwrap_or(&content))?;
                    File::create(&path)?
                }
                result => result?,
            };
            self.open = Some(Open { file, path, info, left: info.size });
            if info.size > 0 {
                return Ok(true);
            }
            self.close()?;
        }
        Ok(false)
    }

    /// Schließt die fertige Datei ab.
    fn close(&mut self) -> io::Result<()> {
        let Some(open) = self.open.take() else { return Ok(()) };
        mark_as_downloaded(&open.path);
        if open.info.executable {
            make_executable(&open.file)?;
        }
        let modified = UNIX_EPOCH + Duration::from_nanos(open.info.modified);
        // Nicht jedes Dateisystem kennt jeden Zeitpunkt; wichtig ist er nicht.
        open.file.set_modified(modified.min(SystemTime::now())).ok();
        Ok(())
    }
}

fn staging(folder: &Path, id: ContentId) -> PathBuf {
    folder.join(format!("{PREFIX}{id}{SUFFIX}"))
}

fn acquire(lock: &File) -> Result<(), StoreError> {
    match lock.try_lock() {
        Ok(()) => Ok(()),
        Err(TryLockError::WouldBlock) => Err(StoreError::Busy),
        Err(TryLockError::Error(error)) => Err(error.into()),
    }
}

/// Ein verworfener Download, der nur noch zu löschen ist.
///
/// Bei vielen Dateien dauert das. Er hat deshalb schon einen anderen Namen: Unter dem alten kann
/// derselbe Download neu beginnen, und endet das Programm mittendrin, setzt ihn niemand fort.
#[must_use = "gelöscht wird erst mit `delete`"]
#[derive(Debug)]
pub struct Discarded(Option<PathBuf>);

impl Discarded {
    /// `lock` ist die Sperre dieses Programms.
    fn staging(staging: &Path, lock: File) -> Self {
        // Mit Sperre kommt niemand dazwischen. Windows benennt aber nichts um, worin noch eine
        // Datei geöffnet ist; dort geht es erst danach und auch nur, wenn kein anderer Download
        // begonnen hat.
        let path = free_discarded(staging);
        if fs::rename(staging, &path).is_ok() {
            return Self(Some(path));
        }
        drop(lock);
        Self::rename(staging, staging)
    }

    fn rename(from: &Path, staging: &Path) -> Self {
        let path = free_discarded(staging);
        match rename_patiently(from, &path) {
            Ok(()) => Self(Some(path)),
            Err(error) => {
                tracing::warn!(path = %from.display(), %error, "Download nicht verworfen");
                Self(None)
            }
        }
    }

    pub fn delete(self) {
        let Some(path) = self.0 else { return };
        let deleted =
            if path.is_dir() { fs::remove_dir_all(&path) } else { fs::remove_file(&path) };
        // Vielleicht räumt gerade noch jemand auf.
        if let Err(error) = deleted
            && path.exists()
        {
            tracing::warn!(path = %path.display(), %error, "Reste eines Downloads nicht entfernt");
        }
    }
}

/// Freier Name für einen verworfenen Download.
fn free_discarded(staging: &Path) -> PathBuf {
    let mut number = 0u32;
    loop {
        let path = staging.with_extension(format!("{number}{DISCARDED}"));
        if fs::symlink_metadata(&path).is_err() {
            return path;
        }
        number += 1;
    }
}

/// Verschiebt den fertigen Download an den ersten freien Namen: „Mods“, „Mods (2)“ und so weiter.
/// Vorhandenes wird nie ersetzt, auch wenn es gerade erst entsteht.
fn place(from: &Path, folder: &Path, name: &str, is_file: bool) -> io::Result<PathBuf> {
    let (stem, extension) = match name.rfind('.').filter(|&dot| is_file && dot > 0) {
        Some(dot) => name.split_at(dot),
        None => (name, ""),
    };
    let exists = |path: &Path| fs::symlink_metadata(path).is_ok();
    let mut number = 1u32;
    loop {
        let target = folder.join(match number {
            1 => name.to_owned(),
            _ => format!("{stem} ({number}){extension}"),
        });
        number += 1;
        if exists(&target) {
            continue;
        }
        if is_file {
            // Beim Verschieben ersetzt eine Datei eine andere ohne Nachfrage. Eine eigene leere
            // hält den Namen deshalb frei.
            match File::create_new(&target) {
                Err(error) if error.kind() == io::ErrorKind::AlreadyExists => continue,
                result => drop(result?),
            }
            return match rename_patiently(from, &target) {
                Ok(()) => Ok(target),
                Err(error) => {
                    fs::remove_file(&target).ok();
                    Err(error)
                }
            };
        }
        // Ein Ordner ersetzt höchstens einen leeren.
        match rename_patiently(from, &target) {
            Ok(()) => return Ok(target),
            Err(_) if exists(&target) => {}
            Err(error) => return Err(error),
        }
    }
}

/// Unter Windows hält ein Virenscanner frische Dateien oft noch einen Moment offen.
fn rename_patiently(from: &Path, to: &Path) -> io::Result<()> {
    const PATIENCE: Duration = Duration::from_secs(if cfg!(windows) { 10 } else { 0 });
    let started = Instant::now();
    loop {
        match fs::rename(from, to) {
            Err(error)
                if error.kind() == io::ErrorKind::PermissionDenied
                    && started.elapsed() < PATIENCE =>
            {
                std::thread::sleep(Duration::from_millis(200));
            }
            result => return result,
        }
    }
}

#[cfg(unix)]
fn make_executable(file: &File) -> io::Result<()> {
    use std::os::unix::fs::PermissionsExt;
    let mode = file.metadata()?.permissions().mode();
    // Wer lesen darf, darf auch ausführen.
    file.set_permissions(fs::Permissions::from_mode(mode | (mode & 0o444) >> 2))
}

#[cfg(not(unix))]
#[expect(clippy::unnecessary_wraps, reason = "gleiche Signatur wie unter Unix")]
fn make_executable(_file: &File) -> io::Result<()> {
    Ok(())
}

/// Windows warnt dann vor dem Start fremder Programme, wie bei Downloads im Browser. Das
/// Dateisystem eines USB-Sticks kennt die Kennzeichnung nicht, dann fehlt sie.
#[cfg(windows)]
fn mark_as_downloaded(path: &Path) {
    let mut stream = path.as_os_str().to_owned();
    stream.push(":Zone.Identifier");
    fs::write(stream, "[ZoneTransfer]\r\nZoneId=3\r\n").ok();
}

#[cfg(not(windows))]
fn mark_as_downloaded(_path: &Path) {}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use super::*;
    use crate::{HEADER_LENGTH, block::BlockReader, source::Source};

    #[test]
    fn only_what_is_safely_on_disk_counts_after_a_power_failure() {
        let [from, to] = [(); 2].map(|()| tempfile::tempdir().unwrap());
        let root = from.path().join("Mods");
        fs::create_dir(&root).unwrap();
        for name in ["a", "b", "c"] {
            fs::write(root.join(name), name.repeat(20_000)).unwrap();
        }
        let source = Arc::new(Source::scan(&[root]).unwrap());
        let manifest = Manifest::decode(source.manifest().encoded().to_vec()).unwrap();
        let mut store = Store::create(to.path(), manifest).unwrap();
        let mut reader = BlockReader::new(source.clone(), 0).unwrap();
        let block = reader.next_block().unwrap().unwrap();
        let (header, body) = block.split_first_chunk::<HEADER_LENGTH>().unwrap();
        store.write(BlockHeader::decode(*header).unwrap(), body.to_vec()).unwrap();
        assert!(store.position() > 20_000);

        let secured = |store: &Store| fs::read_to_string(store.staging.join(POSITION)).unwrap();
        store.secure(Duration::ZERO).unwrap();
        assert_eq!(secured(&store), "0");
        store.save().unwrap();
        assert_eq!(secured(&store), store.position().to_string());
    }

    #[test]
    fn a_discarded_download_makes_room_at_once_and_never_comes_back() {
        let folder = tempfile::tempdir().unwrap();
        let from = folder.path().join("a.bin");
        fs::write(&from, "Inhalt").unwrap();
        let source = Source::scan(&[from]).unwrap();
        let to = tempfile::tempdir().unwrap();
        let create = || {
            let manifest = Manifest::decode(source.manifest().encoded().to_vec()).unwrap();
            Store::create(to.path(), manifest).unwrap()
        };
        // Das Programm endete, bevor alles gelöscht war.
        let store = create();
        let left = free_discarded(&store.staging);
        fs::rename(&store.staging, &left).unwrap();
        drop(store);
        assert!(!Store::is_stopped(to.path(), source.id()));

        let store = create();
        assert_ne!(free_discarded(&store.staging), left);
        Store::clean_up(to.path());
        assert!(!left.exists() && store.staging.exists());

        // Der nächste beginnt, während der vorige noch gelöscht wird.
        let discarded = store.discard();
        let next = create();
        discarded.delete();
        assert!(next.staging.join(MANIFEST).exists());
        next.discard().delete();

        // Auch was schon fertig ist, verschwindet wieder, Datei wie Ordner.
        fs::write(to.path().join("a.bin"), "").unwrap();
        fs::create_dir(to.path().join("Mods")).unwrap();
        for name in ["a.bin", "Mods"] {
            Store::discard_finished(to.path(), source.id(), &to.path().join(name)).delete();
        }
        assert_eq!(fs::read_dir(to.path()).unwrap().count(), 0);
    }

    #[test]
    fn existing_files_and_folders_are_never_replaced() {
        let folder = tempfile::tempdir().unwrap();
        let path = |name: &str| folder.path().join(name);
        for name in ["a.txt", "a (2).txt"] {
            fs::write(path(name), "alt").unwrap();
        }
        fs::write(path("neu"), "neu").unwrap();
        let target = place(&path("neu"), folder.path(), "a.txt", true).unwrap();
        assert_eq!(target, path("a (3).txt"));
        assert_eq!(fs::read_to_string(target).unwrap(), "neu");
        assert_eq!(fs::read_to_string(path("a.txt")).unwrap(), "alt");

        // Scheitert es, bleibt auch der freigehaltene Name nicht zurück.
        assert!(place(&path("fehlt"), folder.path(), "b.txt", true).is_err());
        assert!(!path("b.txt").exists());

        for name in ["Mods", "neuer Ordner"] {
            fs::create_dir(path(name)).unwrap();
        }
        let target = place(&path("neuer Ordner"), folder.path(), "Mods", false).unwrap();
        assert_eq!(target, path("Mods (2)"));
    }
}
