//! NanoVNA BMP V4 and one-strip TIFF screenshots.

use super::{Error, FileSystem, Kind, OpenFile, Scratch, create, read_full, write_full};

const BMP_HEADER: usize = 122;
const TIFF_HEADER: usize = 104;
const RGB_START: usize = 128;

#[derive(Clone, Copy)]
pub enum Panel {
    H,
    H4,
}

impl Panel {
    fn dimensions(self) -> (usize, usize) {
        match self {
            Self::H => (320, 240),
            Self::H4 => (480, 320),
        }
    }
}

/// Rows use the display's RGB565 wire byte order (most significant byte first).
pub trait Screen {
    fn prepare_save(&mut self) {}
    fn read_row(&mut self, y: u16, row: &mut [u8]) -> Result<(), Error>;
    fn draw_row(&mut self, y: u16, row: &[u8]) -> Result<(), Error>;
    fn progress(&mut self, _y: u16) {}
    fn label(&mut self, _name: &[u8]) {}
}

const fn put16<const N: usize>(header: &mut [u8; N], offset: usize, value: u16) {
    let bytes = value.to_le_bytes();
    header[offset] = bytes[0];
    header[offset + 1] = bytes[1];
}

const fn put32<const N: usize>(header: &mut [u8; N], offset: usize, value: u32) {
    put16(header, offset, value as u16);
    put16(header, offset + 2, (value >> 16) as u16);
}

fn read16(input: &[u8], offset: usize) -> u16 {
    u16::from_le_bytes([input[offset], input[offset + 1]])
}

const fn bmp_header(width: u32, height: u32) -> [u8; BMP_HEADER] {
    let pixels = width * height * 2;
    let mut header = [0; BMP_HEADER];
    header[0] = b'B';
    header[1] = b'M';
    put32(&mut header, 2, pixels + BMP_HEADER as u32);
    put32(&mut header, 10, BMP_HEADER as u32);
    put32(&mut header, 14, 108);
    put32(&mut header, 18, width);
    put32(&mut header, 22, height);
    put16(&mut header, 26, 1);
    put16(&mut header, 28, 16);
    put32(&mut header, 30, 3);
    put32(&mut header, 34, pixels);
    put32(&mut header, 38, 0x0ec4);
    put32(&mut header, 42, 0x0ec4);
    put32(&mut header, 54, 0xf800);
    put32(&mut header, 58, 0x07e0);
    put32(&mut header, 62, 0x001f);
    put32(&mut header, 70, u32::from_le_bytes(*b"BGRs"));
    header
}

const fn tiff_header(width: u32, height: u32) -> [u8; TIFF_HEADER] {
    let mut header = [0; TIFF_HEADER];
    put16(&mut header, 0, 0x4949);
    put16(&mut header, 2, 42);
    put32(&mut header, 4, 8);
    put16(&mut header, 8, 7);
    let entries = [
        (0x100, 3, 1, width),
        (0x101, 3, 1, height),
        (0x102, 3, 3, 98),
        (0x103, 3, 1, 0x8005),
        (0x106, 3, 1, 2),
        (0x111, 4, 1, TIFF_HEADER as u32),
        (0x115, 3, 1, 3),
    ];
    let mut i = 0;
    while i < entries.len() {
        let (tag, kind, count, value) = entries[i];
        let offset = 10 + 12 * i;
        put16(&mut header, offset, tag);
        put16(&mut header, offset + 2, kind);
        put32(&mut header, offset + 4, count);
        put32(&mut header, offset + 8, value);
        i += 1;
    }
    put16(&mut header, 98, 8);
    put16(&mut header, 100, 8);
    put16(&mut header, 102, 8);
    header
}

const H_BMP: [u8; BMP_HEADER] = bmp_header(320, 240);
const H4_BMP: [u8; BMP_HEADER] = bmp_header(480, 320);
const H_TIFF: [u8; TIFF_HEADER] = tiff_header(320, 240);
const H4_TIFF: [u8; TIFF_HEADER] = tiff_header(480, 320);

pub fn save(
    fs: &mut dyn FileSystem,
    name: &[u8],
    kind: Kind,
    panel: Panel,
    scratch: &mut Scratch,
    screen: &mut dyn Screen,
) -> Result<(), Error> {
    if !kind.screenshot() {
        return Err(Error::Format);
    }
    screen.prepare_save();
    create(fs, name, &mut |fs| match kind {
        Kind::Bmp => save_bmp(fs, panel, scratch, screen),
        _ => save_tiff(fs, panel, scratch, screen),
    })
}

fn save_bmp(
    fs: &mut dyn OpenFile,
    panel: Panel,
    scratch: &mut Scratch,
    screen: &mut dyn Screen,
) -> Result<(), Error> {
    let (width, height) = panel.dimensions();
    let header = match panel {
        Panel::H => &H_BMP,
        Panel::H4 => &H4_BMP,
    };
    write_full(fs, header)?;
    let row = &mut scratch[..width * 2];
    for y in (0..height as u16).rev() {
        screen.read_row(y, row)?;
        for pair in row.chunks_exact_mut(2) {
            pair.swap(0, 1);
        }
        let result = write_full(fs, row);
        screen.progress(y);
        result?;
    }
    Ok(())
}

fn save_tiff(
    fs: &mut dyn OpenFile,
    panel: Panel,
    scratch: &mut Scratch,
    screen: &mut dyn Screen,
) -> Result<(), Error> {
    let (width, height) = panel.dimensions();
    let header = match panel {
        Panel::H => &H_TIFF,
        Panel::H4 => &H4_TIFF,
    };
    write_full(fs, header)?;
    for y in 0..height as u16 {
        screen.read_row(y, &mut scratch[..width * 2])?;
        for x in (0..width).rev() {
            let color = u16::from_be_bytes([scratch[2 * x], scratch[2 * x + 1]]);
            let output = RGB_START + x * 3;
            scratch[output] = (color >> 8) as u8 & 0xf8;
            scratch[output + 1] = (color >> 3) as u8 & 0xfc;
            scratch[output + 2] = (color << 3) as u8 & 0xf8;
        }
        let len = packbits(scratch, width * 3);
        let result = write_full(fs, &scratch[..len]);
        screen.progress(y);
        result?;
    }
    Ok(())
}

/// C common.c:207 uses zero as the literal-packet sentinel. As a result the
/// first packet, whose header is also at zero, completes after its first byte.
fn packbits(scratch: &mut Scratch, bytes: usize) -> usize {
    let mut input = RGB_START;
    let end = input + bytes;
    let mut output = 0;
    let mut header = 0;
    while input < end {
        let available = (end - input).min(128);
        let byte = scratch[input];
        input += 1;
        let mut repeats = 0;
        while repeats + 1 < available && scratch[input + repeats] == byte {
            repeats += 1;
        }
        if header != 0 && repeats < 2 {
            repeats = 0;
        } else if header == 0 || repeats != 0 {
            header = output;
            output += 1;
        }
        scratch[output] = byte;
        output += 1;
        if repeats != 0 {
            input += repeats;
            scratch[header] = 0u8.wrapping_sub(repeats as u8);
        } else {
            scratch[header] = (output - header - 2) as u8;
            if scratch[header] < 127 {
                continue;
            }
        }
        header = 0;
    }
    output
}

pub fn load(
    fs: &mut dyn OpenFile,
    name: &[u8],
    kind: Kind,
    panel: Panel,
    scratch: &mut Scratch,
    screen: &mut dyn Screen,
) -> Result<(), Error> {
    let (width, height) = panel.dimensions();
    match kind {
        Kind::Bmp => {
            let header = &mut scratch[..BMP_HEADER];
            read_full(fs, header).map_err(|_| Error::Format)?;
            if read16(header, 18) as usize != width
                || read16(header, 22) as usize != height
                || read16(header, 28) != 16
            {
                return Err(Error::Format);
            }
            let row = &mut scratch[..width * 2];
            for y in (0..height as u16).rev() {
                read_full(fs, row).map_err(|_| Error::Format)?;
                for pair in row.chunks_exact_mut(2) {
                    pair.swap(0, 1);
                }
                screen.draw_row(y, row)?;
            }
        }
        Kind::Tiff => {
            let header = &mut scratch[..TIFF_HEADER];
            read_full(fs, header).map_err(|_| Error::Format)?;
            if read16(header, 0) != 0x4949
                || read16(header, 18) as usize != width
                || read16(header, 30) as usize != height
                || read16(header, 54) != 0x8005
            {
                return Err(Error::Format);
            }
            let row = &mut scratch[..width * 3];
            for y in 0..height as u16 {
                let mut offset = 0;
                while offset < row.len() {
                    let mut tag = [0; 2];
                    read_full(fs, &mut tag).map_err(|_| Error::Format)?;
                    let count = tag[0] as i8;
                    row[offset] = tag[1];
                    offset += 1;
                    let end = offset + usize::from(count.unsigned_abs());
                    let rest = row.get_mut(offset..end).ok_or(Error::Format)?;
                    if count > 0 {
                        read_full(fs, rest).map_err(|_| Error::Format)?;
                    } else {
                        rest.fill(tag[1]);
                    }
                    offset = end;
                }
                for x in 0..width {
                    let (r, g, b) = (row[x * 3], row[x * 3 + 1], row[x * 3 + 2]);
                    let pixel = (u16::from(r & 0xf8) << 8)
                        | (u16::from(g & 0xfc) << 3)
                        | (u16::from(b) >> 3);
                    let bytes = pixel.to_be_bytes();
                    row[x * 2] = bytes[0];
                    row[x * 2 + 1] = bytes[1];
                }
                screen.draw_row(y, &row[..width * 2])?;
            }
        }
        _ => return Err(Error::Format),
    }
    screen.label(name);
    Ok(())
}
