//! Error codes, open mode flags, and attribute constants matching FatFs `ff.h`.

/// FatFs operation errors (`FRESULT` codes `1..=19`) plus wrapper validation errors.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum FatError {
    DiskErr,
    IntErr,
    NotReady,
    NoFile,
    NoPath,
    InvalidName,
    Denied,
    Exist,
    InvalidObject,
    WriteProtected,
    InvalidDrive,
    NotEnabled,
    NoFilesystem,
    MkfsAborted,
    Timeout,
    Locked,
    NotEnoughCore,
    TooManyOpenFiles,
    InvalidParameter,
    MountInvalidated,
    AlreadyMounted,
    FileAlreadyOpen,
    Unknown(u32),
}

impl FatError {
    #[allow(clippy::unnecessary_cast)]
    pub(crate) const fn from_fresult(res: crate::sys::FatRc) -> Result<(), Self> {
        match res {
            0 => Ok(()),
            1 => Err(Self::DiskErr),
            2 => Err(Self::IntErr),
            3 => Err(Self::NotReady),
            4 => Err(Self::NoFile),
            5 => Err(Self::NoPath),
            6 => Err(Self::InvalidName),
            7 => Err(Self::Denied),
            8 => Err(Self::Exist),
            9 => Err(Self::InvalidObject),
            10 => Err(Self::WriteProtected),
            11 => Err(Self::InvalidDrive),
            12 => Err(Self::NotEnabled),
            13 => Err(Self::NoFilesystem),
            14 => Err(Self::MkfsAborted),
            15 => Err(Self::Timeout),
            16 => Err(Self::Locked),
            17 => Err(Self::NotEnoughCore),
            18 => Err(Self::TooManyOpenFiles),
            19 => Err(Self::InvalidParameter),
            other => Err(Self::Unknown(other as u32)),
        }
    }
}

/// Access and creation flags passed to `f_open`.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct OpenMode(pub u8);

impl OpenMode {
    pub const READ: Self = Self(0x01);
    pub const WRITE: Self = Self(0x02);
    pub const OPEN_EXISTING: Self = Self(0x00);
    pub const CREATE_NEW: Self = Self(0x04);
    pub const CREATE_ALWAYS: Self = Self(0x08);
    pub const OPEN_ALWAYS: Self = Self(0x10);
    pub const OPEN_APPEND: Self = Self(0x30);

    pub const READ_WRITE_CREATE_ALWAYS: Self = Self(0x01 | 0x02 | 0x08);
    pub const READ_WRITE_OPEN_ALWAYS: Self = Self(0x01 | 0x02 | 0x10);

    pub const fn union(self, other: Self) -> Self {
        Self(self.0 | other.0)
    }
}

/// Directory entry attributes (`FILINFO.fattrib`).
pub mod attr {
    pub const READ_ONLY: u8 = 0x01;
    pub const HIDDEN: u8 = 0x02;
    pub const SYSTEM: u8 = 0x04;
    pub const DIRECTORY: u8 = 0x10;
    pub const ARCHIVE: u8 = 0x20;
}

/// Pack broken-down date/time fields into FatFs `DWORD` timestamp format.
pub const fn pack_fattime(year: u16, month: u8, day: u8, hour: u8, minute: u8, second: u8) -> u32 {
    let yr = if year >= 1980 {
        (year - 1980) as u32
    } else {
        0
    };
    ((yr & 0x7F) << 25)
        | (((month as u32) & 0x0F) << 21)
        | (((day as u32) & 0x1F) << 16)
        | (((hour as u32) & 0x1F) << 11)
        | (((minute as u32) & 0x3F) << 5)
        | (((second as u32) >> 1) & 0x1F)
}
