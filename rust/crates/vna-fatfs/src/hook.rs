//! Scoped FatFs `disk_*` and `get_fattime` hook context without C context pointers.

use crate::error::FatError;
use crate::sys::FatRc;
use core::cell::{Cell, RefCell};
use core::ffi::c_void;
use core::ptr::NonNull;
use vna_sd::sd::{DiskResult, Monotonic, SECTOR_SIZE, STA_NOINIT, SdCard, SdError, SpiBus};

/// Synchronous disk I/O backend installed during each FatFs call.
pub trait DiskBackend {
    fn initialize(&mut self) -> u8;
    fn status(&self) -> u8;
    fn read(&mut self, sector: u32, dst: &mut [u8]) -> DiskResult;
    fn write(&mut self, sector: u32, src: &[u8]) -> DiskResult;
    fn sync(&mut self) -> DiskResult;
    fn sector_count(&self) -> Option<u32> {
        None
    }
    fn fattime(&mut self) -> u32 {
        0
    }
}

/// Bridges [`SdCard`], [`SpiBus`], [`Monotonic`], and a FAT timestamp source
/// into [`DiskBackend`].
pub struct SdDisk<'a, B, C, F> {
    pub card: &'a mut SdCard,
    bus: DiskBus<'a, B>,
    pub clock: &'a C,
    pub fattime_fn: &'a mut F,
}

enum DiskBus<'a, B> {
    Exclusive(&'a mut B),
    Shared(&'a RefCell<&'a mut B>),
}

impl<B> DiskBus<'_, B> {
    fn with<T>(&mut self, operation: impl FnOnce(&mut B) -> T) -> Option<T> {
        match self {
            Self::Exclusive(bus) => Some(operation(bus)),
            Self::Shared(bus) => {
                let mut bus = bus.try_borrow_mut().ok()?;
                Some(operation(&mut **bus))
            }
        }
    }
}

impl<B, C, F> SdDisk<'_, B, C, F> {
    pub fn new<'a>(
        card: &'a mut SdCard,
        bus: &'a mut B,
        clock: &'a C,
        fattime_fn: &'a mut F,
    ) -> SdDisk<'a, B, C, F> {
        SdDisk {
            card,
            bus: DiskBus::Exclusive(bus),
            clock,
            fattime_fn,
        }
    }

    /// Borrow SPI for each synchronous disk call. A script may borrow the
    /// same bus for drawing between calls while FatFs keeps its file open.
    pub fn new_shared<'a>(
        card: &'a mut SdCard,
        bus: &'a RefCell<&'a mut B>,
        clock: &'a C,
        fattime_fn: &'a mut F,
    ) -> SdDisk<'a, B, C, F> {
        SdDisk {
            card,
            bus: DiskBus::Shared(bus),
            clock,
            fattime_fn,
        }
    }
}

#[inline(never)]
fn sd_to_disk_result(res: Result<(), SdError>) -> DiskResult {
    match res {
        Ok(()) => DiskResult::Ok,
        Err(SdError::Disk(err)) => err,
        Err(SdError::Bus) => DiskResult::Error,
    }
}

impl<B: SpiBus, C: Monotonic, F: FnMut() -> u32> DiskBackend for SdDisk<'_, B, C, F> {
    fn initialize(&mut self) -> u8 {
        match self.bus.with(|bus| self.card.initialize(bus, self.clock)) {
            Some(Ok(status)) => status,
            _ => STA_NOINIT,
        }
    }

    fn status(&self) -> u8 {
        self.card.disk_status()
    }

    fn read(&mut self, sector: u32, dst: &mut [u8]) -> DiskResult {
        self.bus
            .with(|bus| self.card.read_sectors(bus, self.clock, sector, dst))
            .map_or(DiskResult::Error, sd_to_disk_result)
    }

    fn write(&mut self, sector: u32, src: &[u8]) -> DiskResult {
        self.bus
            .with(|bus| self.card.write_sectors(bus, self.clock, sector, src))
            .map_or(DiskResult::Error, sd_to_disk_result)
    }

    fn sync(&mut self) -> DiskResult {
        self.bus
            .with(|bus| self.card.sync(bus, self.clock))
            .map_or(DiskResult::Error, sd_to_disk_result)
    }

    fn sector_count(&self) -> Option<u32> {
        self.card.sector_count()
    }

    fn fattime(&mut self) -> u32 {
        (self.fattime_fn)()
    }
}

type ErasedBackend = NonNull<dyn DiskBackend + 'static>;

/// Single active hook and mount slot per FatFs C variant (`FatFs[0]` in `ff.c`).
///
/// Uses TLS flags + a per-variant host mutex for parallel `cargo test` isolation while
/// refusing same-thread second mounts before locking (no deadlock), and bare-metal
/// single-core cells on target.
#[cfg(not(target_os = "none"))]
#[doc(hidden)]
pub struct HookSlot {
    slot: &'static std::thread::LocalKey<Cell<Option<ErasedBackend>>>,
    mounted: &'static std::thread::LocalKey<Cell<bool>>,
    lock: &'static std::sync::Mutex<()>,
}

#[cfg(not(target_os = "none"))]
impl HookSlot {
    pub(crate) const fn new(
        slot: &'static std::thread::LocalKey<Cell<Option<ErasedBackend>>>,
        mounted: &'static std::thread::LocalKey<Cell<bool>>,
        lock: &'static std::sync::Mutex<()>,
    ) -> Self {
        Self {
            slot,
            mounted,
            lock,
        }
    }

    fn replace(&self, val: Option<ErasedBackend>) -> Option<ErasedBackend> {
        self.slot.with(|cell| cell.replace(val))
    }

    /// Acquire exclusive ownership of the C `FatFs[0]` volume slot for this variant.
    pub(crate) fn try_acquire_mount(&'static self) -> Result<MountGuard, FatError> {
        if self.mounted.with(|m| m.get()) {
            return Err(FatError::AlreadyMounted);
        }
        let guard = self.lock.lock().unwrap_or_else(|e| e.into_inner());
        let was_mounted = self.mounted.with(|m| m.replace(true));
        debug_assert!(!was_mounted);
        Ok(MountGuard {
            slot: self,
            _lib_guard: guard,
        })
    }
}

#[cfg(not(target_os = "none"))]
pub(crate) struct MountGuard {
    slot: &'static HookSlot,
    _lib_guard: std::sync::MutexGuard<'static, ()>,
}

#[cfg(not(target_os = "none"))]
impl Drop for MountGuard {
    fn drop(&mut self) {
        self.slot.mounted.with(|m| m.set(false));
    }
}

/// Single active hook and mount slot per FatFs C variant (`FatFs[0]` in `ff.c`).
#[cfg(target_os = "none")]
#[doc(hidden)]
pub struct HookSlot {
    slot: Cell<Option<ErasedBackend>>,
    mounted: Cell<bool>,
}

#[cfg(target_os = "none")]
// SAFETY: Firmware targets are single-core cooperative tasks with no FatFs access from ISRs.
unsafe impl Sync for HookSlot {}

#[cfg(target_os = "none")]
impl HookSlot {
    pub(crate) const fn new() -> Self {
        Self {
            slot: Cell::new(None),
            mounted: Cell::new(false),
        }
    }

    fn replace(&self, val: Option<ErasedBackend>) -> Option<ErasedBackend> {
        self.slot.replace(val)
    }

    /// Acquire exclusive ownership of the C `FatFs[0]` volume slot for this variant.
    pub(crate) fn try_acquire_mount(&'static self) -> Result<MountGuard, FatError> {
        if self.mounted.replace(true) {
            return Err(FatError::AlreadyMounted);
        }
        Ok(MountGuard { slot: self })
    }
}

#[cfg(target_os = "none")]
pub(crate) struct MountGuard {
    slot: &'static HookSlot,
}

#[cfg(target_os = "none")]
impl Drop for MountGuard {
    fn drop(&mut self) {
        self.slot.mounted.set(false);
    }
}

/// RAII guard restoring the previous `HookSlot` pointer (`None`) on drop.
///
/// # Safety Invariant (No-Forget Rule)
/// Callers must never pass this guard to `core::mem::forget` or store it inside a leaked
/// container (`ManuallyDrop` without drop): forgetting `HookGuard` leaves an erased
/// `DiskBackend` pointer installed in `HookSlot` past `&'a mut dyn DiskBackend`'s lifetime,
/// turning any subsequent `disk_*` C callback into a dangling-pointer dereference.
pub(crate) struct HookGuard<'a> {
    slot: &'a HookSlot,
    prev: Option<ErasedBackend>,
    _backend: core::marker::PhantomData<&'a mut dyn DiskBackend>,
}

impl Drop for HookGuard<'_> {
    fn drop(&mut self) {
        self.slot.replace(self.prev);
    }
}

struct RestoreGuard<'a> {
    slot: &'a HookSlot,
    ptr: Option<ErasedBackend>,
}

impl Drop for RestoreGuard<'_> {
    fn drop(&mut self) {
        if let Some(ptr) = self.ptr.take() {
            self.slot.replace(Some(ptr));
        }
    }
}

impl HookSlot {
    /// Install `backend` into `self` for one synchronous FatFs call, returning a `HookGuard`
    /// that restores the previous slot value on drop.
    ///
    /// No-forget rule: the returned `HookGuard` must always run `Drop` before `backend` goes
    /// out of scope (`mem::forget` would leave a dangling backend pointer in `self`).
    pub(crate) fn enter<'a>(&'a self, backend: &'a mut dyn DiskBackend) -> HookGuard<'a> {
        let raw: *mut dyn DiskBackend = backend;
        // SAFETY: `ErasedBackend` erases only the borrow lifetime of `backend`, while
        // `HookGuard` restores `prev` (`None`) on drop before the `&'a mut` borrow expires.
        let erased = unsafe {
            NonNull::new_unchecked(core::mem::transmute::<
                *mut dyn DiskBackend,
                *mut (dyn DiskBackend + 'static),
            >(raw))
        };
        let prev = self.replace(Some(erased));
        HookGuard {
            slot: self,
            prev,
            _backend: core::marker::PhantomData,
        }
    }

    fn take_active(&self) -> Option<(RestoreGuard<'_>, *mut dyn DiskBackend)> {
        let ptr = self.replace(None)?;
        let restore = RestoreGuard {
            slot: self,
            ptr: Some(ptr),
        };
        // SAFETY: `ptr` comes from `HookSlot::enter` on an enclosing call frame and is
        // removed from `self` for the lifetime of `restore` to guarantee exclusive access.
        Some((restore, ptr.as_ptr()))
    }

    pub(crate) fn on_disk_initialize(&self, pdrv: u8) -> u8 {
        if pdrv != 0 {
            return STA_NOINIT;
        }
        let Some((_restore, ptr)) = self.take_active() else {
            return STA_NOINIT;
        };
        // SAFETY: `take_active` guarantees exclusive `&mut` access until `_restore` drops.
        unsafe { (&mut *ptr).initialize() }
    }

    pub(crate) fn on_disk_status(&self, pdrv: u8) -> u8 {
        if pdrv != 0 {
            return STA_NOINIT;
        }
        let Some((_restore, ptr)) = self.take_active() else {
            return STA_NOINIT;
        };
        // SAFETY: `take_active` guarantees exclusive access until `_restore` drops.
        unsafe { (&*ptr).status() }
    }

    #[inline(never)]
    unsafe fn on_disk_rw(
        &self,
        pdrv: u8,
        buff: *mut u8,
        sector: u32,
        count: u32,
        is_write: bool,
    ) -> FatRc {
        if pdrv != 0 {
            return DiskResult::NotReady as FatRc;
        }
        if count == 0 {
            return DiskResult::Ok as FatRc;
        }
        let Some(byte_len) = usize::try_from(count)
            .ok()
            .and_then(|c| c.checked_mul(SECTOR_SIZE))
        else {
            return DiskResult::InvalidParameter as FatRc;
        };
        if buff.is_null() {
            return DiskResult::InvalidParameter as FatRc;
        }
        let Some((_restore, ptr)) = self.take_active() else {
            return DiskResult::NotReady as FatRc;
        };
        if is_write {
            // SAFETY: FatFs guarantees `buff` points to `count * SECTOR_SIZE` readable bytes for
            // the duration of `disk_write`, and `_restore` holds exclusive access to `*ptr`.
            let slice = unsafe { core::slice::from_raw_parts(buff, byte_len) };
            // SAFETY: Same exclusive `HookSlot` borrow as `slice`.
            unsafe { (&mut *ptr).write(sector, slice) as FatRc }
        } else {
            // SAFETY: FatFs guarantees `buff` points to `count * SECTOR_SIZE` writable bytes for
            // the duration of `disk_read`, and `_restore` holds exclusive access to `*ptr`.
            let slice = unsafe { core::slice::from_raw_parts_mut(buff, byte_len) };
            // SAFETY: Same exclusive `HookSlot` borrow as `slice`.
            unsafe { (&mut *ptr).read(sector, slice) as FatRc }
        }
    }

    /// # Safety
    /// When `count > 0` and an active backend is installed, `buff` must point to at least
    /// `count * SECTOR_SIZE` writable bytes for the duration of the call.
    pub(crate) unsafe fn on_disk_read(
        &self,
        pdrv: u8,
        buff: *mut u8,
        sector: u32,
        count: u32,
    ) -> FatRc {
        // SAFETY: Forwarded from `disk_read` caller contract.
        unsafe { self.on_disk_rw(pdrv, buff, sector, count, false) }
    }

    /// # Safety
    /// When `count > 0` and an active backend is installed, `buff` must point to at least
    /// `count * SECTOR_SIZE` readable bytes for the duration of the call.
    pub(crate) unsafe fn on_disk_write(
        &self,
        pdrv: u8,
        buff: *const u8,
        sector: u32,
        count: u32,
    ) -> FatRc {
        // SAFETY: Forwarded from `disk_write` caller contract; `is_write = true` reads only.
        unsafe { self.on_disk_rw(pdrv, buff.cast_mut(), sector, count, true) }
    }

    /// # Safety
    /// Signature matches FatFs C `disk_ioctl`; only `CTRL_SYNC` (`cmd == 0`) is compiled into
    /// this configuration and `_buff` is unused.
    pub(crate) unsafe fn on_disk_ioctl(&self, pdrv: u8, cmd: u8, _buff: *mut c_void) -> FatRc {
        if pdrv != 0 {
            return DiskResult::NotReady as FatRc;
        }
        if cmd != 0 {
            return DiskResult::InvalidParameter as FatRc;
        }
        let Some((_restore, ptr)) = self.take_active() else {
            return DiskResult::NotReady as FatRc;
        };
        // SAFETY: `take_active` guarantees exclusive `&mut` access until `_restore` drops.
        unsafe { (&mut *ptr).sync() as FatRc }
    }

    pub(crate) fn on_get_fattime(&self) -> u32 {
        let Some((_restore, ptr)) = self.take_active() else {
            return 0;
        };
        // SAFETY: `take_active` guarantees exclusive `&mut` access until `_restore` drops.
        unsafe { (&mut *ptr).fattime() }
    }
}
