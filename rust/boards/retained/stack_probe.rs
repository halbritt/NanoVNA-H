//! E5-only call path from a modal wait through a console service and the SD card.
//! The emulator supplies the input byte and a sector-backed SPI card.
use super::{
    Board, Error,
    peripherals::{Input, Usb},
};
use core::sync::atomic::{AtomicU32, Ordering};
use vna_drivers::sd::{SdCard, SdConfig};
use vna_fatfs::{DiskBackend, FatError, MountedVolume, OpenMode, SdDisk};
use vna_hal::{
    Address7, Cdc, Edge, I2c, I2cError, InputEdges, Monotonic, SpiBus, SpiMode, SpiTransaction,
    workspace::StorageWorkspace,
};

#[unsafe(no_mangle)]
static E5_COMMAND: AtomicU32 = AtomicU32::new(0);
#[unsafe(no_mangle)]
static E5_RESULT: AtomicU32 = AtomicU32::new(0);

pub(super) fn requested() -> bool {
    E5_COMMAND.load(Ordering::Relaxed) != 0
}

#[inline(never)]
pub(super) fn run(board: &mut Board) {
    let ok = match E5_COMMAND.load(Ordering::Relaxed) {
        1 => modal_wait(board),
        2..=4 => spi_check(board),
        5..=7 => i2c_check(board),
        8 => input_check(board),
        _ => false,
    };
    E5_COMMAND.store(0, Ordering::Relaxed);
    E5_RESULT.store(if ok { 1 } else { 2 }, Ordering::Relaxed);
}

fn input_check(board: &mut Board) -> bool {
    let start = board.clock.now();
    if board.inputs.pending() {
        return false;
    }
    for channel in [1, 2, 3, 1, 2] {
        super::handle_button_interrupt(channel);
    }
    if !board.inputs.pending()
        || !board.inputs.pending()
        || !matches!(board.inputs.poll(), Err(Error::Overrun))
    {
        return false;
    }
    for expected in [Input::Lever1, Input::Push, Input::Lever2, Input::Lever1] {
        if !board.inputs.pending() {
            return false;
        }
        let Ok(Some((input, Edge::Rising, timestamp))) = board.inputs.poll() else {
            return false;
        };
        if input != expected || !timestamp.reached(start) {
            return false;
        }
    }
    !board.inputs.pending() && matches!(board.inputs.poll(), Ok(None))
}

#[inline(never)]
fn modal_wait(board: &mut Board) -> bool {
    let mut card = SdCard::new(SdConfig::c_compat());
    let mut time = || board.rtc.fat_timestamp();
    let mut disk = SdDisk::new(&mut card, &mut board.spi, &board.clock, &mut time);
    console_service(&mut board.cdc, &mut board.workspace.storage(), &mut disk)
}

#[inline(never)]
fn console_service(
    cdc: &mut Usb,
    work: &mut StorageWorkspace<'_, 2048>,
    disk: &mut dyn DiskBackend,
) -> bool {
    let mut command = [0];
    cdc.read(&mut command) == 1 && command[0] == b'F' && file_command(work, disk) == Ok(true)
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

// Emulator observation points in this measurement image only. The operations
// below use the same board owners and trait methods as the application.
#[unsafe(no_mangle)]
static PROBE_PHASE: AtomicU32 = AtomicU32::new(0);
#[inline(never)]
fn spi_check(board: &mut Board) -> bool {
    let case = E5_COMMAND.load(Ordering::Relaxed);
    let (cell, spare) = board.workspace.cells();
    cell.fill(0xa5);
    let mut guard = board.spi.select(if case == 4 {
        SpiMode::SdWrite
    } else {
        SpiMode::DisplayWrite
    });
    let mut calls = 0;
    guard.start_write(cell, &mut || {
        calls += 1;
        spare[7] = 0x5a;
        PROBE_PHASE.store(1, Ordering::Relaxed);
    });
    PROBE_PHASE.store(2, Ordering::Relaxed);
    if case == 2 {
        guard.set_display_data(true);
        guard.start_write(&[], &mut || {
            calls += 1;
            PROBE_PHASE.store(3, Ordering::Relaxed);
        });
        guard.fill(0x1234, 3);
        spare[..3].copy_from_slice(b"ABC");
        guard.transfer_in_place(&mut spare[..3]);
    }
    drop(guard);
    let fault = board.spi.take_fault();
    if board.spi.take_fault() {
        return false;
    }
    match case {
        2 => !fault && calls == 2 && spare[7] == 0x5a && &spare[..3] == b"abc",
        3 => fault && calls == 1,
        4 => fault && calls == 0,
        _ => false,
    }
}

#[inline(never)]
fn i2c_check(board: &mut Board) -> bool {
    let addr = Address7::new(0x60).unwrap();
    let case = E5_COMMAND.load(Ordering::Relaxed);
    if case == 5 {
        let (tx, rx) = board.workspace.cells();
        for (i, b) in tx[..256].iter_mut().enumerate() {
            *b = i as u8;
        }
        board.i2c.write_read(addr, &tx[..256], &mut rx[..257]);
        return board.i2c.take_error().is_none()
            && rx[..257]
                .iter()
                .enumerate()
                .all(|(i, &b)| b == (i as u8) ^ 0xa5);
    }
    board.i2c.write(addr, &[0x42]);
    board.i2c.write(addr, &[0x99]); // suppressed while the first failure is latched
    let expected = if case == 6 {
        I2cError::Nack
    } else {
        I2cError::Timeout
    };
    if board.i2c.take_error() != Some(expected) || board.i2c.take_error().is_some() {
        return false;
    }
    board.i2c.write(addr, &[0x55]);
    board.i2c.take_error().is_none()
}
