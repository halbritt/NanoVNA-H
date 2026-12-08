//! Numerical routines: the `vna_math.c` functions the firmware uses and the
//! time-domain window of `main.c`.
//!
//! Each function repeats the operation order of the **compiled** F072 C build
//! (GCC 8.2.1, `-ffast-math -fsingle-precision-constant`). In [`cbrtf`] and the
//! FFT butterflies that is not the order the C source text shows. Nothing is
//! fused. Results are bit-identical to F072 C, with one exception: [`fft`] is a
//! correct transform and F072 C's is not, so [`fft_f072`] is the one that
//! matches it. F303 C fuses multiply-add, so F303 results differ from it in the
//! last places.
//!
//! "Baseline H.elf" addresses in comments belong to the F072 image of
//! `docs/rust-port/BASELINE.md` (`H.bin` SHA-256 87858bc2...).
//!
//! The C header's `vna_fabsf`, `vna_isnanf` and `vna_isinff` are exactly
//! `f32::abs`, `f32::is_nan` and `f32::is_infinite`.

mod cconv;
mod elementary;
mod fft;
mod sin_table;
mod sqrt;
mod trig;
mod window;

pub use cconv::{f32_to_i32, f32_to_u32};
pub use elementary::{cbrtf, expf, log10f_x_10, logf, modff};
pub use fft::{Direction, fft, fft_f072};
pub use sqrt::{sqrtf_f072, sqrtf_f303};
pub use trig::{atan2f, atan2f_deg, sincosf};
pub use window::{
    KAISER_BETA_MAXIMUM, KAISER_BETA_MINIMUM, KAISER_BETA_NORMAL, Response, Window, bessel_i0_ext,
    kaiser_window_ext,
};
