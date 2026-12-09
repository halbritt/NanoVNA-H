//! The `plot.c` value functions that `measure.c` calls (plot.c:439–551).
//!
//! Temporary copies: they belong to the plot module, which has not landed.

use crate::math;

/// `PORT_Z`: port renormalisation is compiled out.
pub(super) const PORT_Z: f32 = 50.0;

/// `logmag`: 10 log10 |S|².
pub(super) fn logmag([re, im]: [f32; 2]) -> f32 {
    math::log10f_x_10(re * re + im * im)
}

/// `swr`.
pub(super) fn swr([re, im]: [f32; 2], sqrtf: fn(f32) -> f32) -> f32 {
    let x = sqrtf(re * re + im * im);
    if x > 0.99 {
        return f32::INFINITY;
    }
    (1.0 + x) / (1.0 - x)
}

/// `resistance`: R of the S11 impedance.
pub(super) fn resistance([re, im]: [f32; 2]) -> f32 {
    let (re, im) = (1.0 - re, -im);
    let l = re * re + im * im;
    if l == 0.0 {
        return f32::INFINITY;
    }
    (2.0 * PORT_Z * re / l - PORT_Z).abs()
}

/// `reactance`: X of the S11 impedance.
pub(super) fn reactance([re, im]: [f32; 2]) -> f32 {
    let (re, im) = (1.0 - re, -im);
    let l = re * re + im * im;
    if l == 0.0 {
        return 0.0;
    }
    -2.0 * PORT_Z * im / l
}
