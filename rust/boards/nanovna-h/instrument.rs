//! The instrument owns one application state on the retained ChibiOS main thread.
use super::peripherals;
#[cfg(not(f072_headless))]
use super::{BOOT_HEARTBEAT, Board, vna_stack_guards};
#[cfg(not(f072_headless))]
use core::sync::atomic::Ordering;
use vna_core::app::AppState;
#[path = "audio.rs"]
mod audio;
#[cfg(f072_headless)]
#[path = "headless.rs"]
mod headless;
#[cfg(not(board_h4))]
use vna_core::{plot::H as Geometry, storage::H_POINTS as POINTS};
#[cfg(board_h4)]
use vna_core::{plot::H4 as Geometry, storage::H4_POINTS as POINTS};

#[cfg(not(f072_headless))]
struct TargetHal;
// Both the shell and the display are on the instrument thread. A blocked
// queue write can switch threads but cannot run another shell callback.
#[cfg(not(f072_headless))]
impl vna_core::console::wire::DisplayOutput for TargetHal {
    fn connected(&self) -> bool {
        unsafe { peripherals::vna_cdc_connected() }
    }
    fn generation(&self) -> u32 {
        unsafe { peripherals::vna_usb_generation() }
    }
    fn now(&self) -> vna_hal::Ticks {
        vna_hal::Monotonic::now(&crate::BoardClock)
    }
    fn transmit(&self, src: &[u8], timeout: vna_hal::Ticks) -> usize {
        unsafe { peripherals::vna_stream_write(false, src.as_ptr(), src.len(), timeout.0) }
    }
    fn transmit_serial(&self, src: &[u8]) -> usize {
        unsafe { peripherals::vna_uart_display_write(src.as_ptr(), src.len()) }
    }
}

#[cfg(not(f072_headless))]
impl vna_app::Hal<POINTS> for TargetHal {
    type Board = Geometry;
    type Pin = peripherals::Pin;
    type Spi = crate::spi::Spi;
    type I2c = peripherals::I2cPort;
    type Flash = peripherals::FlashPort;
    type Rtc = peripherals::RtcPort;
    type Adc = peripherals::Analog;
    type Dac = peripherals::DacPort;
    const BACKLIGHT_CHANNEL: peripherals::DacChannel = peripherals::DacChannel::Two;
    type System = peripherals::System;
    type Inputs = peripherals::Inputs;
    fn input_request(input: peripherals::Input) -> u8 {
        match input {
            peripherals::Input::Touch => vna_core::app::op::TOUCH,
            _ => vna_core::app::op::LEVER,
        }
    }
    fn buttons(_: &Self::Inputs) -> u8 {
        unsafe extern "C" {
            fn vna_gpio_get(id: u8) -> bool;
        }
        use vna_core::ui::input::button;
        let mut bits = 0;
        for (id, flag) in [(1, button::DOWN), (2, button::PUSH), (3, button::UP)] {
            if unsafe { vna_gpio_get(id) } {
                bits |= flag;
            }
        }
        bits
    }
    fn touch_channel(axis: vna_core::ui::TouchAxis) -> peripherals::AdcChannel {
        match axis {
            vna_core::ui::TouchAxis::X => peripherals::AdcChannel::TouchX,
            vna_core::ui::TouchAxis::Y => peripherals::AdcChannel::TouchY,
        }
    }
    type Clock = crate::BoardClock;
    type Audio = audio::BoardAudio;
    #[inline(always)]
    fn mirror_region(
        console: &vna_core::console::Console,
        wire: &vna_core::console::wire::Wire<'_>,
        header: &[u8; 14],
        pixels: &[u8],
    ) -> Result<bool, vna_core::console::wire::Error> {
        console.send_display_record(wire, &TargetHal, header, pixels)
    }
    #[cfg(board_h4)]
    fn initial_i2c(i2c: &mut Self::I2c) {
        i2c.use_initial_timing();
    }
    fn working_i2c(i2c: &mut Self::I2c) {
        i2c.use_working_timing();
    }
    fn rtc_on_crystal() -> bool {
        unsafe extern "C" {
            fn vna_rtc_on_crystal() -> bool;
        }
        unsafe { vna_rtc_on_crystal() }
    }
    fn drive_scan_led(_: &mut Self::System, high: bool) {
        unsafe extern "C" {
            fn vna_drive_scan_led(high: bool);
        }
        unsafe { vna_drive_scan_led(high) }
    }
    fn start_touch_timer(_: &mut Self::Adc) {
        unsafe { crate::vna_start_touch_timer() }
    }
    fn start_console(_: &Self::Clock) {
        unsafe { crate::vna_start_console() }
    }
}

type State = AppState<POINTS>;
#[cfg(not(f072_headless))]
static mut MEASUREMENTS: vna_app::Measurements = vna_app::Measurements::new();
#[cfg(not(f072_headless))]
static mut GRAPH: vna_app::Graph<Geometry, POINTS> = vna_app::Graph::zeroed();
#[unsafe(no_mangle)]
static mut T13_APP: State = State::zeroed();
core::arch::global_asm!(
    ".global config",
    ".type config, %object",
    ".set config, T13_APP + {offset}",
    ".size config, {size}",
    offset = const State::CONFIG_OFFSET,
    size = const core::mem::size_of::<vna_core::storage::Config>(),
);

// The ChibiOS reset vector runs .init_array before it starts USB or the ADC.
// Their C readers can then see the restored configuration even on the first IRQ.
#[used]
#[unsafe(link_section = ".init_array")]
static LOAD_CONFIG: extern "C" fn() = load_config;

extern "C" fn load_config() {
    let flash = peripherals::FlashPort(());
    // The constructor has exclusive access until the board starts interrupts.
    vna_app::load_config::<Geometry, POINTS>(unsafe { &mut *(&raw mut T13_APP) }, &flash);
}

#[cfg(not(f072_headless))]
type Transports = (crate::BoardClock, peripherals::Usb, peripherals::Serial);

/// The board handles are moved once. Boot-only arguments and their spill
/// slots can then unwind before any UI, file or console service runs.
#[cfg(not(f072_headless))]
#[inline(never)]
fn start_instrument<'a>(
    app: &mut State,
    transports: &'a mut Option<Transports>,
    console: &'a mut Option<(vna_core::console::Console, vna_core::console::wire::Wire<'a>)>,
) -> vna_app::Port<'a, TargetHal, POINTS> {
    let mut board = Board::take().unwrap();
    audio::install(&mut board);
    let (clock, cdc, uart) = transports.insert((board.clock, board.cdc, board.uart));
    vna_app::boot(
        app,
        vna_app::Hardware::<TargetHal, POINTS> {
            // The main thread exclusively owns these caches.
            measurements: unsafe { &mut *(&raw mut MEASUREMENTS) },
            graph: unsafe { &mut *(&raw mut GRAPH) },
            workspace: board.workspace,
            lcd_reset: board.pins.lcd_reset,
            touch: [
                board.pins.touch_xp,
                board.pins.touch_xn,
                board.pins.touch_yp,
                board.pins.touch_yn,
            ],
            spi: board.spi,
            i2c: board.i2c,
            flash: board.flash,
            rtc: board.rtc,
            adc: board.adc,
            dac: board.dac,
            system: board.system,
            inputs: board.inputs,
            clock,
            audio: audio::BoardAudio,
            cdc,
            uart,
            console,
        },
    )
}

#[cfg(not(f072_headless))]
#[unsafe(no_mangle)]
extern "C" fn vna_rust_main() -> ! {
    let app = unsafe { &mut *(&raw mut T13_APP) };
    let mut transports = None;
    let mut console = None;
    let mut port = start_instrument(app, &mut transports, &mut console);
    port.draw(app);
    let mut passes = 0_u32;
    loop {
        assert!(unsafe { vna_stack_guards() });
        vna_app::step(app, &mut port);
        passes = passes.wrapping_add(1);
        BOOT_HEARTBEAT.store(passes, Ordering::Relaxed);
    }
}
