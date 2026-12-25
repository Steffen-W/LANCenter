//! Paketformat: `MAGIC`, Länge des Kopfs (u32), Kopf mit signiertem Verzeichnis,
//! danach die komprimierten Programme in der Reihenfolge des Verzeichnisses.
//!
//! Ältere Versionen müssen neuere Pakete lesen können. Eine Änderung am Format
//! schneidet sie von Updates ab.

use std::{
    fs::File,
    io::{self, Read, Write},
    path::{Path, PathBuf},
};

use ed25519_dalek::Signer;
pub use ed25519_dalek::SigningKey;
use flate2::{Compression, write::DeflateEncoder};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use tempfile::NamedTempFile;

use crate::{Release, Trust, Version, platform, release::SIGNATURE_CONTEXT};

const MAGIC: &[u8; 12] = b"LANCENTER-U1";
/// So viele Bytes reichen, um die Länge des Kopfs zu bestimmen.
pub const PREFIX_LENGTH: usize = MAGIC.len() + 4;
/// Größter erlaubter Kopf samt Präfix.
pub const MAX_HEADER: usize = 4096;
/// Größtes erlaubtes Paket und Programm.
const MAX_SIZE: u64 = 256 * 1024 * 1024;

#[derive(Debug, thiserror::Error)]
pub enum BundleError {
    #[error("Das Update-Paket ist beschädigt")]
    Damaged,
    #[error("Das Update-Paket ist nicht vom Entwickler signiert")]
    Untrusted,
    #[error("Das Update-Paket ist nicht neuer als die installierte Version")]
    NotNewer,
    #[error("Das Update-Paket enthält nichts für dieses Betriebssystem")]
    WrongPlatform,
    #[error("Die neue Version startet auf diesem Rechner nicht")]
    DoesNotStart,
    #[error("In den Programmordner kann nicht geschrieben werden: {0}")]
    NotWritable(io::Error),
    #[error("Dateifehler: {0}")]
    Io(#[from] io::Error),
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
struct Artifact {
    platform: String,
    packed_size: u64,
    packed_sha256: [u8; 32],
    size: u64,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
struct Manifest {
    version: Version,
    artifacts: Vec<Artifact>,
}

#[derive(Serialize, Deserialize)]
struct SignedManifest {
    /// Genau die signierten Bytes; gelesen werden sie erst nach der Prüfung.
    manifest: Vec<u8>,
    signature: Vec<u8>,
}

/// Geprüfter Kopf eines Pakets.
#[derive(Debug, Clone)]
struct Header {
    bytes: Vec<u8>,
    manifest: Manifest,
}

/// Gesamtlänge des Kopfs anhand der ersten [`PREFIX_LENGTH`] Bytes.
pub fn header_length(prefix: &[u8; PREFIX_LENGTH]) -> Result<usize, BundleError> {
    let length = prefix.strip_prefix(MAGIC).and_then(|rest| <[u8; 4]>::try_from(rest).ok());
    let length = u32::from_be_bytes(length.ok_or(BundleError::Damaged)?) as usize;
    let total = length.saturating_add(PREFIX_LENGTH);
    if total > MAX_HEADER { Err(BundleError::Damaged) } else { Ok(total) }
}

impl Header {
    /// Prüft die Signatur, bevor irgendein Inhalt ausgewertet wird.
    fn verify(bytes: Vec<u8>, trust: &Trust) -> Result<Self, BundleError> {
        let (prefix, body) =
            bytes.split_first_chunk::<PREFIX_LENGTH>().ok_or(BundleError::Damaged)?;
        if header_length(prefix)? != bytes.len() {
            return Err(BundleError::Damaged);
        }
        let signed: SignedManifest =
            postcard::from_bytes(body).map_err(|_| BundleError::Damaged)?;
        if !trust.verify(&signed.manifest, &signed.signature) {
            return Err(BundleError::Untrusted);
        }
        let manifest: Manifest =
            postcard::from_bytes(&signed.manifest).map_err(|_| BundleError::Damaged)?;
        let header = Self { bytes, manifest };
        if header.total_size().is_none_or(|size| size > MAX_SIZE)
            || header.manifest.artifacts.iter().any(|artifact| artifact.size > MAX_SIZE)
        {
            return Err(BundleError::Damaged);
        }
        Ok(header)
    }

    fn total_size(&self) -> Option<u64> {
        self.manifest.artifacts.iter().try_fold(self.bytes.len() as u64, |sum, artifact| {
            sum.checked_add(artifact.packed_size)
        })
    }

    /// Ob das Paket für dieses Programm ein sinnvolles Update ist.
    fn check_applicable(&self, release: &Release) -> Result<(), BundleError> {
        if !self.manifest.version.updates(release.version) {
            return Err(BundleError::NotNewer);
        }
        let platform = platform();
        if self.manifest.artifacts.iter().any(|artifact| artifact.platform == platform) {
            Ok(())
        } else {
            Err(BundleError::WrongPlatform)
        }
    }
}

/// Vorhandenes Paket auf der Festplatte.
#[derive(Debug, Clone)]
pub struct Bundle {
    path: PathBuf,
    header: Header,
}

impl Bundle {
    /// Öffnet ein Paket und prüft Signatur und Länge. Den Inhalt prüft der
    /// Empfänger, für ihn zählt ohnehin nur die eigene Prüfung.
    pub fn open(path: &Path, trust: &Trust) -> Result<Self, BundleError> {
        let mut file = File::open(path)?;
        let mut prefix = [0; PREFIX_LENGTH];
        file.read_exact(&mut prefix)?;
        let mut bytes = prefix.to_vec();
        bytes.resize(header_length(&prefix)?, 0);
        file.read_exact(bytes.get_mut(PREFIX_LENGTH..).unwrap_or_default())?;
        let header = Header::verify(bytes, trust)?;
        if Some(file.metadata()?.len()) != header.total_size() {
            return Err(BundleError::Damaged);
        }
        Ok(Self { path: path.to_owned(), header })
    }

    pub fn path(&self) -> &Path {
        &self.path
    }

    pub fn version(&self) -> Version {
        self.header.manifest.version
    }

    pub fn platforms(&self) -> impl Iterator<Item = &str> {
        self.header.manifest.artifacts.iter().map(|artifact| artifact.platform.as_str())
    }

    pub fn size(&self) -> u64 {
        self.header.total_size().unwrap_or_default()
    }
}

/// Nimmt ein Paket stückweise aus dem Netz an.
///
/// Es werden nie mehr Daten geschrieben, als der signierte Kopf ankündigt, und
/// jedes Programm muss zu seiner signierten Prüfsumme passen.
#[derive(Debug)]
pub struct BundleReceiver {
    file: NamedTempFile,
    header: Header,
    /// Artefakt, zu dem die nächsten Bytes gehören, und was davon noch fehlt.
    current: usize,
    missing: u64,
    hash: Sha256,
    received: u64,
}

impl BundleReceiver {
    pub fn start(header: Vec<u8>, release: &Release) -> Result<Self, BundleError> {
        let header = Header::verify(header, &release.trust)?;
        header.check_applicable(release)?;
        let folder = release.executable.parent().ok_or(BundleError::Damaged)?;
        // Im Programmordner, damit sich die Datei später in einem Schritt
        // umbenennen lässt und fehlende Schreibrechte sofort auffallen.
        let mut file = tempfile::Builder::new()
            .prefix(".lancenter-")
            .tempfile_in(folder)
            .map_err(BundleError::NotWritable)?;
        file.write_all(&header.bytes)?;
        let received = header.bytes.len() as u64;
        let mut this = Self { file, header, current: 0, missing: 0, hash: Sha256::new(), received };
        this.missing = this.current_artifact().map_or(0, |artifact| artifact.packed_size);
        this.complete_artifacts()?;
        Ok(this)
    }

    pub fn write(&mut self, mut data: &[u8]) -> Result<(), BundleError> {
        while !data.is_empty() {
            if self.missing == 0 {
                return Err(BundleError::Damaged);
            }
            let length = usize::try_from(self.missing).unwrap_or(usize::MAX).min(data.len());
            let (chunk, rest) = data.split_at(length);
            self.file.write_all(chunk)?;
            self.hash.update(chunk);
            self.missing -= chunk.len() as u64;
            self.received += chunk.len() as u64;
            data = rest;
            self.complete_artifacts()?;
        }
        Ok(())
    }

    /// Empfangene und erwartete Bytes.
    pub fn progress(&self) -> (u64, u64) {
        (self.received, self.header.total_size().unwrap_or_default())
    }

    pub fn finish(self) -> Result<StagedUpdate, BundleError> {
        if self.current != self.header.manifest.artifacts.len() {
            return Err(BundleError::Damaged);
        }
        self.file.as_file().sync_all()?;
        Ok(StagedUpdate { file: self.file, header: self.header })
    }

    fn current_artifact(&self) -> Option<&Artifact> {
        self.header.manifest.artifacts.get(self.current)
    }

    /// Schließt vollständig empfangene Programme ab und prüft ihre Prüfsumme.
    fn complete_artifacts(&mut self) -> Result<(), BundleError> {
        while self.missing == 0 {
            let digest = self.hash.finalize_reset();
            let Some(artifact) = self.current_artifact() else { break };
            if digest.as_slice() != artifact.packed_sha256 {
                return Err(BundleError::Damaged);
            }
            self.current += 1;
            let Some(next) = self.current_artifact() else { break };
            self.missing = next.packed_size;
        }
        Ok(())
    }
}

/// Vollständig empfangenes und geprüftes Paket. Wird es verworfen, statt
/// installiert zu werden, verschwindet auch die Datei.
#[derive(Debug)]
pub struct StagedUpdate {
    pub(crate) file: NamedTempFile,
    header: Header,
}

impl StagedUpdate {
    pub fn version(&self) -> Version {
        self.header.manifest.version
    }

    /// Entpackt das Programm für diese Plattform.
    pub(crate) fn unpack(&self, target: &mut impl Write) -> Result<(), BundleError> {
        use std::io::{Seek, SeekFrom};

        let platform = platform();
        let mut offset = self.header.bytes.len() as u64;
        for artifact in &self.header.manifest.artifacts {
            if artifact.platform != platform {
                offset += artifact.packed_size;
                continue;
            }
            let mut file = self.file.reopen()?;
            file.seek(SeekFrom::Start(offset))?;
            let packed = file.take(artifact.packed_size);
            // Ein Byte mehr als erlaubt lesen, um zu große Inhalte zu erkennen.
            let mut unpacked = flate2::read::DeflateDecoder::new(packed).take(artifact.size + 1);
            let written = io::copy(&mut unpacked, target)?;
            return if written == artifact.size { Ok(()) } else { Err(BundleError::Damaged) };
        }
        Err(BundleError::WrongPlatform)
    }
}

/// Erstellt ein signiertes Paket aus fertig gebauten Programmen je Plattform.
pub fn write_bundle(
    target: &mut impl Write,
    version: Version,
    programs: &[(String, Vec<u8>)],
    key: &SigningKey,
) -> io::Result<()> {
    let mut artifacts = Vec::new();
    let mut blobs = Vec::new();
    for (platform, program) in programs {
        let mut encoder = DeflateEncoder::new(Vec::new(), Compression::best());
        encoder.write_all(program)?;
        let packed = encoder.finish()?;
        artifacts.push(Artifact {
            platform: platform.clone(),
            packed_size: packed.len() as u64,
            packed_sha256: Sha256::digest(&packed).into(),
            size: program.len() as u64,
        });
        blobs.push(packed);
    }
    let manifest =
        postcard::to_stdvec(&Manifest { version, artifacts }).map_err(io::Error::other)?;
    let signature = key.sign(&[SIGNATURE_CONTEXT, &manifest].concat()).to_bytes().to_vec();
    let body =
        postcard::to_stdvec(&SignedManifest { manifest, signature }).map_err(io::Error::other)?;
    if body.len() + PREFIX_LENGTH > MAX_HEADER {
        return Err(io::Error::other("zu viele Plattformen"));
    }
    target.write_all(MAGIC)?;
    target.write_all(&(body.len() as u32).to_be_bytes())?;
    target.write_all(&body)?;
    blobs.iter().try_for_each(|blob| target.write_all(blob))
}

#[cfg(test)]
mod tests {
    use data_encoding::HEXLOWER;

    use super::*;

    const NEW: Version = Version::new(2, 0, 0);

    struct Fixture {
        folder: tempfile::TempDir,
        key: SigningKey,
        release: Release,
    }

    impl Fixture {
        fn new() -> Self {
            let folder = tempfile::tempdir().unwrap();
            let key = SigningKey::from_bytes(&[7; 32]);
            let release = Release {
                version: Version::new(1, 0, 0),
                trust: Trust::new(key.verifying_key()),
                executable: folder.path().join("lancenter"),
            };
            Self { folder, key, release }
        }

        fn bundle(&self, version: Version, platforms: &[&str]) -> Vec<u8> {
            let programs: Vec<_> = platforms.iter().map(|&p| (p.to_owned(), program(p))).collect();
            let mut bytes = Vec::new();
            write_bundle(&mut bytes, version, &programs, &self.key).unwrap();
            bytes
        }

        /// Wie im Netz: erst der Kopf, dann Stücke beliebiger Größe.
        fn receive(&self, bytes: &[u8], chunk: usize) -> Result<StagedUpdate, BundleError> {
            let prefix = bytes.first_chunk().ok_or(BundleError::Damaged)?;
            let length = header_length(prefix)?;
            let (header, rest) = bytes.split_at_checked(length).ok_or(BundleError::Damaged)?;
            let mut receiver = BundleReceiver::start(header.to_vec(), &self.release)?;
            for data in rest.chunks(chunk) {
                receiver.write(data)?;
            }
            receiver.finish()
        }

        fn files(&self) -> usize {
            self.folder.path().read_dir().unwrap().count()
        }
    }

    /// Schlägt dieser Test fehl, können sich ältere Versionen nicht mehr aktualisieren.
    #[test]
    fn header_format_never_changes() {
        let artifact = Artifact {
            platform: "windows-x86_64".into(),
            packed_size: 1000,
            packed_sha256: [5; 32],
            size: 2000,
        };
        let version = Version::new(0, 2, 202_612_251_935);
        let manifest = Manifest { version, artifacts: vec![artifact] };
        let bytes = postcard::to_stdvec(&manifest).unwrap();
        assert_eq!(
            HEXLOWER.encode(&bytes),
            "00029fba86e5f20500010e77696e646f77732d7838365f3634e8070505050505050505050505050505050505050505050505050505050505050505d00f"
        );

        // Rahmen und Signatur, hier ohne Programme.
        let header = Fixture::new().bundle(version, &[]);
        assert_eq!(
            HEXLOWER.encode(&header),
            "4c414e43454e5445522d55310000004c0a00029fba86e5f20500004022863c61aae9b6a1032681117959bf720b668a06e5438f671995ccbd3c711e45908b8ecf6233a113a13f647767ab5d050f864b0e8badcaf7573b3746fb749700"
        );
    }

    fn program(platform: &str) -> Vec<u8> {
        platform.bytes().cycle().take(100_000).collect()
    }

    #[test]
    fn bundle_is_received_and_unpacked_for_this_platform() {
        let fixture = Fixture::new();
        let own = platform();
        let bytes = fixture.bundle(NEW, &["other-a", &own, "other-b"]);
        for chunk in [1, 77, 1 << 20] {
            let staged = fixture.receive(&bytes, chunk).unwrap();
            let mut unpacked = Vec::new();
            staged.unpack(&mut unpacked).unwrap();
            assert_eq!(unpacked, program(&own));
            assert_eq!(staged.version(), NEW);
        }
        assert_eq!(fixture.files(), 0, "verworfene Pakete hinterlassen nichts");
    }

    #[test]
    fn any_changed_byte_is_detected() {
        let fixture = Fixture::new();
        let bytes = fixture.bundle(NEW, &["other", &platform()]);
        for position in 0..bytes.len() {
            let mut changed = bytes.clone();
            changed[position] ^= 1;
            assert!(fixture.receive(&changed, 4096).is_err(), "Byte {position}");
        }
        assert_eq!(fixture.files(), 0);
    }

    #[test]
    fn truncated_and_extended_bundles_are_refused() {
        let fixture = Fixture::new();
        let mut bytes = fixture.bundle(NEW, &[&platform()]);
        assert!(fixture.receive(&bytes[..bytes.len() - 1], 4096).is_err());
        bytes.push(0);
        assert!(fixture.receive(&bytes, 4096).is_err());
    }

    #[test]
    fn foreign_signatures_are_refused() {
        let mut fixture = Fixture::new();
        fixture.key = SigningKey::from_bytes(&[8; 32]);
        let bytes = fixture.bundle(NEW, &[&platform()]);
        assert!(matches!(fixture.receive(&bytes, 4096), Err(BundleError::Untrusted)));
    }

    #[test]
    fn only_newer_versions_for_this_platform_are_accepted() {
        let fixture = Fixture::new();
        let same = fixture.bundle(fixture.release.version, &[&platform()]);
        assert!(matches!(fixture.receive(&same, 4096), Err(BundleError::NotNewer)));
        let foreign = fixture.bundle(NEW, &["amiga-m68k"]);
        assert!(matches!(fixture.receive(&foreign, 4096), Err(BundleError::WrongPlatform)));
    }

    #[test]
    fn only_a_bundle_of_the_running_version_is_shared() {
        let mut fixture = Fixture::new();
        std::fs::write(fixture.release.bundle_path(), fixture.bundle(NEW, &["a", "b"])).unwrap();
        assert!(fixture.release.bundle().is_none());
        fixture.release.version = NEW;
        let bundle = fixture.release.bundle().unwrap();
        assert_eq!(bundle.platforms().collect::<Vec<_>>(), ["a", "b"]);
    }
}
