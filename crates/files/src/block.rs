//! Der Datenstrom: die Inhalte aller Dateien hintereinander, in einzeln gepackten Blöcken.

use std::{
    fs::File,
    io::{self, Read, Seek, SeekFrom},
    sync::Arc,
};

use crate::{
    manifest::{FileInfo, Kind},
    source::{Source, is_unchanged},
};

/// So viel Inhalt steckt in einem Block, nur im letzten ist es weniger. Ein angefangener Block ist
/// nach einem Abbruch verloren, deshalb dauert er selbst bei 250 kbit/s nur etwa eine Sekunde.
/// Größere ließen sich nur wenig besser packen.
pub const MAX_BLOCK: usize = 32 * 1024;
/// Schnellste Stufe von zstd. Sie hält auf einem Kern mit Netzwerken von mehreren Gigabit mit.
const LEVEL: i32 = 1;

pub const HEADER_LENGTH: usize = 8;

#[derive(Debug, thiserror::Error)]
pub enum BlockError {
    #[error("Eine Datei wurde inzwischen geändert")]
    Changed,
    #[error("Eine Datei lässt sich nicht lesen")]
    Unreadable,
    #[error("Ungültige Daten")]
    Damaged,
    #[error(transparent)]
    Io(#[from] io::Error),
}

/// Steht vor jedem Block.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct BlockHeader {
    /// Länge auf der Leitung.
    pub packed: usize,
    /// Länge des Inhalts. Ist sie gleich, wurde nicht gepackt.
    pub content: usize,
}

impl BlockHeader {
    /// Statt eines Blocks: Beim Anbieter hat sich eine Datei geändert, es geht nicht weiter.
    const CHANGED: [u8; HEADER_LENGTH] = [0; HEADER_LENGTH];
    /// Ebenso, wenn sich dort eine Datei nicht mehr lesen lässt.
    const UNREADABLE: [u8; HEADER_LENGTH] = [0, 0, 0, 0, 0, 0, 0, 1];

    /// Sagt dem Empfänger statt eines Blocks, warum es nicht weitergeht.
    pub fn failure(error: &BlockError) -> [u8; HEADER_LENGTH] {
        if matches!(error, BlockError::Changed) { Self::CHANGED } else { Self::UNREADABLE }
    }

    fn encode(self) -> [u8; HEADER_LENGTH] {
        ((self.packed as u64) << 32 | self.content as u64).to_be_bytes()
    }

    /// Nimmt nur Längen an, für die ein Empfänger bedenkenlos Speicher bereitstellen kann.
    pub fn decode(bytes: [u8; HEADER_LENGTH]) -> Result<Self, BlockError> {
        if bytes == Self::CHANGED {
            return Err(BlockError::Changed);
        }
        if bytes == Self::UNREADABLE {
            return Err(BlockError::Unreadable);
        }
        let value = u64::from_be_bytes(bytes);
        let header =
            Self { packed: (value >> 32) as usize, content: (value & 0xffff_ffff) as usize };
        let valid = (1..=MAX_BLOCK).contains(&header.content)
            && (1..=header.content).contains(&header.packed);
        if valid { Ok(header) } else { Err(BlockError::Damaged) }
    }

    /// Packt den Inhalt eines Blocks aus.
    pub(crate) fn unpack(self, packed: Vec<u8>) -> Result<Vec<u8>, BlockError> {
        let content = if self.packed == self.content {
            packed
        } else {
            zstd::bulk::decompress(&packed, self.content).map_err(|_| BlockError::Damaged)?
        };
        if content.len() == self.content { Ok(content) } else { Err(BlockError::Damaged) }
    }
}

/// Liest den Datenstrom eines Angebots ab einer beliebigen Stelle.
pub struct BlockReader {
    source: Arc<Source>,
    packer: zstd::bulk::Compressor<'static>,
    /// Nächster Eintrag des Verzeichnisses.
    next: usize,
    /// So viel ist vor der ersten Datei noch zu überspringen.
    skip: u64,
    open: Option<Open>,
}

struct Open {
    file: File,
    info: FileInfo,
    left: u64,
}

impl BlockReader {
    pub fn new(source: Arc<Source>, position: u64) -> io::Result<Self> {
        let packer = zstd::bulk::Compressor::new(LEVEL)?;
        Ok(Self { source, packer, next: 0, skip: position, open: None })
    }

    /// Nächster Block mitsamt Kopf, `None` am Ende.
    pub fn next_block(&mut self) -> Result<Option<Vec<u8>>, BlockError> {
        let mut content = Vec::with_capacity(MAX_BLOCK);
        while content.len() < MAX_BLOCK {
            let Some(open) = &mut self.open else {
                if self.open_next()? {
                    continue;
                }
                break;
            };
            let wanted = open.left.min((MAX_BLOCK - content.len()) as u64);
            let read = (&mut open.file).take(wanted).read_to_end(&mut content)? as u64;
            open.left -= read;
            let ended_early = read < wanted;
            if ended_early || (open.left == 0 && !is_unchanged(&open.file, open.info)?) {
                return Err(BlockError::Changed);
            }
            if open.left == 0 {
                self.open = None;
            }
        }
        if content.is_empty() {
            return Ok(None);
        }
        let packed = self.packer.compress(&content)?;
        let body = if packed.len() < content.len() { &packed } else { &content };
        let header = BlockHeader { packed: body.len(), content: content.len() };
        Ok(Some([&header.encode(), body.as_slice()].concat()))
    }

    /// Öffnet die nächste Datei mit Inhalt. `false`, wenn es keine mehr gibt.
    fn open_next(&mut self) -> Result<bool, BlockError> {
        while let Some(entry) = self.source.manifest().entries().get(self.next) {
            self.next += 1;
            let Kind::File(info) = entry.kind else { continue };
            if self.skip >= info.size {
                self.skip -= info.size;
                continue;
            }
            let file = self.source.open(&entry.path, info)?;
            let mut file = file.ok_or(BlockError::Changed)?;
            let start = std::mem::take(&mut self.skip);
            if start > 0 {
                file.seek(SeekFrom::Start(start))?;
            }
            self.open = Some(Open { file, info, left: info.size - start });
            return Ok(true);
        }
        Ok(false)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn absurd_lengths_are_refused() {
        let decode = |packed: usize, content: usize| {
            BlockHeader::decode(BlockHeader { packed, content }.encode())
        };
        assert!(decode(10, 10).is_ok() && decode(1, MAX_BLOCK).is_ok());
        for (packed, content) in [(0, 10), (11, 10), (1, MAX_BLOCK + 1), (10, 0)] {
            assert!(matches!(decode(packed, content), Err(BlockError::Damaged)));
        }
        assert!(matches!(BlockHeader::decode(BlockHeader::CHANGED), Err(BlockError::Changed)));
    }

    #[test]
    fn a_block_never_unpacks_to_more_than_announced() {
        let bomb = zstd::bulk::compress(&vec![0; 1_000_000], 1).unwrap();
        let header = BlockHeader { packed: bomb.len(), content: 1000 };
        assert!(matches!(header.unpack(bomb), Err(BlockError::Damaged)));
        let short = zstd::bulk::compress(&[0; 100], 1).unwrap();
        let header = BlockHeader { packed: short.len(), content: 1000 };
        assert!(matches!(header.unpack(short), Err(BlockError::Damaged)));
    }
}
