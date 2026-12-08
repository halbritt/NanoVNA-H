//! FatFs calls these hooks synchronously on the executor thread. The card
//! protocol belongs to the SD driver; the owner supplies it with the shared bus.
use super::{Error, spi::Spi};
use core::ffi::c_void;
use core::sync::atomic::{AtomicBool, AtomicPtr, Ordering};

pub trait Card {
    fn initialize(&mut self, bus: &mut Spi) -> u8;
    fn status(&mut self) -> u8;
    fn read(&mut self, bus: &mut Spi, sector: u32, bytes: &mut [u8]) -> DiskResult;
    fn write(&mut self, bus: &mut Spi, sector: u32, bytes: &[u8]) -> DiskResult;
    fn sync(&mut self, bus: &mut Spi) -> DiskResult;
}
#[derive(Clone, Copy)]
#[repr(u8)]
pub enum DiskResult {
    Ok = 0,
    Error = 1,
    WriteProtected = 2,
    NotReady = 3,
    Parameter = 4,
}
struct Context<'a> {
    bus: &'a mut Spi,
    card: &'a mut dyn Card,
}
static CONTEXT: AtomicPtr<c_void> = AtomicPtr::new(core::ptr::null_mut());
static CALLBACK: AtomicBool = AtomicBool::new(false);

unsafe extern "C" {
    fn vna_in_thread() -> bool;
    fn rtc_get_FAT() -> u32;
}

/// The closure performs a synchronous FatFs call. Both borrows outlive every
/// callback. The scope guard clears the erased pointer before either borrow ends.
pub fn with_disk<T>(bus: &mut Spi, card: &mut dyn Card, f: impl FnOnce() -> T) -> Result<T, Error> {
    if !unsafe { vna_in_thread() } || !CONTEXT.load(Ordering::Relaxed).is_null() {
        return Err(Error::Busy);
    }
    let mut context = Context { bus, card };
    CONTEXT.store((&raw mut context).cast(), Ordering::Relaxed);
    struct Clear;
    impl Drop for Clear {
        fn drop(&mut self) {
            CONTEXT.store(core::ptr::null_mut(), Ordering::Relaxed);
        }
    }
    let _clear = Clear;
    Ok(f())
}
fn with_context<T>(no_card: T, f: impl FnOnce(&mut Context<'_>) -> T) -> T {
    let ptr = CONTEXT.load(Ordering::Relaxed);
    if ptr.is_null() || !unsafe { vna_in_thread() } || CALLBACK.load(Ordering::Relaxed) {
        return no_card;
    }
    CALLBACK.store(true, Ordering::Relaxed);
    struct Clear;
    impl Drop for Clear {
        fn drop(&mut self) {
            CALLBACK.store(false, Ordering::Relaxed);
        }
    }
    let _clear = Clear;
    // The only caller is on the same thread within with_disk. Nested callbacks
    // are rejected; the temporary reference cannot escape the closure.
    f(unsafe { &mut *ptr.cast::<Context<'_>>() })
}
#[unsafe(no_mangle)]
extern "C" fn disk_initialize(drive: u8) -> u8 {
    if drive != 0 {
        return 1;
    }
    with_context(1, |c| c.card.initialize(c.bus))
}
#[unsafe(no_mangle)]
extern "C" fn disk_status(drive: u8) -> u8 {
    if drive != 0 {
        return 1;
    }
    with_context(1, |c| c.card.status())
}
fn byte_count(drive: u8, ptr: *const u8, blocks: u32) -> Option<usize> {
    let n = (blocks as usize).checked_mul(512)?;
    (drive == 0 && !ptr.is_null() && n != 0 && n <= isize::MAX as usize).then_some(n)
}
#[unsafe(no_mangle)]
unsafe extern "C" fn disk_read(drive: u8, buf: *mut u8, sector: u32, blocks: u32) -> DiskResult {
    let Some(n) = byte_count(drive, buf, blocks) else {
        return DiskResult::Parameter;
    };
    with_context(DiskResult::NotReady, |c| {
        // FatFs guarantees a writable sector buffer until the synchronous call returns.
        c.card.read(c.bus, sector, unsafe {
            core::slice::from_raw_parts_mut(buf, n)
        })
    })
}
#[unsafe(no_mangle)]
unsafe extern "C" fn disk_write(drive: u8, buf: *const u8, sector: u32, blocks: u32) -> DiskResult {
    let Some(n) = byte_count(drive, buf, blocks) else {
        return DiskResult::Parameter;
    };
    with_context(DiskResult::NotReady, |c| {
        c.card.write(c.bus, sector, unsafe {
            core::slice::from_raw_parts(buf, n)
        })
    })
}
#[unsafe(no_mangle)]
extern "C" fn disk_ioctl(drive: u8, cmd: u8, _arg: *mut c_void) -> DiskResult {
    if drive != 0 || cmd != 0 {
        return DiskResult::Parameter;
    }
    // With fixed 512-byte sectors, TRIM=0 and MKFS=0, FatFs uses only CTRL_SYNC.
    with_context(DiskResult::NotReady, |c| c.card.sync(c.bus))
}
#[unsafe(no_mangle)]
extern "C" fn get_fattime() -> u32 {
    unsafe { rtc_get_FAT() }
}
