//! Table sine/cosine and polynomial arctangent.

use super::cconv::{f32_to_i32, f32_to_u32};
use super::sin_table::SIN_TABLE;

/// `vna_sincosf`: `(sin, cos)` of `angle` **turns** (1.0 = 360 degrees), by
/// linear interpolation in the 512-point table. Maximum error about 1.2e-6.
pub fn sincosf(angle: f32) -> (f32, f32) {
    let mut temp = angle - f32_to_i32(angle) as f32; // -1 < temp < 1
    if temp < 0.0 {
        temp += 1.0;
    }
    temp *= 512.0;
    let table_index = f32_to_u32(temp);
    let frac = temp - table_index as f32;
    let sidx = (table_index & 127) as usize;
    let cidx = 128 - sidx;
    let s = SIN_TABLE[sidx] + frac * (SIN_TABLE[sidx + 1] - SIN_TABLE[sidx]);
    let c = SIN_TABLE[cidx] + frac * (SIN_TABLE[cidx - 1] - SIN_TABLE[cidx]);
    // C's `1 << quadrant`: ARM register shifts use the low byte of the amount,
    // and a bit past the fourth (an index rounded up to 512, or an
    // out-of-range angle) matches none of the tests.
    let sector = 1u32.checked_shl((table_index >> 7) & 0xff).unwrap_or(0);
    let (mut s, mut c) = if sector & 0b1010 != 0 { (c, s) } else { (s, c) };
    if sector & 0b0110 != 0 {
        c = -c;
    }
    if sector & 0b1100 != 0 {
        s = -s;
    }
    (s, c)
}

const PI: f32 = core::f32::consts::PI;

/// Shared reduction of `vna_atan2f` and `vna_atan2f_deg`: the ratio of the
/// smaller magnitude to the larger, or `None` for the all-zero-bits input.
fn octant_ratio(y: f32, x: f32) -> Option<(f32, f32, f32)> {
    if x.to_bits() | y.to_bits() == 0 {
        return None;
    }
    let (ax, ay) = (x.abs(), y.abs());
    // Choose the operands first: written as two quotients, LLVM computes both
    // soft-float divisions and then selects.
    let (small, large) = if ay < ax { (ay, ax) } else { (ax, ay) };
    Some((ax, ay, small / large))
}

/// Maps the first-octant angle back to the full circle.
fn unfold(mut r: f32, y: f32, x: f32, ax: f32, ay: f32, quarter: f32, half: f32) -> f32 {
    if ay > ax {
        r = quarter - r;
    }
    if x.is_sign_negative() {
        r = half - r;
    }
    if y.is_sign_negative() {
        r = -r;
    }
    r
}

/// `vna_atan2f`: radians, error about 0.005 degrees. No firmware code calls it.
#[allow(clippy::excessive_precision)]
pub fn atan2f(y: f32, x: f32) -> f32 {
    let Some((ax, ay, mut r)) = octant_ratio(y, x) else {
        return 0.0;
    };
    let s = r * r;
    r *= 0.999133448222780
        + s * (-0.320533292381664 + s * (0.144982490144465 + s * -0.038254464970299));
    unfold(r, y, x, ax, ay, PI / 2.0, PI)
}

/// `vna_atan2f_deg`: degrees in (-180, 180], error about 0.0007 degrees.
#[allow(clippy::excessive_precision)]
pub fn atan2f_deg(y: f32, x: f32) -> f32 {
    let Some((ax, ay, mut r)) = octant_ratio(y, x) else {
        return 0.0;
    };
    let s = r * r;
    r *= 57.288120755
        + s * (-18.925070157 + s * (10.322367203 + s * (-4.879099474 + s * 1.194337053)));
    unfold(r, y, x, ax, ay, 90.0, 180.0)
}

// The coefficients, checked against the literal pools of the C object files.
#[allow(clippy::excessive_precision)]
const _: () = {
    assert!(0.999133448222780f32.to_bits() == 0x3f7f_c736);
    assert!(0.320533292381664f32.to_bits() == 0x3ea4_1cf1);
    assert!(0.144982490144465f32.to_bits() == 0x3e14_764a);
    assert!(0.038254464970299f32.to_bits() == 0x3d1c_b0b7);
    assert!((PI / 2.0).to_bits() == 0x3fc9_0fdb);
    assert!(PI.to_bits() == 0x4049_0fdb);
    assert!(57.288120755f32.to_bits() == 0x4265_2709);
    assert!(18.925070157f32.to_bits() == 0x4197_668b);
    assert!(10.322367203f32.to_bits() == 0x4125_286b);
    assert!(4.879099474f32.to_bits() == 0x409c_2195);
    assert!(1.194337053f32.to_bits() == 0x3f98_e009);
};
