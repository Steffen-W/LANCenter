//! Testdaten, auch für die Tests von `net`.

/// Lässt sich nicht packen, ist aber immer gleich.
pub(crate) fn noise(length: usize) -> Vec<u8> {
    let mut state = 1u32;
    std::iter::repeat_with(|| {
        state = state.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
        (state >> 24) as u8
    })
    .take(length)
    .collect()
}
