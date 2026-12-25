//! Signierte Update-Pakete von LANCenter.
//!
//! Ein Paket enthält das Spiel für alle Plattformen einer Version. Es liegt neben
//! dem Programm, sodass jeder Spieler es an andere weitergeben kann. Von wem ein
//! Paket stammt, spielt keine Rolle: Vertraut wird allein der Signatur des
//! Entwicklers, deren öffentlicher Schlüssel fest im Programm steckt.

mod bundle;
mod install;
mod release;
mod version;

pub use bundle::{
    Bundle, BundleError, BundleReceiver, MAX_HEADER, PREFIX_LENGTH, SigningKey, StagedUpdate,
    header_length, write_bundle,
};
pub use install::{Installed, cleanup, reports_version};
pub use release::{Release, Trust, platform};
pub use version::Version;
