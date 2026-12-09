use vna_fatfs::{DirectoryPattern, DiskBackend, FatError, OpenMode, attr};
use vna_hal::workspace::StorageWorkspace;

use super::{
    ClosedFile, Entry, Error, FileSize, FileSystem, FsError, Open, OpenFile, SCRATCH_BYTES,
    Scratch,
    script::{SCRIPT_BYTES, ScriptScratch},
};

const OBJECT_BYTES: usize = SCRATCH_BYTES - SCRIPT_BYTES - size_of::<DirectoryPattern>();

/// Run one file operation using the board's SD disk and the shared workspace.
/// The operation mounts on demand. Its directory and file operations share
/// that mount, which ends before the caller can borrow the workspace again.
pub fn with_fatfs<T>(
    storage: &mut StorageWorkspace<'_, SCRATCH_BYTES>,
    disk: &mut dyn DiskBackend,
    operation: impl FnOnce(&mut dyn FileSystem, &mut Scratch) -> T,
) -> T {
    with_script_fatfs(storage, disk, |fs, scratch, _| operation(fs, scratch))
}

/// Keep the script read and line buffers beside FATFS/FIL, leaving the entire
/// first half available for drawing between file reads.
pub fn with_script_fatfs<T>(
    storage: &mut StorageWorkspace<'_, SCRATCH_BYTES>,
    disk: &mut dyn DiskBackend,
    operation: impl FnOnce(&mut dyn FileSystem, &mut Scratch, &mut ScriptScratch) -> T,
) -> T {
    native::with_volume(storage, disk, operation)
}

/// The two Cortex-M images each retain one C FatFs configuration. A host
/// image can run either board, including its filename and exFAT rules.
pub fn with_board_fatfs<T>(
    board: &vna_hal::board::Capabilities,
    storage: &mut StorageWorkspace<'_, SCRATCH_BYTES>,
    disk: &mut dyn DiskBackend,
    operation: impl FnOnce(&mut dyn FileSystem, &mut Scratch, &mut ScriptScratch) -> T,
) -> T {
    #[cfg(not(target_os = "none"))]
    if board.long_filenames {
        return host_h4::with_volume(storage, disk, operation);
    }
    let _ = board;
    native::with_volume(storage, disk, operation)
}

mod native {
    use super::*;
    use vna_fatfs::{File, FileInfo, Volume};
    include!("fatfs/volume.rs");
}

#[cfg(not(target_os = "none"))]
mod host_h4 {
    use super::*;
    use vna_fatfs::f303::{File, FileInfo, Volume};
    include!("fatfs/volume.rs");
}

impl From<FatError> for FsError {
    fn from(error: FatError) -> Self {
        match error {
            FatError::NotReady => Self::NoCard,
            FatError::NoFile | FatError::NoPath => Self::NoFile,
            FatError::WriteProtected => Self::WriteProtected,
            _ => Self::Io,
        }
    }
}
