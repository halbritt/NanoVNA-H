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
    fn arg(&mut self) -> Result<&Arg<'b>, Error> {
        let (value, rest) = self.args.split_first().ok_or(Error::MissingArgument)?;
        self.args = rest;
        Ok(value)
    }

    fn parameter(&mut self, mut byte: u8) -> Result<(i32, u8), Error> {
        let mut value = 0i32;
        loop {
            let digit = match byte {
                b'0'..=b'9' => i32::from(byte - b'0'),
                b'*' => return Err(Error::InvalidFormat),
                _ => return Ok((value, byte)),
            };
            const MAX_BEFORE_DIGIT: i32 = i32::MAX / 10;
            if !(-MAX_BEFORE_DIGIT..=MAX_BEFORE_DIGIT).contains(&value) {
                return Err(Error::InvalidFormat);
            }
            value = (value * 10)
                .checked_add(digit)
                .ok_or(Error::InvalidFormat)?;
            byte = self.byte().ok_or(Error::InvalidFormat)?;
        }
    }
}

struct Field {
    bytes: [u8; 23],
    len: usize,
    overflow: bool,
}

impl Field {
    fn new() -> Self {
        Self {
            bytes: [0; 23],
            len: 0,
            overflow: false,
        }
    }

    #[inline(never)]
    fn push(&mut self, byte: u8) {
        if let Some(slot) = self.bytes.get_mut(self.len) {
            *slot = byte;
            self.len += 1;
        } else {
            self.overflow = true;
        }
    }

    fn bytes(&self) -> &[u8] {
        self.bytes.get(..self.len).unwrap_or_default()
    }

    fn output(&self) -> Result<&[u8], Error> {
        if self.overflow {
            return Err(Error::NumberOutOfRange);
        }
        Ok(self.bytes())
    }

    fn trim_fraction(&mut self, sep: u8) {
        while let Some(&last) = self.bytes().last() {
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

    fn unsigned(&mut self, value: u32, radix: u32, precision: usize) {
        let mut digits = [0; 11];
        for &byte in integer_digits(&mut digits, value, radix, precision) {
            self.push(byte);
        }
    }

    #[inline(never)]
    fn frequency(&mut self, value: u32, precision: i32) {
        let mut storage = [0; 11];
        let digits = integer_digits(&mut storage, value, 10, 0);
        let mut left = digits.len();
        let mut groups = 0;
        while left > 3 {
            left -= 3;
            groups += 1;
        }
        let grouped = precision == 0;
        let mut limit = precision.clamp(0, 14) as usize;
        let mut fraction = false;
        for &digit in digits {
            if left == 0 {
                left = 3;
                if !fraction {
                    if precision < 0 {
                        break;
                    }
                    self.push(b'.');
                    fraction = true;
                } else if grouped {
                    self.push(b' ');
                }
            }
            if fraction && !grouped {
                if limit == 0 {
                    break;
                }
                limit -= 1;
            }
            self.push(digit);
            left -= 1;
        }
        if grouped && groups > 0 {
            self.push(b' ');
        }
        self.push(*LARGE_PREFIX.get(groups).unwrap_or(&b' '))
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

    fn engineering(&mut self, mut value: f32, precision: i32, sep: u8) -> Result<(), Error> {
        // F072 H.elf inlines ftoaS in chvprintf_sep at 0x08003780..0x08003850.
        let mut prefix = None;
        if value.to_bits() >= 1000.0f32.to_bits() {
            for &candidate in &LARGE_PREFIX[1..] {
                if value.to_bits() < 1000.0f32.to_bits() {
                    break;
                }
                // GCC -ffast-math uses a multiply by the f32 reciprocal here.
                value *= 0.001;
                prefix = Some(candidate);
            }
        } else if value.to_bits() < 1.0f32.to_bits() {
            for &candidate in SMALL_PREFIX {
                if value.to_bits() >= 1.0f32.to_bits() {
                    break;
                }
                value *= 1000.0;
                prefix = Some(candidate);
            }
            if value.to_bits() <= 0.001f32.to_bits() {
                prefix = None;
            }
        }
        let precision = i32::from(precision as i16) - i32::from(prefix.is_some());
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
        if let Some(prefix) = prefix {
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

fn integer_digits(storage: &mut [u8; 11], mut value: u32, radix: u32, precision: usize) -> &[u8] {
    let mut count = 0;
    for slot in storage.iter_mut().rev() {
        let quotient = value / radix;
        let digit = (value - quotient * radix) as u8;
        *slot = if digit < 10 {
            b'0' + digit
        } else {
            b'A' - 10 + digit
        };
        value = quotient;
        count += 1;
        if value == 0 && count >= precision {
            break;
        }
    }
    storage.get(storage.len() - count..).unwrap_or_default()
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
        let text = match kind {
            b's' => {
                flags &= !ZERO;
                let s = match *format.arg()? {
                    Arg::Str(s) => s,
                    Arg::NullStr => b"(null)",
                    _ => return Err(Error::ArgumentType),
                };
                let limit = s.len().min(precision.unwrap_or(32767).max(0) as usize);
                let prefix = s.get(..limit).ok_or(Error::InvalidFormat)?;
                prefix.split(|&b| b == 0).next().unwrap_or_default()
            }
            _ => {
                match kind {
                    b'c' => {
                        flags &= !ZERO;
                        match *format.arg()? {
                            Arg::Char(c) => field.push(c),
                            _ => return Err(Error::ArgumentType),
                        }
                    }
                    b'd' | b'D' | b'i' | b'I' => {
                        let Arg::Signed(n) = *format.arg()? else {
                            return Err(Error::ArgumentType);
                        };
                        negative = n < 0;
                        field.sign(negative, flags);
                        field.unsigned(n.unsigned_abs(), 10, 0);
                    }
                    b'u' | b'U' | b'x' | b'X' | b'o' | b'O' | b'q' => {
                        let Arg::Unsigned(n) = *format.arg()? else {
                            return Err(Error::ArgumentType);
                        };
                        match kind {
                            b'q' => field.frequency(n, precision.unwrap_or(0)),
                            b'x' | b'X' => field.unsigned(n, 16, 0),
                            b'o' | b'O' => field.unsigned(n, 8, 0),
                            _ => field.unsigned(n, 10, 0),
                        }
                    }
                    b'f' | b'F' => {
                        let Arg::Float(n) = *format.arg()? else {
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
                                if kind == b'F' {
                                    field.engineering(n, precision, sep)?;
                                } else if precision >= 0 {
                                    field.fixed(n, precision as usize, sep)?;
                                } else {
                                    return Err(Error::InvalidFormat);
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
    storage: &'a mut [u8],
    used: usize,
}

impl Sink for Buffer<'_> {
    fn write(&mut self, bytes: &[u8]) -> Result<(), Error> {
        let rest = self.storage.get_mut(self.used..).ok_or(Error::Sink)?;
        let mut source = bytes;
        for slot in rest.iter_mut() {
            let Some((&byte, remaining)) = source.split_first() else {
                break;
            };
            *slot = byte;
            source = remaining;
        }
        self.used += bytes.len() - source.len();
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
    let capacity = storage.len().saturating_sub(1);
    let mut sink = Buffer {
        storage: &mut storage[..capacity],
        used: 0,
    };
    let result = format(&mut sink, pattern, args, decimal);
    let used = sink.used;
    if let Some(terminator) = storage.get_mut(used) {
        *terminator = 0;
    }
    result.map(|_| used)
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
