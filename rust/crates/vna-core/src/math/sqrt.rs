//! The two square roots the C builds use.

/// F072 `vna_sqrtf`: the fdlibm bit-by-bit square root without its special
/// cases. Correctly rounded for positive normal inputs and +0. For negative,
/// subnormal, infinite and NaN inputs it returns a meaningless finite value,
/// exactly as the C firmware does.
pub fn sqrtf_f072(x: f32) -> f32 {
    let ix = x.to_bits() as i32;
    if ix == 0 {
        return 0.0;
    }
    root((ix & 0x007f_ffff) | 0x0080_0000, (ix >> 23) - 127)
}

/// F303 `vna_sqrtf` is the `vsqrt.f32` instruction: IEEE-754 square root.
/// Portable software here, because `core` has no stable `f32::sqrt` and this
/// crate forbids `unsafe`.
pub fn sqrtf_f303(x: f32) -> f32 {
    let bits = x.to_bits();
    let magnitude = bits & 0x7fff_ffff;
    if magnitude == 0 || bits == 0x7f80_0000 {
        return x;
    }
    if magnitude > 0x7f80_0000 {
        return f32::from_bits(bits | 0x0040_0000); // quiet NaN, payload kept
    }
    if bits >> 31 != 0 {
        return f32::from_bits(0x7fc0_0000); // default NaN
    }
    let mut mantissa = (magnitude & 0x007f_ffff) as i32;
    let mut exponent = (magnitude >> 23) as i32;
    if exponent == 0 {
        let shift = mantissa.leading_zeros() as i32 - 8;
        mantissa <<= shift;
        exponent = 1 - shift;
    }
    root(mantissa | 0x0080_0000, exponent - 127)
}

/// Square root of `mantissa * 2^(exponent - 23)`, `mantissa` in `[2^23, 2^24)`,
/// rounded to nearest.
fn root(mantissa: i32, exponent: i32) -> f32 {
    // Double the mantissa for an odd exponent so the exponent halves exactly.
    let mut ix = mantissa << ((exponent & 1) + 1);
    let (mut q, mut r) = (0i32, 0x0100_0000i32);
    while r != 0 {
        // fdlibm also carries `s`, which is always `2 * q`.
        let t = (q << 1) + r;
        if t <= ix {
            ix -= t;
            q += r;
        }
        ix += ix;
        r >>= 1;
    }
    if ix != 0 {
        q += q & 1; // round to even; the tie case cannot occur for a square root
    }
    let result = (q >> 1) + 0x3f00_0000;
    f32::from_bits(result.wrapping_add((exponent >> 1) << 23) as u32)
}
