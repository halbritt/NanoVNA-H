//! E5-style probe cases for `checks/boundary.py --embassy`, built
//! only with `--features size-probe` and entered from `main` in
//! place of transport/instrument. Mirrors the retained probe in
//! `rust/boards/retained/stack_probe.rs`: the harness writes a
//! case number to `E5_COMMAND`, this loop runs it against the real
//! M4 board drivers, and `E5_RESULT` reports 1 (ok) or 2. Case
//! numbers 2-4, 8-10 keep their retained meanings; 12-16 are the
//! Embassy analog additions. Nothing here is in the production
//! instrument link.
use core::sync::atomic::{AtomicU32, Ordering};
use vna_hal as hal;
use hal::{
    Adc as _, AdcWatchdog as _, Dac as _, Edge, EdgeEvent, InputEdges as _, Monotonic as _,
    SpiBus as _, SpiMode, SpiTransaction as _,
};

#[unsafe(no_mangle)]
static E5_COMMAND: AtomicU32 = AtomicU32::new(0);
#[unsafe(no_mangle)]
static E5_RESULT: AtomicU32 = AtomicU32::new(0);
#[unsafe(no_mangle)]
static PROBE_PHASE: AtomicU32 = AtomicU32::new(0);
#[unsafe(no_mangle)]
static PROBE_VALUE: AtomicU32 = AtomicU32::new(0);
#[unsafe(no_mangle)]
static PROBE_VALUE2: AtomicU32 = AtomicU32::new(0);

/// Stop marker for the harness, called once after the drivers are
/// constructed (same pattern as `vna_embassy_platform_ready`). The
/// counter keeps the body distinct from that marker so identical
/// code folding cannot merge the two harness stop points.
#[unsafe(no_mangle)]
static PROBE_READY_COUNT: AtomicU32 = AtomicU32::new(0);
#[unsafe(no_mangle)]
#[inline(never)]
pub extern "C" fn vna_embassy_probe_ready() {
    PROBE_READY_COUNT.fetch_add(1, Ordering::Relaxed);
}

struct Board {
    spi: crate::spi::Spi1Dma,
    adc: crate::adc::Analog,
    dac: crate::dac::DacPort,
    inputs: crate::exti::Inputs,
    workspace: &'static mut hal::workspace::HWorkspace,
}

pub fn run_loop() -> ! {
    let mut board = Board {
        spi: crate::spi::Spi1Dma::new(),
        adc: crate::adc::Analog::new(),
        dac: crate::dac::DacPort::new(),
        inputs: crate::exti::Inputs::new(),
        workspace: unsafe {
            &mut *(&raw mut crate::spi_buffer).cast::<hal::workspace::HWorkspace>()
        },
    };
    vna_embassy_probe_ready();
    loop {
        let case = E5_COMMAND.load(Ordering::Relaxed);
        if case != 0 {
            let ok = run_case(&mut board, case);
            E5_COMMAND.store(0, Ordering::Relaxed);
            E5_RESULT.store(if ok { 1 } else { 2 }, Ordering::Relaxed);
        }
    }
}

#[inline(never)]
fn run_case(board: &mut Board, case: u32) -> bool {
    match case {
        1 => sd_modal(board, b"E5STACK.BIN"),
        17 => sd_modal(board, b"LongNameEmbassy.txt"),
        2..=4 => spi_check(board, case),
        8 => input_check(board),
        9 => {
            board.dac.write(crate::dac::DacChannel::Two, 0x9123);
            true
        }
        10 => ccm_display(board),
        12 => {
            let first = board.adc.vbat();
            let second = board.adc.vbat();
            PROBE_VALUE.store(first.map_or(u32::MAX, |v| v as u32), Ordering::Relaxed);
            PROBE_VALUE2.store(second.map_or(u32::MAX, |v| v as u32), Ordering::Relaxed);
            first.is_some() && first == second
        }
        13 => {
            let v = board.adc.vbat();
            PROBE_VALUE.store(v.map_or(u32::MAX, |x| x as u32), Ordering::Relaxed);
            v.is_none()
        }
        14 => {
            crate::adc::start_touch_timer();
            board.adc.set_touch_watchdog(true);
            true
        }
        15 => {
            let code = match board.inputs.poll() {
                Some(EdgeEvent::Edge { input, .. }) => match input {
                    crate::exti::Input::Lever1 => 0,
                    crate::exti::Input::Push => 1,
                    crate::exti::Input::Lever2 => 2,
                    crate::exti::Input::Touch => 3,
                },
                Some(EdgeEvent::Overflow) => 254,
                None => 255,
            };
            PROBE_VALUE.store(code, Ordering::Relaxed);
            true
        }
        16 => {
            let v = board.adc.sample(crate::adc::AdcChannel::TouchX);
            PROBE_VALUE.store(v as u32, Ordering::Relaxed);
            true
        }
        _ => false,
    }
}

// Retained modal file_command (stack_probe.rs:86-140) without the
// CDC console feed: mount -> write 953 B -> sync -> read back from
// offset 101 -> directory check -> unlink, through the M5 board
// wiring (src/sd.rs) over the real Spi1Dma. Case 17 repeats it with
// a long file name, then remounts and reads it back before the
// unlink, so the LFN directory entries are re-parsed cold.
fn fat_code(e: vna_fatfs::FatError) -> u32 {
    use vna_fatfs::FatError::*;
    match e {
        DiskErr => 1,
        IntErr => 2,
        NotReady => 3,
        NoFile => 4,
        NoPath => 5,
        InvalidName => 6,
        Denied => 7,
        Exist => 8,
        InvalidObject => 9,
        WriteProtected => 10,
        InvalidDrive => 11,
        NotEnabled => 12,
        NoFilesystem => 13,
        MkfsAborted => 14,
        Timeout => 15,
        Locked => 16,
        NotEnoughCore => 17,
        TooManyOpenFiles => 18,
        InvalidParameter => 19,
        MountInvalidated => 20,
        AlreadyMounted => 21,
        FileAlreadyOpen => 22,
        Unknown(n) => 100 + n,
    }
}

#[inline(never)]
fn sd_modal(board: &mut Board, file: &[u8]) -> bool {
    use vna_fatfs::{FileInfo, OpenMode};
    let mut card = vna_drivers::sd::SdCard::c_compat();
    let write_once = |board: &mut Board, card: &mut vna_drivers::sd::SdCard| {
        crate::sd::with_mounted(
            &mut board.workspace.storage(),
            card,
            &mut board.spi,
            |mounted, disk| {
                let (volume, buf) = mounted.split();
                let data = &mut buf[..953];
                for (i, byte) in data.iter_mut().enumerate() {
                    *byte = i as u8;
                }
                let mut written = Ok(0);
                volume.with_file(
                    disk,
                    file,
                    OpenMode::READ_WRITE_CREATE_ALWAYS,
                    &mut |f| {
                        written = f.write(data).and_then(|n| f.sync().map(|()| n));
                    },
                )??;
                Ok(written? == data.len())
            },
        )
    };
    match write_once(board, &mut card) {
        Ok(true) => {}
        other => {
            // Stage 1 failure code for the harness assertion text.
            let code = match other {
                Ok(false) => 900,
                Err(e) => 100 + fat_code(e),
                Ok(true) => unreachable!(),
            };
            PROBE_VALUE.store(code, Ordering::Relaxed);
            return false;
        }
    }
    // Second mount (a fresh disk_initialize): read back, verify the
    // directory entry, unlink. For the 8.3 case this is the same
    // mount the retained probe verifies in; splitting it proves
    // remount for both cases.
    let second = crate::sd::with_mounted(
        &mut board.workspace.storage(),
        &mut card,
        &mut board.spi,
        |mounted, disk| {
            let (volume, buf) = mounted.split();
            let data = &mut buf[..953];
            data.fill(0xA5);
            let mut read = Ok(0);
            volume.with_file(disk, file, OpenMode::READ, &mut |f| {
                read = f.seek(101).and_then(|()| f.read(data));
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
            let mut found = false;
            while dir.read_next(disk, &mut info)? {
                if info.name_bytes() == file && info.size == 953 {
                    found = true;
                    break;
                }
            }
            dir.close(disk)?;
            volume.unlink(disk, file)?;
            Ok(found)
        },
    );
    match second {
        Ok(true) => true,
        Ok(false) => {
            PROBE_VALUE.store(901, Ordering::Relaxed);
            false
        }
        Err(e) => {
            PROBE_VALUE.store(200 + fat_code(e), Ordering::Relaxed);
            false
        }
    }
}

// Retained input_check (stack_probe.rs:49), with pending bits
// seeded into EXTI PR and the production serve() called per
// channel, where the retained check calls its C button callback.
fn input_check(board: &mut Board) -> bool {
    fn wr(address: usize, value: u32) {
        unsafe { core::ptr::write_volatile(address as *mut u32, value) }
    }
    fn rd(address: usize) -> u32 {
        unsafe { core::ptr::read_volatile(address as *const u32) }
    }
    // SWIER is the hardware way to raise an EXTI pending bit in
    // software; PR itself is write-one-to-clear.
    const EXTI_SWIER: usize = 0x4001_0410;
    let start = crate::clock::BoardClock.now();
    if board.inputs.pending() {
        return false;
    }
    for channel in [1u8, 2, 3, 1, 2] {
        wr(EXTI_SWIER, rd(EXTI_SWIER) | (1 << channel));
        crate::exti::serve(channel);
    }
    if !board.inputs.pending()
        || !matches!(board.inputs.poll(), Some(EdgeEvent::Overflow))
    {
        return false;
    }
    for expected in [
        crate::exti::Input::Lever1,
        crate::exti::Input::Push,
        crate::exti::Input::Lever2,
        crate::exti::Input::Lever1,
    ] {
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

// Retained spi_check (stack_probe.rs:152), unchanged in shape: the
// harness observes PROBE_PHASE and the DMA/wire model around it.
#[inline(never)]
fn spi_check(board: &mut Board, case: u32) -> bool {
    let (cell, spare) = board.workspace.cells();
    cell.fill(0xA5);
    let mut guard = board.spi.select(if case == 4 {
        SpiMode::SdWrite
    } else {
        SpiMode::DisplayWrite
    });
    let mut calls = 0;
    guard.start_write(cell, &mut || {
        calls += 1;
        spare[7] = 0x5A;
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
        let mut bytes = [0u8; 3];
        guard.write(b"ignored");
        guard.fill(0xA5A5, 8);
        guard.set_display_data(false);
        guard.read(&mut bytes);
        if bytes != [0xFF; 3] {
            return false;
        }
        bytes.fill(0);
        guard.transfer_in_place(&mut bytes);
        if bytes != [0xFF; 3] || !guard.faulted() {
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
        2 => !fault && calls == 2 && spare[7] == 0x5A && &spare[..3] == b"abc",
        3 | 4 => fault && calls == 2,
        _ => false,
    }
}

// Retained ccm_display (stack_probe.rs:247): the source lives in
// CPU-only CCM. The Embassy linker keeps CCM for GRAPH alone, so
// the probe stages its three bytes at the base of that same CCM
// window; the CPU-prefix plus SRAM tail bounce under test is
// identical.
fn ccm_display(board: &mut Board) -> bool {
    let cell = unsafe { core::slice::from_raw_parts_mut(0x1000_0000 as *mut u8, 3) };
    cell.copy_from_slice(b"CCM");
    let cell: &[u8] = cell;
    let mut selection = board.spi.select(SpiMode::DisplayWrite);
    let mut calls = 0;
    selection.start_write(core::hint::black_box(cell), &mut || {
        calls += 1;
        PROBE_PHASE.store(1, Ordering::Relaxed);
    });
    PROBE_PHASE.store(2, Ordering::Relaxed);
    calls == 1 && !selection.faulted()
}
