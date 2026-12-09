//! The NanoVNA S1P/S2P schema and two-pass import (ui.c:1476–1791, RI validation from caf53b4).

use core::cmp::Ordering;

use super::{Error, FileSize, FileSystem, OpenFile, Scratch, create, write_full};
use crate::cal::Sample;
use crate::fmt::{Arg, Decimal, format_buf};

const HEADER: &[u8] = b"!File created by NanoVNA\r\n# Hz S RI R 50\r\n";
const S1P_ROW: &[u8] = b"%u % f % f\r\n";
const S2P_ROW: &[u8] = b"%u % f % f % f % f 0 0 0 0\r\n";
const MIN_POINTS: u16 = 21;
const MIN_HZ: u32 = 600;
const MAX_HZ: u32 = 2_000_000_000;
const CHUNK: usize = 256;
const LINE: usize = 128;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Ports {
    One,
    Two,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Capture {
    Ready,
    RestoreTime,
    MissingChannel,
    Unavailable,
}

pub trait Export {
    fn prepare(&mut self, ports: Ports) -> Capture;
    fn points(&self) -> u16;
    fn sample(&self, index: u16) -> (u32, [Sample; 2]);
    fn restore_time_display(&mut self);
}

pub fn save(
    fs: &mut dyn FileSystem,
    name: &[u8],
    ports: Ports,
    scratch: &mut Scratch,
    export: &mut dyn Export,
) -> Result<(), Error> {
    let capture = export.prepare(ports);
    match capture {
        Capture::MissingChannel => return Err(Error::MissingChannel),
        Capture::Unavailable => return Err(Error::TraceUnavailable),
        _ => {}
    }
    let result = create(fs, name, &mut |file| {
        write_full(file, HEADER)?;
        let (format, count) = match ports {
            Ports::One => (S1P_ROW, 3),
            Ports::Two => (S2P_ROW, 5),
        };
        for index in 0..export.points() {
            let (hz, [[a, b], [c, d]]) = export.sample(index);
            let args = [
                Arg::Unsigned(hz),
                Arg::Float(a),
                Arg::Float(b),
                Arg::Float(c),
                Arg::Float(d),
            ];
            let row = scratch.first_chunk_mut::<LINE>().ok_or(Error::Scratch)?;
            let args = args.get(..count).ok_or(Error::Format)?;
            let len = format_buf(row, format, args, Decimal::Dot).map_err(|_| Error::Format)?;
            if len == 0 || len >= LINE {
                return Err(Error::Format);
            }
            write_full(file, row.get(..len).ok_or(Error::Format)?)?;
        }
        Ok(())
    });
    if capture == Capture::RestoreTime {
        export.restore_time_display();
    }
    result
}

pub trait Import {
    /// Invalidates the previous capture immediately before overwriting data.
    fn begin(&mut self);
    fn sample(&mut self, index: u16, channels: [Sample; 2]);
    /// Freezes the loaded frequency-domain capture and resets electrical delays.
    fn finish(&mut self, start: u32, stop: u32, count: u16);
}

#[derive(Default)]
struct Pass {
    count: u16,
    start: u32,
    stop: u32,
    unit: Option<u8>,
    bytes: FileSize,
}

struct Tokens<'a>(&'a [u8]);

impl<'a> Iterator for Tokens<'a> {
    type Item = &'a [u8];

    fn next(&mut self) -> Option<Self::Item> {
        let remainder = trim_space(self.0);
        if remainder.is_empty() {
            self.0 = &[];
            return None;
        }
        let end = remainder
            .iter()
            .position(|&b| matches!(b, b' ' | b'\t'))
            .unwrap_or(remainder.len());
        self.0 = remainder.get(end + 1..).unwrap_or_default();
        remainder.get(..end)
    }
}

/// Halfway between `f32::MAX` and `2^128`: the first decimal that rounds to
/// infinity in binary32 (caf53b4 `ui.c:1609-1613`).
const RI_INF_THRESHOLD: &[u8; 39] = b"340282356779733661637539395458142568448";

/// Parse a complete, finite Touchstone RI decimal token (caf53b4 `ui.c:1573-1633`).
#[inline(never)]
fn parse_ri(mut token: &[u8]) -> Option<f32> {
    let negative = token.first() == Some(&b'-');
    if negative || token.first() == Some(&b'+') {
        token = &token[1..];
    }
    let mut mantissa = 0u32;
    let mut count = 0i32;
    let mut scale = 0i32;
    let mut decimal = false;
    let mut have_digit = false;
    let mut limit_cmp = Ordering::Equal;
    while let Some((&byte, rest)) = token.split_first() {
        let digit = byte.wrapping_sub(b'0');
        if digit < 10 {
            have_digit = true;
            if digit != 0 || count != 0 {
                if limit_cmp == Ordering::Equal {
                    limit_cmp = match RI_INF_THRESHOLD.get(count as usize) {
                        Some(&limit_byte) => byte.cmp(&limit_byte),
                        None => Ordering::Greater,
                    };
                }
                if count < 9 {
                    mantissa = mantissa * 10 + u32::from(digit);
                }
                count += 1;
            }
            if decimal {
                scale -= 1;
            }
        } else if byte == b'.' && !decimal {
            decimal = true;
        } else {
            break;
        }
        token = rest;
    }
    if !have_digit {
        return None;
    }
    if let Some((&(b'e' | b'E'), mut rest)) = token.split_first() {
        let inverse = rest.first() == Some(&b'-');
        if inverse || rest.first() == Some(&b'+') {
            rest = &rest[1..];
        }
        let (&first, after) = rest.split_first()?;
        let mut digit = first.wrapping_sub(b'0');
        if digit >= 10 {
            return None;
        }
        let mut exponent = 0i32;
        rest = after;
        loop {
            // Greater than the entire input line plus the binary32 exponent range.
            if exponent < 200 {
                exponent = exponent * 10 + i32::from(digit);
            }
            let Some((&next, tail)) = rest.split_first() else {
                break;
            };
            digit = next.wrapping_sub(b'0');
            if digit >= 10 {
                break;
            }
            rest = tail;
        }
        scale += if inverse { -exponent } else { exponent };
        token = rest;
    }
    if !token.is_empty() {
        return None;
    }
    if count != 0 {
        let total = count + scale;
        let ge_limit = match limit_cmp {
            Ordering::Greater => true,
            Ordering::Equal => count >= RI_INF_THRESHOLD.len() as i32,
            Ordering::Less => false,
        };
        if total > 39 || (total == 39 && ge_limit) {
            return None;
        }
    }
    if count > 9 {
        scale += count - 9;
    }
    let mut value = mantissa as f32;
    let (step, eight_decades) = if scale < 0 {
        scale = -scale;
        (0.1f32, 1e-8f32)
    } else {
        (10.0f32, 1e8f32)
    };
    // Even the largest nine-digit mantissa rounds to zero at 10^-56.
    if scale > 56 {
        scale = 56;
    }
    while scale >= 8 {
        value *= eight_decades;
        scale -= 8;
    }
    while scale > 0 {
        value *= step;
        scale -= 1;
    }
    if value.is_infinite() {
        value = f32::MAX;
    }
    Some(if negative { -value } else { value })
}

fn trim_space(mut text: &[u8]) -> &[u8] {
    while let Some((&(b' ' | b'\t'), rest)) = text.split_first() {
        text = rest;
    }
    text
}

fn scaled_integer(token: &[u8], mut digits: u8) -> Option<u32> {
    let mut value = 0u32;
    let mut decimal = false;
    let mut have_digit = false;
    for &byte in token {
        if byte == b'.' && !decimal {
            decimal = true;
            continue;
        }
        let digit = u32::from(byte.wrapping_sub(b'0'));
        if digit > 9 {
            return None;
        }
        have_digit = true;
        if decimal && digits == 0 {
            if digit != 0 {
                return None;
            }
            continue;
        }
        // MAX_HZ is divisible by ten. This bounds the next digit without
        // dividing by ten for each byte.
        if value > MAX_HZ / 10 || (value == MAX_HZ / 10 && digit != 0) {
            return None;
        }
        value = value * 10 + digit;
        if decimal {
            digits -= 1;
        }
    }
    for _ in 0..digits {
        if value > MAX_HZ / 10 {
            return None;
        }
        value *= 10;
    }
    have_digit.then_some(value)
}

fn header(line: &[u8], state: &mut Pass) -> Result<(), Error> {
    let mut args = Tokens(line);
    let unit = args.next().ok_or(Error::Format)?;
    if state.count != 0
        || !args
            .next()
            .is_some_and(|token| token.eq_ignore_ascii_case(b"S"))
        || !args
            .next()
            .is_some_and(|token| token.eq_ignore_ascii_case(b"RI"))
    {
        return Err(Error::Format);
    }
    if let Some(reference) = args.next() {
        if !reference.eq_ignore_ascii_case(b"R")
            || args.next().and_then(|token| scaled_integer(token, 0)) != Some(50)
            || args.next().is_some()
        {
            return Err(Error::Format);
        }
    }
    let digits = match unit {
        [b'h' | b'H', b'z' | b'Z'] => 0,
        [b'k' | b'K', b'h' | b'H', b'z' | b'Z'] => 3,
        [b'm' | b'M', b'h' | b'H', b'z' | b'Z'] => 6,
        [b'g' | b'G', b'h' | b'H', b'z' | b'Z'] => 9,
        _ => return Err(Error::Format),
    };
    if state.unit.is_some_and(|previous| previous != digits) {
        return Err(Error::Format);
    }
    state.unit = Some(digits);
    Ok(())
}

fn row(
    line: &[u8],
    ports: Ports,
    state: &mut Pass,
    grid: &mut [[u8; 4]],
    import: &mut Option<&mut dyn Import>,
) -> Result<(), Error> {
    if line.contains(&b'"') {
        return Err(Error::Format);
    }
    let line = trim_space(line);
    if let Some(line) = line.strip_prefix(b"#") {
        return header(line, state);
    }
    let mut args = Tokens(line);
    let Some(token) = args.next() else {
        return Ok(());
    };
    let hz = scaled_integer(token, state.unit.unwrap_or(0)).ok_or(Error::Format)?;
    if hz < MIN_HZ {
        return Err(Error::Format);
    }
    let req_fields = match ports {
        Ports::One => 2usize,
        Ports::Two => 4usize,
    };
    let max_fields = match ports {
        Ports::One => 2usize,
        Ports::Two => 8usize,
    };
    let mut sample = [0.0f32; 4];
    let mut fields = 0usize;
    for token in args {
        if fields >= max_fields {
            return Err(Error::Format);
        }
        let value = parse_ri(token).ok_or(Error::Format)?;
        if fields < req_fields {
            sample[fields] = value;
        }
        fields += 1;
    }
    if fields != req_fields && !(ports == Ports::Two && matches!(fields, 6 | 8)) {
        return Err(Error::Format);
    }
    let index = state.count as usize;
    let slot = grid.get_mut(index).ok_or(Error::Format)?;
    if state.count != 0 && hz <= state.stop {
        return Err(Error::Format);
    }
    if let Some(receiver) = import {
        if u32::from_le_bytes(*slot) != hz {
            return Err(Error::Format);
        }
        if index == 0 {
            receiver.begin();
        }
        receiver.sample(
            state.count,
            [[sample[0], sample[1]], [sample[2], sample[3]]],
        );
    } else {
        *slot = hz.to_le_bytes();
    }
    if state.count == 0 {
        state.start = hz;
    }
    state.stop = hz;
    state.count += 1;
    Ok(())
}

fn stream(
    fs: &mut dyn OpenFile,
    ports: Ports,
    buf: &mut [u8],
    line: &mut [u8],
    grid: &mut [[u8; 4]],
    state: &mut Pass,
    mut import: Option<&mut dyn Import>,
) -> Result<(), Error> {
    let mut used = 0;
    let mut comment = false;
    loop {
        let size = fs.read(buf).map_err(|_| Error::Read)?;
        let bytes = buf.get(..size).ok_or(Error::Read)?;
        if bytes.is_empty() {
            break;
        }
        state.bytes = state.bytes.wrapping_add(size as FileSize);
        for &byte in bytes {
            match byte {
                b'\r' | b'\n' => {
                    comment = false;
                    if used != 0 {
                        row(
                            line.get(..used).ok_or(Error::Format)?,
                            ports,
                            state,
                            grid,
                            &mut import,
                        )?;
                        used = 0;
                    }
                }
                b'!' => comment = true,
                _ if comment => {}
                _ if byte < 0x20 && byte != b'\t' => return Err(Error::Format),
                _ => {
                    *line.get_mut(used).ok_or(Error::Format)? = byte;
                    used += 1;
                }
            }
        }
    }
    if used != 0 {
        row(
            line.get(..used).ok_or(Error::Format)?,
            ports,
            state,
            grid,
            &mut import,
        )?;
    }
    if state.count < MIN_POINTS {
        return Err(Error::Format);
    }
    Ok(())
}

fn validate_grid(state: &Pass, grid: &[[u8; 4]]) -> Result<(), Error> {
    let steps = u32::from(state.count.saturating_sub(1));
    let span = state.stop - state.start;
    let delta = span.checked_div(steps).ok_or(Error::Format)?;
    let rem = span - delta * steps;
    let mut nominal = state.start;
    let mut fraction = steps / 2;
    for stored in grid.iter().take(steps as usize).skip(1) {
        nominal += delta;
        fraction += rem;
        if fraction >= steps {
            fraction -= steps;
            nominal += 1;
        }
        if u32::from_le_bytes(*stored).abs_diff(nominal) > 1 {
            return Err(Error::Format);
        }
    }
    Ok(())
}

pub fn load(
    fs: &mut dyn OpenFile,
    size: FileSize,
    ports: Ports,
    max_points: u16,
    scratch: &mut Scratch,
    import: &mut dyn Import,
) -> Result<(), Error> {
    let (buf, tail) = scratch.split_at_mut(CHUNK);
    let (line, tail) = tail.split_at_mut(LINE);
    let line = line
        .first_chunk_mut::<{ LINE - 1 }>()
        .ok_or(Error::Scratch)?;
    let grid = tail
        .as_chunks_mut::<4>()
        .0
        .get_mut(..max_points as usize)
        .ok_or(Error::Scratch)?;

    let mut validated = Pass::default();
    stream(fs, ports, buf, line, grid, &mut validated, None)?;
    validate_grid(&validated, grid)?;
    if validated.bytes != size {
        return Err(Error::Read);
    }
    fs.seek(0).map_err(|_| Error::Read)?;
    let mut loaded = Pass::default();
    let result = stream(fs, ports, buf, line, grid, &mut loaded, Some(import));
    if result.is_err() || loaded.bytes != size || loaded.count != validated.count {
        return if loaded.count != 0 {
            Err(Error::PartialImport)
        } else {
            result.and(Err(Error::Read))
        };
    }
    import.finish(loaded.start, loaded.stop, loaded.count);
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::parse_ri;

    #[test]
    fn parse_ri_accepts_caf53b4_finite_tokens_and_boundaries() {
        assert_eq!(parse_ri(b"+.125").unwrap().to_bits(), 0x3e00_0000);
        assert_eq!(parse_ri(b"-2.e-1").unwrap().to_bits(), 0xbe4c_cccd);
        assert_eq!(
            parse_ri(b"12345678901234567890e-19").unwrap().to_bits(),
            0x3f9e_0652
        );
        assert_eq!(parse_ri(b"-1E+2").unwrap().to_bits(), 0xc2c8_0000);
        assert_eq!(
            parse_ri(b"340282356779733661637539395458142568447"),
            Some(f32::MAX)
        );
        assert_eq!(
            parse_ri(b"-340282356779733661637539395458142568447"),
            Some(-f32::MAX)
        );
        assert_eq!(
            parse_ri(b"3402823567797336616375393954581425684479e-1"),
            Some(f32::MAX)
        );
        assert_eq!(
            parse_ri(b"34028235677973366163753939545814256844e1"),
            Some(f32::MAX)
        );
        assert_eq!(
            parse_ri(b"0000340282356779733661637539395458142568447"),
            Some(f32::MAX)
        );
        assert_eq!(
            parse_ri(b"0.000340282356779733661637539395458142568447e42"),
            Some(f32::MAX)
        );
        assert_eq!(parse_ri(b"3.4028235e38"), Some(f32::MAX));
        let underflow = parse_ri(b"-1e-99999999999999").unwrap();
        assert_eq!(underflow, 0.0);
        assert_eq!(underflow.to_bits(), (-0.0f32).to_bits());
        assert_eq!(parse_ri(b"0.00000e999"), Some(0.0));
        assert_eq!(parse_ri(b"-0.0e+999").unwrap().to_bits(), (-0.0f32).to_bits());
        assert_eq!(parse_ri(b".0"), Some(0.0));
        assert_eq!(parse_ri(b"0."), Some(0.0));
        assert_eq!(parse_ri(b"1e-45").unwrap().to_bits(), 0x0000_0001);
        assert_eq!(parse_ri(b"1e-56"), Some(0.0));
        assert_eq!(parse_ri(b"1e+000038").unwrap().to_bits(), 0x7e96_769a);
        // Exact caf53b4 snp_parse_ri bit patterns (9-digit mantissa + decade steps).
        assert_eq!(parse_ri(b"0.123456").unwrap().to_bits(), 0x3dfc_d682);
        assert_eq!(parse_ri(b"-0.815679").unwrap().to_bits(), 0xbf50_d058);
        assert_eq!(parse_ri(b"0.050001").unwrap().to_bits(), 0x3d4c_cddb);
        assert_eq!(parse_ri(b"-0.999999").unwrap().to_bits(), 0xbf7f_fff0);
        assert_eq!(parse_ri(b"0.110000").unwrap().to_bits(), 0x3de1_47af);
    }

    #[test]
    fn parse_ri_rejects_malformed_and_overflow_tokens() {
        for bad in [
            &b""[..],
            b".",
            b"+",
            b"-",
            b"+.",
            b"-.",
            b".e1",
            b"1junk",
            b"1e",
            b"1E",
            b"1e+",
            b"-2e+",
            b"1e-",
            b"1e+x",
            b"1e2x",
            b"1e++2",
            b"1.2.3",
            b"1k",
            b"-Inf",
            b"Inf",
            b"NaN",
            b"++1",
            b"--1",
            b"1,5",
            b"4e38",
            b"-4e38",
            b"1e+000039",
            b"-1e99999999999999999999999",
            b"3.4028236e38",
            b"340282356779733661637539395458142568448",
            b"-340282356779733661637539395458142568448",
            b"3402823567797336616375393954581425684480e-1",
            b"0000340282356779733661637539395458142568448",
            b"0.000340282356779733661637539395458142568448e42",
            b"1\x002",
            b"1\x7f",
        ] {
            assert_eq!(parse_ri(bad), None, "expected reject for {bad:?}");
        }
    }
}
