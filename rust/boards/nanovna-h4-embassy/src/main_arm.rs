// P3 slice entrypoint (W1 lane).  This is a link slice, not bootable
// firmware: it pulls `embassy_stm32::init` (with the stock TIM4 time
// driver) and, under `--features instrument`, the real
// `vna_app::boot`/`step` call shapes over the stub board drivers in
// `stubs.rs`.  The transport construction shapes are in this link
// (TIM7 `InterruptExecutor`, USB device build and run future, CDC
// endpoint futures, `BufferedUart`), but the L5 pump tasks that own
// them are not, and neither is L4's assembly `__pre_init`; see the
// README P3 table for the exact missing list.

use core::panic::PanicInfo;

/// `device.x` (stm32-metapac) aliases every unimplemented interrupt to
/// `DefaultHandler`; cortex-m-rt's `link.x` normally provides it, and
/// this package uses its own `link_f303.x`, so the bin defines it.
#[unsafe(no_mangle)]
extern "C" fn DefaultHandler() -> ! {
    loop {
        cortex_m::asm::wfi();
    }
}

#[panic_handler]
fn panic(_info: &PanicInfo) -> ! {
    loop {
        cortex_m::asm::wfi();
    }
}

#[cfg(feature = "instrument")]
use nanovna_h4_embassy::stubs;
#[cfg(feature = "instrument")]
use vna_core::{app::AppState, plot::H4 as Geometry, storage::H4_POINTS as POINTS};

#[cfg(feature = "instrument")]
static mut MEASUREMENTS: vna_app::Measurements = vna_app::Measurements::new();
#[cfg(feature = "instrument")]
#[unsafe(no_mangle)]
static mut T13_APP: AppState<POINTS> = AppState::zeroed();
#[cfg(feature = "instrument")]
core::arch::global_asm!(
    ".global config",
    ".type config, %object",
    ".set config, T13_APP + {offset}",
    ".size config, {size}",
    offset = const AppState::<POINTS>::CONFIG_OFFSET,
    size = const core::mem::size_of::<vna_core::storage::Config>(),
);

embassy_stm32::bind_interrupts!(struct Irqs {
    USB_LP_CAN_RX0 => embassy_stm32::usb::InterruptHandler<embassy_stm32::peripherals::USB>;
    USART1 => embassy_stm32::usart::BufferedInterruptHandler<embassy_stm32::peripherals::USART1>;
});

static EXECUTOR_PUMP: embassy_executor::InterruptExecutor = embassy_executor::InterruptExecutor::new();

#[allow(unused_imports)]
use stm32_metapac::interrupt;

#[cortex_m_rt::interrupt]
fn TIM7() {
    // Only the TIM7 handler calls this, after `start` in main, as
    // embassy-executor requires.
    unsafe { EXECUTOR_PUMP.on_interrupt() }
}

#[embassy_executor::task]
async fn pump_probe() {
    // P3 shape only: the real TIM7 pump tasks (USB CDC and USART1 ring
    // ends) are L5.  This keeps the executor task machinery and the
    // TIM4-backed embassy-time Timer in the link at production shape.
    loop {
        embassy_time::Timer::after_millis(1).await;
    }
}

/// Construct the L5 transport shapes at their production buffer sizes
/// (72 B configuration, 12 B BOS, 64 B control; 64 B UART rings), then
/// leak them: the P3 link must carry the real construction and run
/// code, but nothing in this slice enumerates or pumps yet.
fn transport(p: embassy_stm32::Peripherals) {
    use embassy_usb::class::cdc_acm::{CdcAcmClass, State};
    use embassy_usb::driver::EndpointAddress;
    use embassy_usb::{Builder, Config, UsbVersion};
    static mut CONFIG_DESC: [u8; 72] = [0; 72];
    static mut BOS_DESC: [u8; 12] = [0; 12];
    static mut MSOS_DESC: [u8; 0] = [];
    static mut CONTROL: [u8; 64] = [0; 64];
    static mut CDC_STATE: State = State::new();
    static mut UART_TX: [u8; 64] = [0; 64];
    static mut UART_RX: [u8; 64] = [0; 64];

    let driver = embassy_stm32::usb::Driver::new(p.USB, Irqs, p.PA12, p.PA11);
    let mut config = Config::new(0x0483, 0x5740);
    config.bcd_usb = UsbVersion::OneOne;
    config.device_class = 0x02;
    config.device_sub_class = 0;
    config.device_protocol = 0;
    config.composite_with_iads = false;
    config.device_release = 0x0200;
    config.self_powered = true;
    config.max_power = 500;
    config.manufacturer = Some("nanovna.com");
    config.product = Some("NanoVNA-H4");
    config.serial_number = Some("400");
    // The entry thread exclusively owns these buffers until L5 moves
    // them into the pump tasks.
    let (config_desc, bos_desc, msos_desc, control, state) = unsafe {
        (
            &mut *(&raw mut CONFIG_DESC),
            &mut *(&raw mut BOS_DESC),
            &mut *(&raw mut MSOS_DESC),
            &mut *(&raw mut CONTROL),
            &mut *(&raw mut CDC_STATE),
        )
    };
    let mut builder = Builder::new(driver, config, config_desc, bos_desc, msos_desc, control);
    let class = CdcAcmClass::new_with_endpoints(
        &mut builder,
        state,
        64,
        Some(EndpointAddress::from(0x82u8)),
        Some(EndpointAddress::from(0x01u8)),
        Some(EndpointAddress::from(0x81u8)),
    );
    let mut device = builder.build();
    core::hint::black_box(device.buffer_usage());
    // Reference the CDC endpoint futures the L5 pump will await, so
    // their code is in this link too.  One noop-waker poll each; the
    // endpoints are not enabled, so both pend and are dropped.
    let (mut sender, mut receiver) = class.split();
    let waker = core::task::Waker::noop();
    let mut cx = core::task::Context::from_waker(waker);
    let mut rx = [0u8; 64];
    let mut read = core::pin::pin!(receiver.read_packet(&mut rx));
    let _ = read.as_mut().poll(&mut cx);
    let mut write = core::pin::pin!(sender.write_packet(&[0u8; 1]));
    let _ = write.as_mut().poll(&mut cx);
    drop(read);
    drop(write);
    // Reference the device run future so its code links, then leak the
    // device and class instead of running them (L5 owns the pump).
    let mut run = core::pin::pin!(device.run_until_suspend());
    let waker = core::task::Waker::noop();
    let mut cx = core::task::Context::from_waker(waker);
    let _ = run.as_mut().poll(&mut cx);
    core::mem::forget(run);

    let (tx_buf, rx_buf) = unsafe { (&mut *(&raw mut UART_TX), &mut *(&raw mut UART_RX)) };
    let uart = embassy_stm32::usart::BufferedUart::new(
        p.USART1,
        p.PA10,
        p.PA9,
        tx_buf,
        rx_buf,
        Irqs,
        embassy_stm32::usart::Config::default(),
    );
    core::hint::black_box(&uart);
    core::mem::forget(uart);

    let spawner = EXECUTOR_PUMP.start(stm32_metapac::Interrupt::TIM7);
    if let Ok(token) = pump_probe() {
        let _ = spawner.spawn(token);
    }
}

#[cortex_m_rt::entry]
fn main() -> ! {
    use nanovna_h4_embassy::clock;
    // Startup interrupt mask (plan section 3.1): held across the RTC
    // resolution, HAL init (which enables the TIM4 time-driver and
    // DMA vectors) and the priority/CH2-CH3 masking sequence.
    cortex_m::interrupt::disable();
    // RTC clock resolution BEFORE embassy_stm32::init (plan M1): warm
    // LSE/LSI preserved with no BDRST, fresh domain gets the bounded
    // LSE attempt then LSI. TIM4's P2 byte is likewise preset before
    // the HAL enables its IRQ.
    let ls = clock::resolve_rtc_clock();
    clock::preset_tim4_priority();
    let mut peripherals = embassy_stm32::init(clock::embassy_config(ls));
    clock::after_init(); // PRFTBE, I2C1SW=SYSCLK, TIM2, NVIC table, RTC calendar
    // M3 pin/bus setup under the startup mask, mirroring the retained
    // boardInit pin table + i2c_start order (board_glue.c C main):
    // PB8/PB9 AF4 + I2C1 init timing, PB12/PB13/PB15 AF5 for I2S2.
    // The audio DMA itself starts later, from BoardAudio::start.
    nanovna_h4_embassy::i2c::init(peripherals.PB8.reborrow(), peripherals.PB9.reborrow());
    nanovna_h4_embassy::audio::init_pins(
        peripherals.PB12.reborrow(),
        peripherals.PB13.reborrow(),
        peripherals.PB15.reborrow(),
    );
    clock::vna_embassy_platform_ready();
    // ORDERING POINT (plan M1 / section 3.1): load_config runs here,
    // after clocks and TIM2/TIM4 exist and BEFORE USB (`transport`)
    // or any ADC start (L7, inside `instrument`'s boot). USB serial
    // selection in L5 also depends on the loaded config.
    #[cfg(feature = "instrument")]
    {
        let app = unsafe { &mut *(&raw mut T13_APP) };
        let flash = stubs::FlashPort;
        vna_app::load_config::<Geometry, POINTS>(app, &flash);
    }
    // The startup sequence above is complete; unmask so TIM4/TIM2 and
    // the TIM7 executor started by `transport` can run. Interrupts
    // were disabled at the top of this function only.
    unsafe { cortex_m::interrupt::enable() }
    transport(peripherals);
    // Keep the layout-bearing statics live even in the no-instrument
    // link, so invariants.ld always binds to real symbols.
    core::hint::black_box(unsafe { &*(&raw const nanovna_h4_embassy::GRAPH) });
    #[cfg(feature = "instrument")]
    instrument();
    #[cfg(not(feature = "instrument"))]
    loop {
        cortex_m::asm::wfi();
    }
}

#[cfg(feature = "instrument")]
fn instrument() -> ! {
    // load_config already ran at the ordering point in `main`, before
    // USB/ADC start; `boot` below is the first ADC-touching call.
    let app = unsafe { &mut *(&raw mut T13_APP) };
    static mut CLOCK: stubs::BoardClock = stubs::BoardClock;
    static mut USB: stubs::Usb = stubs::Usb;
    static mut UART: stubs::Serial = stubs::Serial;
    static mut CONSOLE: Option<(
        vna_core::console::Console,
        vna_core::console::wire::Wire<'static>,
    )> = None;
    // The entry thread exclusively owns these statics; no interrupt
    // handler in this slice touches them.
    let (clock, cdc, uart, console) = unsafe {
        (
            &*(&raw const CLOCK),
            &mut *(&raw mut USB),
            &mut *(&raw mut UART),
            &mut *(&raw mut CONSOLE),
        )
    };
    let mut port = vna_app::boot(
        app,
        vna_app::Hardware::<stubs::TargetHal, POINTS> {
            measurements: unsafe { &mut *(&raw mut MEASUREMENTS) },
            graph: unsafe { &mut *(&raw mut nanovna_h4_embassy::GRAPH) },
            // spi_buffer is the same 4 KiB the workspace views, as in
            // the retained board (rust/boards/retained.rs:82).
            workspace: unsafe {
                &mut *(&raw mut nanovna_h4_embassy::spi_buffer)
                    .cast::<vna_hal::workspace::HWorkspace>()
            },
            lcd_reset: stubs::Pin(0),
            touch: [stubs::Pin(1), stubs::Pin(2), stubs::Pin(3), stubs::Pin(4)],
            spi: stubs::Spi,
            i2c: stubs::I2cPort::new(),
            flash: stubs::FlashPort,
            rtc: stubs::RtcPort,
            adc: stubs::Analog,
            dac: stubs::DacPort,
            system: stubs::System,
            inputs: stubs::Inputs,
            clock,
            audio: stubs::BoardAudio,
            cdc,
            uart,
            console,
        },
    );
    port.draw(app);
    loop {
        vna_app::step(app, &mut port);
    }
}
