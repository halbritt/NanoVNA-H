//! NanoVNA BMP V4 and one-strip TIFF screenshots.

use super::{Error, FileSystem, Kind, OpenFile, Scratch, create, read_full, write_full};

const BMP_HEADER: usize = 122;
const TIFF_HEADER: usize = 104;
const RGB_START: usize = 128;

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

#[inline]
fn read16(input: &[u8], offset: usize) -> Option<u16> {
    Some(u16::from_le_bytes(*input.get(offset..)?.first_chunk()?))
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

#[derive(Clone, Copy)]
pub struct Panel {
    width: u16,
    height: u16,
    bmp: &'static [u8; BMP_HEADER],
    tiff: &'static [u8; TIFF_HEADER],
}

impl Panel {
    pub const H: Self = Self {
        width: 320,
        height: 240,
        bmp: &H_BMP,
        tiff: &H_TIFF,
    };
    pub const H4: Self = Self {
        width: 480,
        height: 320,
        bmp: &H4_BMP,
        tiff: &H4_TIFF,
    };
}

type ImageFlow = fn(&mut dyn OpenFile, &Panel, &mut Scratch, &mut dyn Screen) -> Result<(), Error>;

struct Codec {
    save: ImageFlow,
    load: ImageFlow,
}

const BMP: Codec = Codec {
    save: save_bmp,
    load: load_bmp,
};
const TIFF: Codec = Codec {
    save: save_tiff,
    load: load_tiff,
};

fn codec(kind: Kind) -> Result<&'static Codec, Error> {
    match kind {
        Kind::Bmp => Ok(&BMP),
        Kind::Tiff => Ok(&TIFF),
        _ => Err(Error::Format),
    }
}

pub fn save(
    fs: &mut dyn FileSystem,
    name: &[u8],
    kind: Kind,
    panel: &Panel,
    scratch: &mut Scratch,
    screen: &mut dyn Screen,
) -> Result<(), Error> {
    let writer = codec(kind)?.save;
    screen.prepare_save();
    create(fs, name, &mut |fs| writer(fs, panel, scratch, screen))
}

fn swap_row(row: &mut [u8]) {
    for [high, low] in row.as_chunks_mut::<2>().0 {
        core::mem::swap(high, low);
    }
}

fn save_bmp(
    fs: &mut dyn OpenFile,
    panel: &Panel,
    scratch: &mut Scratch,
    screen: &mut dyn Screen,
) -> Result<(), Error> {
    write_full(fs, panel.bmp)?;
    let row = scratch
        .get_mut(..usize::from(panel.width) * 2)
        .ok_or(Error::Scratch)?;
    for y in (0..panel.height).rev() {
        screen.read_row(y, row)?;
        swap_row(row);
        let result = write_full(fs, row);
        screen.progress(y);
        result?;
    }
    Ok(())
}

fn save_tiff(
    fs: &mut dyn OpenFile,
    panel: &Panel,
    scratch: &mut Scratch,
    screen: &mut dyn Screen,
) -> Result<(), Error> {
    let width = usize::from(panel.width);
    write_full(fs, panel.tiff)?;
    for y in 0..panel.height {
        screen.read_row(y, scratch.get_mut(..width * 2).ok_or(Error::Scratch)?)?;
        for x in (0..width).rev() {
            let pixel = scratch
                .get(2 * x..2 * x + 2)
                .and_then(<[u8]>::first_chunk)
                .ok_or(Error::Scratch)?;
            let color = u16::from_be_bytes(*pixel);
            let output = RGB_START + x * 3;
            let rgb = scratch
                .get_mut(output..output + 3)
                .and_then(<[u8]>::first_chunk_mut)
                .ok_or(Error::Scratch)?;
            *rgb = [
                (color >> 8) as u8 & 0xf8,
                (color >> 3) as u8 & 0xfc,
                (color << 3) as u8 & 0xf8,
            ];
        }
        let len = packbits(scratch, width * 3)?;
        let result = write_full(fs, scratch.get(..len).ok_or(Error::Scratch)?);
        screen.progress(y);
        result?;
    }
    Ok(())
}

/// C common.c:207 uses zero as the literal-packet sentinel. As a result the
/// first packet, whose header is also at zero, completes after its first byte.
fn packbits(scratch: &mut Scratch, bytes: usize) -> Result<usize, Error> {
    let mut input = RGB_START;
    let end = input + bytes;
    let mut output = 0;
    let mut header = 0;
    while input < end {
        let (byte, suffix) = scratch
            .get(input..end)
            .and_then(<[u8]>::split_first)
            .ok_or(Error::Scratch)?;
        let byte = *byte;
        input += 1;
        let mut repeats = suffix
            .iter()
            .take(127)
            .take_while(|&&next| next == byte)
            .count();
        if header != 0 && repeats < 2 {
            repeats = 0;
        } else if header == 0 || repeats != 0 {
            header = output;
            output += 1;
        }
        *scratch.get_mut(output).ok_or(Error::Scratch)? = byte;
        output += 1;
        let size = scratch.get_mut(header).ok_or(Error::Scratch)?;
        if repeats != 0 {
            input += repeats;
            *size = 0u8.wrapping_sub(repeats as u8);
        } else {
            *size = (output - header - 2) as u8;
            if *size < 127 {
                continue;
            }
        }
        header = 0;
    }
    Ok(output)
}

pub fn load(
    fs: &mut dyn OpenFile,
    name: &[u8],
    kind: Kind,
    panel: &Panel,
    scratch: &mut Scratch,
    screen: &mut dyn Screen,
) -> Result<(), Error> {
    let reader = codec(kind)?.load;
    reader(fs, panel, scratch, screen)?;
    screen.label(name);
    Ok(())
}

fn load_bmp(
    fs: &mut dyn OpenFile,
    panel: &Panel,
    scratch: &mut Scratch,
    screen: &mut dyn Screen,
) -> Result<(), Error> {
    let header = scratch
        .first_chunk_mut::<BMP_HEADER>()
        .ok_or(Error::Scratch)?;
    read_image(fs, header)?;
    if read16(header, 18) != Some(panel.width)
        || read16(header, 22) != Some(panel.height)
        || read16(header, 28) != Some(16)
    {
        return Err(Error::Format);
    }
    let row = scratch
        .get_mut(..usize::from(panel.width) * 2)
        .ok_or(Error::Scratch)?;
    for y in (0..panel.height).rev() {
        read_image(fs, row)?;
        swap_row(row);
        screen.draw_row(y, row)?;
    }
    Ok(())
}

fn load_tiff(
    fs: &mut dyn OpenFile,
    panel: &Panel,
    scratch: &mut Scratch,
    screen: &mut dyn Screen,
) -> Result<(), Error> {
    let header = scratch
        .first_chunk_mut::<TIFF_HEADER>()
        .ok_or(Error::Scratch)?;
    read_image(fs, header)?;
    if read16(header, 0) != Some(0x4949)
        || read16(header, 18) != Some(panel.width)
        || read16(header, 30) != Some(panel.height)
        || read16(header, 54) != Some(0x8005)
    {
        return Err(Error::Format);
    }
    let width = usize::from(panel.width);
    let row = scratch.get_mut(..width * 3).ok_or(Error::Scratch)?;
    for y in 0..panel.height {
        let mut remaining = &mut *row;
        while let Some((first, tail)) = remaining.split_first_mut() {
            let mut tag = [0; 2];
            read_image(fs, &mut tag)?;
            let [count, byte] = tag;
            let count = count as i8;
            *first = byte;
            let (rest, next) = tail
                .split_at_mut_checked(usize::from(count.unsigned_abs()))
                .ok_or(Error::Format)?;
            if count > 0 {
                read_image(fs, rest)?;
            } else {
                rest.fill(byte);
            }
            remaining = next;
        }
        for x in 0..width {
            let input = x * 3;
            let &[r, g, b] = row
                .get(input..input + 3)
                .and_then(<[u8]>::first_chunk)
                .ok_or(Error::Scratch)?;
            let pixel =
                (u16::from(r & 0xf8) << 8) | (u16::from(g & 0xfc) << 3) | (u16::from(b) >> 3);
            let output = x * 2;
            let pair = row
                .get_mut(output..output + 2)
                .and_then(<[u8]>::first_chunk_mut)
                .ok_or(Error::Scratch)?;
            *pair = pixel.to_be_bytes();
        }
        screen.draw_row(y, row.get(..width * 2).ok_or(Error::Scratch)?)?;
    }
    Ok(())
}

fn read_image(fs: &mut dyn OpenFile, buf: &mut [u8]) -> Result<(), Error> {
    read_full(fs, buf).map_err(|_| Error::Format)
}
