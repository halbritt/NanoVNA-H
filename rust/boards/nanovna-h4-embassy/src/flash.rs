//! Internal-flash port (plan M1): halfword program with erased check
//! and readback verify, single-page erase, never an implicit erase.
//!
//! Transliterated from the retained pair, which splits the job the
//! same way: range/erased validation in
//! `rust/boards/retained/peripherals.rs:237-261`, the register
//! sequence in `rust/backend/board_glue.c:336-363`
//! (`vna_flash_program`, explicitly the no-erase primitive) over
//! `NANOVNA_STM32_F303/flash.c` (`flash_wait_for_last_operation`,
//! `flash_unlock`/`flash_lock`, `flash_erase_page0`).
use vna_hal as hal;
use hal::Monotonic as _;

fn rd(address: usize) -> u32 {
    unsafe { core::ptr::read_volatile(address as *const u32) }
}
fn wr(address: usize, value: u32) {
    unsafe { core::ptr::write_volatile(address as *mut u32, value) }
}

// FLASH controller 0x4002_2000 (RM0316): KEYR +0x04, SR +0x0C, CR +0x10, AR +0x14.
const FLASH_KEYR: usize = 0x4002_2004;
const FLASH_SR: usize = 0x4002_200C;
const FLASH_CR: usize = 0x4002_2010;
const FLASH_AR: usize = 0x4002_2014;
const SR_BSY: u32 = 1 << 0;
const SR_ERRORS: u32 = (1 << 2) | (1 << 4); // PGERR | WRPERR
const SR_CLEAR: u32 = SR_ERRORS | (1 << 5); // + EOP (flash.c FLASH_SR_CLEAR)
const CR_PG: u32 = 1 << 0;
const CR_PER: u32 = 1 << 1;
const CR_STRT: u32 = 1 << 6;
const CR_LOCK: u32 = 1 << 7;
const KEY1: u32 = 0x4567_0123;
const KEY2: u32 = 0xCDEF_89AB;

/// Saved-data window (link_f303.x flash7) and whole device window.
const SAVED: core::ops::Range<u32> = 0x0802_3800..0x0804_0000;
const WHOLE: core::ops::Range<u32> = 0x0800_0000..0x0804_0000;
/// F303 page size (`flash.c` FLASH_PAGESIZE; retained erase validates
/// page alignment in peripherals.rs:238-241).
const PAGE: u32 = 2048;

pub struct FlashPort;

fn view<'a>(range: &core::ops::Range<u32>, address: u32, len: usize) -> Result<&'a [u8], ()> {
    let end = address.checked_add(len as u32).ok_or(())?;
    if address < range.start || end > range.end {
        return Err(());
    }
    // Checked against the memory-mapped flash window; never mutated
    // through this view (erase/program take &mut self).
    Ok(unsafe { core::slice::from_raw_parts(address as *const u8, len) })
}

/// BSY bound in TIM2 ticks (100 kHz): 100 ms. A halfword
/// program is tens of microseconds and a 2 KiB page erase is
/// tens of milliseconds worst case (RM0316 flash timings), so
/// this keeps margin over the slowest operation `wait_idle`
/// serves. Erase/program run only on the save path
/// (storage/mod.rs store), never during boot (`load_config`
/// only reads through `view`), but the C wait is unbounded
/// (`flash_wait_for_last_operation`), so it is bounded the
/// same way as the ADC polls in adc.rs.
const BSY_TIMEOUT: u32 = 10_000; // 100 ms

fn wait_idle() -> u32 {
    let start = crate::clock::BoardClock.now();
    while rd(FLASH_SR) & SR_BSY != 0 {
        if crate::clock::BoardClock.now().elapsed_since(start).0 >= BSY_TIMEOUT {
            // Report through the same SR_ERRORS the callers
            // already test, so a stuck controller fails the
            // erase/program instead of hanging the foreground.
            return rd(FLASH_SR) | SR_ERRORS;
        }
    }
    rd(FLASH_SR)
}

fn unlock() {
    if rd(FLASH_CR) & CR_LOCK != 0 {
        wr(FLASH_KEYR, KEY1);
        wr(FLASH_KEYR, KEY2);
    }
}

fn lock() {
    wr(FLASH_CR, rd(FLASH_CR) | CR_LOCK);
}

impl hal::Flash for FlashPort {
    type Error = ();
    fn view(&self, address: u32, len: usize) -> Result<&[u8], ()> {
        view(&SAVED, address, len)
    }

    #[inline(never)] // cold path; keeps a harness-callable symbol like retained vna_flash_program
    fn erase_page(&mut self, page_address: u32) -> Result<(), ()> {
        if !page_address.is_multiple_of(PAGE) {
            return Err(());
        }
        view(&SAVED, page_address, PAGE as usize)?;
        unlock();
        // flash_erase_page0 (flash.c): PER + AR + STRT, wait, report.
        wait_idle();
        wr(FLASH_SR, SR_CLEAR);
        wr(FLASH_CR, rd(FLASH_CR) | CR_PER);
        wr(FLASH_AR, page_address);
        wr(FLASH_CR, rd(FLASH_CR) | CR_STRT);
        let sr = wait_idle();
        wr(FLASH_CR, rd(FLASH_CR) & !CR_PER);
        wr(FLASH_SR, SR_CLEAR);
        lock();
        if sr & SR_ERRORS != 0 { Err(()) } else { Ok(()) }
    }

    #[inline(never)] // cold path; keeps a harness-callable symbol like retained vna_flash_program
    fn program(&mut self, address: u32, halfwords: &[u16]) -> Result<(), ()> {
        if !address.is_multiple_of(2) {
            return Err(());
        }
        // Erased check first (peripherals.rs:253-259): every target
        // halfword must already hold the new value or still be erased.
        // No erase happens here, implicit or otherwise.
        let before = view(&SAVED, address, core::mem::size_of_val(halfwords))?;
        for (old, new) in before.chunks_exact(2).zip(halfwords) {
            let old = u16::from_le_bytes([old[0], old[1]]);
            if old != 0xFFFF && old != *new {
                return Err(());
            }
        }
        unlock();
        let mut ok = true;
        for (i, &data) in halfwords.iter().enumerate() {
            let dst = (address as usize + 2 * i) as *mut u16;
            // vna_flash_program F303 path: identical content is skipped.
            if unsafe { core::ptr::read_volatile(dst) } == data {
                continue;
            }
            wait_idle();
            wr(FLASH_SR, SR_CLEAR);
            wr(FLASH_CR, rd(FLASH_CR) | CR_PG);
            unsafe { core::ptr::write_volatile(dst, data) }
            let sr = wait_idle();
            // Readback verify (board_glue.c:356).
            ok = sr & SR_ERRORS == 0 && unsafe { core::ptr::read_volatile(dst) } == data;
            wr(FLASH_CR, rd(FLASH_CR) & !CR_PG);
            wr(FLASH_SR, SR_CLEAR);
            if !ok {
                break;
            }
        }
        lock();
        if ok { Ok(()) } else { Err(()) }
    }
}

impl hal::ProgramFlash for FlashPort {
    fn program_view(&self, address: u32, len: usize) -> Result<&[u8], ()> {
        view(&WHOLE, address, len)
    }
}
