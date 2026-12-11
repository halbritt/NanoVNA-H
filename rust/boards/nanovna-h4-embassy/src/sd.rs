//! SD storage wiring (plan M5, section 3.2 storage row): the
//! `vna-fatfs` C hooks (`disk_*`, `get_fattime`, exported by
//! `vna_fatfs::bindings::v303` in the vna-fatfs crate itself, so no
//! `libretained.a` object provides them) reach hardware only through
//! the scoped `SdDisk` backend built here from the Embassy board
//! parts: `Spi1Dma` (src/spi.rs), `vna_sd::SdCard`, the TIM2
//! `BoardClock` (src/clock.rs) and the RTC FAT timestamp
//! (src/rtc.rs `RtcPort`, via `hal::RtcControl::read_bcd().fattime()`,
//! the same packing the retained board exposes as
//! `fat_timestamp`, rust/boards/retained/peripherals.rs:271).
//!
//! The production instrument reaches the same backend generically:
//! `vna_app::Port` holds `SdCard::c_compat()` plus this board's
//! `Spi`/`Clock`/`Rtc` Hal types (src/stubs.rs) and constructs
//! `SdDisk` per operation (rust/crates/vna-app/src/files.rs:24,
//! browser.rs:34), leasing `HWorkspace::storage()` so `FATFS`/`FIL`
//! stay in the upper 2 KiB half (`vna_fatfs::f303::
//! WORKSPACE_REQUIRED_BYTES <= 1,952 B` is const-asserted in
//! rust/crates/vna-fatfs/src/lib.rs) and file scratch stays in the
//! lower half. This module is the board-level spelling of that same
//! construction for callers outside `vna-app` (the size-probe SD
//! modal cases in src/probe.rs); it adds no second backend.
use vna_drivers::sd::SdCard;
use vna_fatfs::{DiskBackend, SdDisk};
use vna_hal::RtcControl as _;
use vna_hal::workspace::StorageWorkspace;

/// FAT timestamp from the live RTC, the `get_fattime` source.
/// `RtcPort` is a unit port over the RTC registers, so reading it
/// here cannot alias a second RTC owner.
pub fn fat_timestamp() -> u32 {
    crate::rtc::RtcPort.read_bcd().fattime()
}

/// Run `op` with the one scoped disk backend over the board SPI1.
/// The `SdDisk` (and with it the `HookSlot` backend pointer the C
/// `disk_*` hooks dispatch through) lives only for this call, as in
/// the retained modal path (rust/boards/retained/stack_probe.rs:86).
pub fn with_disk<T>(
    card: &mut SdCard,
    spi: &mut crate::spi::Spi1Dma,
    op: impl FnOnce(&mut dyn DiskBackend) -> T,
) -> T {
    let mut time = fat_timestamp;
    let mut disk = SdDisk::new(card, spi, &crate::clock::BoardClock, &mut time);
    op(&mut disk)
}

/// Mount-scoped convenience: lease the workspace storage split and
/// the disk backend together for one FatFs operation.
pub fn with_mounted<T>(
    work: &mut StorageWorkspace<'_, 2048>,
    card: &mut SdCard,
    spi: &mut crate::spi::Spi1Dma,
    op: impl FnOnce(
        &mut vna_fatfs::MountedVolume<'_, 2048>,
        &mut dyn DiskBackend,
    ) -> Result<T, vna_fatfs::FatError>,
) -> Result<T, vna_fatfs::FatError> {
    with_disk(card, spi, |disk| {
        let mut mounted = vna_fatfs::MountedVolume::mount(work, disk)?;
        op(&mut mounted, disk)
    })
}
