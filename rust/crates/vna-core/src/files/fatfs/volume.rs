// Each instantiation uses the native ABI of its FATFS, FIL and FILINFO.
pub(super) fn with_volume<T>(
    storage: &mut StorageWorkspace<'_, SCRATCH_BYTES>,
    disk: &mut dyn DiskBackend,
    operation: impl FnOnce(&mut dyn FileSystem, &mut Scratch, &mut ScriptScratch) -> T,
) -> T {
    let (scratch, second_half) = storage.parts();
    let (objects, rest) = second_half.split_at_mut(OBJECT_BYTES);
    let (script, pattern) = rest.split_at_mut(SCRIPT_BYTES);
    let objects = objects.try_into().unwrap();
    let script = script.try_into().unwrap();
    let mut fs = FatFs {
        objects: Some(objects),
        pattern: pattern.try_into().unwrap(),
        volume: None,
        disk,
    };
    operation(&mut fs, scratch, script)
}

struct FatFs<'w, 'd> {
    objects: Option<&'w mut [u8; OBJECT_BYTES]>,
    pattern: &'w mut DirectoryPattern,
    volume: Option<Volume<'w>>,
    disk: &'d mut dyn DiskBackend,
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
            match Volume::try_mount_objects(objects, self.disk) {
                Ok(volume) => self.volume = Some(volume),
                Err((error, objects)) => {
                    self.objects = Some(objects);
                    return Err(error.into());
                }
            }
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
        Ok(self.scan(pattern, visit)??)
    }

    fn walk_browser_dir(&mut self, visit: &mut dyn FnMut(&Entry) -> bool) -> Result<(), FsError> {
        self.scan(None, visit).map(|_| ())
    }

    fn unlink(&mut self, name: &[u8]) -> Result<(), FsError> {
        let volume = self.volume.as_mut().ok_or(FsError::Io)?;
        Ok(volume.unlink(self.disk, name)?)
    }
}

impl FatFs<'_, '_> {
    fn scan(
        &mut self,
        pattern: Option<&[u8]>,
        visit: &mut dyn FnMut(&Entry) -> bool,
    ) -> Result<Result<(), FatError>, FsError> {
        let volume = self.volume.as_mut().ok_or(FsError::Io)?;
        let mut info = FileInfo::empty();
        Ok(volume.scan_root(self.disk, pattern, self.pattern, &mut info, &mut |info| {
            visit_entry(info, visit)
        })?)
    }
}

// FatFs reads the directory on the same stack. Convert its entry only after
// the sector read returns, when the visitor needs the portable representation.
#[inline(never)]
fn visit_entry(info: &FileInfo, visit: &mut dyn FnMut(&Entry) -> bool) -> bool {
    let mut entry = Entry::empty();
    for (dst, src) in entry.name.iter_mut().zip(info.name_bytes()) {
        *dst = *src;
    }
    entry.size = FileSize::from(info.size);
    entry.directory = info.attrib & attr::DIRECTORY != 0;
    visit(&entry)
}
