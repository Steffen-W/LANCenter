//! Darstellung und Bedienung der Spiele, je Spiel ein Ordner.
//!
//! Gemeinsames liegt nicht hier, sondern in `ui`. Die Regeln stehen in eigenen
//! Crates: `lancenter-games` für die Brettspiele, `lancenter-arena` für die Arena.

pub(crate) mod arena;
pub(crate) mod chess;
pub(crate) mod connect_four;
