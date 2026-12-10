//! USART1 console transport (plan M2; section 3.2 USART row at
//! `docs/rust-port/EMBASSY-PORT-PLAN.md:162`).
//!
//! A board PAC interrupt handler on USART1 (IRQ 37, priority P2
//! `0x20`, plan line 147, set by src/clock.rs) moves bytes
//! directly between the wire registers and the foreground SPSC
//! rings, one byte per RXNE or TXE event. The foreground end is
//! [`Serial`], the `vna_hal::Uart` impl over the same rings, and
//! it sets TXEIE after queueing so the handler drains the ring.
//! This replaced the `BufferedUart` plus TIM7-pump shape in the
//! size-shrink lane (plan M2 allows either); the rings, timeouts
//! and baud validation below are unchanged, and there is no
//! second internal buffer for a reset to recall.
//!
//! Baud changes keep the retained contract exactly:
//! `set_baud` rejects a divisor outside `16..=65535` before any
//! register move (`rust/boards/retained/peripherals.rs:197-203`,
//! divisor = USART clock / baud, truncation as there). The BRR
//! update is serialized with the IRQ handler by writing it in a
//! PRIMASK section with UE dropped around the write, as the
//! reference manual requires for a BRR change; that is also the
//! path the Unicorn harness calls, and it is named as such there.

use vna_hal as hal;
#[cfg(target_arch = "arm")]
use vna_hal::Monotonic as _;

#[cfg(target_arch = "arm")]
use crate::clock::BoardClock;
use crate::ring::UartRing;

/// Receive ring: USART1 IRQ produces, foreground consumes (64 B).
#[unsafe(no_mangle)]
pub static vna_uart_rx_ring: UartRing = UartRing::new();
/// Transmit ring: foreground produces, USART1 IRQ consumes (64 B).
#[unsafe(no_mangle)]
pub static vna_uart_tx_ring: UartRing = UartRing::new();

/// USART1 kernel clock: APB2 at 72 MHz (`APBPrescaler::DIV1` in
/// src/clock.rs `embassy_config`). The retained divisor used
/// `SD1.clock` (board_glue.c:105-107), which is the same APB2
/// clock ChibiOS computed for USART1 on this tree.
pub const USART1_CLOCK_HZ: u32 = 72_000_000;
/// Fallback when the loaded config speed fails validation
/// (board_glue.c:105-107 used `SERIAL_DEFAULT_BITRATE`; the
/// config default itself is 38,400 at
/// `rust/crates/vna-core/src/app/defaults.rs:73`).
pub const DEFAULT_BAUD: u32 = 38_400;

/// The retained divisor rule, shared by `set_baud`, the boot
/// speed selection and the harness: `16..=65535` or reject.
pub fn baud_divisor(baud: u32) -> Option<u32> {
    if baud == 0 {
        return None;
    }
    let divisor = USART1_CLOCK_HZ / baud;
    (16..=65535).contains(&divisor).then_some(divisor)
}

/// The validated boot speed: the loaded config value if its
/// divisor passes, else the default (board_glue.c:105-107).
pub fn boot_baud(config_speed: u32) -> u32 {
    if baud_divisor(config_speed).is_some() {
        config_speed
    } else {
        DEFAULT_BAUD
    }
}

#[cfg(target_arch = "arm")]
const USART1_BASE: usize = 0x4001_3800;
#[cfg(target_arch = "arm")]
const USART1_CR1: usize = USART1_BASE;
#[cfg(target_arch = "arm")]
const USART1_BRR: usize = USART1_BASE + 0x0C;
#[cfg(target_arch = "arm")]
const USART1_ISR: usize = USART1_BASE + 0x1C;
#[cfg(target_arch = "arm")]
const USART1_ICR: usize = USART1_BASE + 0x20;
#[cfg(target_arch = "arm")]
const USART1_RDR: usize = USART1_BASE + 0x24;
#[cfg(target_arch = "arm")]
const USART1_TDR: usize = USART1_BASE + 0x28;
// CR1 bits.
#[cfg(target_arch = "arm")]
const UE: u32 = 1 << 0;
#[cfg(target_arch = "arm")]
const RE: u32 = 1 << 2;
#[cfg(target_arch = "arm")]
const TE: u32 = 1 << 3;
#[cfg(target_arch = "arm")]
const RXNEIE: u32 = 1 << 5;
#[cfg(target_arch = "arm")]
const TXEIE: u32 = 1 << 7;
// ISR bits.
#[cfg(target_arch = "arm")]
const RXNE: u32 = 1 << 5;
#[cfg(target_arch = "arm")]
const TXE: u32 = 1 << 7;
/// PE, FE, NE and ORE occupy ISR and ICR bits 0-3 alike.
#[cfg(target_arch = "arm")]
const ERROR_FLAGS: u32 = 0x0F;
/// IDLECF: an idle line can set IDLE beside RXNE, and no code
/// here acts on it, so the handler and the flush just clear it.
#[cfg(target_arch = "arm")]
const IDLECF: u32 = 1 << 4;
// NVIC (Cortex-M4 PPB); USART1 is IRQ 37 on F303 (word 1, bit 5),
// the same number clock.rs uses for its P2 priority byte.
#[cfg(target_arch = "arm")]
const NVIC_ISER1: usize = 0xE000_E104;
#[cfg(target_arch = "arm")]
const NVIC_ICPR1: usize = 0xE000_E284;
#[cfg(target_arch = "arm")]
const IRQ_USART1_BIT: u32 = 1 << (37 - 32);

#[cfg(target_arch = "arm")]
fn rd(address: usize) -> u32 {
    unsafe { core::ptr::read_volatile(address as *const u32) }
}
#[cfg(target_arch = "arm")]
fn wr(address: usize, value: u32) {
    unsafe { core::ptr::write_volatile(address as *mut u32, value) }
}

/// The BRR value at oversampling 16: `clock / baud` rounded to
/// nearest, where the register holds USARTDIV in its 12.4
/// fixed-point form, so the rounded quotient is the raw
/// register value. Every baud that passes [`baud_divisor`] got
/// this same value from the old `BufferedUart` configuration,
/// whose oversampling-8 path only engages below a divisor of
/// 16, so the wire rate is unchanged.
#[cfg(target_arch = "arm")]
fn brr_value(baud: u32) -> u32 {
    (USART1_CLOCK_HZ + baud / 2) / baud
}

/// Configure USART1 on PA9 (TX) and PA10 (RX) at the validated
/// boot `baud` and enable its interrupt. Pin electricals match
/// what `BufferedUart` set from its default config: AF7
/// push-pull at medium speed for TX, AF7 floating input for RX
/// (alternate 7 at `NANOVNA_STM32_F303/board.h:126-127`).
/// The register shape is likewise the old driver's: 8 data
/// bits, no parity, 1 stop bit, no flow control, from the
/// reset state plus BRR and UE, TE, RE and RXNEIE in CR1.
/// TXEIE is set later by the foreground write path, and the
/// P2 priority byte is already in place from
/// `clock::after_init` (src/clock.rs, IRQ 37 at `0x20`).
#[cfg(target_arch = "arm")]
pub fn init(
    tx: embassy_stm32::Peri<'_, embassy_stm32::peripherals::PA9>,
    rx: embassy_stm32::Peri<'_, embassy_stm32::peripherals::PA10>,
    baud: u32,
) {
    use embassy_stm32::gpio::{AfType, Flex, OutputType, Pull, Speed};
    let mut tx = Flex::new(tx);
    tx.set_as_af_unchecked(7, AfType::output(OutputType::PushPull, Speed::Medium));
    let mut rx = Flex::new(rx);
    rx.set_as_af_unchecked(7, AfType::input(Pull::None));
    core::mem::forget((tx, rx));

    stm32_metapac::RCC.apb2enr().modify(|w| w.set_usart1en(true));
    stm32_metapac::RCC.apb2rstr().modify(|w| w.set_usart1rst(true));
    stm32_metapac::RCC.apb2rstr().modify(|w| w.set_usart1rst(false));
    wr(USART1_BRR, brr_value(baud));
    wr(USART1_CR1, UE | TE | RE | RXNEIE);
    wr(NVIC_ICPR1, IRQ_USART1_BIT);
    wr(NVIC_ISER1, IRQ_USART1_BIT);
}

/// The wire end of both rings. RXNE moves one received byte
/// into the RX ring (dropped if the ring is full, as a full
/// internal buffer dropped it in the old shape) and the error
/// flags are cleared whether or not a byte arrived, so an
/// overrun cannot wedge the vector. TXE loads the next TX
/// ring byte, or clears TXEIE when the ring is empty; the
/// next foreground write sets it again.
#[cfg(target_arch = "arm")]
fn on_irq() {
    let isr = rd(USART1_ISR);
    // IDLE (ISR bit 4) and IDLECF (ICR bit 4) share a position.
    let clear = isr & (ERROR_FLAGS | IDLECF);
    if clear != 0 {
        wr(USART1_ICR, clear);
    }
    if isr & RXNE != 0 {
        let byte = rd(USART1_RDR) as u8;
        let _ = vna_uart_rx_ring.push_byte(byte);
    }
    if isr & TXE != 0 && rd(USART1_CR1) & TXEIE != 0 {
        match vna_uart_tx_ring.pop_byte() {
            Some(byte) => wr(USART1_TDR, byte as u32),
            None => wr(USART1_CR1, rd(USART1_CR1) & !TXEIE),
        }
    }
}

#[cfg(target_arch = "arm")]
#[allow(unused_imports)]
use stm32_metapac::interrupt;

/// The board crate's USART1 handler at P2 (plan section 3.1;
/// IRQ 37, enabled by [`init`]).
#[cfg(target_arch = "arm")]
#[cortex_m_rt::interrupt]
fn USART1() {
    on_irq();
}

/// Direct BRR write, the only baud path now that no pump owns
/// the register: validated by the caller, serialized against
/// the IRQ handler by the PRIMASK section, UE dropped around
/// the write and restored (TXEIE survives in the saved CR1).
#[cfg(target_arch = "arm")]
fn write_brr_direct(baud: u32) {
    let brr = brr_value(baud);
    critical_section::with(|_| {
        let cr1 = rd(USART1_CR1);
        wr(USART1_CR1, cr1 & !UE);
        wr(USART1_BRR, brr);
        wr(USART1_CR1, cr1);
    });
}

/// Ask the IRQ handler to start draining the TX ring. The
/// CR1 read-modify-write runs masked so it cannot lose the
/// handler's own TXEIE clear.
#[cfg(target_arch = "arm")]
fn kick_tx() {
    critical_section::with(|_| {
        wr(USART1_CR1, rd(USART1_CR1) | TXEIE);
    });
}

/// Foreground USART1 end over the rings. Replaces the L5 stub
/// in `src/stubs.rs`.
pub struct Serial;

#[cfg(target_arch = "arm")]
impl Serial {
    fn flush() {
        critical_section::with(|_| {
            vna_uart_rx_ring.flush();
            vna_uart_tx_ring.flush();
            // The IRQ is masked here, so draining RDR and
            // clearing the flags drops the one received byte
            // that is not in a ring yet.
            if rd(USART1_ISR) & RXNE != 0 {
                let _ = rd(USART1_RDR);
            }
            wr(USART1_ICR, ERROR_FLAGS | IDLECF);
        });
    }
}

#[cfg(target_arch = "arm")]
use hal::Uart as _;

#[cfg(target_arch = "arm")]
impl hal::Uart for Serial {
    type Error = ();

    /// Flush both queues (retained `vna_uart_reset`,
    /// board_glue.c:459-466). A byte already in TDR or the
    /// shift register cannot be recalled and may still
    /// transmit; the rings and RDR, which are what the
    /// foreground can observe, are empty on return.
    fn reset(&mut self) {
        Self::flush();
    }

    fn set_baud(&mut self, baud: u32) -> Result<(), ()> {
        baud_divisor(baud).ok_or(())?;
        write_brr_direct(baud);
        Ok(())
    }

    fn read(&mut self, dst: &mut [u8], timeout: hal::Ticks) -> usize {
        let infinite = timeout.0 == u32::MAX;
        let deadline = BoardClock.now().wrapping_add(timeout);
        let mut done = 0;
        loop {
            done += vna_uart_rx_ring.pop_slice(&mut dst[done..]);
            if done == dst.len() || timeout.0 == 0 {
                return done;
            }
            if !infinite && BoardClock.now().reached(deadline) {
                return done;
            }
            crate::clock::wait_for_interrupt();
        }
    }

    /// Prefix write within `timeout`; `Ticks(u32::MAX)` is the
    /// console's unbounded `transmit_serial` budget
    /// (`vna-core/src/console/wire.rs:15` and 94-96), so the
    /// selected-serial path blocks until every byte is queued,
    /// with interrupts enabled while it waits for ring space.
    fn write(&mut self, src: &[u8], timeout: hal::Ticks) -> usize {
        let infinite = timeout.0 == u32::MAX;
        let deadline = BoardClock.now().wrapping_add(timeout);
        let mut done = 0;
        loop {
            done += vna_uart_tx_ring.push_slice(&src[done..]);
            if done > 0 {
                kick_tx();
            }
            if done == src.len() || timeout.0 == 0 {
                return done;
            }
            if !infinite && BoardClock.now().reached(deadline) {
                return done;
            }
            crate::clock::wait_for_interrupt();
        }
    }
}

// --- C-ABI harness seam -------------------------------------------------
// Labels match `rust/checks/transport.py --embassy`: these call
// the real foreground ends and simulate only the IRQ ring ends.

#[cfg(target_arch = "arm")]
#[unsafe(no_mangle)]
pub extern "C" fn vna_embassy_uart_read(dst: *mut u8, len: usize, ticks: u32) -> usize {
    let dst = unsafe { core::slice::from_raw_parts_mut(dst, len) };
    Serial.read(dst, hal::Ticks(ticks))
}

#[cfg(target_arch = "arm")]
#[unsafe(no_mangle)]
pub extern "C" fn vna_embassy_uart_write(src: *const u8, len: usize, ticks: u32) -> usize {
    let src = unsafe { core::slice::from_raw_parts(src, len) };
    Serial.write(src, hal::Ticks(ticks))
}

#[cfg(target_arch = "arm")]
#[unsafe(no_mangle)]
pub extern "C" fn vna_embassy_uart_reset() {
    Serial.reset();
}

/// Returns 1 on success, 0 on a rejected baud. The harness
/// runs before [`init`], so success just writes BRR.
#[cfg(target_arch = "arm")]
#[unsafe(no_mangle)]
pub extern "C" fn vna_embassy_uart_set_baud(baud: u32) -> u32 {
    u32::from(Serial.set_baud(baud).is_ok())
}

/// IRQ-end simulation: push received bytes into the RX ring.
#[unsafe(no_mangle)]
pub extern "C" fn vna_embassy_uart_rx_push(src: *const u8, len: usize) -> usize {
    let src = unsafe { core::slice::from_raw_parts(src, len) };
    vna_uart_rx_ring.push_slice(src)
}

/// IRQ-end simulation: pop bytes the wire would take next.
#[unsafe(no_mangle)]
pub extern "C" fn vna_embassy_uart_tx_pop(dst: *mut u8, len: usize) -> usize {
    let dst = unsafe { core::slice::from_raw_parts_mut(dst, len) };
    vna_uart_tx_ring.pop_slice(dst)
}
