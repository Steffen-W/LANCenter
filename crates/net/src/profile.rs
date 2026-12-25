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
    problem: Option<String>,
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
            Err(error) => Self {
                identity: Identity::temporary(),
                storage: None,
                problem: Some(format!(
                    "Profil nicht verfügbar, dieses Mal wird nichts gespeichert: {error}"
                )),
            },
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
        let mut problem = None;
        let key = match fs::read(&path) {
            Ok(content) => parse_key(&content).or_else(|| {
                problem =
                    Some("Schlüsseldatei beschädigt, dieses Gerät bekommt einen neuen".into());
                None
            }),
            Err(error) if error.kind() == io::ErrorKind::NotFound => None,
            // Vielleicht nur vorübergehend nicht lesbar, also auf keinen Fall ersetzen.
            Err(error) => return Err(error),
        };
        let key = if let Some(key) = key {
            key
        } else {
            let key = SecretKey::generate();
            write_private(&path, &HEXLOWER.encode(&key.to_bytes()))?;
            key
        };
        let storage = Storage { folder: folder.to_owned(), _lock: lock };
        Ok(Self { identity: Identity::new(key), storage: Some(storage), problem })
    }

    /// Was beim Öffnen schiefging. Wird nicht selbst protokolliert, weil das Protokoll
    /// erst danach beginnen kann: Sein Dateiname hängt von [`Self::is_first`] ab.
    pub fn problem(&self) -> Option<&str> {
        self.problem.as_deref()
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
        let group = SavedGroup::parse(&fs::read_to_string(path).ok()?);
        if group.is_none() {
            tracing::warn!("Gespeicherte Gruppe nicht lesbar");
        }
        group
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

fn parse_key(content: &[u8]) -> Option<SecretKey> {
    let bytes = HEXLOWER.decode(content.trim_ascii()).ok()?;
    Some(SecretKey::from_bytes(&bytes.try_into().ok()?))
}

/// Schreibt eine Datei, die nur der eigene Benutzer lesen darf. Sie wird am Stück
/// ausgetauscht, damit nach einem Absturz nie eine halbe Datei zurückbleibt.
fn write_private(path: &Path, content: &str) -> io::Result<()> {
    let temporary = path.with_extension("tmp");
    // Ein Überrest von einem Absturz behielte seine eigenen Zugriffsrechte.
    match fs::remove_file(&temporary) {
        Err(error) if error.kind() != io::ErrorKind::NotFound => return Err(error),
        _ => {}
    }
    let mut options = OpenOptions::new();
    options.write(true).create_new(true);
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
        let open = || {
            let profile = Profile::open(folder.path(), Duration::ZERO);
            (profile.identity().id(), profile.problem().is_some())
        };
        let (first, problem) = open();
        assert!(!problem);
        assert_eq!(open(), (first, false));
        fs::write(folder.path().join(KEY_FILE), b"kaputt\xff").unwrap();
        let (second, problem) = open();
        assert_ne!(second, first);
        assert!(problem);
        assert_eq!(open(), (second, false));
    }

    #[test]
    fn an_unreadable_key_is_never_replaced() {
        let folder = tempfile::tempdir().unwrap();
        // Ein Ordner lässt sich auf jedem System nicht als Datei lesen.
        let path = folder.path().join(KEY_FILE);
        fs::create_dir(&path).unwrap();
        let profile = Profile::open(folder.path(), Duration::ZERO);
        assert!(!profile.is_first());
        assert!(profile.problem().is_some());
        assert!(path.is_dir());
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
        // Überrest eines Absturzes, den alle lesen dürfen.
        let leftover = folder.path().join(KEY_FILE).with_extension("tmp");
        fs::write(&leftover, "alt").unwrap();
        fs::set_permissions(&leftover, fs::Permissions::from_mode(0o644)).unwrap();
        Profile::open(folder.path(), Duration::ZERO);
        let mode = fs::metadata(folder.path().join(KEY_FILE)).unwrap().permissions().mode();
        assert_eq!(mode & 0o777, 0o600);
    }
}
