//! Schnittstelle zwischen Spielregeln und ausrichtendem Rechner.

use crate::PlayerId;

/// Verbindlicher Spielzustand beim ausrichtenden Rechner.
///
/// Je Simulationsschritt erst alle Eingaben mit [`Self::apply`] ausführen, dann einmal
/// [`Self::advance`] aufrufen.
pub trait World {
    type Input: Copy + Default;
    type State;
    /// Nur jeder so vielte Schritt wird verschickt.
    const TICKS_PER_SNAPSHOT: u32;

    /// Derselbe Startwert und dieselben Eingaben ergeben denselben Verlauf.
    fn new(seed: u64) -> Self;

    /// Setzt einen neuen Spieler auf den ersten freien Platz; `None`, wenn alles voll ist.
    fn spawn(&mut self) -> Option<PlayerId>;

    fn remove(&mut self, id: PlayerId);

    /// Führt eine Eingabe aus. Ausgeschiedene und Unbekannte bleiben ohne Wirkung.
    fn apply(&mut self, id: PlayerId, input: Self::Input);

    /// Lässt die Zeit um einen Simulationsschritt weiterlaufen.
    fn advance(&mut self);

    /// Zustand für die Mitspieler.
    fn state(&self) -> Self::State;
}
