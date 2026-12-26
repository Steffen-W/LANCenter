//! Zufall ohne Abhängigkeiten.

/// Kleiner Zufallsgenerator (`SplitMix64`). Derselbe Startwert ergibt überall dieselbe
/// Folge.
#[derive(Debug)]
pub struct Rng(u64);

impl Rng {
    pub fn new(seed: u64) -> Self {
        Self(seed)
    }

    pub fn draw(&mut self) -> u32 {
        self.0 = self.0.wrapping_add(0x9E37_79B9_7F4A_7C15);
        let mut mixed = self.0;
        mixed = (mixed ^ (mixed >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        mixed = (mixed ^ (mixed >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
        ((mixed ^ (mixed >> 31)) >> 32) as u32
    }

    pub fn chance(&mut self, percent: u32) -> bool {
        self.draw() % 100 < percent
    }

    /// `None` nur bei leerer Auswahl.
    pub fn pick<T: Copy>(&mut self, choices: &[T]) -> Option<T> {
        let index = self.draw() as usize % choices.len().max(1);
        choices.get(index).copied()
    }
}
