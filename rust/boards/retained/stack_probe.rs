//! E5-only call path from a modal wait through a console service and the SD card.
//! The emulator supplies the input byte and a sector-backed SPI card.
use super::{
    Board,
    peripherals::{DacChannel, Input, Usb},
};
use core::sync::atomic::{AtomicU32, Ordering};
use vna_drivers::sd::SdCard;
use vna_fatfs::{DiskBackend, FatError, FileInfo, MountedVolume, OpenMode, SdDisk};
use vna_hal::{
    Address7, Cdc, Dac, Edge, EdgeEvent, Flash, I2c, I2cError, InputEdges, Monotonic, SpiBus,
    SpiMode, SpiTransaction, workspace::StorageWorkspace,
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
        9 => {
            board.dac.write(DacChannel::One, 0xfabc);
            board.dac.write(DacChannel::Two, 0x9123);
            true
        }
        #[cfg(board_h4)]
        10 => ccm_display(board),
        11 => {
            let addr = super::capabilities().storage.flash_end - 6;
            let words = [0, 0x5aa5, 0x1234];
            board.flash.program(addr, &words).is_ok() && board.flash.program(addr, &words).is_ok()
        }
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
        || !matches!(board.inputs.poll(), Some(EdgeEvent::Overflow))
    {
        return false;
    }
    for expected in [Input::Lever1, Input::Push, Input::Lever2, Input::Lever1] {
        if !board.inputs.pending() {
            return false;
        }
        let Some(EdgeEvent::Edge {
            input,
            edge: Edge::Rising,
            at,
        }) = board.inputs.poll()
        else {
            return false;
        };
        if input != expected || !at.reached(start) {
            return false;
        }
    }
    !board.inputs.pending() && board.inputs.poll().is_none()
}

#[inline(never)]
fn modal_wait(board: &mut Board) -> bool {
    let mut card = SdCard::c_compat();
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
    const FILE: &[u8] = b"E5STACK.BIN";
    let mut mounted = MountedVolume::mount(work, disk)?;
    let (volume, buf) = mounted.split();
    let data = &mut buf[..953];
    for (i, byte) in data.iter_mut().enumerate() {
        *byte = i as u8;
    }
    let mut written = Ok(0);
    volume.with_file(
        disk,
        FILE,
        OpenMode::READ_WRITE_CREATE_ALWAYS,
        &mut |file| {
            written = file.write(data).and_then(|n| file.sync().map(|()| n));
        },
    )??;
    if written? != data.len() {
        return Ok(false);
    }

    data.fill(0xa5);
    let mut read = Ok(0);
    volume.with_file(disk, FILE, OpenMode::READ, &mut |file| {
        read = file.seek(101).and_then(|()| file.read(data));
    })??;
    let n = read?;
    if n != 852
        || data[..n]
            .iter()
            .enumerate()
            .any(|(i, &b)| b != (i + 101) as u8)
    {
        return Ok(false);
    }
    let mut dir = volume.opendir(disk, b"")?;
    let mut info = FileInfo::default();
    let found = dir.read_next(disk, &mut info)? && info.name_bytes() == FILE && info.size == 953;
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
    let held_fault = guard.faulted();
    if held_fault {
        let mut bytes = [0; 3];
        guard.write(b"ignored");
        guard.fill(0xa5a5, 8);
        guard.set_display_data(false);
        guard.read(&mut bytes);
        if bytes != [0xff; 3] {
            return false;
        }
        bytes.fill(0);
        guard.transfer_in_place(&mut bytes);
        if bytes != [0xff; 3] || !guard.faulted() {
            return false;
        }
        guard.start_write(cell, &mut || {
            calls += 1;
            PROBE_PHASE.store(4, Ordering::Relaxed);
        });
    }
    drop(guard);
    let fault = board.spi.take_fault();
    if held_fault != fault || board.spi.take_fault() {
        return false;
    }
    if fault {
        board.spi.select(SpiMode::DisplayWrite).write(b"OK");
        if board.spi.take_fault() {
            return false;
        }
    }
    match case {
        2 => !fault && calls == 2 && spare[7] == 0x5a && &spare[..3] == b"abc",
        3 | 4 => fault && calls == 2,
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

#[cfg(board_h4)]
fn ccm_display(board: &mut Board) -> bool {
    // Loaded through the board linker into CPU-only CCM (not DMA-visible).
    #[unsafe(link_section = ".ram4_init")]
    static CELL: [u8; 3] = *b"CCM";
    let mut selection = board.spi.select(SpiMode::DisplayWrite);
    let mut calls = 0;
    selection.start_write(core::hint::black_box(&CELL), &mut || {
        calls += 1;
        PROBE_PHASE.store(1, Ordering::Relaxed);
    });
    PROBE_PHASE.store(2, Ordering::Relaxed);
    calls == 1 && !selection.faulted()
}
