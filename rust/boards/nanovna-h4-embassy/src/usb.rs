//! USB CDC-ACM transport (plan M2, section 3.2 USB row at
//! `docs/rust-port/EMBASSY-PORT-PLAN.md:161` and M2 scope at
//! lines 221-230).
//!
//! Structure: one TIM7 task (priority P4, plan line 147, in
//! src/main_arm.rs) joins the futures in this file - the
//! `embassy-usb` device run loop, one CDC receive pump and one
//! CDC transmit pump - with the USART1 pumps. Each pump
//! iteration moves at most one 64 B packet and then yields or
//! awaits, and `join` polls each future once per executor poll,
//! which is the "bounded to 1 packet/poll" rule of plan lines
//! 145 and 223. The pumps touch only their endpoint halves and
//! the two SPSC ring ends below; they never touch `AppState`,
//! `Console` or `Wire` (plan line 145).
//!
//! The foreground end is [`Usb`], the `vna_hal::Cdc` impl over
//! the same rings. Its waits are TIM2-deadline WFI loops with
//! interrupts enabled (plan line 150), so TIM7 keeps draining
//! while the foreground waits for ring space. The 100 ms
//! stalled-host bound is the timeout the console passes
//! (`vna-core/src/console/wire.rs:14`, `CONSOLE_WRITE_TIMEOUT`);
//! this impl honours any caller timeout and returns the accepted
//! prefix, as the retained `queue_transfer` does
//! (`rust/backend/board_glue.c:146-163`), including its
//! generation-change early exit (board_glue.c:151).

use core::sync::atomic::{AtomicBool, AtomicU32, Ordering};

use embassy_usb::Handler;
use vna_hal as hal;
#[cfg(target_arch = "arm")]
use vna_hal::Monotonic as _;

#[cfg(target_arch = "arm")]
use crate::clock::BoardClock;
use crate::ring::{RxRing, TxRing};

/// Receive ring: TIM7 pump produces, foreground consumes (64 B).
#[unsafe(no_mangle)]
pub static vna_usb_rx_ring: RxRing = RxRing::new();
/// Transmit ring: foreground produces, TIM7 pump consumes (128 B).
#[unsafe(no_mangle)]
pub static vna_usb_tx_ring: TxRing = TxRing::new();

/// Wrapping bus-event counter, the Embassy twin of the retained
/// `usb_generation` (`rust/backend/board_glue.c:68-75`). Bumped
/// on reset, configure and suspend (board_glue.c:72-74), which is
/// also the `vna_hal::Cdc::generation` contract
/// (`rust/crates/vna-hal/src/lib.rs:147-149`).
#[unsafe(no_mangle)]
pub static usb_generation: AtomicU32 = AtomicU32::new(0);

static BUS_CONFIGURED: AtomicBool = AtomicBool::new(false);
static BUS_SUSPENDED: AtomicBool = AtomicBool::new(false);
/// Foreground selection from `Cdc::reset(enabled)`: the pumps move
/// data only while set. `connected()` does not gate on it, exactly
/// as the retained `vna_cdc_connected` reads only the USB device
/// state (board_glue.c:127) while `vna_usb_reset` configures or
/// disconnects the CDC queues (board_glue.c:449-458).
static CDC_ENABLED: AtomicBool = AtomicBool::new(true);
/// Bumped by every reset flush; the TX pump drops a packet it
/// popped before the flush instead of sending stale bytes.
static FLUSH_EPOCH: AtomicU32 = AtomicU32::new(0);

fn bump_generation() {
    usb_generation.fetch_add(1, Ordering::Relaxed);
}

/// The one place bus events update board state. The device task
/// reaches it through [`BusHandler`]; the Unicorn transport
/// harness reaches the same code through
/// `vna_embassy_usb_bus_event` because Unicorn has no USB
/// peripheral model (named as a seam there, not endpoint truth).
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum BusEvent {
    Reset,
    Configured(bool),
    Suspended(bool),
}

/// Flush both rings on a bus reset, unconfigure or suspend,
/// as the ChibiOS serial-USB hooks reset their queues on those
/// events, so bytes from the old session cannot leak into the
/// next one. This runs in the TIM7 device future; inside the
/// joined TIM7 task the pumps are not running at this point in
/// the poll, and the epoch bump makes the TX pump drop any
/// packet it popped earlier. On the host (endpoint test) the
/// same flush runs without a mask, single-threaded.
fn flush_rings_on_bus_event() {
    #[cfg(target_arch = "arm")]
    critical_section::with(|_| {
        vna_usb_rx_ring.flush();
        vna_usb_tx_ring.flush();
        FLUSH_EPOCH.fetch_add(1, Ordering::Relaxed);
    });
    #[cfg(not(target_arch = "arm"))]
    {
        vna_usb_rx_ring.flush();
        vna_usb_tx_ring.flush();
        FLUSH_EPOCH.fetch_add(1, Ordering::Relaxed);
    }
}

pub fn on_bus_event(event: BusEvent) {
    match event {
        BusEvent::Reset => {
            BUS_CONFIGURED.store(false, Ordering::Release);
            BUS_SUSPENDED.store(false, Ordering::Release);
            flush_rings_on_bus_event();
            bump_generation();
        }
        BusEvent::Configured(configured) => {
            BUS_CONFIGURED.store(configured, Ordering::Release);
            if !configured {
                flush_rings_on_bus_event();
            }
            bump_generation();
        }
        BusEvent::Suspended(true) => {
            BUS_SUSPENDED.store(true, Ordering::Release);
            flush_rings_on_bus_event();
            bump_generation();
        }
        BusEvent::Suspended(false) => {
            BUS_SUSPENDED.store(false, Ordering::Release);
        }
    }
}

/// `embassy-usb` device handler: forwards bus events to
/// [`on_bus_event`] and handles no control requests itself, so
/// descriptor answers stay inside the patched `embassy-usb`
/// stack audited by P1.
pub struct BusHandler;

impl Handler for BusHandler {
    fn reset(&mut self) {
        on_bus_event(BusEvent::Reset);
    }
    fn configured(&mut self, configured: bool) {
        on_bus_event(BusEvent::Configured(configured));
    }
    fn suspended(&mut self, suspended: bool) {
        on_bus_event(BusEvent::Suspended(suspended));
    }
}

fn bus_connected() -> bool {
    BUS_CONFIGURED.load(Ordering::Acquire) && !BUS_SUSPENDED.load(Ordering::Acquire)
}

/// The mixed-UID serial of pinned `usbcfg.c:215-232`, transcribed
/// through the independent host encoding in
/// `rust/checks/usb_p1.py:162-180`: 64-bit mix of the three UID
/// words, then 12 radix-32 digits, least significant first, in
/// the charset `0-9A-V`.
pub fn uid_serial(uid: [u32; 3], out: &mut [u8; 12]) {
    let (id0, id1, id2) = (uid[0], uid[1], uid[2]);
    let mut lo = id0 ^ id2.wrapping_mul(0x9E37_79B1);
    let mut hi = id1 ^ id2.rotate_left(16) ^ id0.wrapping_mul(0x85EB_CA77);
    lo ^= hi >> 13;
    hi = hi.wrapping_add(lo.wrapping_mul(0xC2B2_AE3D));
    lo ^= hi >> 11;
    let mut mixed = ((hi as u64) << 32) | lo as u64;
    for slot in out.iter_mut() {
        let digit = (mixed & 0x1F) as u8;
        *slot = if digit < 0x0A {
            b'0' + digit
        } else {
            b'A' + digit - 0x0A
        };
        mixed >>= 5;
    }
}

static mut UID_SERIAL: [u8; 12] = [0; 12];

/// Boot-time serial selection (plan line 161): call exactly
/// once, after `load_config()` and before `Builder::new`, from
/// the entry thread. `use_uid` is the loaded
/// `VNA_MODE_USB_UID` mode bit (`vna_mode::USB_UID`,
/// `rust/crates/vna-core/src/app/consts.rs:70`); `uid` is the
/// factory unique ID (`System::unique_id`, src/system.rs:30).
/// The deliberate difference from C, which re-reads the mode at
/// each descriptor request (`usbcfg.c:255`), is recorded in
/// `docs/rust-port/COMPAT.md`.
pub fn select_serial(use_uid: bool, uid: [u32; 3]) -> &'static str {
    if !use_uid {
        return "400";
    }
    // One boot-time call before any task exists, so this static
    // has a single writer and is never written again.
    let buf = unsafe { &mut *(&raw mut UID_SERIAL) };
    uid_serial(uid, buf);
    // uid_serial writes only ASCII `0-9A-V`.
    unsafe { core::str::from_utf8_unchecked(buf) }
}

/// The explicit `embassy-usb` config of plan line 161. Every
/// field that fixes a descriptor byte is set here, in one place,
/// so the P1 audit and the firmware cannot drift apart; the
/// probe in `tests/p1_probe.rs` and the endpoint test in
/// `tests/usb_endpoint.rs` build through this same function.
pub fn device_config(serial: &'static str) -> embassy_usb::Config<'static> {
    let mut config = embassy_usb::Config::new(0x0483, 0x5740);
    config.bcd_usb = embassy_usb::UsbVersion::OneOne;
    config.device_class = 0x02;
    config.device_sub_class = 0;
    config.device_protocol = 0;
    config.composite_with_iads = false;
    config.device_release = 0x0200;
    config.self_powered = true;
    config.max_power = 500;
    config.manufacturer = Some("nanovna.com");
    config.product = Some("NanoVNA-H4");
    config.serial_number = Some(serial);
    config
}

/// Drive PA12 (USB D+) push-pull low for 100 ms so the host sees
/// a disconnect before enumeration, then leave the pin for
/// `Driver::new` to take over (plan line 161 and M2 line 224;
/// retained twin `usbDisconnectBus` + 100 ms sleep at
/// board_glue.c:110-114). Raw GPIOA registers are used because
/// the `embassy_stm32` PA12 peripheral token must still be
/// available for `Driver::new` afterwards.
#[cfg(target_arch = "arm")]
pub fn disconnect_pulse() {
    fn rd(address: usize) -> u32 {
        unsafe { core::ptr::read_volatile(address as *const u32) }
    }
    fn wr(address: usize, value: u32) {
        unsafe { core::ptr::write_volatile(address as *mut u32, value) }
    }
    const RCC_AHBENR: usize = 0x4002_1014;
    const GPIOA_MODER: usize = 0x4800_0000;
    const GPIOA_OTYPER: usize = 0x4800_0004;
    const GPIOA_BSRR: usize = 0x4800_0018;
    wr(RCC_AHBENR, rd(RCC_AHBENR) | (1 << 17)); // GPIOAEN
    wr(GPIOA_BSRR, 1 << 28); // BR12: output data low first
    wr(GPIOA_OTYPER, rd(GPIOA_OTYPER) & !(1 << 12)); // push-pull
    wr(
        GPIOA_MODER,
        (rd(GPIOA_MODER) & !(0b11 << 24)) | (0b01 << 24), // PA12 output
    );
    // TIM2-deadline WFI delay with interrupts enabled (plan
    // line 150), not a spin.
    BoardClock.delay(hal::Ticks::from_ms(100));
}

#[cfg(target_arch = "arm")]
type UsbDriver = embassy_stm32::usb::Driver<'static, embassy_stm32::peripherals::USB>;

/// TIM7 device future: runs the control and bus-event machine.
/// `UsbDevice::run` handles one bus or control event per poll
/// iteration inside `run_until_suspend`. It runs joined with
/// the pumps in the single TIM7 task (src/main_arm.rs), so each
/// executor poll still moves at most one packet per pump.
#[cfg(target_arch = "arm")]
pub async fn device_run(mut device: embassy_usb::UsbDevice<'static, UsbDriver>) -> ! {
    device.run().await
}

/// TIM7 receive pump: at most one OUT packet per iteration. It
/// reads only when the whole 64 B packet fits the ring, so the
/// endpoint NAKs while the foreground is busy instead of
/// dropping bytes (the FatFs-window backpressure recorded in
/// COMPAT.md; the retained stack held one 64 B receive buffer).
#[cfg(target_arch = "arm")]
pub async fn rx_pump(mut receiver: embassy_usb::class::cdc_acm::Receiver<'static, UsbDriver>) -> ! {
    let mut packet = [0u8; 64];
    loop {
        receiver.wait_connection().await;
        if !CDC_ENABLED.load(Ordering::Acquire) || vna_usb_rx_ring.space() < packet.len() {
            embassy_time::Timer::after_millis(1).await;
            continue;
        }
        if let Ok(len) = receiver.read_packet(&mut packet).await {
            if len > 0 {
                // Space for a full packet was checked above and
                // this pump is the only producer.
                let pushed = vna_usb_rx_ring.push_slice(&packet[..len]);
                debug_assert_eq!(pushed, len);
            }
        }
        embassy_futures::yield_now().await;
    }
}

/// TIM7 transmit pump: at most one IN packet per iteration.
#[cfg(target_arch = "arm")]
pub async fn tx_pump(mut sender: embassy_usb::class::cdc_acm::Sender<'static, UsbDriver>) -> ! {
    let mut packet = [0u8; 64];
    loop {
        sender.wait_connection().await;
        if !CDC_ENABLED.load(Ordering::Acquire) || vna_usb_tx_ring.is_empty() {
            // Idle poll on the TIM4-backed timer: the first packet
            // after an idle gap waits at most 1 ms, and back-to-back
            // packets take the yield path below with no delay.
            embassy_time::Timer::after_millis(1).await;
            continue;
        }
        let epoch = FLUSH_EPOCH.load(Ordering::Acquire);
        let len = vna_usb_tx_ring.pop_slice(&mut packet);
        if len == 0 || epoch != FLUSH_EPOCH.load(Ordering::Acquire) {
            continue; // flushed while popping: drop the packet
        }
        let _ = sender.write_packet(&packet[..len]).await;
        embassy_futures::yield_now().await;
    }
}

/// Foreground CDC end over the rings. Replaces the L5 stub in
/// `src/stubs.rs`.
pub struct Usb;

#[cfg(target_arch = "arm")]
impl Usb {
    /// Flush both rings and set the enabled selection, without
    /// re-enumerating (plan lines 161 and 224). The flush runs
    /// in a critical section so the TIM7 consumer and producer
    /// indices move atomically against the pumps; it copies
    /// zero bytes under the mask (plan line 149 cap, see
    /// `ring.rs`).
    fn flush(enabled: bool) {
        critical_section::with(|_| {
            vna_usb_rx_ring.flush();
            vna_usb_tx_ring.flush();
            FLUSH_EPOCH.fetch_add(1, Ordering::Relaxed);
            CDC_ENABLED.store(enabled, Ordering::Relaxed);
        });
    }
}

#[cfg(target_arch = "arm")]
use hal::Cdc as _;

#[cfg(target_arch = "arm")]
impl hal::Cdc for Usb {
    fn reset(&mut self, enabled: bool) {
        Self::flush(enabled);
    }

    fn connected(&self) -> bool {
        bus_connected()
    }

    fn generation(&self) -> u32 {
        usb_generation.load(Ordering::Relaxed)
    }

    /// Immediate read (the `Cdc` contract,
    /// `rust/crates/vna-hal/src/lib.rs:140-143`).
    fn read(&mut self, dst: &mut [u8]) -> usize {
        if !bus_connected() {
            return 0;
        }
        vna_usb_rx_ring.pop_slice(dst)
    }

    /// Accepted-prefix write within `timeout`. The wait is a
    /// TIM2-deadline WFI loop with interrupts enabled, so the
    /// TIM7 TX pump drains the ring during the wait. A bus
    /// generation change ends the write early with the prefix
    /// sent so far (retained board_glue.c:151).
    fn write(&mut self, src: &[u8], timeout: hal::Ticks) -> usize {
        if !bus_connected() || !CDC_ENABLED.load(Ordering::Acquire) {
            return 0;
        }
        let generation = self.generation();
        let infinite = timeout.0 == u32::MAX;
        let deadline = BoardClock.now().wrapping_add(timeout);
        let mut done = 0;
        loop {
            done += vna_usb_tx_ring.push_slice(&src[done..]);
            if done == src.len() || timeout.0 == 0 {
                return done;
            }
            if self.generation() != generation || !bus_connected() {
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
// The Unicorn transport harness (`rust/checks/transport.py
// --embassy`) drives the foreground ends and the TIM7 ring ends
// through these wrappers and labels that evidence SEAM. The one
// un-intercepted endpoint-level test is the host test in
// `tests/usb_endpoint.rs`, not this seam (plan M2 line 230).

/// Bus event codes: 0 reset, 1 configured, 2 unconfigured,
/// 3 suspend, 4 resume.
#[unsafe(no_mangle)]
pub extern "C" fn vna_embassy_usb_bus_event(code: u32) {
    on_bus_event(match code {
        0 => BusEvent::Reset,
        1 => BusEvent::Configured(true),
        2 => BusEvent::Configured(false),
        3 => BusEvent::Suspended(true),
        _ => BusEvent::Suspended(false),
    });
}

#[cfg(target_arch = "arm")]
#[unsafe(no_mangle)]
pub extern "C" fn vna_embassy_cdc_read(dst: *mut u8, len: usize) -> usize {
    let dst = unsafe { core::slice::from_raw_parts_mut(dst, len) };
    Usb.read(dst)
}

#[cfg(target_arch = "arm")]
#[unsafe(no_mangle)]
pub extern "C" fn vna_embassy_cdc_write(src: *const u8, len: usize, ticks: u32) -> usize {
    let src = unsafe { core::slice::from_raw_parts(src, len) };
    Usb.write(src, hal::Ticks(ticks))
}

#[cfg(target_arch = "arm")]
#[unsafe(no_mangle)]
pub extern "C" fn vna_embassy_cdc_reset(enabled: bool) {
    Usb.reset(enabled);
}

/// TIM7-end simulation: push host bytes into the RX ring.
#[unsafe(no_mangle)]
pub extern "C" fn vna_embassy_usb_rx_push(src: *const u8, len: usize) -> usize {
    let src = unsafe { core::slice::from_raw_parts(src, len) };
    vna_usb_rx_ring.push_slice(src)
}

/// TIM7-end simulation: pop one packet's worth from the TX ring.
#[unsafe(no_mangle)]
pub extern "C" fn vna_embassy_usb_tx_pop(dst: *mut u8, len: usize) -> usize {
    let dst = unsafe { core::slice::from_raw_parts_mut(dst, len) };
    vna_usb_tx_ring.pop_slice(dst)
}
