//! Back end for the SD console commands (main.c:3058–3128).

use super::{Entry, Error, FileSystem, FsError, Open, Scratch};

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

/// The caller owns the console framing. Supply the advertised length first,
/// followed by each read. A read error can interrupt the binary transfer.
pub fn read(
    fs: &mut dyn FileSystem,
    name: &[u8],
    scratch: &mut Scratch,
    transmit: &mut dyn FnMut(&[u8]) -> Result<(), Error>,
) -> Result<(), Error> {
    fs.mount()?;
    // C prints the same message for all open failures after mounting.
    let result = fs
        .with_file(name, Open::Read, &mut |file, size| {
            transmit(&(size as u32).to_le_bytes())?;
            let buf = scratch.first_chunk_mut::<512>().ok_or(Error::Scratch)?;
            loop {
                let size = file.read(buf)?;
                if size == 0 {
                    return Ok(());
                }
                transmit(buf.get(..size).ok_or(Error::Read)?)?;
            }
        })
        .map_err(|_| FsError::NoFile)?;
    result.result()
}

pub fn delete(fs: &mut dyn FileSystem, name: &[u8]) -> Result<(), FsError> {
    fs.mount()?;
    fs.unlink(name)
}
