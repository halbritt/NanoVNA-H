use crate::fmt::Arg;

use super::{
    backend::{DirectoryEntry, DisplayRead, ScreenRead, SdError, SdFiles},
    wire::{Error, Wire},
};

pub(super) fn list(
    files: &mut dyn SdFiles,
    wire: &mut Wire<'_>,
    pattern: &[u8],
) -> Result<(), Error> {
    match files.open_directory(pattern) {
        Ok(()) => (),
        Err(SdError::NoCard) => return wire.write(b"err: no card\r\n"),
        Err(_) => return Ok(()),
    };
    let mut result = Ok(());
    let mut entry = DirectoryEntry {
        name: [0; 32],
        size: 0,
    };
    while let Ok(true) = files.read_directory(&mut entry) {
        if entry.name[0] == 0 {
            break;
        }
        result = wire.print(
            b"%s %u\r\n",
            &[Arg::Str(&entry.name), Arg::Unsigned(entry.size)],
        );
        if result.is_err() || wire.reply_discarded() {
            break;
        }
    }
    let close = files.close_directory();
    result?;
    close.map_err(|_| Error::Storage)
}

pub(super) fn read(files: &mut dyn SdFiles, wire: &mut Wire<'_>, name: &[u8]) -> Result<(), Error> {
    let size = match files.open_file(name) {
        Ok(size) => size,
        Err(SdError::NoCard) => return wire.write(b"err: no card\r\n"),
        Err(_) => return wire.write(b"err: no file\r\n"),
    };
    let transfer = file_bytes(files, wire, size);
    let close = files.close_file();
    transfer?;
    close.map_err(|_| Error::Storage)
}

fn file_bytes(files: &mut dyn SdFiles, wire: &mut Wire<'_>, mut left: u32) -> Result<(), Error> {
    wire.write_word(left)?;
    let mut buffer = [0; 128];
    while left != 0 && !wire.reply_discarded() {
        let size = (left as usize).min(buffer.len());
        let got = files
            .read_file(buffer.get_mut(..size).ok_or(Error::Storage)?)
            .map_err(|_| Error::Storage)?;
        if got == 0 || got > size {
            return Err(Error::Storage);
        }
        wire.write(buffer.get(..got).ok_or(Error::Storage)?)?;
        left -= got as u32;
    }
    Ok(())
}

pub(super) fn delete(
    files: &mut dyn SdFiles,
    wire: &mut Wire<'_>,
    name: &[u8],
) -> Result<(), Error> {
    let result = match files.remove(name) {
        Ok(()) => &b"OK"[..],
        Err(SdError::NoCard) => return wire.write(b"err: no card\r\n"),
        Err(_) => &b"err"[..],
    };
    wire.print(b"delete: %s %s\r\n", &[Arg::Str(name), Arg::Str(result)])
}

pub(super) fn capture(
    display: &mut dyn DisplayRead,
    wire: &mut Wire<'_>,
    compressed: bool,
) -> Result<(), Error> {
    let view = display.capture().map_err(|_| Error::Display)?;
    if compressed {
        return compressed_capture(view, wire);
    }
    let (width, height) = view.dimensions();
    for y in 0..height {
        if wire.reply_discarded() {
            break;
        }
        let row = view.row(y).map_err(|_| Error::Display)?;
        if row.len() != usize::from(width) * 2 {
            return Err(Error::Display);
        }
        wire.write(row)?;
    }
    Ok(())
}

fn compressed_capture(view: &mut dyn ScreenRead, wire: &mut Wire<'_>) -> Result<(), Error> {
    let (width, height) = view.dimensions();
    if width > 480 {
        return Err(Error::Display);
    }
    let width_bytes = width.to_le_bytes();
    let height_bytes = height.to_le_bytes();
    wire.write(&[
        b'B',
        b'M',
        width_bytes[0],
        width_bytes[1],
        height_bytes[0],
        height_bytes[1],
        8,
        1,
        64,
        0,
    ])?;
    let palette = view.palette();
    let mut palette_bytes = [0; 64];
    let mut bytes = palette_bytes.as_mut_slice();
    for color in palette {
        let (value, rest) = core::mem::take(&mut bytes)
            .split_first_chunk_mut::<2>()
            .ok_or(Error::Display)?;
        *value = color.to_le_bytes();
        bytes = rest;
    }
    wire.write(&palette_bytes)?;
    let mut indices = [0u8; 480];
    let mut packed = [0u8; 484];
    for y in 0..height {
        if wire.reply_discarded() {
            break;
        }
        let row = view.row(y).map_err(|_| Error::Display)?;
        let width = usize::from(width);
        if row.len() != width * 2 {
            return Err(Error::Display);
        }
        for (slot, pair) in indices.iter_mut().zip(row.as_chunks::<2>().0) {
            let pixel = u16::from_le_bytes(*pair);
            *slot = palette
                .iter()
                .position(|&color| color == pixel)
                .unwrap_or(0) as u8;
        }
        let size = packbits(indices.get(..width).ok_or(Error::Display)?, &mut packed)?;
        wire.write(&(size as u16).to_le_bytes())?;
        wire.write(packed.get(..size).ok_or(Error::Display)?)?;
    }
    Ok(())
}

/// Reproduce the firmware's PackBits split: a run of two stays in a
/// preceding literal packet, while a run at a packet boundary can use RLE.
fn packbits(mut input: &[u8], output: &mut [u8]) -> Result<usize, Error> {
    let mut out = 0;
    let mut literal: Option<usize> = None;
    while let Some(&byte) = input.first() {
        let mut run = input.iter().take(128).take_while(|&&b| b == byte).count();
        if literal.is_some() && run < 3 {
            run = 1;
        }
        if run > 1 {
            let Some([tag, value]) = output.get_mut(out..out + 2) else {
                return Err(Error::Display);
            };
            *tag = (1i16 - run as i16) as u8;
            *value = byte;
            out += 2;
            literal = None;
        } else {
            let header = if let Some(header) = literal {
                header
            } else {
                let header = out;
                out += 1;
                header
            };
            *output.get_mut(out).ok_or(Error::Display)? = byte;
            *output.get_mut(header).ok_or(Error::Display)? = (out - header - 1) as u8;
            literal = (out - header < 128).then_some(header);
            out += 1;
        }
        input = input.get(run..).ok_or(Error::Display)?;
    }
    Ok(out)
}
