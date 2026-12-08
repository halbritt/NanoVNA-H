//! File formats and synchronous flows above FatFs (ui.c and main.c).

pub mod browser;
pub mod calibration;
pub mod image;
pub mod script;
pub mod shell;
pub mod touchstone;

use vna_hal::board;

pub const SCRATCH_BYTES: usize = board::H.workspace_bytes / 2;
pub type Scratch = [u8; SCRATCH_BYTES];
// FatFs/ffconf_{072,303}.h and FatFs/ff.h. FILINFO adds a byte for NUL.
pub const SAVE_NAME_BYTES: usize = 32;
pub const ENTRY_NAME_BYTES: usize = SAVE_NAME_BYTES + 1;

const _: () = {
    assert!(SCRATCH_BYTES == board::H4.workspace_bytes / 2);
};

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum FsError {
    NoCard,
    NoFile,
    Full,
    WriteProtected,
    Io,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Open {
    Read,
    Replace,
}

#[derive(Clone, Copy)]
pub struct Entry {
    pub name: [u8; ENTRY_NAME_BYTES],
    pub size: u64,
    pub directory: bool,
}

impl Entry {
    pub fn name(&self) -> &[u8] {
        self.name
            .split(|&byte| byte == 0)
            .next()
            .unwrap_or_default()
    }
}

/// File handle valid only during the volume operation.
pub trait OpenFile {
    fn read(&mut self, destination: &mut [u8]) -> Result<usize, FsError>;
    fn write(&mut self, source: &[u8]) -> Result<usize, FsError>;
    fn seek(&mut self, offset: u64) -> Result<(), FsError>;
    fn sync(&mut self) -> Result<(), FsError>;
}

pub struct ClosedFile {
    pub io: Result<(), Error>,
    pub close: Result<(), FsError>,
}

impl ClosedFile {
    fn result(self) -> Result<(), Error> {
        self.io.and(self.close.map_err(Error::Fs))
    }
}

/// The adapter holds the mounted FatFs objects separately from Scratch.
/// Paths are bytes in the FatFs code page with no trailing NUL.
pub trait FileSystem {
    fn mount(&mut self) -> Result<(), FsError>;
    /// Open the file, supply f_size and the temporary handle, then close it
    /// even after a callback failure. Detach the volume if close fails.
    fn with_file(
        &mut self,
        name: &[u8],
        mode: Open,
        operation: &mut dyn FnMut(&mut dyn OpenFile, u64) -> Result<(), Error>,
    ) -> Result<ClosedFile, FsError>;
    /// Visit entries in FatFs order and close the directory after EOF, read
    /// error, or the first false callback. None disables wildcard matching.
    fn walk_dir(
        &mut self,
        pattern: Option<&[u8]>,
        visit: &mut dyn FnMut(&Entry) -> bool,
    ) -> Result<(), FsError>;
    fn unlink(&mut self, name: &[u8]) -> Result<(), FsError>;
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Error {
    Fs(FsError),
    Read,
    Write,
    Format,
    PartialImport,
    Scratch,
    MissingChannel,
    Display,
}

impl From<FsError> for Error {
    fn from(error: FsError) -> Self {
        Self::Fs(error)
    }
}

pub(crate) fn read_full(fs: &mut dyn OpenFile, buf: &mut [u8]) -> Result<(), Error> {
    if fs.read(buf)? == buf.len() {
        Ok(())
    } else {
        Err(Error::Read)
    }
}

pub(crate) fn write_full(fs: &mut dyn OpenFile, buf: &[u8]) -> Result<(), Error> {
    if fs.write(buf)? == buf.len() {
        Ok(())
    } else {
        Err(Error::Write)
    }
}

/// Replace a file and run its writer before the FatFs close/flush.
pub fn create(
    fs: &mut dyn FileSystem,
    name: &[u8],
    writer: &mut dyn FnMut(&mut dyn OpenFile) -> Result<(), Error>,
) -> Result<(), Error> {
    fs.mount()?;
    fs.with_file(name, Open::Replace, &mut |file, _| writer(file))?
        .result()
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Kind {
    S1p,
    S2p,
    Bmp,
    Tiff,
    Cal,
    Bin,
    Cmd,
}

impl Kind {
    pub const fn extension(self) -> &'static [u8] {
        match self {
            Self::S1p => b"s1p",
            Self::S2p => b"s2p",
            Self::Bmp => b"bmp",
            Self::Tiff => b"tif",
            Self::Cal => b"cal",
            Self::Bin => b"bin",
            Self::Cmd => b"cmd",
        }
    }

    pub const fn screenshot(self) -> bool {
        matches!(self, Self::Bmp | Self::Tiff)
    }
}

#[derive(Clone, Copy)]
pub enum FileName<'a> {
    Manual(&'a [u8]),
    FatTime(u32),
    RtcBcd { date: u32, time: u32 },
}

pub trait NameClock {
    fn fat_time(&mut self) -> u32;
    fn time_bcd(&mut self) -> u32;
    fn date_bcd(&mut self) -> u32;
}

pub fn auto_name(clock: &mut dyn NameClock, long_names: bool) -> FileName<'static> {
    if long_names {
        let time = clock.time_bcd();
        let date = clock.date_bcd();
        FileName::RtcBcd { date, time }
    } else {
        FileName::FatTime(clock.fat_time())
    }
}

fn hex(output: &mut [u8], value: u32) {
    let digits = b"0123456789ABCDEF";
    let mut value = value;
    for byte in output.iter_mut().rev() {
        *byte = digits[(value & 15) as usize];
        value >>= 4;
    }
}

pub fn file_name<'a>(
    base: FileName<'_>,
    kind: Kind,
    output: &'a mut [u8; SAVE_NAME_BYTES],
) -> &'a [u8] {
    let limit = output.len() - 1;
    let n = match base {
        FileName::Manual(name) => {
            let name = name.splitn(2, |&byte| byte == 0).next().unwrap_or_default();
            let len = name.len().min(limit);
            output[..len].copy_from_slice(&name[..len]);
            len
        }
        FileName::FatTime(time) => {
            hex(&mut output[..8], time);
            8
        }
        FileName::RtcBcd { date, time } => {
            output[..4].copy_from_slice(b"VNA_");
            hex(&mut output[4..10], date);
            output[10] = b'_';
            hex(&mut output[11..17], time);
            17
        }
    };
    let mut end = n;
    for &byte in b".".iter().chain(kind.extension()) {
        if end >= limit {
            break;
        }
        output[end] = byte;
        end += 1;
    }
    output[end] = 0;
    &output[..end]
}

/// C writes the whole internal flash image in one f_write call.
pub fn dump_firmware(fs: &mut dyn OpenFile, flash: &[u8]) -> Result<(), Error> {
    write_full(fs, flash)
}
