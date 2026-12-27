//! Darstellung und Bedienung der Spiele, je Spiel ein Ordner.
//!
//! Gemeinsames liegt in `scene` und `ui`, der Ablauf der Echtzeitspiele in [`realtime`]
//! und das Menü, das Esc in jedem Spiel öffnet, in [`pause`].
//! Die Regeln stehen in eigenen Crates: `lancenter-games` für die Brettspiele,
//! `lancenter-arena` für die Bombenarena, `lancenter-scrapyard` für die Schrottwache,
//! `lancenter-derby` für Blechschaden und Blechrennen.

pub(crate) mod arena;
pub(crate) mod chess;
pub(crate) mod connect_four;
pub(crate) mod derby;
pub(crate) mod ludo;
pub(crate) mod pause;
mod realtime;
pub(crate) mod scrapyard;
