//! Cube root, logarithms, exponent and `modff`.

use super::cconv::f32_to_i32;

/// `vna_cbrtf`: bit-level initial guess and two Newton steps.
pub fn cbrtf(x: f32) -> f32 {
    const B1: u32 = 709_958_130; // (127 - 127/3 - 0.03306235651) * 2^23
    const B2: u32 = 642_849_266; // (127 - 127/3 - 24/3 - 0.03306235651) * 2^23
    let mut u = x.to_bits();
    let mut hx = u & 0x7fff_ffff;
    if hx < 0x0080_0000 {
        // zero or subnormal
        if hx == 0 {
            return x;
        }
        u = (x * 16_777_216.0).to_bits();
        hx = (u & 0x7fff_ffff) / 3 + B2;
    } else {
        hx = hx / 3 + B1;
    }
    let mut t = f32::from_bits((u & 0x8000_0000) | hx);
    // Compiled order, not source order: the source writes `x+r+r`, the F072 build
    // computes `(r+r)+x`, and following it makes the results bit-identical.
    // Baseline H.elf `vna_cbrtf`, 0x08012a94..0x08012b64: the denominator
    // additions are at 0x08012b04, 0x08012b0a and 0x08012b38, 0x08012b3e.
    let r = t * t * t;
    t *= ((x + x) + r) / ((r + r) + x);
    let r = t * t * t;
    t *= ((x + x) + r) / ((r + r) + x);
    t
}

// Folded constants, as they appear in the C literal pools.
const LN2_OVER_2_23: f32 = f32::from_bits(0x33b1_7218); // ln(2) / 2^23
const LOG_C0: f32 = f32::from_bits(0x42ac_36a8); // 124.225784301758 * ln(2)
const LOG_C1: f32 = f32::from_bits(0x3f84_e4c4); // 1.497851252556 * ln(2)
const LOG_C2: f32 = f32::from_bits(0x3eb4_4356); // 0.352076232433
const LOG_C3: f32 = f32::from_bits(0x3f99_1a72); // 1.725635766983 * ln(2)

const LOG10_SCALE: f32 = f32::from_bits(0x34c0_a8c6); // 3.588558655063e-07
const LOG10_C0: f32 = f32::from_bits(0x43ba_fa41); // 373.955116469345
const LOG10_C1: f32 = f32::from_bits(0x4090_4e9a); // 4.509594876113
const LOG10_C2: f32 = f32::from_bits(0x3eb4_5af4); // 0.352256419296
const LOG10_C3: f32 = f32::from_bits(0x40a6_4f0f); // 5.197150890108

const EXP_SCALE: f32 = f32::from_bits(0x4b38_aa3b); // 2^23 / ln(2)

/// The mantissa of `x` rescaled into `[0.5, 1)`.
fn half_mantissa(bits: u32) -> f32 {
    f32::from_bits((bits & 0x007f_ffff) | 0x3f00_0000)
}

/// `vna_logf`: natural logarithm, error up to about 6.1e-5. `x <= 0` (by its
/// bit pattern) gives negative infinity.
pub fn logf(x: f32) -> f32 {
    let i = x.to_bits() as i32;
    if i <= 0 {
        return f32::NEG_INFINITY;
    }
    let mx = half_mantissa(i as u32);
    i as f32 * LN2_OVER_2_23 - LOG_C0 - LOG_C1 * mx - LOG_C3 / (LOG_C2 + mx)
}

/// `vna_log10f_x_10`: `10 * log10(x)`, error up to about 2.4e-4.
pub fn log10f_x_10(x: f32) -> f32 {
    let i = x.to_bits() as i32;
    if i <= 0 {
        return f32::NEG_INFINITY;
    }
    let mx = half_mantissa(i as u32);
    i as f32 * LOG10_SCALE - LOG10_C0 - LOG10_C1 * mx - LOG10_C3 / (LOG10_C2 + mx)
}

/// `vna_expf`: exponential, relative error about 1e-5.
pub fn expf(x: f32) -> f32 {
    let v = f32_to_i32(x * EXP_SCALE).wrapping_add(0x3f80_0000);
    let m = (v >> 7) & 0xffff; // top bits of the mantissa
    // Quartic spline in fixed point, wrapping like the ARM `muls`/`adds`.
    let mut p = 903i32.wrapping_mul(m) >> 14;
    p = p.wrapping_add(13521).wrapping_mul(m) >> 18;
    p = p.wrapping_add(15838).wrapping_mul(m) >> 14;
    p = p.wrapping_sub(80482).wrapping_mul(m) >> 11;
    f32::from_bits(v.wrapping_add(p) as u32)
}

/// `vna_modff`: `(fraction, integer part)`, both as `f32`. No firmware code
/// calls it; the linker drops it from both C images.
pub fn modff(x: f32) -> (f32, f32) {
    let bits = x.to_bits();
    let exponent = ((bits >> 23) & 0xff) as i32 - 0x7f;
    if exponent < 0 {
        return (x, 0.0);
    }
    if exponent >= 23 {
        return (0.0, x);
    }
    let integer = f32::from_bits(bits & !(0x007f_ffff >> exponent));
    (x - integer, integer)
}
