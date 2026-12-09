use vna_fatfs::{DiskBackend, FatError, File, FileInfo, OpenMode, Volume, attr};
use vna_hal::workspace::StorageWorkspace;

use super::{
    ClosedFile, Entry, Error, FileSize, FileSystem, FsError, Open, OpenFile, SCRATCH_BYTES,
    Scratch,
    script::{SCRIPT_BYTES, ScriptScratch},
};

const OBJECT_BYTES: usize = SCRATCH_BYTES - SCRIPT_BYTES;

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
    let (scratch, second_half) = storage.parts();
    let (objects, script) = second_half.split_at_mut(OBJECT_BYTES);
    let objects = objects.try_into().unwrap();
    let script = script.try_into().unwrap();
    let mut fs = FatFs {
        objects: Some(objects),
        volume: None,
        disk,
    };
    operation(&mut fs, scratch, script)
}

struct FatFs<'w, 'd> {
    objects: Option<&'w mut [u8; OBJECT_BYTES]>,
    volume: Option<Volume<'w>>,
    disk: &'d mut dyn DiskBackend,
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

impl OpenFile for File<'_, '_> {
    fn read(&mut self, destination: &mut [u8]) -> Result<usize, FsError> {
        Ok(File::read(self, destination)?)
    }

    fn write(&mut self, source: &[u8]) -> Result<usize, FsError> {
        Ok(File::write(self, source)?)
    }

    fn seek(&mut self, offset: u32) -> Result<(), FsError> {
        Ok(File::seek(self, offset.into())?)
    }

    fn sync(&mut self) -> Result<(), FsError> {
        Ok(File::sync(self)?)
    }
}

impl FileSystem for FatFs<'_, '_> {
    fn mount(&mut self) -> Result<(), FsError> {
        if self.volume.is_none() {
            let objects = self.objects.take().ok_or(FsError::Io)?;
            self.volume = Some(Volume::mount_objects(objects, self.disk)?);
        }
        Ok(())
    }

    fn with_file(
        &mut self,
        name: &[u8],
        mode: Open,
        operation: &mut dyn FnMut(&mut dyn OpenFile, FileSize) -> Result<(), Error>,
    ) -> Result<ClosedFile, FsError> {
        let volume = self.volume.as_mut().ok_or(FsError::Io)?;
        let mode = match mode {
            Open::Read => OpenMode::READ,
            Open::Replace => OpenMode::READ_WRITE_CREATE_ALWAYS,
        };
        let mut io = Ok(());
        let close = volume.with_file(self.disk, name, mode, &mut |file| {
            let size = FileSize::from(file.size());
            io = operation(file, size);
        })?;
        if close.is_err() {
            self.volume = None;
        }
        Ok(ClosedFile {
            io,
            close: close.map_err(FsError::from),
        })
    }

    fn walk_dir(
        &mut self,
        pattern: Option<&[u8]>,
        visit: &mut dyn FnMut(&Entry) -> bool,
    ) -> Result<(), FsError> {
        let volume = self.volume.as_mut().ok_or(FsError::Io)?;
        let mut info = FileInfo::empty();
        let (mut dir, mut next) = if let Some(pattern) = pattern {
            let (dir, found) = volume.find_first(self.disk, b"", pattern, &mut info)?;
            (dir, Ok(found))
        } else {
            let mut dir = volume.opendir(self.disk, b"")?;
            let found = dir.read_next(self.disk, &mut info);
            (dir, found)
        };
        let mut entry = Entry::empty();
        while let Ok(true) = next {
            entry.name.fill(0);
            for (dst, src) in entry.name.iter_mut().zip(info.name_bytes()) {
                *dst = *src;
            }
            entry.size = FileSize::from(info.size);
            entry.directory = info.attrib & attr::DIRECTORY != 0;
            if !visit(&entry) {
                break;
            }
            next = match pattern {
                Some(_) => dir.find_next(self.disk, &mut info),
                None => dir.read_next(self.disk, &mut info),
            };
        }
        let close = dir.close(self.disk);
        next.and(close).map_err(FsError::from)
    }

    fn unlink(&mut self, name: &[u8]) -> Result<(), FsError> {
        let volume = self.volume.as_mut().ok_or(FsError::Io)?;
        Ok(volume.unlink(self.disk, name)?)
    }
}
