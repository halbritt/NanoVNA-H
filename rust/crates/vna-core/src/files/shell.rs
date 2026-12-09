//! Back end for the SD console commands (main.c:3058–3128).

use super::{Entry, Error, FileSize, FileSystem, FsError, Open, Scratch, read_full};

pub fn list(
    fs: &mut dyn FileSystem,
    pattern: &[u8],
    entry: &mut dyn FnMut(&Entry) -> Result<(), Error>,
) -> Result<(), Error> {
    fs.mount()?;
    let mut result = Ok(());
    fs.walk_dir(Some(pattern), &mut |file| {
        result = entry(file);
        result.is_ok()
    })?;
    result
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum ReadMode {
    Legacy,
    Checked,
}

/// Stream the advertised file size in blocks of at most 512 bytes (C 7f646b9).
/// Report media errors only after closing the file. A stopped writer receives
/// no further blocks or status.
pub fn read(
    fs: &mut dyn FileSystem,
    name: &[u8],
    mode: ReadMode,
    scratch: &mut Scratch,
    transmit: &mut dyn FnMut(&[u8]) -> Result<(), Error>,
) -> Result<(), Error> {
    fs.mount()?;
    let mut oversized = false;
    let mut failed = false;
    let closed = fs
        .with_file(name, Open::Read, &mut |file, mut left| {
            if mode == ReadMode::Legacy {
                if left > FileSize::from(u32::MAX) {
                    oversized = true;
                    return Ok(());
                }
                transmit(&(left as u32).to_le_bytes())?;
            }
            while left != 0 {
                let count = left.min(512) as u16;
                let block = scratch
                    .get_mut(..usize::from(count))
                    .ok_or(Error::Scratch)?;
                if !failed && read_full(file, block).is_err() {
                    failed = true;
                    if mode == ReadMode::Checked {
                        break;
                    }
                    // All later blocks fit inside this zeroed prefix.
                    block.fill(0);
                }
                if mode == ReadMode::Checked {
                    transmit(&count.to_le_bytes())?;
                }
                transmit(block)?;
                left -= FileSize::from(count);
            }
            Ok(())
        })
        .map_err(|_| FsError::NoFile)?;
    closed.io?;
    let failed = failed || closed.close.is_err();
    match mode {
        ReadMode::Legacy if oversized => transmit(b"err: size\r\n"),
        ReadMode::Legacy if failed => transmit(b"err: read\r\n"),
        ReadMode::Legacy => Ok(()),
        ReadMode::Checked => transmit(&(if failed { u16::MAX } else { 0 }).to_le_bytes()),
    }
}

pub fn delete(fs: &mut dyn FileSystem, name: &[u8]) -> Result<(), FsError> {
    fs.mount()?;
    fs.unlink(name)
}
