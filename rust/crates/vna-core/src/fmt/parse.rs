//! NanoVNA shell number parsing. Stops at the first unrecognized byte,
//! with the same radix prefixes and engineering suffixes as the C shell.

fn skip(input: &[u8], prefix: u8) -> &[u8] {
    match input.split_first() {
        Some((&byte, rest)) if byte == prefix => rest,
        _ => input,
    }
}

fn sign(input: &[u8]) -> (bool, &[u8]) {
    match input {
        [b'-', rest @ ..] => (true, rest),
        [b'+', rest @ ..] => (false, rest),
        _ => (false, input),
    }
}

pub fn signed(input: &[u8]) -> i32 {
    let negative = input.first() == Some(&b'-');
    let input = skip(skip(input, b'-'), b'+');
    let mut value = 0i32;
    for &digit in input {
        if !digit.is_ascii_digit() {
            break;
        }
        value = value.wrapping_mul(10).wrapping_add(i32::from(digit - b'0'));
    }
    if negative {
        value.wrapping_neg()
    } else {
        value
    }
}

pub fn unsigned(input: &[u8]) -> u32 {
    let input = skip(input, b'+');
    let (radix, input) = match input {
        [b'0', b'x', tail @ ..] => (16, tail),
        [b'0', b'o', tail @ ..] => (8, tail),
        [b'0', b'b', tail @ ..] => (2, tail),
        _ => (10, input),
    };
    let mut result = 0u32;
    for &b in input {
        let mut digit = u32::from(b).wrapping_sub(u32::from(b'0'));
        if digit >= u32::from(b'A' - b'0') {
            digit = (digit & !0x20).wrapping_sub(u32::from(b'A' - b'0') - 10);
        }
        if digit >= radix {
            break;
        }
        result = result.wrapping_mul(radix).wrapping_add(digit);
    }
    result
}

/// Convert a C shell decimal in the F072 operation order on both boards.
///
/// F303 C contracts `x + place * digit` into one FMA. For finite normal
/// intermediates, the absolute difference at each digit is bounded by the
/// prior difference plus half an ULP of the separately rounded product and
/// half an ULP of each sum. The place calculation is the same on both paths.
/// For `-0.999999`, the second separate addition ties at the lower even
/// result. The exact product moves the fused addition 3/64 of an ULP above
/// that midpoint. Each subsequent addition keeps that one-ULP distance in
/// the same binade, yielding F072/Rust `0xbf7fffef` and F303 C `0xbf7ffff0`.
pub fn float(input: &[u8]) -> f32 {
    let (negative, mut rest) = sign(input);
    let mut result = signed(rest) as f32;
    while let Some((&(b'0'..=b'9'), suffix)) = rest.split_first() {
        rest = suffix;
    }
    if let Some((b'.' | b',', suffix)) = rest.split_first() {
        rest = suffix;
        let mut place = 1.0f32;
        while let Some((&digit @ b'0'..=b'9', suffix)) = rest.split_first() {
            place *= 0.1;
            result += place * f32::from(digit - b'0');
            rest = suffix;
        }
    }
    let exponent = match rest.split_first() {
        Some((b'e' | b'E', suffix)) => {
            let (negative, suffix) = sign(suffix);
            let mut magnitude = 0;
            for &digit in suffix {
                if !digit.is_ascii_digit() || magnitude >= 38 {
                    break;
                }
                magnitude = magnitude * 10 + i32::from(digit - b'0');
            }
            if negative { -magnitude } else { magnitude }
        }
        Some((b'G', _)) => 9,
        Some((b'M', _)) => 6,
        Some((b'k', _)) => 3,
        Some((b'm', _)) => -3,
        Some((b'u', _)) => -6,
        Some((b'n', _)) => -9,
        Some((b'p', _)) => -12,
        _ => 0,
    }
    .clamp(-38, 38);
    let scale = if exponent < 0 { 0.1 } else { 10.0 };
    for _ in 0..exponent.unsigned_abs() {
        result *= scale;
    }
    if negative { -result } else { result }
}
