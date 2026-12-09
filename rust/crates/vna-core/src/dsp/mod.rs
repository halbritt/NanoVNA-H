//! Digital signal processing (`dsp.c`): the reference table, the audio
//! half-buffer accumulation and the sample/reference ratio.
//!
//! There is no global state. The audio interrupt owns an accumulator and calls
//! [`Accumulate::process`] on each DMA half buffer: no locks, no allocation, a
//! fixed 48 iterations. The two boards accumulate differently, as the C
//! preprocessor selects them:
//!
//! * [`F072Accumulator`]: each product is divided by 16 and summed in `i32`;
//!   each block sum is then added to an `f32` accumulator. Those four
//!   int-to-float conversions and float additions run in the interrupt in C
//!   too, and are required for bit-identical results.
//! * [`F303Accumulator`]: full products summed in `i64` (the C build's
//!   `smlalxx` path), integer only.

mod accumulator;
mod table;

pub use accumulator::{Accumulate, F072Accumulator, F303Accumulator, Sums};
pub use table::SinCosTable;
/// One DMA half buffer: 48 `[reference, measurement]` frames (250 us).
pub use vna_hal::AudioBlock;

/// `AUDIO_ADC_FREQ`: both boards sample at 192 kHz.
pub const AUDIO_ADC_FREQ: u32 = 192_000;
/// `AUDIO_SAMPLES_COUNT`: frames in one DMA half buffer.
pub const FRAMES: usize = vna_hal::AUDIO_FRAMES;
