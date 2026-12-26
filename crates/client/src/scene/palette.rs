//! Eine Farbpalette für Spiele und Menüs, damit alles zusammenpasst.

use macroquad::color::Color;

// ----- Oberfläche -----

/// Hintergrund des Fensters. In ihn läuft auch der Tisch der Spiele aus.
pub(crate) const BACKGROUND: Color = Color::new(0.063, 0.071, 0.098, 1.0);
pub(crate) const PANEL: Color = Color::new(0.118, 0.133, 0.180, 1.0);
/// Felder und Zeilen innerhalb einer Tafel.
pub(crate) const FIELD: Color = Color::new(0.172, 0.194, 0.258, 1.0);
pub(crate) const TEXT: Color = Color::new(0.93, 0.94, 0.97, 1.0);
pub(crate) const MUTED: Color = Color::new(0.60, 0.64, 0.73, 1.0);
pub(crate) const GOOD: Color = Color::new(0.40, 0.82, 0.55, 1.0);
pub(crate) const WARNING: Color = Color::new(1.0, 0.74, 0.36, 1.0);
pub(crate) const ACCENT: Color = Color::new(0.24, 0.46, 0.90, 1.0);
pub(crate) const ACCENT_HOVER: Color = Color::new(0.35, 0.57, 1.0, 1.0);

// ----- Spieler -----

/// Farbe je Platz in einem Spiel, gut unterscheidbar auch nebeneinander.
pub(crate) const SEATS: [Color; 8] = [
    Color::new(0.30, 0.58, 0.98, 1.0),
    Color::new(0.94, 0.35, 0.35, 1.0),
    Color::new(0.38, 0.80, 0.46, 1.0),
    Color::new(0.99, 0.77, 0.26, 1.0),
    Color::new(0.70, 0.48, 0.96, 1.0),
    Color::new(0.26, 0.80, 0.84, 1.0),
    Color::new(0.98, 0.55, 0.78, 1.0),
    Color::new(0.82, 0.85, 0.90, 1.0),
];
/// Die beiden Parteien eines Brettspiels.
pub(crate) const SIDE_ONE: Color = SEATS[1];
pub(crate) const SIDE_TWO: Color = SEATS[3];

// ----- Spielwelt -----

/// Tischplatte unter den Spielen.
pub(crate) const TABLE: Color = Color::new(0.215, 0.235, 0.300, 1.0);
/// Boden eines Spielfelds, das flach auf dem Tisch liegt, und der zweite Ton für
/// ein Schachbrettmuster darauf. Dunkel und ruhig, damit Figuren darauf leuchten.
pub(crate) const FLOOR: Color = Color::new(0.345, 0.385, 0.485, 1.0);
pub(crate) const FLOOR_DARK: Color = Color::new(0.290, 0.325, 0.415, 1.0);
/// Helle und dunkle Felder eines Bretts für klassische Brettspiele, mit genug Abstand
/// zueinander und zu den Steinen darauf.
pub(crate) const SQUARE_LIGHT: Color = Color::new(0.70, 0.75, 0.84, 1.0);
pub(crate) const SQUARE_DARK: Color = Color::new(0.30, 0.38, 0.58, 1.0);
/// Helle und dunkle Steine, je mit einem zweiten Ton für ihren Zierrat.
pub(crate) const IVORY: Color = Color::new(0.91, 0.86, 0.75, 1.0);
pub(crate) const IVORY_TRIM: Color = Color::new(0.88, 0.68, 0.40, 1.0);
pub(crate) const EBONY: Color = Color::new(0.19, 0.20, 0.27, 1.0);
pub(crate) const EBONY_TRIM: Color = Color::new(0.42, 0.47, 0.62, 1.0);
/// Spielbretter und feste Aufbauten.
pub(crate) const BOARD: Color = Color::new(0.20, 0.38, 0.80, 1.0);
pub(crate) const BOARD_LIGHT: Color = Color::new(0.29, 0.49, 0.93, 1.0);
/// Unzerstörbares wie Säulen und Mauern.
pub(crate) const STONE: Color = Color::new(0.47, 0.51, 0.60, 1.0);
/// Zerstörbares wie Kisten.
pub(crate) const WOOD: Color = Color::new(0.78, 0.56, 0.36, 1.0);
/// Dunkles wie Bomben und Schlitze.
pub(crate) const COAL: Color = Color::new(0.11, 0.12, 0.16, 1.0);
pub(crate) const SHADOW: Color = Color::new(0.015, 0.02, 0.04, 1.0);
/// Flammen von innen nach außen.
pub(crate) const FLAME_CORE: Color = Color::new(1.0, 0.95, 0.70, 1.0);
pub(crate) const FLAME: Color = Color::new(1.0, 0.58, 0.16, 1.0);
pub(crate) const EMBER: Color = Color::new(0.85, 0.20, 0.08, 1.0);
pub(crate) const DUST: Color = Color::new(0.74, 0.77, 0.84, 1.0);

/// Farbe eines Platzes. Platznummern kommen aus dem Netz, daher ohne Annahme über
/// ihren Wert.
pub(crate) fn seat(index: usize) -> Color {
    SEATS.get(index).copied().unwrap_or(TEXT)
}

/// Mischt zwei Farben samt Deckkraft; `amount` 0 ergibt `from`, 1 ergibt `to`.
pub(crate) fn mix(from: Color, to: Color, amount: f32) -> Color {
    let blend = |a: f32, b: f32| a + (b - a) * amount;
    Color::new(blend(from.r, to.r), blend(from.g, to.g), blend(from.b, to.b), blend(from.a, to.a))
}

/// Heller (über 1) oder dunkler (unter 1) bei gleicher Deckkraft.
pub(crate) fn shade(color: Color, factor: f32) -> Color {
    let scale = |value: f32| (value * factor).clamp(0.0, 1.0);
    Color::new(scale(color.r), scale(color.g), scale(color.b), color.a)
}

pub(crate) const fn with_alpha(color: Color, alpha: f32) -> Color {
    Color::new(color.r, color.g, color.b, alpha)
}
