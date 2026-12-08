//! The NanoVNA S1P/S2P schema and two-pass import (ui.c:1476–1765).

use super::{Error, FileSystem, OpenFile, Scratch, create, write_full};
use crate::cal::Sample;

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
}

pub trait Export {
    fn prepare(&mut self, ports: Ports) -> Capture;
    fn points(&self) -> u16;
    fn sample(&self, index: u16) -> (u32, [Sample; 2]);
    fn restore_time_display(&mut self);
}

/// Typed arguments compatible with the T07 formatter. The adapter is always
/// called with dot decimals and returns the number of bytes filled.
#[derive(Clone, Copy)]
pub enum Arg {
    Unsigned(u32),
    Float(f32),
}

pub trait FormatRow {
    fn format_dot(
        &mut self,
        format: &[u8],
        args: &[Arg],
        output: &mut [u8],
    ) -> Result<usize, Error>;
}

pub fn save(
    fs: &mut dyn FileSystem,
    name: &[u8],
    ports: Ports,
    scratch: &mut Scratch,
    export: &mut dyn Export,
    formatter: &mut dyn FormatRow,
) -> Result<(), Error> {
    let capture = export.prepare(ports);
    if capture == Capture::MissingChannel {
        return Err(Error::MissingChannel);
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
            let row = &mut scratch[..LINE];
            let len = formatter.format_dot(format, &args[..count], row)?;
            if len == 0 || len >= row.len() {
                return Err(Error::Format);
            }
            write_full(file, &row[..len])?;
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
    bytes: u64,
}

struct Tokens<'a>(&'a [u8]);

impl<'a> Iterator for Tokens<'a> {
    type Item = &'a [u8];

    fn next(&mut self) -> Option<Self::Item> {
        let remainder = self.0.trim_ascii_start();
        let (&first, _) = remainder.split_first()?;
        let quoted = first == b'"';
        let body = if quoted { &remainder[1..] } else { remainder };
        let end = body
            .iter()
            .position(|&b| {
                if quoted {
                    b == b'"'
                } else {
                    matches!(b, b' ' | b'\t')
                }
            })
            .unwrap_or(body.len());
        self.0 = body.get(end + 1..).unwrap_or_default();
        body.get(..end)
    }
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
        if value > (MAX_HZ - digit) / 10 {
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

fn read_decimal(mut token: &[u8]) -> Result<f32, Error> {
    let &first = token.first().ok_or(Error::Format)?;
    if !first.is_ascii_digit() && !matches!(first, b'-' | b'+' | b'.') {
        return Err(Error::Format);
    }
    if matches!(first, b'-' | b'+') {
        token = &token[1..];
    }
    // my_atof calls my_atoi after consuming its sign. my_atoi handles a
    // second sign itself, while my_atof advances only over decimal digits.
    let signed_token = token.strip_prefix(b"-");
    let digits = signed_token.unwrap_or(token);
    let mut digits = digits.strip_prefix(b"+").unwrap_or(digits);
    let unsigned_prefix = digits.len() == token.len();
    let mut integer = 0i32;
    while let Some((&byte, rest)) = digits.split_first() {
        if !byte.is_ascii_digit() {
            break;
        }
        integer = integer
            .wrapping_mul(10)
            .wrapping_add(i32::from(byte - b'0'));
        digits = rest;
    }
    if unsigned_prefix {
        token = digits;
    }
    let mut value = if signed_token.is_some() {
        integer.wrapping_neg()
    } else {
        integer
    } as f32;
    if let Some((&(b'.' | b','), rest)) = token.split_first() {
        token = rest;
        let mut factor = 1.0f32;
        while let Some((&byte, rest)) = token.split_first() {
            if !byte.is_ascii_digit() {
                break;
            }
            factor *= 0.1;
            value += factor * f32::from(byte - b'0');
            token = rest;
        }
    }
    let exponent = match token.first().copied() {
        Some(b'e' | b'E') => {
            let rest = &token[1..];
            let negative = rest.first() == Some(&b'-');
            let digits = if matches!(rest.first(), Some(b'-' | b'+')) {
                &rest[1..]
            } else {
                rest
            };
            let mut exp = 0;
            for &digit in digits {
                if !digit.is_ascii_digit() {
                    break;
                }
                exp = (exp * 10 + i32::from(digit - b'0')).min(38);
            }
            if negative { -exp } else { exp }
        }
        Some(b'G') => 9,
        Some(b'M') => 6,
        Some(b'k') => 3,
        Some(b'm') => -3,
        Some(b'u') => -6,
        Some(b'n') => -9,
        Some(b'p') => -12,
        _ => 0,
    };
    for _ in 0..exponent.abs() {
        value *= if exponent < 0 { 0.1 } else { 10.0 };
    }
    Ok(if first == b'-' { -value } else { value })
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
    let units: [&[u8]; 4] = [b"Hz", b"kHz", b"MHz", b"GHz"];
    let digits = units
        .iter()
        .position(|letter| unit.eq_ignore_ascii_case(letter))
        .map(|index| (index * 3) as u8)
        .ok_or(Error::Format)?;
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
    let line = line.trim_ascii_start();
    if let Some(line) = line.strip_prefix(b"#") {
        return header(line, state);
    }
    let mut args = Tokens(line);
    let Some(token) = args.next() else {
        return Ok(());
    };
    let hz = scaled_integer(token, state.unit.unwrap_or(0)).ok_or(Error::Format)?;
    if hz < MIN_HZ || (state.count != 0 && hz <= state.stop) {
        return Err(Error::Format);
    }
    let index = state.count as usize;
    let slot = grid.get_mut(index).ok_or(Error::Format)?;
    let mut values = [[0.0; 2]; 2];
    let channels = if ports == Ports::Two { 2 } else { 1 };
    for channel in values.iter_mut().take(channels) {
        for sample in channel {
            let token = args.next().ok_or(Error::Format)?;
            if import.is_some() {
                *sample = read_decimal(token)?;
            } else if !token
                .first()
                .is_some_and(|&byte| byte.is_ascii_digit() || matches!(byte, b'-' | b'+' | b'.'))
            {
                return Err(Error::Format);
            }
        }
    }
    if let Some(receiver) = import.as_deref_mut() {
        if u32::from_le_bytes(*slot) != hz {
            return Err(Error::Format);
        }
        if index == 0 {
            receiver.begin();
        }
        receiver.sample(state.count, values);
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
        state.bytes += size as u64;
        for &byte in bytes {
            match byte {
                b'\r' | b'\n' => {
                    comment = false;
                    if used != 0 {
                        row(&line[..used], ports, state, grid, &mut import)?;
                        used = 0;
                    }
                }
                b'!' => comment = true,
                _ if comment || (byte < 32 && byte != b'\t') => {}
                _ if used < line.len() => {
                    line[used] = byte;
                    used += 1;
                }
                _ => return Err(Error::Format),
            }
        }
    }
    if used != 0 {
        row(&line[..used], ports, state, grid, &mut import)?;
    }
    if state.count < MIN_POINTS {
        return Err(Error::Format);
    }
    Ok(())
}

fn validate_grid(state: &Pass, grid: &[[u8; 4]]) -> Result<(), Error> {
    let steps = u32::from(state.count - 1);
    let span = state.stop - state.start;
    let delta = span / steps;
    let rem = span % steps;
    for (index, stored) in grid.iter().take(steps as usize).enumerate().skip(1) {
        let index = index as u32;
        let nominal = state.start + delta * index + (steps / 2 + rem * index) / steps;
        if u32::from_le_bytes(*stored).abs_diff(nominal) > 1 {
            return Err(Error::Format);
        }
    }
    Ok(())
}

pub fn load(
    fs: &mut dyn OpenFile,
    size: u64,
    ports: Ports,
    max_points: u16,
    scratch: &mut Scratch,
    import: &mut dyn Import,
) -> Result<(), Error> {
    let (buf, tail) = scratch.split_at_mut(CHUNK);
    let (line, tail) = tail.split_at_mut(LINE);
    let line = &mut line[..LINE - 1];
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
