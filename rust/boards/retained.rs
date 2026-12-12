#![no_std]
#![no_main]

use core::cell::Cell;
use core::sync::atomic::{AtomicBool, AtomicU32, AtomicUsize, Ordering};
use critical_section::Mutex;
use vna_fatfs as _;
use vna_hal::{AudioBlock, Monotonic, Ticks, workspace::HWorkspace};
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
    Busy,
    Peripheral,
    NotErased,
}
pub const fn capabilities() -> &'static vna_hal::board::Capabilities {
    if cfg!(board_h4) {
        &vna_hal::board::H4
    } else {
        &vna_hal::board::H
    }
}
// FlashPort bounds writes using the HAL profile; the instrument selects records through vna-core.
const _: () = {
    let Ok(origin) = u32::from_str_radix(env!("VNA_RECORD_ORIGIN"), 16) else {
        panic!("invalid linker record origin");
    };
    let records = if cfg!(board_h4) {
        vna_core::storage::H4.storage_start()
    } else {
        vna_core::storage::H.storage_start()
    };
    assert!(
        origin == capabilities().storage.start && origin == records,
        "linker, flash writer and record layout must agree on the first storage address"
    );
};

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
            i2c: peripherals::I2cPort::new(),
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
    fn vna_start_console();
    fn vna_start_audio();
    fn vna_ticks() -> u32;
    #[cfg(f072_headless)]
    fn vna_rocker_contacts() -> u8;
    #[cfg(not(f072_headless))]
    fn vna_start_touch_timer();
    fn vna_thread_sleep(ticks: u32);
    fn vna_stack_guards() -> bool;
    fn vna_audio_copy(flags: u32, dst: *mut u32) -> bool;
    fn vna_touch_mask();
}

// Both targets use the same 4 KiB working area. Only the main thread may lend it.
#[unsafe(no_mangle)]
static mut spi_buffer: HWorkspace = HWorkspace::new();

#[cfg(not(feature = "instrument"))]
#[repr(C, align(4))]
struct ConfigImage([u8; 116]);
#[cfg(not(feature = "instrument"))]
const fn initial_config() -> ConfigImage {
    let mut b = [0; 116];
    b[20] = 0x10;
    b[24] = 450_u16.to_le_bytes()[0];
    b[25] = 450_u16.to_le_bytes()[1];
    ConfigImage(b)
}
// Retained code reads mode and battery offset. The C build checks size, alignment
// and both offsets. Configuration is replaced in a critical section at application integration.
#[cfg(not(feature = "instrument"))]
#[unsafe(no_mangle)]
static mut config: ConfigImage = initial_config();

#[unsafe(no_mangle)]
static BOOT_HEARTBEAT: AtomicU32 = AtomicU32::new(0);

pub struct BoardClock;
impl Monotonic for BoardClock {
    fn now(&self) -> Ticks {
        Ticks(unsafe { vna_ticks() })
    }
    fn delay(&self, duration: Ticks) {
        if duration != Ticks::ZERO {
            unsafe { vna_thread_sleep(duration.0) };
        }
    }
}

#[unsafe(no_mangle)]
static BOOT_AUDIO: AtomicU32 = AtomicU32::new(0);
static AUDIO_SINK: AtomicUsize = AtomicUsize::new(0);
static AUDIO_SEQUENCE: AtomicU32 = AtomicU32::new(0);
static AUDIO_LOST: AtomicBool = AtomicBool::new(false);

#[repr(C, align(4))]
struct AlignedBlock(AudioBlock);
const _: () = assert!(core::mem::size_of::<AlignedBlock>() == 48 * 4);

#[unsafe(no_mangle)]
extern "C" fn i2s_lld_serve_rx_interrupt(flags: u32) {
    // Only this non-reentrant IRQ modifies the sequence and loss marker.
    let seq = AUDIO_SEQUENCE.load(Ordering::Relaxed);
    AUDIO_SEQUENCE.store(seq.wrapping_add(1), Ordering::Relaxed);
    let sink = AUDIO_SINK.load(Ordering::Acquire);
    if sink == 0 {
        return;
    }
    let mut block = core::mem::MaybeUninit::<AlignedBlock>::uninit();
    if flags & 6 == 0 || !unsafe { vna_audio_copy(flags, block.as_mut_ptr().cast()) } {
        AUDIO_LOST.store(true, Ordering::Relaxed);
        return;
    }
    // The single writer stores only a static Rust function of this exact type.
    let call: fn(u32, bool, &AudioBlock) = unsafe { core::mem::transmute(sink) };
    // A successful transfer initialized all 48 aligned words. Every i16 bit pattern is valid.
    let block = unsafe { block.assume_init_ref() };
    call(seq, AUDIO_LOST.load(Ordering::Relaxed), &block.0);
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
    #[cfg(f072_headless)]
    let edge = if unsafe { vna_rocker_contacts() } & (1 << channel) == 0 {
        vna_hal::Edge::Falling
    } else {
        vna_hal::Edge::Rising
    };
    #[cfg(not(f072_headless))]
    let edge = vna_hal::Edge::Rising;
    peripherals::post(input, edge);
}
#[unsafe(no_mangle)]
extern "C" fn handle_touch_interrupt() {
    unsafe { vna_touch_mask() };
    peripherals::post(peripherals::Input::Touch, vna_hal::Edge::Rising);
}
#[panic_handler]
fn panic(_: &core::panic::PanicInfo) -> ! {
    cortex_m::interrupt::disable();
    loop {
        cortex_m::asm::wfi();
    }
}

#[cfg(feature = "stack-probe")]
#[path = "retained/stack_probe.rs"]
mod stack_probe;

#[cfg_attr(not(feature = "instrument"), path = "retained/plain.rs")]
#[cfg_attr(feature = "instrument", path = "nanovna-h/instrument.rs")]
mod plain;
