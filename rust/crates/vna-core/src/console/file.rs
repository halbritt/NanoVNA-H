use crate::{
    files::{packbits, shell::ReadMode},
    fmt::Arg,
};

use super::{
    backend::{DisplayRead, ScreenRead, SdError, SdFiles},
    wire::{Error, Wire},
};

pub(super) fn list(files: &mut dyn SdFiles, wire: &Wire<'_>, pattern: &[u8]) -> Result<(), Error> {
    let mut output = Ok(());
    let result = files.list(pattern, &mut |name, size| {
        if matches!(name.first(), None | Some(0)) {
            return false;
        }
        output = wire.print(b"%s %u\r\n", &[Arg::Str(name), Arg::Unsigned(size)]);
        output.is_ok() && !wire.reply_discarded()
    });
    output?;
    match result {
        Ok(()) | Err(SdError::NoFile) => Ok(()),
        Err(SdError::NoCard) => wire.write(b"err: no card\r\n"),
        Err(SdError::Io) => Err(Error::Storage),
    }
}

pub(super) fn read(
    files: &mut dyn SdFiles,
    wire: &Wire<'_>,
    name: &[u8],
    mode: ReadMode,
) -> Result<(), Error> {
    let mut output = Ok(());
    let result = files.read(name, mode, &mut |bytes| {
        output = wire.write(bytes);
        output.is_ok() && !wire.reply_discarded()
    });
    output?;
    match result {
        Ok(()) => Ok(()),
        Err(SdError::NoCard) => wire.write(b"err: no card\r\n"),
        Err(SdError::NoFile) => wire.write(b"err: no file\r\n"),
        Err(SdError::Io) => Err(Error::Storage),
    }
}

pub(super) fn delete(files: &mut dyn SdFiles, wire: &Wire<'_>, name: &[u8]) -> Result<(), Error> {
    let result = match files.remove(name) {
        Ok(()) => &b"OK"[..],
        Err(SdError::NoCard) => return wire.write(b"err: no card\r\n"),
        Err(_) => &b"err"[..],
    };
    wire.print(b"delete: %s %s\r\n", &[Arg::Str(name), Arg::Str(result)])
}

pub(super) fn capture(
    display: &mut dyn DisplayRead,
    wire: &Wire<'_>,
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
        let (row, _) = view.row(y).map_err(|_| Error::Display)?;
        if row.len() != usize::from(width) * 2 {
            return Err(Error::Display);
        }
        wire.write(row)?;
    }
    Ok(())
}

fn compressed_capture(view: &mut dyn ScreenRead, wire: &Wire<'_>) -> Result<(), Error> {
    const MAX_WIDTH: usize = 480;
    const PACKED_CAPACITY: usize = MAX_WIDTH + MAX_WIDTH.div_ceil(128) + 1;
    let (width, height) = view.dimensions();
    if usize::from(width) > MAX_WIDTH {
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
    let source_end = PACKED_CAPACITY + usize::from(width);
    for y in 0..height {
        if wire.reply_discarded() {
            break;
        }
        let (row, scratch) = view.row(y).map_err(|_| Error::Display)?;
        let width = usize::from(width);
        if row.len() != width * 2 {
            return Err(Error::Display);
        }
        let packed = scratch.get_mut(..source_end).ok_or(Error::Display)?;
        // Leave the unread indices beyond the largest possible output.
        let indices = packed.get_mut(PACKED_CAPACITY..).ok_or(Error::Display)?;
        for (slot, pair) in indices.iter_mut().zip(row.as_chunks::<2>().0) {
            let pixel = u16::from_le_bytes(*pair);
            *slot = palette
                .iter()
                .position(|&color| color == pixel)
                .unwrap_or(0) as u8;
        }
        let size =
            packbits::encode(packed, PACKED_CAPACITY..source_end).map_err(|_| Error::Display)?;
        wire.write(&(size as u16).to_le_bytes())?;
        wire.write(packed.get(..size).ok_or(Error::Display)?)?;
    }
    Ok(())
}
