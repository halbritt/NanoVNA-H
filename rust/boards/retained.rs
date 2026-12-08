#![no_std]
#![no_main]

use core::cell::Cell;
use core::future::poll_fn;
use core::pin::pin;
use core::sync::atomic::{AtomicBool, AtomicU32, AtomicUsize, Ordering};
use core::task::{RawWaker, RawWakerVTable, Waker};
use critical_section::Mutex;
use vna_core::runtime::{IrqSignal, Scheduler, Timebase, boot_pulses, observe_pulses};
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
const WAIT_IO: u32 = 16; // I2C and SPI DMA completion flags need a polled deadline.
static INTEREST: AtomicU32 = AtomicU32::new(0);
fn want(mask: u32) {
    // Set only by the cooperative main thread between executor steps.
    INTEREST.store(INTEREST.load(Ordering::Relaxed) | mask, Ordering::Relaxed);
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
    fn take() -> Option<Self> {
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
    fn vna_ticks() -> u32;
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

static CLOCK: Timebase = Timebase::new();
static CLOCK_EPOCH: Mutex<Cell<(u32, u64)>> = Mutex::new(Cell::new((0, 0)));
static READY: AtomicBool = AtomicBool::new(false);
#[unsafe(no_mangle)]
static BOOT_HEARTBEAT: AtomicU32 = AtomicU32::new(0);
#[unsafe(no_mangle)]
static VNA_FUTURE_SIZES: [AtomicU32; 2] = [const { AtomicU32::new(0) }; 2];

pub struct BoardClock;
impl BoardClock {
    fn live(&self) -> (u32, u64) {
        critical_section::with(|cs| {
            let tick = unsafe { vna_ticks() };
            let (last, us) = CLOCK_EPOCH.borrow(cs).get();
            let us = us + u64::from(tick.wrapping_sub(last)) * 10;
            CLOCK_EPOCH.borrow(cs).set((tick, us));
            (tick, us)
        })
    }

    // Register or wake Rust task wakers only on the main thread.
    fn sample(&self) -> u32 {
        let (tick, us) = self.live();
        CLOCK.advance(us - CLOCK.now_us());
        tick
    }
}
impl Monotonic for BoardClock {
    fn now_us(&self) -> u64 {
        self.live().1
    }
    async fn wait_until(&self, deadline: u64) {
        poll_fn(|cx| {
            self.sample();
            CLOCK.poll_until(deadline, cx)
        })
        .await
    }
}

static WAKER_VTABLE: RawWakerVTable = RawWakerVTable::new(
    |_| raw_waker(),
    |_| READY.store(true, Ordering::Relaxed),
    |_| READY.store(true, Ordering::Relaxed),
    |_| {},
);
fn raw_waker() -> RawWaker {
    RawWaker::new(core::ptr::null(), &WAKER_VTABLE)
}

#[cfg(not(feature = "blocking-boot"))]
#[unsafe(no_mangle)]
extern "C" fn vna_rust_main() -> ! {
    let mut board = Board::take().unwrap();
    board.set_audio_callback(|seq, gap, block| {
        // Bring-up observer until the acquisition worker installs its DSP sink.
        BOOT_AUDIO.store(
            (seq & 0x7fff) << 16 | u32::from(gap) << 31 | u32::from(block[0][0] as u16),
            Ordering::Relaxed,
        );
    });
    let pulse = IrqSignal::new();
    let sweep = boot_pulses(&board.clock, &pulse);
    let console = observe_pulses(&pulse, |n| BOOT_HEARTBEAT.store(n, Ordering::Relaxed));
    VNA_FUTURE_SIZES[0].store(core::mem::size_of_val(&sweep) as u32, Ordering::Relaxed);
    VNA_FUTURE_SIZES[1].store(core::mem::size_of_val(&console) as u32, Ordering::Relaxed);
    let sweep = pin!(sweep);
    let console = pin!(console);
    let mut tasks = Scheduler::new(sweep, console);
    // Static vtable owns no data. Waking only sets a single-core readiness bit.
    let waker = unsafe { Waker::from_raw(raw_waker()) };
    loop {
        assert!(unsafe { vna_stack_guards() });
        READY.store(false, Ordering::Relaxed);
        INTEREST.store(0, Ordering::Relaxed);
        let _ = tasks.step(&waker);
        let ticks = BoardClock.sample();
        let delay = CLOCK
            .next_deadline_us()
            .saturating_sub(CLOCK.now_us())
            .div_ceil(10)
            .min(1 << 30);
        let mask = INTEREST.load(Ordering::Relaxed);
        let delay = if mask & WAIT_IO != 0 {
            delay.min(2)
        } else {
            delay
        };
        unsafe { vna_arm_alarm(ticks.wrapping_add(delay as u32)) };
        critical_section::with(|_| {
            if !READY.load(Ordering::Relaxed) && !unsafe { vna_timer_ready() || vna_io_ready(mask) }
            {
                // A pending enabled IRQ wakes WFI even with PRIMASK set.
                cortex_m::asm::dsb();
                cortex_m::asm::wfi();
            }
        });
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

#[cfg(not(feature = "blocking-boot"))]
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
#[cfg(not(feature = "blocking-boot"))]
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

#[cfg(feature = "blocking-boot")]
#[path = "retained/plain.rs"]
mod plain;
