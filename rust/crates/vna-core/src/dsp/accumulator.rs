//! `dsp_process`, `reset_dsp_accumerator`, `calculate_gamma` and
//! `fetch_amplitude{,_ref}`.

use super::{AudioBlock, FRAMES, SinCosTable};

/// The four accumulators: the measured sample and the reference, each mixed
/// with the sine and cosine reference.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Sums<T> {
    pub samp_s: T,
    pub samp_c: T,
    pub ref_s: T,
    pub ref_c: T,
}

/// What the sweep needs from a board's accumulation path.
pub trait Accumulate {
    /// `reset_dsp_accumerator`.
    fn reset(&mut self);
    /// `dsp_process` for one half buffer of `[reference, measurement]` frames.
    fn process(&mut self, table: &SinCosTable, block: &AudioBlock);
    /// `calculate_gamma`: sample / reference, `[re, im]`. `[0, 0]` when the
    /// reference power is zero, NaN or infinite.
    fn gamma(&self) -> [f32; 2];
    /// `fetch_amplitude`: the sample accumulators times 1e-9.
    fn amplitude(&self) -> [f32; 2];
    /// `fetch_amplitude_ref`: the reference accumulators times 1e-9.
    fn amplitude_ref(&self) -> [f32; 2];
}

/// `fetch_amplitude` scale; the C literal is single precision.
const AMPLITUDE_SCALE: f32 = 1e-9;

/// `calculate_gamma` on accumulators already converted to `f32`.
fn gamma(sums: Sums<f32>) -> [f32; 2] {
    let Sums {
        samp_s: ss,
        samp_c: sc,
        ref_s: rs,
        ref_c: rc,
    } = sums;
    let rr = rs * rs + rc * rc;
    if rr <= 0.0 || !rr.is_finite() {
        return [0.0, 0.0];
    }
    let irr = 1.0 / rr;
    [(sc * rc + ss * rs) * irr, (ss * rc - sc * rs) * irr]
}

/// Position of each channel in a frame.
const REFERENCE: usize = 0;
const MEASUREMENT: usize = 1;

/// One channel against both reference phases for the F072: the sums of
/// `x * sin / 16` and `x * cos / 16`.
///
/// C runs one loop with all four sums. On Thumb-1 that shape makes LLVM keep the
/// sums on the stack (14% more instructions than C, see the E2 script), so each
/// channel gets its own pass. Wrapping integer addition does not depend on the
/// order, so the sums are the same.
#[inline(never)]
fn correlate_f072(table: &SinCosTable, block: &AudioBlock, channel: usize) -> (i32, i32) {
    let entries = table.entries();
    let (mut sin_sum, mut cos_sum) = (0i32, 0i32);
    for i in 0..FRAMES {
        let x = i32::from(block[i][channel & 1]);
        let [sin, cos] = entries[i];
        // Each product of two `i16` fits; `/ 16` truncates toward zero.
        sin_sum = sin_sum.wrapping_add(x * i32::from(sin) / 16);
        cos_sum = cos_sum.wrapping_add(x * i32::from(cos) / 16);
    }
    (sin_sum, cos_sum)
}

/// The STM32F072 path (`__USE_DSP__` undefined).
#[derive(Clone, Copy, Debug, Default)]
pub struct F072Accumulator {
    sums: Sums<f32>,
}

impl F072Accumulator {
    pub const fn new() -> Self {
        Self::from_sums(Sums {
            samp_s: 0.0,
            samp_c: 0.0,
            ref_s: 0.0,
            ref_c: 0.0,
        })
    }

    pub const fn from_sums(sums: Sums<f32>) -> Self {
        Self { sums }
    }

    pub const fn sums(&self) -> Sums<f32> {
        self.sums
    }
}

impl Accumulate for F072Accumulator {
    fn reset(&mut self) {
        *self = Self::new();
    }

    fn process(&mut self, table: &SinCosTable, block: &AudioBlock) {
        let (samp_s, samp_c) = correlate_f072(table, block, MEASUREMENT);
        let (ref_s, ref_c) = correlate_f072(table, block, REFERENCE);
        self.sums.samp_s += samp_s as f32;
        self.sums.samp_c += samp_c as f32;
        self.sums.ref_s += ref_s as f32;
        self.sums.ref_c += ref_c as f32;
    }

    fn gamma(&self) -> [f32; 2] {
        gamma(self.sums)
    }

    fn amplitude(&self) -> [f32; 2] {
        [
            self.sums.samp_s * AMPLITUDE_SCALE,
            self.sums.samp_c * AMPLITUDE_SCALE,
        ]
    }

    fn amplitude_ref(&self) -> [f32; 2] {
        [
            self.sums.ref_s * AMPLITUDE_SCALE,
            self.sums.ref_c * AMPLITUDE_SCALE,
        ]
    }
}

/// The STM32F303 path (`__USE_DSP__`).
#[derive(Clone, Copy, Debug, Default)]
pub struct F303Accumulator {
    sums: Sums<i64>,
}

impl F303Accumulator {
    pub const fn new() -> Self {
        Self::from_sums(Sums {
            samp_s: 0,
            samp_c: 0,
            ref_s: 0,
            ref_c: 0,
        })
    }

    pub const fn from_sums(sums: Sums<i64>) -> Self {
        Self { sums }
    }

    pub const fn sums(&self) -> Sums<i64> {
        self.sums
    }

    fn to_f32(self) -> Sums<f32> {
        Sums {
            samp_s: self.sums.samp_s as f32,
            samp_c: self.sums.samp_c as f32,
            ref_s: self.sums.ref_s as f32,
            ref_c: self.sums.ref_c as f32,
        }
    }
}

impl Accumulate for F303Accumulator {
    fn reset(&mut self) {
        *self = Self::new();
    }

    fn process(&mut self, table: &SinCosTable, block: &AudioBlock) {
        let entries = table.entries();
        let mut sums = self.sums;
        for i in 0..FRAMES {
            let [reference, sample] = block[i];
            let [sin, cos] = entries[i];
            let (reference, sample) = (i32::from(reference), i32::from(sample));
            let (sin, cos) = (i32::from(sin), i32::from(cos));
            sums.samp_s = sums.samp_s.wrapping_add(i64::from(sample * sin));
            sums.samp_c = sums.samp_c.wrapping_add(i64::from(sample * cos));
            sums.ref_s = sums.ref_s.wrapping_add(i64::from(reference * sin));
            sums.ref_c = sums.ref_c.wrapping_add(i64::from(reference * cos));
        }
        self.sums = sums;
    }

    fn gamma(&self) -> [f32; 2] {
        gamma(self.to_f32())
    }

    fn amplitude(&self) -> [f32; 2] {
        let sums = self.to_f32();
        [sums.samp_s * AMPLITUDE_SCALE, sums.samp_c * AMPLITUDE_SCALE]
    }

    fn amplitude_ref(&self) -> [f32; 2] {
        let sums = self.to_f32();
        [sums.ref_s * AMPLITUDE_SCALE, sums.ref_c * AMPLITUDE_SCALE]
    }
}
