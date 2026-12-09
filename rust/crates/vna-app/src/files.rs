//! Synchronous SD shell operations on the shared 4 KiB workspace.
use crate::{Hal, Port, Profile, commands::Device};
use vna_core::{
    console::backend::{SdError, SdFiles},
    files::{self, FileSystem, FsError, Scratch, with_board_fatfs},
};
use vna_fatfs::{SdDisk, pack_fattime};
use vna_hal::Rtc;

impl<H: Hal<N>, const N: usize> Port<'_, H, N> {
    fn with_files<T>(
        &mut self,
        operation: impl FnOnce(&mut dyn FileSystem, &mut Scratch) -> Result<T, SdError>,
    ) -> Result<T, SdError> {
        self.with_files_and_flash(|fs, scratch, _| operation(fs, scratch))
    }

    pub(super) fn with_files_and_flash<T>(
        &mut self,
        operation: impl FnOnce(&mut dyn FileSystem, &mut Scratch, &H::Flash) -> Result<T, SdError>,
    ) -> Result<T, SdError> {
        let rtc = &self.rtc;
        let mut time = || {
            rtc.read().map_or(0, |v| {
                pack_fattime(v.year, v.month, v.day, v.hour, v.minute, v.second)
            })
        };
        let mut disk = SdDisk::new(&mut self.card, &mut self.spi, self.clock, &mut time);
        with_board_fatfs(
            H::Board::CAPS,
            &mut self.workspace.as_deref_mut().ok_or(SdError::Io)?.storage(),
            &mut disk,
            |fs, scratch, _| {
                mount_for_console(fs)?;
                operation(fs, scratch, &self.flash)
            },
        )
    }
}
pub(super) fn mount_for_console(fs: &mut dyn FileSystem) -> Result<(), SdError> {
    fs.mount().map_err(|_| SdError::NoCard)
}
fn sd_error(error: FsError) -> SdError {
    match error {
        FsError::NoCard => SdError::NoCard,
        FsError::NoFile => SdError::NoFile,
        _ => SdError::Io,
    }
}
impl<H: Hal<N>, const N: usize> SdFiles for Device<'_, '_, H, N> {
    fn check_mount(&mut self) -> Result<(), SdError> {
        self.port.with_files(|_, _| Ok(()))
    }
    fn list(
        &mut self,
        pattern: &[u8],
        emit: &mut dyn FnMut(&[u8], u32) -> bool,
    ) -> Result<(), SdError> {
        self.port.with_files(|fs, _| {
            let mut stopped = false;
            let result = files::shell::list(fs, pattern, &mut |entry| {
                if emit(entry.name(), entry.size as u32) {
                    Ok(())
                } else {
                    stopped = true;
                    Err(files::Error::Write)
                }
            });
            match result {
                Ok(()) => Ok(()),
                Err(files::Error::Write) if stopped => Ok(()),
                Err(files::Error::Fs(FsError::NoCard)) => Err(SdError::NoCard),
                Err(_) => Err(SdError::NoFile),
            }
        })
    }
    fn read(&mut self, name: &[u8], emit: &mut dyn FnMut(&[u8]) -> bool) -> Result<(), SdError> {
        self.port.with_files(|fs, buf| {
            let mut started = false;
            let mut stopped = false;
            let result = files::shell::read(fs, name, buf, &mut |bytes| {
                started = true;
                if emit(bytes) {
                    Ok(())
                } else {
                    stopped = true;
                    Err(files::Error::Write)
                }
            });
            match result {
                Ok(()) => Ok(()),
                Err(files::Error::Write) if stopped => Ok(()),
                Err(files::Error::Fs(error)) if !started => Err(sd_error(error)),
                Err(_) => Err(SdError::Io),
            }
        })
    }
    fn remove(&mut self, name: &[u8]) -> Result<(), SdError> {
        self.port
            .with_files(|fs, _| files::shell::delete(fs, name).map_err(sd_error))
    }
}
