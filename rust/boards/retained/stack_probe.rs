//! E5-only call path from a modal wait through a console service and the SD card.
//! The emulator supplies the input byte and a sector-backed SPI card.
use super::{Board, peripherals::Usb};
use core::sync::atomic::{AtomicU32, Ordering};
use vna_drivers::sd::{SdCard, SdConfig};
use vna_fatfs::{DiskBackend, FatError, MountedVolume, OpenMode, SdDisk};
use vna_hal::{Cdc, workspace::StorageWorkspace};

#[unsafe(no_mangle)]
static E5_COMMAND: AtomicU32 = AtomicU32::new(0);
#[unsafe(no_mangle)]
static E5_RESULT: AtomicU32 = AtomicU32::new(0);

pub(super) fn requested() -> bool {
    E5_COMMAND.load(Ordering::Relaxed) != 0
}

#[inline(never)]
pub(super) fn modal_wait(board: &mut Board) {
    let mut card = SdCard::new(SdConfig::c_compat());
    let mut time = || board.rtc.fat_timestamp();
    let mut disk = SdDisk::new(&mut card, &mut board.spi, &board.clock, &mut time);
    let result = console_service(&mut board.cdc, &mut board.workspace.storage(), &mut disk);
    E5_COMMAND.store(0, Ordering::Relaxed);
    E5_RESULT.store(if result { 1 } else { 2 }, Ordering::Relaxed);
}

#[inline(never)]
fn console_service(
    cdc: &mut Usb,
    work: &mut StorageWorkspace<'_, 2048>,
    disk: &mut dyn DiskBackend,
) -> bool {
    let mut command = [0];
    cdc.read(&mut command) == Ok(1) && command[0] == b'F' && file_command(work, disk) == Ok(true)
}

#[inline(never)]
fn file_command(
    work: &mut StorageWorkspace<'_, 2048>,
    disk: &mut dyn DiskBackend,
) -> Result<bool, FatError> {
    const FILE: &str = "E5STACK.BIN";
    let mut mounted = MountedVolume::mount(work, disk)?;
    let (volume, buf) = mounted.split();
    let data = &mut buf[..953];
    for (i, byte) in data.iter_mut().enumerate() {
        *byte = i as u8;
    }
    let mut file = volume.open(disk, FILE, OpenMode::READ_WRITE_CREATE_ALWAYS)?;
    if file.write(disk, data)? != data.len() {
        return Ok(false);
    }
    file.sync(disk)?;
    file.close(disk)?;
    let mut file = volume.open(disk, FILE, OpenMode::READ)?;
    file.seek(disk, 101)?;
    data.fill(0xa5);
    let n = file.read(disk, data)?;
    if n != 852
        || data[..n]
            .iter()
            .enumerate()
            .any(|(i, &b)| b != (i + 101) as u8)
    {
        return Ok(false);
    }
    file.close(disk)?;
    let mut dir = volume.opendir(disk, "")?;
    let found = dir
        .read_next(disk)?
        .is_some_and(|info| info.name_bytes() == FILE.as_bytes() && info.size == 953);
    dir.close(disk)?;
    volume.unlink(disk, FILE)?;
    Ok(found)
}
