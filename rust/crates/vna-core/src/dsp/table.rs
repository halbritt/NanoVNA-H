//! The sine/cosine reference of the digital down-conversion.

use super::{AUDIO_ADC_FREQ, FRAMES};
use crate::math::{f32_to_i32, sincosf};

/// `sincos_tbl`: one `[sin, cos]` pair per frame, scaled by 32700.
#[derive(Clone, Debug, PartialEq, Eq)]
#[repr(transparent)]
pub struct SinCosTable {
    entries: [[i16; 2]; FRAMES],
}

// Compiled order, not source order: `offset / AUDIO_ADC_FREQ` is compiled to a
// multiplication by this rounded reciprocal (`-freciprocal-math`), which is not
// the same as dividing: dividing changes the table for some offsets.
// Baseline H.elf `generate_DSP_Table`, 0x0800943c..0x080094a4: literal
// 0x36aec33e at 0x08009498, multiplied at 0x08009446.
const RECIPROCAL_ADC_FREQ: f32 = 1.0 / AUDIO_ADC_FREQ as f32;
const _: () = assert!(RECIPROCAL_ADC_FREQ.to_bits() == 0x36ae_c33e);

impl SinCosTable {
    /// The table before the first `generate`, as C's zeroed BSS.
    pub const ZERO: Self = Self {
        entries: [[0; 2]; FRAMES],
    };

    /// A table with the given `[sin, cos]` pairs, for example from a fixture.
    pub const fn from_entries(entries: [[i16; 2]; FRAMES]) -> Self {
        Self { entries }
    }

    /// `generate_DSP_Table(offset_hz)`: rebuild for an intermediate frequency.
    ///
    /// F303 C fuses a multiply-add inside the sine interpolation. Its table is
    /// identical to this one for every IF setting of the menu (multiples of
    /// 4 kHz up to 96 kHz), but differs by 1 in one entry for some other
    /// offsets that only the `offset` console command can select.
    pub fn generate(&mut self, offset_hz: i32) {
        let step = offset_hz as f32 * RECIPROCAL_ADC_FREQ;
        let mut w = step * 0.5;
        for entry in &mut self.entries {
            let (s, c) = sincosf(w);
            *entry = [
                f32_to_i32(s * 32700.0) as i16,
                f32_to_i32(c * 32700.0) as i16,
            ];
            w += step;
        }
    }

    /// The `[sin, cos]` pairs in frame order.
    pub fn entries(&self) -> &[[i16; 2]; FRAMES] {
        &self.entries
    }
}
