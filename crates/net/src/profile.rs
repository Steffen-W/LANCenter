//! Was dieses Gerät dauerhaft über sich und seine Gruppe weiß.

use std::{
    fs::{self, File, OpenOptions},
    io::{self, Write},
    path::{Path, PathBuf},
    sync::Arc,
    time::{Duration, Instant},
};

use data_encoding::HEXLOWER;
use iroh::SecretKey;
use tokio::sync::Semaphore;

use crate::{SavedGroup, group::MemberId};

const LOCK_FILE: &str = "profile.lock";
const KEY_FILE: &str = "identity.key";
const GROUP_FILE: &str = "group.txt";

/// Dauerhafter Schlüssel, an dem andere Mitglieder dieses Gerät erkennen.
#[derive(Debug, Clone)]
pub struct Identity {
    pub(crate) key: SecretKey,
    /// Derselbe Schlüssel darf nur einmal gleichzeitig im Netz sein. Eine neue
    /// Gruppe wartet daher, bis sich die vorige vollständig abgemeldet hat.
    pub(crate) lease: Arc<Semaphore>,
}

impl Identity {
    /// Neuer Schlüssel, der nirgends gespeichert wird.
    pub fn temporary() -> Self {
        Self::new(SecretKey::generate())
    }

    fn new(key: SecretKey) -> Self {
        Self { key, lease: Arc::new(Semaphore::new(1)) }
    }

    pub fn id(&self) -> MemberId {
        self.key.public()
    }
}

/// Ordner mit Schlüssel und letzter Gruppe.
///
/// Läuft das Programm ein zweites Mal, ist der Ordner bereits vergeben. Diese
/// Instanz arbeitet dann mit einem flüchtigen Schlüssel und speichert nichts.
pub struct Profile {
    identity: Identity,
    storage: Option<Storage>,
}

struct Storage {
    folder: PathBuf,
    /// Hält die Sperre, solange die Datei geöffnet ist.
    _lock: File,
}

impl Profile {
    /// `patience` ist die Wartezeit, falls eine vorige Instanz sich noch beendet.
    pub fn open(folder: &Path, patience: Duration) -> Self {
        match Self::try_open(folder, patience) {
            Ok(profile) => profile,
            Err(error) => {
                tracing::warn!(%error, "Profil nicht verfügbar, dieses Mal wird nichts gespeichert");
                Self { identity: Identity::temporary(), storage: None }
            }
        }
    }

    fn try_open(folder: &Path, patience: Duration) -> io::Result<Self> {
        fs::create_dir_all(folder)?;
        let lock = OpenOptions::new()
            .create(true)
            .truncate(false)
            .write(true)
            .open(folder.join(LOCK_FILE))?;
        let deadline = Instant::now() + patience;
        while let Err(error) = lock.try_lock() {
            if Instant::now() >= deadline {
                return Err(error.into());
            }
            std::thread::sleep(Duration::from_millis(50));
        }

        let path = folder.join(KEY_FILE);
        let key = if let Some(key) = read_key(&path) {
            key
        } else {
            let key = SecretKey::generate();
            write_private(&path, &HEXLOWER.encode(&key.to_bytes()))?;
            key
        };
        let storage = Storage { folder: folder.to_owned(), _lock: lock };
        Ok(Self { identity: Identity::new(key), storage: Some(storage) })
    }

    /// `false`, wenn bereits ein anderes Programm dieses Profil benutzt.
    pub fn is_first(&self) -> bool {
        self.storage.is_some()
    }

    pub fn identity(&self) -> &Identity {
        &self.identity
    }

    /// Zuletzt benutzte Gruppe, falls man sie nicht verlassen hat.
    pub fn load_group(&self) -> Option<SavedGroup> {
        let path = self.storage.as_ref()?.folder.join(GROUP_FILE);
        SavedGroup::parse(&fs::read_to_string(path).ok()?)
    }

    pub fn save_group(&self, group: &SavedGroup) {
        let Some(storage) = &self.storage else { return };
        if let Err(error) = write_private(&storage.folder.join(GROUP_FILE), &group.to_string()) {
            tracing::warn!(%error, "Gruppe nicht gespeichert");
        }
    }

    pub fn forget_group(&self) {
        let Some(storage) = &self.storage else { return };
        match fs::remove_file(storage.folder.join(GROUP_FILE)) {
            Err(error) if error.kind() != io::ErrorKind::NotFound => {
                tracing::warn!(%error, "Gespeicherte Gruppe nicht gelöscht");
            }
            _ => {}
        }
    }
}

fn read_key(path: &Path) -> Option<SecretKey> {
    let bytes = HEXLOWER.decode(fs::read_to_string(path).ok()?.trim().as_bytes()).ok()?;
    Some(SecretKey::from_bytes(&bytes.try_into().ok()?))
}

/// Schreibt eine Datei, die nur der eigene Benutzer lesen darf. Sie wird am Stück
/// ausgetauscht, damit nach einem Absturz nie eine halbe Datei zurückbleibt.
fn write_private(path: &Path, content: &str) -> io::Result<()> {
    let temporary = path.with_extension("tmp");
    let mut options = OpenOptions::new();
    options.write(true).create(true).truncate(true);
    #[cfg(unix)]
    std::os::unix::fs::OpenOptionsExt::mode(&mut options, 0o600);
    let mut file = options.open(&temporary)?;
    file.write_all(content.as_bytes())?;
    file.sync_all()?;
    drop(file);
    fs::rename(temporary, path)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn identity_survives_a_restart_and_damaged_files_are_replaced() {
        let folder = tempfile::tempdir().unwrap();
        let open = || Profile::open(folder.path(), Duration::ZERO).identity().id();
        let first = open();
        assert_eq!(open(), first);
        fs::write(folder.path().join(KEY_FILE), "kaputt").unwrap();
        let second = open();
        assert_ne!(second, first);
        assert_eq!(open(), second);
    }

    #[test]
    fn second_instance_gets_its_own_temporary_identity() {
        let folder = tempfile::tempdir().unwrap();
        let first = Profile::open(folder.path(), Duration::ZERO);
        let second = Profile::open(folder.path(), Duration::ZERO);
        assert_ne!(first.identity().id(), second.identity().id());
        assert!(second.storage.is_none());
    }

    #[cfg(unix)]
    #[test]
    fn the_key_is_private() {
        use std::os::unix::fs::PermissionsExt;
        let folder = tempfile::tempdir().unwrap();
        Profile::open(folder.path(), Duration::ZERO);
        let mode = fs::metadata(folder.path().join(KEY_FILE)).unwrap().permissions().mode();
        assert_eq!(mode & 0o777, 0o600);
    }
}
