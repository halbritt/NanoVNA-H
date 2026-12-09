//! File formats and synchronous flows above FatFs (ui.c and main.c).

pub mod browser;
pub mod calibration;
#[cfg(any(feature = "screenshot-bmp", feature = "screenshot-tiff"))]
pub mod image;
pub(crate) mod packbits;
pub mod script;
pub mod shell;
pub mod touchstone;

mod fatfs;
pub use fatfs::{with_board_fatfs, with_fatfs, with_script_fatfs};

use vna_hal::board;

pub const SCRATCH_BYTES: usize = board::H.workspace_bytes / 2;
pub type Scratch = [u8; SCRATCH_BYTES];
// FatFs/ffconf_{072,303}.h and FatFs/ff.h. FILINFO adds a byte for NUL.
pub const SAVE_NAME_BYTES: usize = 32;
#[cfg(all(target_os = "none", target_arch = "arm", target_abi = "eabi"))]
pub const ENTRY_NAME_BYTES: usize = 13;
#[cfg(not(all(target_os = "none", target_arch = "arm", target_abi = "eabi")))]
pub const ENTRY_NAME_BYTES: usize = SAVE_NAME_BYTES + 1;

// FatFs uses DWORD on H, and QWORD on H4 where FF_FS_EXFAT is enabled.
#[cfg(all(target_os = "none", target_arch = "arm", target_abi = "eabi"))]
pub type FileSize = u32;
#[cfg(not(all(target_os = "none", target_arch = "arm", target_abi = "eabi")))]
pub type FileSize = u64;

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
    pub size: FileSize,
    pub directory: bool,
}

impl Entry {
    pub const fn empty() -> Self {
        Self {
            name: [0; ENTRY_NAME_BYTES],
            size: 0,
            directory: false,
        }
    }

    pub fn name(&self) -> &[u8] {
        let length = self
            .name
            .iter()
            .position(|&byte| byte == 0)
            .unwrap_or(ENTRY_NAME_BYTES);
        self.name.get(..length).unwrap_or_default()
    }
}

/// File handle valid only during the volume operation.
pub trait OpenFile {
    fn read(&mut self, destination: &mut [u8]) -> Result<usize, FsError>;
    fn write(&mut self, source: &[u8]) -> Result<usize, FsError>;
    /// T09b only seeks within the first 4 GiB. On H4 the adapter widens the
    /// offset to FatFs's exFAT type.
    fn seek(&mut self, offset: u32) -> Result<(), FsError>;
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
        operation: &mut dyn FnMut(&mut dyn OpenFile, FileSize) -> Result<(), Error>,
    ) -> Result<ClosedFile, FsError>;
    /// Visit entries in FatFs order and close the directory after EOF, read
    /// error, or the first false callback. None disables wildcard matching.
    fn walk_dir(
        &mut self,
        pattern: Option<&[u8]>,
        visit: &mut dyn FnMut(&Entry) -> bool,
    ) -> Result<(), FsError>;
    /// C's browser retains a partial page on a read or close failure after open.
    fn walk_browser_dir(&mut self, visit: &mut dyn FnMut(&Entry) -> bool) -> Result<(), FsError> {
        self.walk_dir(None, visit)
    }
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
#[repr(u8)]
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
    pub const fn extension(self) -> &'static [u8; 3] {
        const EXTENSIONS: [[u8; 3]; 7] = [
            *b"s1p", *b"s2p", *b"bmp", *b"tif", *b"cal", *b"bin", *b"cmd",
        ];
        &EXTENSIONS[self as usize]
    }

    pub const fn screenshot(self) -> bool {
        (cfg!(feature = "screenshot-bmp") && matches!(self, Self::Bmp))
            || (cfg!(feature = "screenshot-tiff") && matches!(self, Self::Tiff))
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
        FileName::Manual(name) => output
            .get_mut(..limit)
            .unwrap_or_default()
            .iter_mut()
            .zip(name.iter().take_while(|&&byte| byte != 0))
            .fold(0, |count, (slot, &byte)| {
                *slot = byte;
                count + 1
            }),
        FileName::FatTime(time) => {
            hex(output.get_mut(..8).unwrap_or_default(), time);
            8
        }
        FileName::RtcBcd { date, time } => {
            if let Some(prefix) = output.first_chunk_mut::<4>() {
                *prefix = *b"VNA_";
            }
            hex(output.get_mut(4..10).unwrap_or_default(), date);
            output[10] = b'_';
            hex(output.get_mut(11..17).unwrap_or_default(), time);
            17
        }
    };
    let end = (n + 4).min(limit);
    if let Some(suffix) = output.get_mut(n..=end) {
        if let Some((nul, remainder)) = suffix.split_last_mut() {
            for (dst, &byte) in remainder
                .iter_mut()
                .zip(b".".iter().chain(kind.extension()))
            {
                *dst = byte;
            }
            *nul = 0;
        }
    }
    output.get(..end).unwrap_or_default()
}

/// C writes the whole internal flash image in one f_write call.
pub fn dump_firmware(fs: &mut dyn OpenFile, flash: &[u8]) -> Result<(), Error> {
    write_full(fs, flash)
}
