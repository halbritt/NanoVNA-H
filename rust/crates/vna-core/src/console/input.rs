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
            _ => {
                let Some(slot) = self.bytes.get_mut(self.len) else {
                    return Echo::None;
                };
                *slot = byte;
                self.len += 1;
                Echo::Byte(byte)
            }
        }
    }

    pub fn bytes(&self) -> &[u8] {
        self.bytes.get(..self.len).unwrap_or_default()
    }

    pub fn reset(&mut self) {
        self.len = 0;
    }
}

#[derive(Default)]
pub struct Tokens<'a> {
    pub name: &'a [u8],
    args: [&'a [u8]; ARGUMENTS],
    len: usize,
}

#[derive(Clone, Copy, Eq, PartialEq)]
pub struct TooManyArguments;

impl<'a> Tokens<'a> {
    pub fn parse(&mut self, mut line: &'a [u8]) -> Result<bool, TooManyArguments> {
        self.len = 0;
        line = until(line, 0, 0);
        let Some(name) = token(&mut line) else {
            self.name = b"";
            return Ok(false);
        };
        self.name = name;
        while let Some(value) = token(&mut line) {
            *self.args.get_mut(self.len).ok_or(TooManyArguments)? = value;
            self.len += 1;
        }
        Ok(true)
    }

    pub fn args(&self) -> &[&'a [u8]] {
        self.args.get(..self.len).unwrap_or_default()
    }
}

fn until(bytes: &[u8], first: u8, second: u8) -> &[u8] {
    let end = bytes
        .iter()
        .position(|&byte| byte == first || byte == second);
    end.and_then(|end| bytes.get(..end)).unwrap_or(bytes)
}

fn token<'a>(line: &mut &'a [u8]) -> Option<&'a [u8]> {
    while let Some((b' ' | b'\t', rest)) = line.split_first() {
        *line = rest;
    }
    let (&first, rest) = line.split_first()?;
    let value = if first == b'"' {
        *line = rest;
        until(line, b'"', b'"')
    } else {
        until(line, b' ', b'\t')
    };
    *line = line.get(value.len() + 1..).unwrap_or_default();
    Some(value)
}

#[inline(never)]
pub(super) fn keyword(token: &[u8], items: &[u8]) -> Option<u8> {
    items
        .split(|&byte| byte == b'|')
        .position(|word| word == token)
        .map(|index| index as u8)
}
