//! Dateien und Ordner, die ein Mitglied anderen anbietet.
//!
//! Der Anbieter liest einmal ein, was es gibt ([`Source`]), und schickt den Inhalt aller Dateien
//! hintereinander als einen Strom aus Blöcken ([`BlockReader`]). So kosten zehntausend winzige
//! Dateien kaum mehr als eine große, und ein Abbruch kostet nur das letzte Stück: Der Empfänger
//! ([`Store`]) weiß immer, bis zu welchem Byte er alles hat.
//!
//! Was aus dem Netz kommt, wird hier geprüft, bevor es die Festplatte erreicht.

mod block;
mod manifest;
mod meter;
mod path;
mod source;
mod store;
pub mod text;

pub use block::{BlockError, BlockHeader, BlockReader, HEADER_LENGTH, MAX_BLOCK};
pub use manifest::{ContentId, MAX_MANIFEST, Manifest, ManifestError};
pub use meter::{HISTORY, Meter, Speed, Steadiness};
pub use source::{ScanError, Source};
pub use store::{Discarded, Store, StoreError};
