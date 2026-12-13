//! I2C1 port (plan M3, section 3.2 I2C1 row): custom driver directly
//! on `stm32_metapac::I2C1`, because `embassy_stm32::i2c::I2c` exposes
//! neither the dynamic TIMINGR switch nor the exact `4837afc` error
//! semantics below.
//!
//! Transliterated, not re-derived, from the retained F303 path the
//! 20-case oracle (`rust/checks/h4_i2c.py`,
//! `tests/reference-c-h4-4837afc/`) pins:
//! - transfer core: `rust/backend/board_glue.c:194-267` (`i2c_wait`,
//!   `i2c_phase`, `vna_i2c_transfer`, `NANOVNA_F303` branches), itself
//!   the bounded/RELOAD extension of `i2c_v2.c:37-92` at `4837afc`;
//! - timing switch: `i2c_v2.c:25-29` (`i2c_set_timings`) via
//!   `rust/backend/board_glue.c:122-125`;
//! - bus start: `i2c_v2.c:31-34` (`i2c_start`: clock on, init timing);
//! - TIMINGR values: `hardware.h:69-77` (72 MHz branch, speed 900 from
//!   `NANOVNA_STM32_F303/mcuconf.h:66`) through the
//!   `STM32_I2C_TIMINGS` macro at `hardware.h:51-55`;
//! - pins: `NANOVNA_STM32_F303/board.h:241-242,338-339` (PB8/PB9 AF4,
//!   push-pull, pull-up, 100 MHz speed class);
//! - port/error latch shape: `rust/boards/retained/peripherals.rs:51-96`.
//!
//! Register access goes through the `pac::I2C1` base pointer with the
//! metapac `i2c_v2` offsets (CR1 +0x00, CR2 +0x04, TIMINGR +0x10,
//! ISR +0x18, ICR +0x1C, RXDR +0x24, TXDR +0x28) as single volatile
//! accesses, so the read/write sequence is exactly the C one the
//! Unicorn bus model counts (one TIM2 read per `wait` poll that
//! reaches the deadline test, one CR1 write at PE-on and at the
//! PE-off recovery, three CR1 reads while PE is low).
use hal::Monotonic as _;
use vna_hal as hal;

fn rd(address: usize) -> u32 {
    // Fixed STM32F303 peripheral registers, always mapped, word-aligned.
    unsafe { core::ptr::read_volatile(address as *const u32) }
}
fn wr(address: usize, value: u32) {
    unsafe { core::ptr::write_volatile(address as *mut u32, value) }
}

fn base() -> usize {
    stm32_metapac::I2C1.as_ptr() as usize
}
fn cr1() -> usize {
    base()
}
fn cr2() -> usize {
    base() + 0x04
}
fn timingr() -> usize {
    base() + 0x10
}
fn isr() -> usize {
    base() + 0x18
}
fn icr() -> usize {
    base() + 0x1C
}
fn rxdr() -> usize {
    base() + 0x24
}
fn txdr() -> usize {
    base() + 0x28
}

// ISR bits (board_glue.c I2C_ISR_* names).
const TXIS: u32 = 1 << 1;
const RXNE: u32 = 1 << 2;
const NACKF: u32 = 1 << 4;
const STOPF: u32 = 1 << 5;
const TC: u32 = 1 << 6;
const TCR: u32 = 1 << 7;
const BERR: u32 = 1 << 8;
const ARLO: u32 = 1 << 9;
const OVR: u32 = 1 << 10;
const BUSY: u32 = 1 << 15;
// CR1/CR2 bits.
const PE: u32 = 1 << 0;
const RD_WRN: u32 = 1 << 10;
const START: u32 = 1 << 13;
const RELOAD: u32 = 1 << 24;
const AUTOEND: u32 = 1 << 25;
/// STOPCF|NACKCF|BERRCF|ARLOCF|OVRCF (board_glue.c:240).
const CLEAR: u32 = STOPF | NACKF | BERR | ARLO | OVR;
/// 20 ms at the 100 kHz TIM2 tick (board_glue.c:208 `>= 2000`).
const DEADLINE_TICKS: u32 = 2000;

/// `STM32_I2C_TIMINGS` (hardware.h:51-55).
const fn timings(presc: u32, scldel: u32, sdadel: u32, sclh: u32, scll: u32) -> u32 {
    (presc << 28) | (scldel << 20) | (sdadel << 16) | (sclh << 8) | scll
}
/// `STM32_I2C_INIT_T`, 72 MHz branch (hardware.h:70).
pub const INIT_TIMING: u32 = timings(0, 20, 20, 80, 100);
/// `STM32_I2C_TIMINGR` at speed 900, 72 MHz branch (hardware.h:77).
pub const WORKING_TIMING: u32 = timings(0, 10, 10, 40, 65);
const _: () = assert!(INIT_TIMING == 0x0154_5064);
const _: () = assert!(WORKING_TIMING == 0x00AA_2841);

fn now() -> u32 {
    crate::clock::BoardClock.now().0
}

/// `i2c_set_timings` (i2c_v2.c:25-29): PE low, load TIMINGR, PE high.
fn set_timings(timing: u32) {
    wr(cr1(), rd(cr1()) & !PE);
    wr(timingr(), timing);
    wr(cr1(), rd(cr1()) | PE);
}

#[unsafe(no_mangle)]
pub extern "C" fn vna_i2c_initial_timing() {
    set_timings(INIT_TIMING);
}

#[unsafe(no_mangle)]
pub extern "C" fn vna_i2c_working_timing() {
    set_timings(WORKING_TIMING);
}

/// `i2c_wait`, F303 branch (board_glue.c:194-213). One deadline from
/// `start` covers the whole transfer. A spurious BERR (ES0204 2.5.7)
/// is cleared in place and never terminates or extends the wait;
/// NACKF returns 1 before the ARLO/OVR bus-error test returns 3, and
/// both precede the flag test, so a fault latched on the final byte
/// still fails the STOPF wait.
/// The ES0204 spurious-BERR clear as its own call, so the store is
/// an unconditional `str` in a leaf function rather than a
/// predicated store inside an IT block. The register sequence is
/// unchanged (one ICR write per poll that sees BERR, before the
/// NACKF test); the shape only avoids an emulator fault the
/// Unicorn harness hits when a memory hook fires mid-IT-block
/// (observed as a skipped epilogue load after the clear).
#[inline(never)]
fn clear_berr() {
    wr(icr(), BERR);
}

fn wait(mask: u32, set: bool, start: u32) -> u8 {
    loop {
        let status = rd(isr());
        if status & BERR != 0 {
            clear_berr();
        }
        if status & NACKF != 0 {
            return 1;
        }
        if status & (ARLO | OVR) != 0 {
            return 3;
        }
        if ((status & mask) != 0) == set {
            return 0;
        }
        if now().wrapping_sub(start) >= DEADLINE_TICKS {
            return 2;
        }
    }
}

/// `i2c_phase` (board_glue.c:215-237): one addressed phase in 255 B
/// RELOAD chunks. Only the first chunk carries START; a non-final
/// chunk carries RELOAD, the final chunk AUTOEND iff `stop`. Received
/// bytes are stored as they arrive, so a later fault leaves the
/// received prefix in `rx` (the `vna_hal::I2c` contract).
fn phase(
    addr: u8,
    tx: *const u8,
    rx: *mut u8,
    len: usize,
    reading: bool,
    stop: bool,
    started_at: u32,
) -> u8 {
    let mut start_bit = START;
    let mut len = len;
    let mut tx = tx;
    let mut rx = rx;
    loop {
        let count = if len > 255 { 255 } else { len };
        len -= count;
        let mut command = ((addr as u32) << 1) | ((count as u32) << 16) | start_bit;
        if reading {
            command |= RD_WRN;
        }
        if len != 0 {
            command |= RELOAD;
        } else if stop {
            command |= AUTOEND;
        }
        wr(cr2(), command);
        start_bit = 0;
        for _ in 0..count {
            let error = wait(if reading { RXNE } else { TXIS }, true, started_at);
            if error != 0 {
                return error;
            }
            if reading {
                // Each pointer advances only within the caller's slice.
                unsafe {
                    *rx = rd(rxdr()) as u8;
                    rx = rx.add(1);
                }
            } else {
                unsafe {
                    wr(txdr(), *tx as u32);
                    tx = tx.add(1);
                }
            }
        }
        let flag = if len != 0 {
            TCR
        } else if stop {
            STOPF
        } else {
            TC
        };
        let error = wait(flag, true, started_at);
        if error != 0 {
            return error;
        }
        if len == 0 {
            return 0;
        }
    }
}

/// `vna_i2c_transfer`, F303 branch (board_glue.c:239-267), kept at
/// the same C ABI the retained board and `rust/checks/h4_i2c.py`
/// call. Returns 0 ok, 1 NACK, 2 timeout, 3 bus/invalid. The empty
/// transfer is rejected before any register or tick access. On any
/// error PE is dropped for at least three APB clocks (three CR1
/// reads) and TIMINGR is preserved; the next transfer re-enables PE.
#[unsafe(no_mangle)]
pub extern "C" fn vna_i2c_transfer(
    addr: u8,
    tx: *const u8,
    wn: usize,
    rx: *mut u8,
    rn: usize,
) -> u8 {
    if wn == 0 && rn == 0 {
        return 3;
    }
    // One budget covers bus acquisition, every byte, repeated START and STOP.
    let started_at = now();
    wr(cr1(), rd(cr1()) | PE);
    wr(icr(), CLEAR);
    let mut error = wait(BUSY, false, started_at);
    if error == 0 && (wn != 0 || rn == 0) {
        error = phase(
            addr,
            tx,
            core::ptr::null_mut(),
            wn,
            false,
            rn == 0,
            started_at,
        );
    }
    if error == 0 && rn != 0 {
        error = phase(addr, core::ptr::null(), rx, rn, true, true, started_at);
    }
    if error != 0 {
        wr(cr1(), rd(cr1()) & !PE);
        core::hint::black_box(rd(cr1()));
        core::hint::black_box(rd(cr1()));
        core::hint::black_box(rd(cr1()));
    }
    error
}

/// Board I2C1 port over the transfer core above. The first error
/// latches until `take_error`, exactly as the retained port
/// (`rust/boards/retained/peripherals.rs:69-96`).
pub struct I2c1Port {
    error: Option<hal::I2cError>,
}

impl I2c1Port {
    pub const fn new() -> Self {
        Self { error: None }
    }

    /// Init timing, before codec setup (board_glue.c:122).
    pub fn use_initial_timing(&mut self) {
        vna_i2c_initial_timing();
    }

    /// Working (900 kHz) timing, after codec setup (board_glue.c:125).
    pub fn use_working_timing(&mut self) {
        vna_i2c_working_timing();
    }
}

impl Default for I2c1Port {
    fn default() -> Self {
        Self::new()
    }
}

impl hal::I2c for I2c1Port {
    fn rfdbg_mcu(&self) -> hal::RfdbgMcu {
        // Plain reads only (no writes, no RXDR read), so the
        // sample leaves ISR exactly as the warm reset left it.
        // RCC CFGR3 (clock.rs) and GPIOB MODER/IDR/AFRH (gpio.rs).
        hal::RfdbgMcu {
            isr: rd(isr()),
            cr1: rd(cr1()),
            timingr: rd(timingr()),
            cfgr3: rd(0x4002_1030),
            gpiob_idr: rd(crate::gpio::GPIOB + 0x10),
            gpiob_moder: rd(crate::gpio::GPIOB),
            gpiob_afrh: rd(crate::gpio::GPIOB + 0x24),
        }
    }
    fn write(&mut self, addr: hal::Address7, bytes: &[u8]) {
        self.write_read(addr, bytes, &mut []);
    }
    fn write_read(&mut self, addr: hal::Address7, write: &[u8], read: &mut [u8]) {
        if self.error.is_some() {
            return;
        }
        // Both slices stay borrowed through STOP or peripheral recovery.
        self.error = match vna_i2c_transfer(
            addr.get(),
            write.as_ptr(),
            write.len(),
            read.as_mut_ptr(),
            read.len(),
        ) {
            0 => None,
            1 => Some(hal::I2cError::Nack),
            2 => Some(hal::I2cError::Timeout),
            _ => Some(hal::I2cError::Bus),
        };
    }
    fn take_error(&mut self) -> Option<hal::I2cError> {
        self.error.take()
    }
}

/// Warm-reset bus clear (deliberate difference; C has none:
/// `i2c_start`, i2c_v2.c:31-34, only enables the clock and loads the
/// init timing). Only the MCU resets on a warm reset, so a slave
/// (Si5351 or AIC3204) left mid-byte can hold SDA low waiting for
/// clocks that never come; the peripheral then sees BUSY forever
/// and every transfer times out into the error latch. Nine SCL
/// clocks flush any pending byte plus its ACK bit, and the STOP
/// that follows resets every slave state machine (the standard
/// I2C bus-clear sequence). Harmless when not needed: the lines
/// are sampled first as released open-drain outputs, and on a cold
/// boot both read high from the pull-ups, so no clock or STOP is
/// generated and the AF4 setup below is exactly the C one. Bounded
/// at 9 clocks even if a slave also holds SCL low (open-drain
/// cannot force it; the peripheral path then reports its usual
/// timeout instead of hanging here). Runs before the peripheral
/// clock is enabled, under the startup interrupt mask, so the
/// half-period is a cycle spin (~5 us at 72 MHz, a 100 kHz clock),
/// never a WFI delay.
fn bus_clear() {
    use crate::gpio::{GPIOB, enable_clock, pad_is_high, set_pad};
    // GPIOB register offsets (gpio.rs MODER/OTYPER/PUPDR), PB8/PB9.
    const MODER: usize = 0x00;
    const OTYPER: usize = 0x04;
    const PUPDR: usize = 0x0C;
    enable_clock(GPIOB);
    for pin in [8u8, 9] {
        // Released before the mode switch, so open-drain never
        // drives the bus low on entry (gpio.rs set_pad ordering).
        set_pad(GPIOB, pin, true);
        wr(GPIOB + OTYPER, rd(GPIOB + OTYPER) | (1 << pin));
        let m2 = 3u32 << (pin * 2);
        wr(GPIOB + PUPDR, (rd(GPIOB + PUPDR) & !m2) | (1 << (pin * 2)));
        wr(GPIOB + MODER, (rd(GPIOB + MODER) & !m2) | (1 << (pin * 2)));
    }
    if pad_is_high(GPIOB, 8) && pad_is_high(GPIOB, 9) {
        return;
    }
    for _ in 0..9 {
        if pad_is_high(GPIOB, 9) {
            break;
        }
        set_pad(GPIOB, 8, false);
        cortex_m::asm::delay(360);
        set_pad(GPIOB, 8, true);
        cortex_m::asm::delay(360);
    }
    // STOP: SDA low, then SCL high, then SDA high.
    set_pad(GPIOB, 9, false);
    cortex_m::asm::delay(360);
    set_pad(GPIOB, 8, true);
    cortex_m::asm::delay(360);
    set_pad(GPIOB, 9, true);
    cortex_m::asm::delay(360);
}

/// Bus start (`i2c_start`, i2c_v2.c:31-34) plus the board.h pin setup
/// the retained `boardInit` applied statically: PB8 SCL / PB9 SDA on
/// AF4, push-pull with pull-up at the 100 MHz speed class
/// (board.h:258-259,274-275,290-291,306-307). Runs once, under the
/// startup interrupt mask, after `clock::after_init` has selected
/// `I2C1SW=SYSCLK`; the pin handles are forgotten so the alternate
/// function stays attached for the life of the program.
pub fn init(
    scl: embassy_stm32::Peri<'_, embassy_stm32::peripherals::PB8>,
    sda: embassy_stm32::Peri<'_, embassy_stm32::peripherals::PB9>,
) {
    use embassy_stm32::gpio::{AfType, Flex, OutputType, Pull, Speed};
    bus_clear();
    let af = AfType::output_pull(OutputType::PushPull, Speed::VeryHigh, Pull::Up);
    let mut scl = Flex::new(scl);
    scl.set_as_af_unchecked(4, af);
    let mut sda = Flex::new(sda);
    sda.set_as_af_unchecked(4, af);
    core::mem::forget((scl, sda));
    stm32_metapac::RCC.apb1enr().modify(|w| w.set_i2c1en(true));
    set_timings(INIT_TIMING);
}
