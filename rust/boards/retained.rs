#![no_std]
#![no_main]

use core::cell::Cell;
use core::sync::atomic::{AtomicBool, AtomicU32, AtomicUsize, Ordering};
use critical_section::Mutex;
use vna_hal::{AudioBlock, Monotonic, workspace::HWorkspace};
#[path = "retained/disk.rs"]
pub mod disk;
#[path = "retained/peripherals.rs"]
pub mod peripherals;
#[cfg(feature = "size-probe")]
#[path = "retained/probe.rs"]
mod probe;
#[path = "retained/spi.rs"]
pub mod spi;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Error {
    Range,
    Timeout,
    Busy,
    Peripheral,
    Disconnected,
    NotErased,
    Overrun,
}
pub fn capabilities() -> &'static vna_hal::board::Capabilities {
    if cfg!(board_h4) {
        &vna_hal::board::H4
    } else {
        &vna_hal::board::H
    }
}
pub struct Board {
    pub spi: spi::Spi,
    pub i2c: peripherals::I2cPort,
    pub pins: peripherals::Pins,
    pub flash: peripherals::FlashPort,
    pub cdc: peripherals::Usb,
    pub uart: peripherals::Serial,
    pub adc: peripherals::Analog,
    pub dac: peripherals::DacPort,
    pub rtc: peripherals::RtcPort,
    pub inputs: peripherals::Inputs,
    pub system: peripherals::System,
    pub clock: BoardClock,
    pub workspace: &'static mut HWorkspace,
}
impl Board {
    pub fn take() -> Option<Self> {
        static TAKEN: Mutex<Cell<bool>> = Mutex::new(Cell::new(false));
        if critical_section::with(|cs| TAKEN.borrow(cs).replace(true)) {
            return None;
        }
        Some(Self {
            spi: spi::Spi::new(),
            i2c: peripherals::I2cPort(()),
            pins: peripherals::Pins::new(),
            flash: peripherals::FlashPort(()),
            cdc: peripherals::Usb(()),
            uart: peripherals::Serial(()),
            adc: peripherals::Analog(()),
            dac: peripherals::DacPort(()),
            rtc: peripherals::RtcPort(()),
            inputs: peripherals::Inputs(()),
            system: peripherals::System(()),
            clock: BoardClock,
            // The C side has no lcd.c and no alias to the workspace. The singleton owns the only borrow.
            workspace: unsafe { &mut *(&raw mut spi_buffer) },
        })
    }
    pub fn set_audio_callback(&mut self, callback: fn(u32, bool, &AudioBlock)) {
        AUDIO_SINK.store(callback as usize, Ordering::Release);
    }
}

unsafe extern "C" {
    fn vna_ticks() -> u32;
    fn vna_thread_sleep(ticks: u32);
    fn vna_arm_alarm(deadline: u32);
    fn vna_timer_ready() -> bool;
    fn vna_stack_guards() -> bool;
    fn vna_io_ready(mask: u32) -> bool;
    fn vna_audio_copy(flags: u32, dst: *mut i16) -> bool;
    fn vna_touch_mask();
}

// Both targets use the same 4 KiB working area. Only the main thread may lend it.
#[unsafe(no_mangle)]
static mut spi_buffer: HWorkspace = HWorkspace::new();

#[repr(C, align(4))]
struct ConfigImage([u8; 116]);
const fn initial_config() -> ConfigImage {
    let mut b = [0; 116];
    b[20] = 0x10;
    b[24] = 450_u16.to_le_bytes()[0];
    b[25] = 450_u16.to_le_bytes()[1];
    ConfigImage(b)
}
// Retained code reads mode and battery offset. The C build checks size, alignment
// and both offsets. Configuration is replaced in a critical section at application integration.
#[unsafe(no_mangle)]
static mut config: ConfigImage = initial_config();

// Extend the retained TIM2 counter. The system reads it at each service point
// and at least once per bounded sleep interval (well below its 11.9 h wrap).
static CLOCK_EPOCH: Mutex<Cell<(u32, u32)>> = Mutex::new(Cell::new((0, 0)));
#[unsafe(no_mangle)]
static BOOT_HEARTBEAT: AtomicU32 = AtomicU32::new(0);

pub struct BoardClock;
impl Monotonic for BoardClock {
    fn now_us(&self) -> u64 {
        critical_section::with(|cs| {
            let ticks = unsafe { vna_ticks() };
            let epoch = CLOCK_EPOCH.borrow(cs);
            let (last, wraps) = epoch.get();
            let wraps = wraps.wrapping_add(u32::from(ticks < last));
            epoch.set((ticks, wraps));
            ((u64::from(wraps) << 32) | u64::from(ticks)).wrapping_mul(10)
        })
    }

    fn delay_us(&self, mut us: u64) {
        while us != 0 {
            let part = us.min(1_000_000_000) as u32;
            unsafe { vna_thread_sleep(part.div_ceil(10)) };
            self.now_us();
            us -= u64::from(part);
        }
    }
}

#[unsafe(no_mangle)]
static BOOT_AUDIO: AtomicU32 = AtomicU32::new(0);
static AUDIO_SINK: AtomicUsize = AtomicUsize::new(0);
static AUDIO_SEQUENCE: AtomicU32 = AtomicU32::new(0);
static AUDIO_LOST: AtomicBool = AtomicBool::new(false);

#[unsafe(no_mangle)]
extern "C" fn i2s_lld_serve_rx_interrupt(flags: u32) {
    // Only this non-reentrant IRQ modifies the sequence and loss marker.
    let seq = AUDIO_SEQUENCE.load(Ordering::Relaxed);
    AUDIO_SEQUENCE.store(seq.wrapping_add(1), Ordering::Relaxed);
    let sink = AUDIO_SINK.load(Ordering::Acquire);
    if sink == 0 {
        return;
    }
    let mut block: AudioBlock = [[0; 2]; 48];
    if flags & 6 == 0 || !unsafe { vna_audio_copy(flags, block.as_mut_ptr().cast()) } {
        AUDIO_LOST.store(true, Ordering::Relaxed);
        return;
    }
    // The single writer stores only a static Rust function of this exact type.
    let call: fn(u32, bool, &AudioBlock) = unsafe { core::mem::transmute(sink) };
    call(seq, AUDIO_LOST.load(Ordering::Relaxed), &block);
    AUDIO_LOST.store(false, Ordering::Relaxed);
}

#[unsafe(no_mangle)]
extern "C" fn handle_button_interrupt(channel: u16) {
    use peripherals::Input;
    let input = match channel {
        1 => Input::Lever1,
        2 => Input::Push,
        3 => Input::Lever2,
        _ => return,
    };
    peripherals::post(input);
}
#[unsafe(no_mangle)]
extern "C" fn handle_touch_interrupt() {
    unsafe { vna_touch_mask() };
    peripherals::post(peripherals::Input::Touch);
}
#[panic_handler]
fn panic(_: &core::panic::PanicInfo) -> ! {
    cortex_m::interrupt::disable();
    loop {
        cortex_m::asm::wfi();
    }
}

#[path = "retained/plain.rs"]
mod plain;
