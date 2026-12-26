//! Zufall fürs Aussehen.

/// Folge gleichmäßig verteilter Zahlen (Xorshift).
pub(crate) struct Noise(u32);

impl Default for Noise {
    fn default() -> Self {
        Self(0x9E37_79B9)
    }
}

impl Noise {
    /// Nächste Zahl von 0 bis 1.
    pub(crate) fn unit(&mut self) -> f32 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 17;
        self.0 ^= self.0 << 5;
        fraction(self.0)
    }
}

/// Zahl von 0 bis 1, die für denselben Schlüssel immer dieselbe ist; `salt` wählt eine
/// von mehreren unabhängigen aus.
pub(crate) fn grain(key: usize, salt: u32) -> f32 {
    let mut hash = (key as u32).wrapping_add(1).wrapping_mul(0x9E37_79B9)
        ^ salt.wrapping_add(1).wrapping_mul(0x85EB_CA6B);
    hash ^= hash >> 15;
    hash = hash.wrapping_mul(0x2C1B_3C6D);
    hash ^= hash >> 12;
    fraction(hash)
}

fn fraction(bits: u32) -> f32 {
    (bits >> 8) as f32 / (1 << 24) as f32
}
