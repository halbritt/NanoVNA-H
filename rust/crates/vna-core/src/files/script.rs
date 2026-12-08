//! The two C script readers have different read and line lengths.

use super::{Error, FileSystem, Open, OpenFile, Scratch};

/// The console adapter executes only commands marked CMD_RUN_IN_LOAD and
/// suppresses text for this execution. The line includes no trailing NUL.
pub trait ScriptExecutor {
    fn execute_quiet(&mut self, line: &mut [u8]);
}

fn stream(
    fs: &mut dyn OpenFile,
    buf: &mut [u8],
    line: &mut [u8],
    executor: &mut dyn ScriptExecutor,
) -> Result<(), Error> {
    let mut used = 0;
    loop {
        let count = fs.read(buf)?;
        let bytes = buf.get(..count).ok_or(Error::Read)?;
        if bytes.is_empty() {
            break;
        }
        for &byte in bytes {
            match byte {
                b'\r' | b'\n' if used > 0 => {
                    executor.execute_quiet(line.get_mut(..used).ok_or(Error::Read)?);
                    used = 0;
                }
                0..=31 => {}
                _ => {
                    if let Some(next) = line.get_mut(used) {
                        *next = byte;
                        used += 1;
                    }
                }
            }
        }
    }
    if used != 0 {
        executor.execute_quiet(line.get_mut(..used).ok_or(Error::Read)?);
    }
    Ok(())
}

/// The browser has already opened the selected .cmd file.
pub fn load_cmd(
    fs: &mut dyn OpenFile,
    scratch: &mut Scratch,
    executor: &mut dyn ScriptExecutor,
) -> Result<(), Error> {
    let (buf, rest) = scratch.split_at_mut(256);
    stream(
        fs,
        buf,
        rest.first_chunk_mut::<127>().ok_or(Error::Scratch)?,
        executor,
    )
}

pub fn load_config(
    fs: &mut dyn FileSystem,
    scratch: &mut Scratch,
    executor: &mut dyn ScriptExecutor,
) -> Result<(), Error> {
    fs.mount()?;
    fs.with_file(b"config.ini", Open::Read, &mut |file, _| {
        let (buf, rest) = scratch.split_at_mut(512);
        stream(
            file,
            buf,
            rest.first_chunk_mut::<63>().ok_or(Error::Scratch)?,
            executor,
        )
    })?
    .result()
}
