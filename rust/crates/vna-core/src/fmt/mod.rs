//! NanoVNA firmware text formatting, including the LCD glyph bytes.
//!
//! Ported from `chprintf.c` (ChibiOS, Copyright (C) 2006–2016 Giovanni Di Sirio,
//! Apache-2.0, with contributions by Fabio Utzig and Brent Roman).

/// A synchronous byte destination. A write accepts the entire slice or fails.
pub trait Sink {
    fn write(&mut self, bytes: &[u8]) -> Result<(), Error>;
}

#[derive(Clone, Copy)]
pub enum Arg<'a> {
    Signed(i32),
    Unsigned(u32),
    Float(f32),
    Char(u8),
    Str(&'a [u8]),
    NullStr,
}

#[derive(Clone, Copy)]
#[cfg_attr(not(target_os = "none"), derive(Debug))]
pub enum Decimal {
    Dot,
    Comma,
}

#[derive(Clone, Copy, Eq, PartialEq)]
#[cfg_attr(not(target_os = "none"), derive(Debug))]
pub enum Error {
    MissingArgument,
    ArgumentType,
    InvalidFormat,
    NumberOutOfRange,
    Sink,
}

const LEFT: u8 = 1;
const PLUS: u8 = 2;
const ZERO: u8 = 4;
const COMPLEX: u8 = 8;
const SPACE: u8 = 16;

const POW10: [u32; 10] = [
    1,
    10,
    100,
    1_000,
    10_000,
    100_000,
    1_000_000,
    10_000_000,
    100_000_000,
    1_000_000_000,
];
const LARGE_PREFIX: &[u8; 9] = b" kMGTPEZY";
const SMALL_PREFIX: &[u8; 8] = b"m\x1dnpfazy";

struct Format<'a, 'b> {
    input: &'a [u8],
    args: &'a [Arg<'b>],
}

impl<'a, 'b> Format<'a, 'b> {
    #[inline(always)]
    fn byte(&mut self) -> Option<u8> {
        let (&byte, rest) = self.input.split_first()?;
        self.input = rest;
        Some(byte)
    }

    #[inline(never)]
    fn arg(&mut self) -> Option<&Arg<'b>> {
        let (value, rest) = self.args.split_first()?;
        self.args = rest;
        Some(value)
    }

    #[inline(always)]
    fn parameter(&mut self, mut byte: u8) -> Result<(i32, u8), Error> {
        let mut value = 0u32;
        loop {
            if byte == b'*' {
                return Err(Error::InvalidFormat);
            }
            let digit = u32::from(byte.wrapping_sub(b'0'));
            if digit > 9 {
                return Ok((value as i32, byte));
            }
            if value > i32::MAX as u32 / 10 {
                return Err(Error::InvalidFormat);
            }
            value = value * 10 + digit;
            if value > i32::MAX as u32 {
                return Err(Error::InvalidFormat);
            }
            byte = self.byte().ok_or(Error::InvalidFormat)?;
        }
    }
}

struct Field {
    bytes: [u8; 23],
    len: usize,
}

impl Field {
    fn new() -> Self {
        Self {
            bytes: [0; 23],
            len: 0,
        }
    }

    #[inline(never)]
    fn push(&mut self, byte: u8) {
        if let Some(slot) = self.bytes.get_mut(self.len) {
            *slot = byte;
            self.len += 1;
        } else {
            self.len = self.bytes.len() + 1;
        }
    }

    fn output(&self) -> Result<&[u8], Error> {
        self.bytes.get(..self.len).ok_or(Error::NumberOutOfRange)
    }

    fn trim_fraction(&mut self, sep: u8) {
        let Some(bytes) = self.bytes.get(..self.len) else {
            return;
        };
        for &last in bytes.iter().rev() {
            if last != b'0' {
                self.len -= usize::from(last == sep);
                break;
            }
            self.len -= 1;
        }
    }

    fn sign(&mut self, negative: bool, flags: u8) {
        if negative {
            self.push(b'-');
        } else if flags & PLUS != 0 {
            self.push(b'+');
        } else if flags & SPACE != 0 {
            self.push(b' ');
        }
        if flags & COMPLEX != 0 {
            self.push(b'j');
        }
    }

    #[inline(never)]
    fn unsigned(&mut self, value: u32, radix: u32, precision: usize) {
        let end = self.len + digit_count(value, radix).max(precision);
        if let Some(digits) = self.bytes.get_mut(self.len..end) {
            write_digits(digits, value, radix);
            self.len = end;
        } else {
            self.len = self.bytes.len() + 1;
        }
    }

    #[inline(never)]
    fn frequency(&mut self, value: u32, precision: usize) {
        // Generate at most ten digits in an empty field, then move them
        // backward to make room for at most three separators.
        self.unsigned(value, 10, 0);
        let digits = self.len;
        let groups = match digits {
            0..=3 => 0,
            4..=6 => 1,
            7..=9 => 2,
            _ => 3,
        };
        if groups != 0 {
            let point = digits - groups * 3;
            let grouped = precision == 0;
            let mut read = if grouped {
                digits
            } else {
                digits.min(point + precision)
            };
            self.len = read + if grouped { groups } else { 1 };
            let mut write = self.len;
            let bytes = &mut self.bytes;
            let mut left = 3;
            while read > point {
                read -= 1;
                write -= 1;
                match (bytes.get(read).copied(), bytes.get_mut(write)) {
                    (Some(digit), Some(out)) => *out = digit,
                    _ => break,
                }
                left -= 1;
                if grouped && left == 0 {
                    write -= 1;
                    if let Some(out) = bytes.get_mut(write) {
                        *out = b' ';
                    }
                    left = 3;
                }
            }
            if let Some(out) = bytes.get_mut(point) {
                *out = b'.';
            }
            if grouped {
                self.push(b' ');
            }
        }
        self.push(*LARGE_PREFIX.get(groups).unwrap_or(&b' '));
    }

    fn fixed(&mut self, value: f32, precision: usize, sep: u8) -> Result<(), Error> {
        // The C conversion to uint32_t requires a representable integer part.
        if value.to_bits() >= 4_294_967_296.0f32.to_bits() {
            return Err(Error::NumberOutOfRange);
        }
        let precision = precision.min(9);
        let scale = *POW10.get(precision).ok_or(Error::InvalidFormat)?;
        // Match ftoa in the F072 baseline H.elf (0x08003390..0x08003414).
        // H4.elf fuses the multiply-add at 0x080027da, changing rare last digits.
        let mut whole = truncate(value);
        let mut fraction = truncate(((value - whole as f32) * scale as f32) + 0.5);
        if fraction >= scale {
            fraction -= scale;
            whole = whole.wrapping_add(1);
        }
        self.unsigned(whole, 10, 0);
        if precision != 0 {
            self.push(sep);
            self.unsigned(fraction, 10, precision);
        }
        Ok(())
    }

    #[inline(never)]
    fn engineering(&mut self, mut value: f32, precision: i32, sep: u8) -> Result<(), Error> {
        // F072 H.elf inlines ftoaS in chvprintf_sep at 0x08003780..0x08003850.
        let up = value.to_bits() < 1.0f32.to_bits();
        // For magnitudes of 1,000 or more, subtracting the lower bound
        // wraps out of the scaling range when the value falls below it.
        // Keep GCC's reciprocal multiplier for the F072 baseline.
        let (prefixes, factor, first, span) = if up {
            (&SMALL_PREFIX[..], 1000.0, 0, 1.0f32.to_bits())
        } else {
            let first = 1000.0f32.to_bits();
            (
                &LARGE_PREFIX[1..],
                0.001,
                first,
                f32::INFINITY.to_bits() - first,
            )
        };
        let mut prefix = 0;
        for &candidate in prefixes {
            if value.to_bits().wrapping_sub(first) >= span {
                break;
            }
            value *= factor;
            prefix = candidate;
        }
        if up && value.to_bits() <= 0.001f32.to_bits() {
            prefix = 0;
        }
        let precision = i32::from(precision as i16) - i32::from(prefix != 0);
        let places = if value.to_bits() >= 100.0f32.to_bits() {
            2
        } else {
            i32::from(value.to_bits() >= 10.0f32.to_bits())
        };
        let precision = (precision - places).max(0) as usize;
        self.fixed(value, precision, sep)?;
        if precision != 0 {
            self.trim_fraction(sep);
        }
        if prefix != 0 {
            self.push(prefix);
        }
        Ok(())
    }
}

// Both callers supply nonnegative finite values below 2^32.
fn truncate(value: f32) -> u32 {
    let bits = value.to_bits();
    let exponent = (bits >> 23) as i32 - 150;
    let significand = (bits & 0x7f_ffff) | 0x80_0000;
    if exponent < -23 {
        0
    } else if exponent < 0 {
        significand.wrapping_shr((-exponent) as u32)
    } else {
        significand.wrapping_shl(exponent as u32)
    }
}

#[inline(never)]
fn digit_count(value: u32, radix: u32) -> usize {
    let mut width = 1;
    let max = match radix {
        8 => 11,
        16 => 8,
        _ => 10,
    };
    let mut threshold = radix;
    while width < max && value >= threshold {
        width += 1;
        // The next power after the maximum width need not fit in a u32.
        threshold = threshold.wrapping_mul(radix);
    }
    width
}

#[inline(never)]
fn write_digits(dst: &mut [u8], mut value: u32, radix: u32) {
    for slot in dst.iter_mut().rev() {
        let quotient = value / radix;
        let digit = (value - quotient * radix) as u8;
        *slot = digit + if digit < 10 { b'0' } else { b'A' - 10 };
        value = quotient;
    }
}

#[inline(always)]
fn pad(sink: &mut dyn Sink, byte: u8, count: usize) -> Result<(), Error> {
    let filler = [byte];
    for _ in 0..count {
        sink.write(&filler)?;
    }
    Ok(())
}

/// Format raw firmware bytes. The return value counts bytes accepted by the sink.
/// A sink failure can leave a partial output. Unused arguments are ignored as in C.
/// Width and precision accept literal digits. An asterisk is invalid.
/// A finite float whose integer part does not fit 32 bits, which C converts
/// undefined, leaves its field empty, and the rest of the pattern follows.
pub fn format(
    sink: &mut dyn Sink,
    pattern: &[u8],
    args: &[Arg<'_>],
    decimal: Decimal,
) -> Result<usize, Error> {
    let sep = match decimal {
        Decimal::Dot => b'.',
        Decimal::Comma => b',',
    };
    let mut format = Format {
        input: pattern,
        args,
    };
    let mut count = 0usize;
    while let Some((&byte, remaining)) = format.input.split_first() {
        format.input = remaining;
        if byte == 0 {
            break;
        }
        if byte != b'%' {
            sink.write(&[byte])?;
            count = count.saturating_add(1);
            continue;
        }
        let mut kind = format.byte().ok_or(Error::InvalidFormat)?;
        let mut flags = 0;
        loop {
            flags |= match kind {
                b'-' => LEFT,
                b'+' => PLUS,
                b'0' => ZERO,
                b'j' => COMPLEX,
                b' ' => SPACE,
                // C's b selects f32 instead of a promoted double.
                b'b' => 0,
                _ => break,
            };
            kind = format.byte().ok_or(Error::InvalidFormat)?;
        }
        let (width, kind) = format.parameter(kind)?;
        let (precision, kind) = if kind == b'.' {
            let next = format.byte().ok_or(Error::InvalidFormat)?;
            let (precision, kind) = format.parameter(next)?;
            (Some(precision), kind)
        } else {
            (None, kind)
        };
        let mut field = Field::new();
        let mut negative = false;
        let radix = match kind {
            b'q' | b'u' | b'U' => 10,
            b'x' | b'X' => 16,
            b'o' | b'O' => 8,
            _ => 0,
        };
        let text = if radix != 0 {
            let Arg::Unsigned(n) = *format.arg().ok_or(Error::MissingArgument)? else {
                return Err(Error::ArgumentType);
            };
            if kind == b'q' {
                field.frequency(n, precision.unwrap_or(0) as usize);
            } else {
                field.unsigned(n, radix, 0);
            }
            field.output()?
        } else {
            match kind {
                b's' => {
                    flags &= !ZERO;
                    let s = match *format.arg().ok_or(Error::MissingArgument)? {
                        Arg::Str(s) => s,
                        Arg::NullStr => b"(null)",
                        _ => return Err(Error::ArgumentType),
                    };
                    let limit = s.len().min(precision.unwrap_or(32767).max(0) as usize);
                    let prefix = s.get(..limit).ok_or(Error::InvalidFormat)?;
                    let end = prefix.iter().position(|&b| b == 0).unwrap_or(limit);
                    prefix.get(..end).ok_or(Error::InvalidFormat)?
                }
                _ => {
                    match kind {
                        b'c' => {
                            flags &= !ZERO;
                            match *format.arg().ok_or(Error::MissingArgument)? {
                                Arg::Char(c) => field.push(c),
                                _ => return Err(Error::ArgumentType),
                            }
                        }
                        b'd' | b'D' | b'i' | b'I' => {
                            let Arg::Signed(n) = *format.arg().ok_or(Error::MissingArgument)?
                            else {
                                return Err(Error::ArgumentType);
                            };
                            negative = n < 0;
                            field.sign(negative, flags);
                            field.unsigned(n.unsigned_abs(), 10, 0);
                        }
                        b'f' | b'F' => {
                            let Arg::Float(n) = *format.arg().ok_or(Error::MissingArgument)? else {
                                return Err(Error::ArgumentType);
                            };
                            let magnitude = n.to_bits() & 0x7fff_ffff;
                            if magnitude > f32::INFINITY.to_bits() {
                                flags &= !ZERO;
                                for byte in b"NaN" {
                                    field.push(*byte);
                                }
                            } else {
                                negative = n.to_bits() >> 31 != 0 && magnitude != 0;
                                field.sign(negative, flags);
                                let n = f32::from_bits(magnitude);
                                if magnitude == f32::INFINITY.to_bits() {
                                    field.push(0x19);
                                    field.push(b' ');
                                } else {
                                    let precision =
                                        precision.unwrap_or(if kind == b'F' { 3 } else { 9 });
                                    let converted = if kind == b'F' {
                                        field.engineering(n, precision, sep)
                                    } else {
                                        field.fixed(n, precision as usize, sep)
                                    };
                                    match converted {
                                        // C converts such a value undefined. The
                                        // field prints nothing, sign included.
                                        Err(Error::NumberOutOfRange) => field.len = 0,
                                        other => other?,
                                    }
                                    if flags & ZERO != 0 {
                                        flags &= !ZERO;
                                        field.trim_fraction(sep);
                                    }
                                }
                            }
                        }
                        0 => return Err(Error::InvalidFormat),
                        literal => field.push(literal),
                    }
                    field.output()?
                }
            }
        };
        let width = width.max(0) as usize;
        let padding = width.saturating_sub(text.len());
        let filler = if flags & ZERO != 0 { b'0' } else { b' ' };
        let mut rest = text;
        if flags & LEFT == 0 {
            if flags & ZERO != 0 && (negative || flags & (PLUS | SPACE) != 0) {
                if let Some((first, tail)) = text.split_first() {
                    sink.write(core::slice::from_ref(first))?;
                    rest = tail;
                }
            }
            pad(sink, filler, padding)?;
        }
        if !rest.is_empty() {
            sink.write(rest)?;
        }
        if flags & LEFT != 0 {
            pad(sink, filler, padding)?;
        }
        count = count.saturating_add(width.max(text.len()));
    }
    Ok(count)
}

struct Buffer<'a> {
    remaining: &'a mut [u8],
}

impl Sink for Buffer<'_> {
    fn write(&mut self, bytes: &[u8]) -> Result<(), Error> {
        let mut remaining = core::mem::take(&mut self.remaining);
        for &byte in bytes {
            // Keep one byte for the NUL terminator.
            if remaining.len() < 2 {
                break;
            }
            let Some((slot, rest)) = core::mem::take(&mut remaining).split_first_mut() else {
                break;
            };
            *slot = byte;
            remaining = rest;
        }
        self.remaining = remaining;
        Ok(())
    }
}

/// Format like C `plot_printf`: reserve space for a terminal NUL and return
/// the number stored excluding that byte. Empty buffers accept zero bytes.
pub fn format_buf(
    storage: &mut [u8],
    pattern: &[u8],
    args: &[Arg<'_>],
    decimal: Decimal,
) -> Result<usize, Error> {
    if storage.is_empty() {
        return Ok(0);
    }
    let capacity = storage.len();
    let mut sink = Buffer { remaining: storage };
    let result = format(&mut sink, pattern, args, decimal);
    if let Some(terminator) = sink.remaining.first_mut() {
        *terminator = 0;
    }
    result.map(|_| capacity - sink.remaining.len())
}

#[cfg(test)]
mod tests {
    use super::{Error, Field};

    #[test]
    fn oversized_field_returns_an_error() {
        let mut field = Field::new();
        for _ in 0..23 {
            field.push(b'1');
        }
        assert_eq!(field.output(), Ok(&[b'1'; 23][..]));
        field.push(b'2');
        assert_eq!(field.output(), Err(Error::NumberOutOfRange));
    }
}
