//! Wire input framing and number parsing from main.c and common.c.

pub const LINE_BYTES: usize = 64;
pub const ARGUMENTS: usize = 4;

pub struct Line {
    bytes: [u8; LINE_BYTES - 1],
    len: usize,
}

#[derive(Clone, Copy, Eq, PartialEq)]
pub enum Echo {
    None,
    Byte(u8),
    Erase,
    Complete,
}

impl Default for Line {
    fn default() -> Self {
        Self {
            bytes: [0; LINE_BYTES - 1],
            len: 0,
        }
    }
}

impl Line {
    pub fn push(&mut self, byte: u8) -> Echo {
        match byte {
            0x08 | 0x7f if self.len != 0 => {
                self.len -= 1;
                Echo::Erase
            }
            0x08 | 0x7f => Echo::None,
            b'\r' => Echo::Complete,
            0..=0x1f => Echo::None,
            _ if self.len == self.bytes.len() => Echo::None,
            _ => {
                self.bytes[self.len] = byte;
                self.len += 1;
                Echo::Byte(byte)
            }
        }
    }

    pub fn bytes(&self) -> &[u8] {
        &self.bytes[..self.len]
    }

    pub fn reset(&mut self) {
        self.len = 0;
    }
}

pub struct Tokens<'a> {
    pub name: &'a [u8],
    args: [&'a [u8]; ARGUMENTS],
    len: usize,
}

#[derive(Clone, Copy, Eq, PartialEq)]
pub struct TooManyArguments;

impl<'a> Tokens<'a> {
    pub fn parse(mut line: &'a [u8]) -> Result<Option<Self>, TooManyArguments> {
        line = until(line, |byte| byte == 0);
        let Some(name) = token(&mut line) else {
            return Ok(None);
        };
        let mut args = [&b""[..]; ARGUMENTS];
        let mut len = 0;
        while let Some(value) = token(&mut line) {
            *args.get_mut(len).ok_or(TooManyArguments)? = value;
            len += 1;
        }
        Ok(Some(Self { name, args, len }))
    }

    pub fn args(&self) -> &[&'a [u8]] {
        &self.args[..self.len]
    }
}

fn until(bytes: &[u8], delimiter: impl Fn(u8) -> bool) -> &[u8] {
    &bytes[..bytes
        .iter()
        .position(|&b| delimiter(b))
        .unwrap_or(bytes.len())]
}

fn token<'a>(line: &mut &'a [u8]) -> Option<&'a [u8]> {
    while matches!(line.first(), Some(b' ' | b'\t')) {
        *line = &line[1..];
    }
    let quoted = *line.first()? == b'"';
    if quoted {
        *line = &line[1..];
    }
    let value = until(line, |byte| {
        if quoted {
            byte == b'"'
        } else {
            byte == b' ' || byte == b'\t'
        }
    });
    *line = line.get(value.len() + 1..).unwrap_or_default();
    Some(value)
}

pub(super) fn keyword(token: &[u8], items: &[&[u8]]) -> Option<u8> {
    items
        .iter()
        .position(|&word| word == token)
        .map(|index| index as u8)
}

pub(super) fn signed(input: &[u8]) -> i32 {
    let negative = input.starts_with(b"-");
    let input = input.strip_prefix(b"-").unwrap_or(input);
    let input = input.strip_prefix(b"+").unwrap_or(input);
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

pub(super) fn unsigned(input: &[u8]) -> u32 {
    let input = input.strip_prefix(b"+").unwrap_or(input);
    let (radix, input) = if let Some(rest) = input.strip_prefix(b"0x") {
        (16, rest)
    } else if let Some(rest) = input.strip_prefix(b"0o") {
        (8, rest)
    } else if let Some(rest) = input.strip_prefix(b"0b") {
        (2, rest)
    } else {
        (10, input)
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

pub(super) fn float(input: &[u8]) -> f32 {
    let negative = input.starts_with(b"-");
    let mut rest = input
        .strip_prefix(b"-")
        .or_else(|| input.strip_prefix(b"+"))
        .unwrap_or(input);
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
            let negative = suffix.starts_with(b"-");
            let suffix = suffix
                .strip_prefix(b"-")
                .or_else(|| suffix.strip_prefix(b"+"))
                .unwrap_or(suffix);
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
