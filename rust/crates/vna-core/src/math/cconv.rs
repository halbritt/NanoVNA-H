//! C `(int32_t)x` and `(uint32_t)x` as the F072 build executes them.
//!
//! F072 calls libgcc `__aeabi_f2iz` and `__aeabi_f2uiz`. Rust's `as` agrees for
//! every value in range, but not for NaN (libgcc saturates by sign, `as` gives
//! 0) or for negative inputs to the unsigned conversion (libgcc wraps the
//! truncated value, `as` gives 0). F303 C uses `vcvt`, which behaves like `as`;
//! the two builds only disagree on inputs that are NaN or out of range.

/// `__aeabi_f2iz`: truncate toward zero, saturating; NaN saturates by its sign.
#[inline]
pub fn f32_to_i32(x: f32) -> i32 {
    let bits = x.to_bits();
    let sign = bits as i32 >> 31;
    // Right shift that turns the left-aligned mantissa into the magnitude.
    let shift = 158 - ((bits >> 23) & 0xff) as i32;
    if shift > 31 {
        0 // |x| < 1
    } else if shift <= 0 {
        i32::MAX ^ sign // |x| >= 2^31, infinity or NaN
    } else {
        let magnitude = ((bits << 8 | 0x8000_0000) >> shift) as i32;
        (magnitude ^ sign) - sign
    }
}

/// `__aeabi_f2uiz`: values from 2^31 up convert as unsigned and saturate;
/// everything else, negative values and NaN included, goes through
/// [`f32_to_i32`].
#[inline]
pub fn f32_to_u32(x: f32) -> u32 {
    let bits = x.to_bits();
    // Bit patterns of the non-NaN values >= 2^31, +infinity included.
    if (0x4f00_0000..=0x7f80_0000).contains(&bits) {
        if bits < 0x4f80_0000 {
            bits << 8 | 0x8000_0000
        } else {
            u32::MAX
        }
    } else {
        f32_to_i32(x) as u32
    }
}
