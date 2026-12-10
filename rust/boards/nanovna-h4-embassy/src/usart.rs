//! USART1 console transport (plan M2; section 3.2 USART row at
//! `docs/rust-port/EMBASSY-PORT-PLAN.md:162`).
//!
//! `embassy_stm32::usart::BufferedUart` on PA9 and PA10 at
//! interrupt priority P2 (`0x20`, plan line 147, set by
//! src/clock.rs) owns the wire with its own 64 B RX and TX
//! buffers. Two TIM7 pump futures in this file (joined into the
//! one TIM7 task in src/main_arm.rs) move bytes between the
//! split `BufferedUart` halves and the foreground SPSC rings,
//! one chunk per pump iteration and then a yield or a wait,
//! under the same 1 packet per poll bound as USB (plan lines
//! 145 and 223). The foreground end is [`Serial`], the
//! `vna_hal::Uart` impl over the rings.
//!
//! Baud changes keep the retained contract exactly:
//! `set_baud` rejects a divisor outside `16..=65535` before any
//! register move (`rust/boards/retained/peripherals.rs:197-203`,
//! divisor = USART clock / baud, truncation as there). The BRR
//! update is serialized with active RX and TX ownership by
//! making the TIM7 TX pump the only BRR writer once the pumps
//! run: the foreground publishes a validated request and waits
//! in a TIM2 WFI loop for the pump to apply it through
//! `BufferedUartTx::set_baudrate`. Before the pumps start there
//! is no other owner, so the foreground writes BRR directly in
//! a critical section; that is also the path the Unicorn harness
//! calls, and it is named as such there.

use core::sync::atomic::{AtomicBool, AtomicU32, Ordering};

use vna_hal as hal;
#[cfg(target_arch = "arm")]
use vna_hal::Monotonic as _;

#[cfg(target_arch = "arm")]
use crate::clock::BoardClock;
use crate::ring::UartRing;

/// Receive ring: TIM7 pump produces, foreground consumes (64 B).
#[unsafe(no_mangle)]
pub static vna_uart_rx_ring: UartRing = UartRing::new();
/// Transmit ring: foreground produces, TIM7 pump consumes (64 B).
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

static PENDING_BAUD: AtomicU32 = AtomicU32::new(0);
static APPLIED_BAUD: AtomicU32 = AtomicU32::new(0);
static PUMP_STARTED: AtomicBool = AtomicBool::new(false);
static FLUSH_EPOCH: AtomicU32 = AtomicU32::new(0);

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

const USART1_CR1: usize = 0x4001_3800;
const USART1_BRR: usize = 0x4001_380C;

/// Direct BRR write for the pre-pump window (and the harness).
/// The BRR value is `clock / baud` rounded to nearest at
/// oversampling 16, where the register holds USARTDIV in its
/// 12.4 fixed-point form, so the rounded quotient is the raw
/// register value. UE is dropped around the write and restored,
/// as the reference manual requires for a BRR change.
#[cfg(target_arch = "arm")]
fn write_brr_direct(baud: u32) {
    fn rd(address: usize) -> u32 {
        unsafe { core::ptr::read_volatile(address as *const u32) }
    }
    fn wr(address: usize, value: u32) {
        unsafe { core::ptr::write_volatile(address as *mut u32, value) }
    }
    let brr = (USART1_CLOCK_HZ + baud / 2) / baud;
    critical_section::with(|_| {
        let cr1 = rd(USART1_CR1);
        wr(USART1_CR1, cr1 & !1); // UE off
        wr(USART1_BRR, brr);
        wr(USART1_CR1, cr1);
    });
    APPLIED_BAUD.store(baud, Ordering::Release);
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
            FLUSH_EPOCH.fetch_add(1, Ordering::Relaxed);
        });
    }
}

#[cfg(target_arch = "arm")]
use hal::Uart as _;

#[cfg(target_arch = "arm")]
impl hal::Uart for Serial {
    type Error = ();

    /// Flush both queues (retained `vna_uart_reset`,
    /// board_glue.c:459-466). The TIM7 RX pump discards its
    /// first post-flush chunk, which drops what the
    /// `BufferedUart` internal receive buffer still held.
    /// Bytes already accepted into the `BufferedUart`
    /// transmit buffer (at most its 64 B) cannot be recalled
    /// through its public API and may still transmit; the SPSC
    /// rings, which are what the foreground can observe, are
    /// empty on return.
    fn reset(&mut self) {
        Self::flush();
    }

    fn set_baud(&mut self, baud: u32) -> Result<(), ()> {
        baud_divisor(baud).ok_or(())?;
        if !PUMP_STARTED.load(Ordering::Acquire) {
            write_brr_direct(baud);
            return Ok(());
        }
        // Serialized BRR update: the TIM7 TX pump is the only
        // writer from here on. Publish, wake it, and wait with
        // interrupts enabled so it can run.
        PENDING_BAUD.store(baud, Ordering::Release);
        while APPLIED_BAUD.load(Ordering::Acquire) != baud {
            // A newer request superseding ours also ends the wait:
            // the newest baud wins, as with back-to-back retained
            // `sdStart` calls.
            if PENDING_BAUD.load(Ordering::Acquire) != baud {
                break;
            }
            crate::clock::wait_for_interrupt();
        }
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

/// Mark the pumps as owning BRR. Called by the entry thread
/// right before it spawns them on TIM7.
pub fn mark_pumps_started(applied_baud: u32) {
    APPLIED_BAUD.store(applied_baud, Ordering::Release);
    PUMP_STARTED.store(true, Ordering::Release);
}

/// TIM7 receive pump: `BufferedUart` internal buffer to the RX
/// ring, one read chunk per iteration. After a flush-epoch
/// change the first chunk read is discarded: one read drains
/// at most the internal 64 B buffer, so this drops the bytes
/// the reset meant to flush from that buffer.
#[cfg(target_arch = "arm")]
pub async fn rx_pump(mut receiver: embassy_stm32::usart::BufferedUartRx<'static>) -> ! {
    use embedded_io_async::Read as _;
    let mut packet = [0u8; 64];
    let mut seen_epoch = FLUSH_EPOCH.load(Ordering::Acquire);
    loop {
        let space = vna_uart_rx_ring.space();
        if space == 0 {
            embassy_time::Timer::after_millis(1).await;
            continue;
        }
        let epoch = FLUSH_EPOCH.load(Ordering::Acquire);
        let discard = epoch != seen_epoch;
        seen_epoch = epoch;
        let want = space.min(packet.len());
        if let Ok(len) = receiver.read(&mut packet[..want]).await {
            if len > 0 && !discard && FLUSH_EPOCH.load(Ordering::Acquire) == epoch {
                // Single producer and space reserved above, so
                // the whole chunk fits.
                let pushed = vna_uart_rx_ring.push_slice(&packet[..len]);
                debug_assert_eq!(pushed, len);
            }
        }
        embassy_futures::yield_now().await;
    }
}

/// TIM7 transmit pump: TX ring to `BufferedUart`, one chunk of
/// at most 32 B per iteration, and the sole BRR writer for
/// validated foreground baud requests.
#[cfg(target_arch = "arm")]
pub async fn tx_pump(mut sender: embassy_stm32::usart::BufferedUartTx<'static>) -> ! {
    use embedded_io_async::Write as _;
    let mut packet = [0u8; 32];
    loop {
        let pending = PENDING_BAUD.load(Ordering::Acquire);
        if pending != 0 && pending != APPLIED_BAUD.load(Ordering::Relaxed) {
            // A failed apply keeps the old baud and is retried on
            // the next pass only if still requested; validation
            // already ran in the foreground, so this cannot fail
            // for a divisor-range reason.
            if sender.set_baudrate(pending).is_ok() {
                APPLIED_BAUD.store(pending, Ordering::Release);
                PENDING_BAUD.store(0, Ordering::Release);
            }
            continue;
        }
        let epoch = FLUSH_EPOCH.load(Ordering::Acquire);
        let len = vna_uart_tx_ring.pop_slice(&mut packet);
        if len == 0 {
            // Idle poll, as in the USB TX pump (src/usb.rs). A
            // pending baud request is also only this far away.
            embassy_time::Timer::after_millis(1).await;
            continue;
        }
        if epoch != FLUSH_EPOCH.load(Ordering::Acquire) {
            continue; // flushed while popping: drop the chunk
        }
        let _ = sender.write(&packet[..len]).await;
        embassy_futures::yield_now().await;
    }
}

// --- C-ABI harness seam -------------------------------------------------
// Labels match `rust/checks/transport.py --embassy`: these call
// the real foreground ends and simulate only the TIM7 ring ends.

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

/// Returns 1 on success, 0 on a rejected baud. The harness runs
/// before the pumps start, so success also writes BRR directly.
#[cfg(target_arch = "arm")]
#[unsafe(no_mangle)]
pub extern "C" fn vna_embassy_uart_set_baud(baud: u32) -> u32 {
    u32::from(Serial.set_baud(baud).is_ok())
}

/// TIM7-end simulation: push received bytes into the RX ring.
#[unsafe(no_mangle)]
pub extern "C" fn vna_embassy_uart_rx_push(src: *const u8, len: usize) -> usize {
    let src = unsafe { core::slice::from_raw_parts(src, len) };
    vna_uart_rx_ring.push_slice(src)
}

/// TIM7-end simulation: pop bytes the wire would take next.
#[unsafe(no_mangle)]
pub extern "C" fn vna_embassy_uart_tx_pop(dst: *mut u8, len: usize) -> usize {
    let dst = unsafe { core::slice::from_raw_parts_mut(dst, len) };
    vna_uart_tx_ring.pop_slice(dst)
}
