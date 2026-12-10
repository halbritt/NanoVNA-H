// Board entrypoint.  Under `--features instrument` it runs the
// real `vna_app::boot`/`step` over the board drivers in
// `stubs.rs` (real M1 platform and M2 transport; the remaining
// drivers are later lanes, see the README P3 table).  The M2
// transport is built and its TIM7 pumps are spawned in
// `transport` below, before `instrument()` boots the app.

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


/// One-shot handoff cells for the TIM7 pump objects. The CDC
/// halves are not `Send` (`ControlShared` holds a `RefCell`), so
/// they cannot be spawned through the `SendSpawner` that
/// `InterruptExecutor::start` returns. The entry thread stores
/// them here before starting TIM7, and the bootstrap task takes
/// them out on the TIM7 executor itself, so no non-`Send` value
/// ever crosses a thread boundary after the executor starts.
struct Handoff<T>(core::cell::UnsafeCell<Option<T>>);
unsafe impl<T> Sync for Handoff<T> {}
impl<T> Handoff<T> {
    const fn new() -> Self { Self(core::cell::UnsafeCell::new(None)) }
    /// Entry thread only, before TIM7 starts.
    fn store(&self, value: T) { unsafe { *self.0.get() = Some(value) } }
    /// Bootstrap task only, called once.
    fn take(&self) -> T {
        match unsafe { (*self.0.get()).take() } {
            Some(value) => value,
            None => loop { cortex_m::asm::wfi() },
        }
    }
}

type UsbDriver = embassy_stm32::usb::Driver<'static, embassy_stm32::peripherals::USB>;
static USB_DEVICE: Handoff<embassy_usb::UsbDevice<'static, UsbDriver>> = Handoff::new();
static USB_SENDER: Handoff<embassy_usb::class::cdc_acm::Sender<'static, UsbDriver>> = Handoff::new();
static USB_RECEIVER: Handoff<embassy_usb::class::cdc_acm::Receiver<'static, UsbDriver>> = Handoff::new();
static UART_TXH: Handoff<embassy_stm32::usart::BufferedUartTx<'static>> = Handoff::new();
static UART_RXH: Handoff<embassy_stm32::usart::BufferedUartRx<'static>> = Handoff::new();

/// The one TIM7 task. It is the only task spawned from the
/// entry thread (through the `SendSpawner`, with no arguments),
/// claims the handoff objects on the TIM7 executor, and joins
/// the device future with the four pumps. `join` polls each
/// future once per executor poll, and each pump yields or
/// waits after at most one packet, which is the plan's
/// 1 packet per poll bound (lines 145 and 223) with one task
/// storage instead of five.
#[embassy_executor::task]
async fn transport_task() {
    use nanovna_h4_embassy::{usart, usb};
    let device = USB_DEVICE.take();
    let usb_receiver = USB_RECEIVER.take();
    let usb_sender = USB_SENDER.take();
    let uart_rx = UART_RXH.take();
    let uart_tx = UART_TXH.take();
    embassy_futures::join::join5(
        usb::device_run(device),
        usb::rx_pump(usb_receiver),
        usb::tx_pump(usb_sender),
        usart::rx_pump(uart_rx),
        usart::tx_pump(uart_tx),
    )
    .await;
}

/// Build the M2 transport and start its TIM7 pumps (plan M2,
/// lines 221-226): PA12 low for 100 ms before `Driver::new`,
/// patched `embassy-usb` CDC-ACM at the explicit endpoints
/// `0x82`/`0x01`/`0x81` over 72/12/64 B builder buffers, and
/// `BufferedUart` USART1 on PA9/PA10 with 64 B internal rings
/// at the boot baud chosen from the loaded config. The TIM7
/// executor (priority P4, set in src/clock.rs) is started here,
/// before `vna_app::boot()` runs in `instrument()`, as plan
/// lines 145 and 150 require.
fn transport(p: embassy_stm32::Peripherals, serial: &'static str, baud: u32) {
    use embassy_usb::class::cdc_acm::{CdcAcmClass, State};
    use embassy_usb::driver::EndpointAddress;
    use embassy_usb::Builder;
    use nanovna_h4_embassy::{usart, usb};
    static mut CONFIG_DESC: [u8; 72] = [0; 72];
    static mut BOS_DESC: [u8; 12] = [0; 12];
    static mut MSOS_DESC: [u8; 0] = [];
    static mut CONTROL: [u8; 64] = [0; 64];
    static mut CDC_STATE: State = State::new();
    static mut HANDLER: usb::BusHandler = usb::BusHandler;
    static mut UART_TX: [u8; 64] = [0; 64];
    static mut UART_RX: [u8; 64] = [0; 64];

    usb::disconnect_pulse();
    let driver = embassy_stm32::usb::Driver::new(p.USB, Irqs, p.PA12, p.PA11);
    // The entry thread exclusively owns these buffers until the
    // tasks below take the built objects.
    let (config_desc, bos_desc, msos_desc, control, state, handler) = unsafe {
        (
            &mut *(&raw mut CONFIG_DESC),
            &mut *(&raw mut BOS_DESC),
            &mut *(&raw mut MSOS_DESC),
            &mut *(&raw mut CONTROL),
            &mut *(&raw mut CDC_STATE),
            &mut *(&raw mut HANDLER),
        )
    };
    let mut builder = Builder::new(
        driver,
        usb::device_config(serial),
        config_desc,
        bos_desc,
        msos_desc,
        control,
    );
    builder.handler(handler);
    let class = CdcAcmClass::new_with_endpoints(
        &mut builder,
        state,
        64,
        Some(EndpointAddress::from(0x82u8)),
        Some(EndpointAddress::from(0x01u8)),
        Some(EndpointAddress::from(0x81u8)),
    );
    let device = builder.build();
    let (usb_sender, usb_receiver) = class.split();

    let (tx_buf, rx_buf) = unsafe { (&mut *(&raw mut UART_TX), &mut *(&raw mut UART_RX)) };
    let mut uart_config = embassy_stm32::usart::Config::default();
    uart_config.baudrate = baud;
    let uart = embassy_stm32::usart::BufferedUart::new(
        p.USART1, p.PA10, p.PA9, tx_buf, rx_buf, Irqs, uart_config,
    );
    // The baud passed `baud_divisor` validation, so the config cannot
    // fail for a divisor-range reason; any other failure is fatal here.
    let uart = match uart {
        Ok(uart) => uart,
        Err(_) => loop { cortex_m::asm::wfi() },
    };
    let (uart_tx, uart_rx) = uart.split();

    // Keep the C-ABI harness seam of usb.rs and usart.rs in the
    // link for `rust/checks/transport.py --embassy`.
    let seam: [usize; 12] = [
        usb::vna_embassy_usb_bus_event as *const () as usize,
        usb::vna_embassy_cdc_read as *const () as usize,
        usb::vna_embassy_cdc_write as *const () as usize,
        usb::vna_embassy_cdc_reset as *const () as usize,
        usb::vna_embassy_usb_rx_push as *const () as usize,
        usb::vna_embassy_usb_tx_pop as *const () as usize,
        usart::vna_embassy_uart_read as *const () as usize,
        usart::vna_embassy_uart_write as *const () as usize,
        usart::vna_embassy_uart_reset as *const () as usize,
        usart::vna_embassy_uart_set_baud as *const () as usize,
        usart::vna_embassy_uart_rx_push as *const () as usize,
        usart::vna_embassy_uart_tx_pop as *const () as usize,
    ];
    core::hint::black_box(seam);

    USB_DEVICE.store(device);
    USB_SENDER.store(usb_sender);
    USB_RECEIVER.store(usb_receiver);
    UART_TXH.store(uart_tx);
    UART_RXH.store(uart_rx);
    usart::mark_pumps_started(baud);
    let spawner = EXECUTOR_PUMP.start(stm32_metapac::Interrupt::TIM7);
    if let Ok(token) = transport_task() {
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
    // Boot-time serial and baud selection (plan line 161 and
    // the USART row): the loaded config decides both, here at
    // the load_config point, before the Builder and the UART
    // exist. Without the instrument there is no config, so the
    // fallback serial and default baud apply.
    #[cfg(feature = "instrument")]
    let (serial, baud) = {
        use vna_hal::SystemControl as _;
        let app = unsafe { &mut *(&raw mut T13_APP) };
        let flash = stubs::FlashPort;
        vna_app::load_config::<Geometry, POINTS>(app, &flash);
        let serial = nanovna_h4_embassy::usb::select_serial(
            app.vna_mode(vna_core::app::vna_mode::USB_UID),
            nanovna_h4_embassy::system::System.unique_id(),
        );
        (serial, nanovna_h4_embassy::usart::boot_baud(app.config.serial_speed))
    };
    #[cfg(not(feature = "instrument"))]
    let (serial, baud) = ("400", nanovna_h4_embassy::usart::DEFAULT_BAUD);
    // The startup sequence above is complete; unmask so TIM4/TIM2 and
    // the TIM7 executor started by `transport` can run. Interrupts
    // were disabled at the top of this function only.
    unsafe { cortex_m::interrupt::enable() }
    transport(peripherals, serial, baud);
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
