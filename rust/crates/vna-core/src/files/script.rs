//! The two C script readers have different read and line lengths.

use super::{Error, FileSystem, Open, OpenFile, Scratch};

pub const SCRIPT_BYTES: usize = 512 + 64;
pub type ScriptScratch = [u8; SCRIPT_BYTES];

/// The console adapter executes only commands marked CMD_RUN_IN_LOAD and
/// suppresses text for this execution. The line includes no trailing NUL. Draw
/// uses the full first workspace half while the open file and script buffers
/// occupy the other half. A drawing executor borrows SPI only inside this call.
pub trait ScriptExecutor {
    fn execute_quiet(&mut self, line: &mut [u8], draw: &mut Scratch);
}

fn stream(
    fs: &mut dyn OpenFile,
    buf: &mut [u8],
    line: &mut [u8],
    draw: &mut Scratch,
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
                    executor.execute_quiet(line.get_mut(..used).ok_or(Error::Read)?, draw);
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
        executor.execute_quiet(line.get_mut(..used).ok_or(Error::Read)?, draw);
    }
    Ok(())
}

/// The browser has already opened the selected .cmd file.
pub fn load_cmd(
    fs: &mut dyn OpenFile,
    scratch: &mut ScriptScratch,
    draw: &mut Scratch,
    executor: &mut dyn ScriptExecutor,
) -> Result<(), Error> {
    let (buf, rest) = scratch.split_at_mut(256);
    stream(
        fs,
        buf,
        rest.first_chunk_mut::<127>().ok_or(Error::Scratch)?,
        draw,
        executor,
    )
}

pub fn load_config(
    fs: &mut dyn FileSystem,
    scratch: &mut ScriptScratch,
    draw: &mut Scratch,
    executor: &mut dyn ScriptExecutor,
) -> Result<(), Error> {
    fs.mount()?;
    fs.with_file(b"config.ini", Open::Read, &mut |file, _| {
        let (buf, rest) = scratch.split_at_mut(512);
        stream(
            file,
            buf,
            rest.first_chunk_mut::<63>().ok_or(Error::Scratch)?,
            draw,
            executor,
        )
    })?
    .result()
}
