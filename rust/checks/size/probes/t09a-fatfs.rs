//! T09a size probe: the safe FatFs wrapper (vna_fatfs, F072 variant: ffconf_072.h,
//! FatFs objects in the second 2 KiB half of the H workspace) with its disk_* and
//! get_fattime hooks. FatFs itself stays C: the build script's ff.o is linked and
//! reported as C rows.
//!
//! One export per wrapper operation that stands for a FatFs call of the F072 C
//! firmware: f_mount (and f_mount(NULL)), f_open, f_unlink, f_opendir, f_findnext
//! with a pattern, f_readdir, f_read, f_write, f_lseek, f_size, f_close (with
//! sd_close_file's detach), f_closedir; the name of a FILINFO; the FAT timestamp.
//! Feature `extra-ops` adds the rest of the public surface (rename, mkdir, stat,
//! free_clusters, truncate, sync, tell, split, name_str, altname_bytes, union).
//!
//! The wrapper takes `&mut dyn DiskBackend`, and the hooks dispatch through it, so
//! their code does not depend on the backend. The backend here is a set of
//! `extern "C"` hooks, so the SD driver (probe t09a) is not counted twice and the
//! SdDisk adapter is not linked. Feature `sd-disk` passes SdDisk over the F072
//! bus hooks instead, which links the SD driver as well.
#![no_std]
#![allow(improper_ctypes_definitions)] // Rust results are returned as they are.

use vna_fatfs::f072::{Dir, FatError, File, FileInfo, MountedVolume, OpenMode};
use vna_hal::workspace::StorageWorkspace;

const HALF: usize = vna_hal::board::H.workspace_bytes / 2;
type Mounted = MountedVolume<'static, HALF>;
type OpenFile = File<'static, 'static>;
type OpenDir = Dir<'static, 'static>;

unsafe fn text(ptr: *const u8, len: usize) -> &'static str {
    unsafe { core::str::from_utf8_unchecked(core::slice::from_raw_parts(ptr, len)) }
}

#[cfg(not(feature = "sd-disk"))]
mod backend {
    use vna_drivers::sd::DiskResult;
    use vna_fatfs::f072::DiskBackend;

    unsafe extern "C" {
        fn disk_backend_initialize() -> u8;
        fn disk_backend_status() -> u8;
        fn disk_backend_read(sector: u32, dst: *mut u8, len: usize) -> u8;
        fn disk_backend_write(sector: u32, src: *const u8, len: usize) -> u8;
        fn disk_backend_sync() -> u8;
        fn disk_backend_sector_count() -> u32;
        fn disk_backend_fattime() -> u32;
    }

    fn result(code: u8) -> DiskResult {
        match code {
            0 => DiskResult::Ok,
            1 => DiskResult::Error,
            2 => DiskResult::WriteProtected,
            3 => DiskResult::NotReady,
            _ => DiskResult::InvalidParameter,
        }
    }

    pub struct Disk;

    impl DiskBackend for Disk {
        fn initialize(&mut self) -> u8 {
            unsafe { disk_backend_initialize() }
        }
        fn status(&self) -> u8 {
            unsafe { disk_backend_status() }
        }
        fn read(&mut self, sector: u32, dst: &mut [u8]) -> DiskResult {
            result(unsafe { disk_backend_read(sector, dst.as_mut_ptr(), dst.len()) })
        }
        fn write(&mut self, sector: u32, src: &[u8]) -> DiskResult {
            result(unsafe { disk_backend_write(sector, src.as_ptr(), src.len()) })
        }
        fn sync(&mut self) -> DiskResult {
            result(unsafe { disk_backend_sync() })
        }
        fn sector_count(&self) -> Option<u32> {
            match unsafe { disk_backend_sector_count() } {
                0 => None,
                n => Some(n),
            }
        }
        fn fattime(&mut self) -> u32 {
            unsafe { disk_backend_fattime() }
        }
    }

    /// Runs `f` with the disk the board would pass.
    pub fn with_disk<R>(f: impl FnOnce(&mut dyn DiskBackend) -> R) -> R {
        f(&mut Disk)
    }
}

#[cfg(feature = "sd-disk")]
mod backend {
    //! SdDisk over the F072 blocking bus and clock, as hooks that can fail (as in t09a).
    use core::marker::PhantomData;
    use vna_drivers::sd::{BlockingClock, BlockingSpiBus, BlockingSpiTransaction, SdCard};
    use vna_fatfs::f072::{DiskBackend, SdDisk};
    use vna_hal::{SpiBus, SpiMode, SpiTransaction};

    unsafe extern "C" {
        fn sd_card_state() -> *mut SdCard;
        fn sd_bus_select(mode: u8) -> bool;
        fn sd_bus_release();
        fn sd_bus_idle_clocks(bytes: usize, max_hz: u32) -> bool;
        fn sd_spi_write(data: *const u8, len: usize) -> bool;
        fn sd_spi_read(dst: *mut u8, len: usize) -> bool;
        fn sd_spi_transfer(data: *mut u8, len: usize) -> bool;
        fn sd_spi_fill(word: u16, count: usize) -> bool;
        fn sd_now_us() -> u64;
        fn sd_sleep_ms(ms: u32);
        fn rtc_fattime() -> u32;
    }

    fn status(ok: bool) -> Result<(), ()> {
        if ok { Ok(()) } else { Err(()) }
    }

    fn mode_code(mode: SpiMode) -> u8 {
        match mode {
            SpiMode::SdInit => 0,
            SpiMode::SdRead => 1,
            SpiMode::SdWrite => 2,
            _ => 3,
        }
    }

    pub struct Bus;
    pub struct Selected<'a>(PhantomData<&'a mut Bus>);

    impl Drop for Selected<'_> {
        fn drop(&mut self) {
            unsafe { sd_bus_release() }
        }
    }

    impl BlockingSpiTransaction for Selected<'_> {
        type Error = ();
        fn write(&mut self, data: &[u8]) -> Result<(), ()> {
            status(unsafe { sd_spi_write(data.as_ptr(), data.len()) })
        }
        fn read(&mut self, dst: &mut [u8]) -> Result<(), ()> {
            status(unsafe { sd_spi_read(dst.as_mut_ptr(), dst.len()) })
        }
        fn transfer_in_place(&mut self, data: &mut [u8]) -> Result<(), ()> {
            status(unsafe { sd_spi_transfer(data.as_mut_ptr(), data.len()) })
        }
    }

    impl SpiTransaction for Selected<'_> {
        type Error = ();
        async fn write(&mut self, data: &[u8]) -> Result<(), ()> {
            BlockingSpiTransaction::write(self, data)
        }
        async fn read(&mut self, dst: &mut [u8]) -> Result<(), ()> {
            BlockingSpiTransaction::read(self, dst)
        }
        async fn fill(&mut self, word: u16, count: usize) -> Result<(), ()> {
            status(unsafe { sd_spi_fill(word, count) })
        }
        async fn transfer_in_place(&mut self, data: &mut [u8]) -> Result<(), ()> {
            BlockingSpiTransaction::transfer_in_place(self, data)
        }
    }

    impl SpiBus for Bus {
        type Error = ();
        type Selected<'a> = Selected<'a>;
        fn select(&mut self, mode: SpiMode) -> Result<Selected<'_>, ()> {
            self.select_blocking(mode)
        }
        async fn idle_clocks(&mut self, bytes: usize, max_hz: u32) -> Result<(), ()> {
            self.idle_clocks_blocking(bytes, max_hz)
        }
    }

    impl BlockingSpiBus for Bus {
        type BlockingSelected<'a> = Selected<'a>;
        fn select_blocking(&mut self, mode: SpiMode) -> Result<Selected<'_>, ()> {
            status(unsafe { sd_bus_select(mode_code(mode)) })?;
            Ok(Selected(PhantomData))
        }
        fn idle_clocks_blocking(&mut self, bytes: usize, max_hz: u32) -> Result<(), ()> {
            status(unsafe { sd_bus_idle_clocks(bytes, max_hz) })
        }
    }

    pub struct Clock;

    impl BlockingClock for Clock {
        fn now_us(&self) -> u64 {
            unsafe { sd_now_us() }
        }
        fn sleep_ms(&mut self, ms: u32) {
            unsafe { sd_sleep_ms(ms) }
        }
    }

    /// One timestamp source type, so that SdDisk is instantiated once, as on the board.
    fn fattime_source() -> impl FnMut() -> u32 {
        || unsafe { rtc_fattime() }
    }

    /// Runs `f` with the disk the board would pass.
    pub fn with_disk<R>(f: impl FnOnce(&mut dyn DiskBackend) -> R) -> R {
        let card = unsafe { &mut *sd_card_state() };
        let mut fattime = fattime_source();
        f(&mut SdDisk::new(card, &mut Bus, &mut Clock, &mut fattime))
    }
}

use backend::with_disk;

/// f_mount(fs_volume, "", 1): place FATFS and FIL in the second half and mount.
#[unsafe(no_mangle)]
pub extern "C" fn t09a_fatfs_mount(
    storage: &'static mut StorageWorkspace<'static, HALF>,
) -> Result<Mounted, FatError> {
    with_disk(|disk| Mounted::mount(storage, disk))
}

/// f_mount(NULL, "", 0) on drop.
#[unsafe(no_mangle)]
pub extern "C" fn t09a_fatfs_unmount(volume: Mounted) {
    volume.unmount()
}

/// f_open.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn t09a_fatfs_open(
    volume: &'static mut Mounted,
    path: *const u8,
    len: usize,
    mode: u8,
) -> Result<OpenFile, FatError> {
    let path = unsafe { text(path, len) };
    with_disk(|disk| volume.open(disk, path, OpenMode(mode)))
}

/// f_unlink.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn t09a_fatfs_unlink(
    volume: &mut Mounted,
    path: *const u8,
    len: usize,
) -> Result<(), FatError> {
    let path = unsafe { text(path, len) };
    with_disk(|disk| volume.unlink(disk, path))
}

/// f_opendir (the file browser filters f_readdir itself).
#[unsafe(no_mangle)]
pub unsafe extern "C" fn t09a_fatfs_opendir(
    volume: &'static mut Mounted,
    path: *const u8,
    len: usize,
) -> Result<OpenDir, FatError> {
    let path = unsafe { text(path, len) };
    with_disk(|disk| volume.opendir(disk, path))
}

/// f_opendir with a pattern and the first f_findnext (cmd_sd_list).
#[unsafe(no_mangle)]
pub unsafe extern "C" fn t09a_fatfs_find_first(
    volume: &'static mut Mounted,
    path: *const u8,
    path_len: usize,
    pattern: *const u8,
    pattern_len: usize,
) -> Result<(OpenDir, Option<FileInfo>), FatError> {
    let (path, pattern) = unsafe { (text(path, path_len), text(pattern, pattern_len)) };
    with_disk(|disk| volume.find_first(disk, path, pattern))
}

/// f_read.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn t09a_fatfs_read(file: &mut OpenFile, dst: *mut u8, len: usize) -> Result<usize, FatError> {
    let dst = unsafe { core::slice::from_raw_parts_mut(dst, len) };
    with_disk(|disk| file.read(disk, dst))
}

/// f_write.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn t09a_fatfs_write(file: &mut OpenFile, src: *const u8, len: usize) -> Result<usize, FatError> {
    let src = unsafe { core::slice::from_raw_parts(src, len) };
    with_disk(|disk| file.write(disk, src))
}

/// f_lseek.
#[unsafe(no_mangle)]
pub extern "C" fn t09a_fatfs_seek(file: &mut OpenFile, offset: u64) -> Result<(), FatError> {
    with_disk(|disk| file.seek(disk, offset))
}

/// f_size.
#[unsafe(no_mangle)]
pub extern "C" fn t09a_fatfs_size(file: &OpenFile) -> u64 {
    file.size()
}

/// f_close, detaching the volume on failure (sd_close_file).
#[unsafe(no_mangle)]
pub extern "C" fn t09a_fatfs_close(file: OpenFile) -> Result<(), FatError> {
    with_disk(|disk| file.close(disk))
}

/// f_readdir.
#[unsafe(no_mangle)]
pub extern "C" fn t09a_fatfs_read_next(dir: &mut OpenDir) -> Result<Option<FileInfo>, FatError> {
    with_disk(|disk| dir.read_next(disk))
}

/// f_findnext.
#[unsafe(no_mangle)]
pub extern "C" fn t09a_fatfs_find_next(dir: &mut OpenDir) -> Result<Option<FileInfo>, FatError> {
    with_disk(|disk| dir.find_next(disk))
}

/// f_closedir.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn t09a_fatfs_dir_close(dir: *mut OpenDir) -> Result<(), FatError> {
    let dir = unsafe { dir.read() };
    with_disk(|disk| dir.close(disk))
}

/// f_closedir when a Dir is dropped without close.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn t09a_fatfs_dir_drop(dir: *mut OpenDir) {
    unsafe { core::ptr::drop_in_place(dir) }
}

/// FILINFO.fname.
#[unsafe(no_mangle)]
pub extern "C" fn t09a_fatfs_name_bytes(info: &FileInfo) -> &[u8] {
    info.name_bytes()
}

/// The packing half of rtc_get_FAT, for the board's get_fattime source.
#[unsafe(no_mangle)]
pub extern "C" fn t09a_fatfs_pack_fattime(year: u16, month: u8, day: u8, hour: u8, minute: u8, second: u8) -> u32 {
    vna_fatfs::pack_fattime(year, month, day, hour, minute, second)
}

#[cfg(feature = "extra-ops")]
mod extra {
    use super::{HALF, Mounted, OpenFile, text, with_disk};
    use vna_fatfs::f072::{FatError, FileInfo, OpenMode, Volume};

    #[unsafe(no_mangle)]
    pub unsafe extern "C" fn t09a_fatfs_rename(
        volume: &mut Mounted,
        old: *const u8,
        old_len: usize,
        new: *const u8,
        new_len: usize,
    ) -> Result<(), FatError> {
        let (old, new) = unsafe { (text(old, old_len), text(new, new_len)) };
        with_disk(|disk| volume.rename(disk, old, new))
    }

    #[unsafe(no_mangle)]
    pub unsafe extern "C" fn t09a_fatfs_mkdir(volume: &mut Mounted, path: *const u8, len: usize) -> Result<(), FatError> {
        let path = unsafe { text(path, len) };
        with_disk(|disk| volume.mkdir(disk, path))
    }

    #[unsafe(no_mangle)]
    pub unsafe extern "C" fn t09a_fatfs_stat(volume: &mut Mounted, path: *const u8, len: usize) -> Result<FileInfo, FatError> {
        let path = unsafe { text(path, len) };
        with_disk(|disk| volume.stat(disk, path))
    }

    #[unsafe(no_mangle)]
    pub extern "C" fn t09a_fatfs_free_clusters(volume: &mut Mounted) -> Result<u32, FatError> {
        with_disk(|disk| volume.free_clusters(disk))
    }

    #[unsafe(no_mangle)]
    pub extern "C" fn t09a_fatfs_split(volume: &'static mut Mounted) -> (&'static mut Volume<'static>, &'static mut [u8; HALF]) {
        volume.split()
    }

    #[unsafe(no_mangle)]
    pub extern "C" fn t09a_fatfs_truncate(file: &mut OpenFile) -> Result<(), FatError> {
        with_disk(|disk| file.truncate(disk))
    }

    #[unsafe(no_mangle)]
    pub extern "C" fn t09a_fatfs_sync(file: &mut OpenFile) -> Result<(), FatError> {
        with_disk(|disk| file.sync(disk))
    }

    #[unsafe(no_mangle)]
    pub extern "C" fn t09a_fatfs_tell(file: &OpenFile) -> u64 {
        file.tell()
    }

    #[unsafe(no_mangle)]
    pub extern "C" fn t09a_fatfs_name_str(info: &FileInfo) -> Option<&str> {
        info.name_str()
    }

    #[unsafe(no_mangle)]
    pub extern "C" fn t09a_fatfs_altname_bytes(info: &FileInfo) -> &[u8] {
        info.altname_bytes()
    }

    #[unsafe(no_mangle)]
    pub extern "C" fn t09a_fatfs_mode_union(a: u8, b: u8) -> u8 {
        OpenMode(a).union(OpenMode(b)).0
    }
}

#[panic_handler]
fn panic(_: &core::panic::PanicInfo<'_>) -> ! {
    loop {}
}
