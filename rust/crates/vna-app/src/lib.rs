//! Shared NanoVNA instrument. The caller owns the state, peripherals and interrupt source.
#![no_std]
use vna_core::{
    app::{self, AppState, PlotHooks, SettingsHooks},
    console::{
        Console,
        wire::{Serial, Wire},
    },
    plot,
    storage::{self, Config, Layout, Storage, Trace},
    sweep,
};
use vna_drivers::{
    lcd::{H4Panel, HPanel, Lcd, PanelFamily},
    sd::SdCard,
    si5351::{BandMode, Si5351, Target},
};
use vna_hal::{self as hal, Flash, Monotonic, RtcControl, Ticks, board};

mod browser;
mod commands;
mod display;
#[cfg(test)]
mod fatfs_test;
mod files;
mod measurement;
pub use display::Graph;
pub use measurement::Measurements;
mod sweep_port;
#[cfg(test)]
mod tests;
#[cfg(test)]
mod version_spec;
mod user_interface;
pub use sweep_port::Port;

pub const VERSION: &str = env!("VNA_VERSION"); // Single build-time source per C 4837afc.
macro_rules! info_text {
    ($board:literal, $profile:literal, $arch:literal, $platform:literal) => {
        concat!(
            "Board: ",
            $board,
            "\r\n",
            "2019-2026 Copyright NanoVNA.com\r\n",
            "based on  @DiSlord @edy555 ... source\r\n",
            "Licensed under GPL.\r\n",
            "Version: ", env!("VNA_VERSION"), " [",
            $profile,
            "]\r\n",
            "Build Time: ",
            env!("VNA_BUILD_TIME"),
            "\r\n",
            "Architecture: ",
            $arch,
            "\r\n",
            "Platform: ",
            $platform,
            "\r\n",
        )
        .as_bytes()
    };
}

pub trait Profile<const N: usize>: plot::Board {
    type Panel: PanelFamily;
    const NAME: &'static [u8];
    const INFO: &'static [u8];
    fn transform(app: &mut AppState<N>, mask: u16, workspace: &mut vna_hal::workspace::HWorkspace);
    const CAPS: &'static board::Capabilities;
    const UI: vna_core::ui::Board;
    const LAYOUT: Layout<N>;
    const DEFAULT: Config;
    const TARGET: Target;
    fn panel() -> Self::Panel;
}
impl Profile<{ storage::H_POINTS }> for plot::H {
    type Panel = HPanel;
    const NAME: &'static [u8] = b"NanoVNA-H";
    const INFO: &'static [u8] = info_text!(
        "NanoVNA-H",
        "p:101, IF:12k, ADC:192k, Lcd:320x240",
        "ARMv6-M Core Variant: Cortex-M0",
        "STM32F072xB Entry Level Medium Density devices"
    );
    fn transform(
        app: &mut AppState<{ storage::H_POINTS }>,
        mask: u16,
        workspace: &mut vna_hal::workspace::HWorkspace,
    ) {
        sweep::transform_domain(app, mask, fft_workspace::<256>(workspace));
    }
    const CAPS: &'static board::Capabilities = &board::H;
    const UI: vna_core::ui::Board = vna_core::ui::H;
    const LAYOUT: Layout<{ storage::H_POINTS }> = storage::H;
    const DEFAULT: Config = app::H_DEFAULT_CONFIG;
    const TARGET: Target = Target::H;
    fn panel() -> HPanel {
        HPanel::new()
    }
}
impl Profile<{ storage::H4_POINTS }> for plot::H4 {
    type Panel = H4Panel;
    const NAME: &'static [u8] = b"NanoVNA-H 4";
    const INFO: &'static [u8] = info_text!(
        "NanoVNA-H 4",
        "p:401, IF:12k, ADC:384k, Lcd:480x320",
        "ARMv7E-M Core Variant: Cortex-M4F",
        "STM32F303xC Analog & DSP"
    );
    fn transform(
        app: &mut AppState<{ storage::H4_POINTS }>,
        mask: u16,
        workspace: &mut vna_hal::workspace::HWorkspace,
    ) {
        sweep::transform_domain(app, mask, fft_workspace::<512>(workspace));
    }
    const CAPS: &'static board::Capabilities = &board::H4;
    const UI: vna_core::ui::Board = vna_core::ui::H4;
    const LAYOUT: Layout<{ storage::H4_POINTS }> = storage::H4;
    const DEFAULT: Config = app::H4_DEFAULT_CONFIG;
    const TARGET: Target = Target::H4;
    fn panel() -> H4Panel {
        H4Panel
    }
}

fn fft_workspace<const FFT: usize>(
    workspace: &mut vna_hal::workspace::HWorkspace,
) -> &mut [[f32; 2]; FFT] {
    const {
        assert!(
            core::mem::size_of::<[[f32; 2]; FFT]>()
                <= core::mem::size_of::<vna_hal::workspace::HWorkspace>()
        );
    }
    // The workspace is 4-byte aligned. All f32 bit patterns are valid and the
    // exclusive borrow excludes display and FatFs use until the transform ends.
    unsafe { &mut *workspace.display().as_mut_ptr().cast::<[[f32; 2]; FFT]>() }
}

/// The interrupt producer and its handoff belong to this instrument instance.
pub trait Audio {
    type Sums: sweep::Accumulator;
    /// Enable audio DMA after the codec's startup delay.
    fn start(&mut self) {}
    fn gate(&self) -> &sweep::Acquisition<Self::Sums>;
    fn reference(&mut self, offset: i32);
    /// Write signed little-endian samples and return whether the capture completed.
    fn capture(
        &mut self,
        now: u32,
        delay: u32,
        bandwidth: u16,
        lane: Option<bool>,
        samples: &mut [[u8; 2]; 192],
        system: &mut impl hal::SystemControl,
    ) -> bool;
}

pub trait Hal<const N: usize> {
    type Board: Profile<N>;
    type Pin: hal::GpioPin;
    type Spi: hal::SpiBus;
    type I2c: hal::I2c;
    type Flash: hal::ProgramFlash;
    type Rtc: hal::RtcControl;
    type Adc: hal::AdcWatchdog;
    type Dac: hal::Dac;
    const BACKLIGHT_CHANNEL: <Self::Dac as hal::Dac>::Channel;
    type System: hal::SystemControl;
    type Inputs: hal::InputEdges;
    fn input_request(input: <Self::Inputs as hal::InputEdges>::Input) -> u8;
    fn buttons(inputs: &Self::Inputs) -> u8;
    fn touch_channel(axis: vna_core::ui::TouchAxis) -> <Self::Adc as hal::Adc>::Channel;
    type Clock: Monotonic;
    type Audio: Audio;
    /// Send one LCD update in the greeted console session. Inactive USB turns off mirroring.
    fn mirror_region(
        console: &Console,
        wire: &Wire<'_>,
        header: &[u8; 14],
        pixels: &[u8],
    ) -> Result<bool, vna_core::console::wire::Error> {
        console.send_display_record(wire, wire, header, pixels)
    }

    /// Connect the shell transports after the panel and synthesizer are ready.
    fn start_console(_clock: &Self::Clock) {}
    /// Start the sampling trigger once the panel electrodes are in sense mode.
    fn start_touch_timer(_adc: &mut Self::Adc) {}
    /// Drive the status pin on HALs that expose a physical scan indicator.
    fn drive_scan_led(_system: &mut Self::System, _high: bool) {}
    fn initial_i2c(_i2c: &mut Self::I2c) {}
    fn working_i2c(_i2c: &mut Self::I2c) {}
    fn rtc_on_crystal() -> bool {
        false
    }
}

pub struct Hardware<'a, H: Hal<N>, const N: usize> {
    pub measurements: &'a mut Measurements,
    pub graph: &'a mut Graph<H::Board, N>,
    pub workspace: &'a mut hal::workspace::HWorkspace,
    pub lcd_reset: H::Pin,
    /// XP, XN, YP and YN in ui::TouchLine order.
    pub touch: [H::Pin; 4],
    pub spi: H::Spi,
    pub i2c: H::I2c,
    pub flash: H::Flash,
    pub rtc: H::Rtc,
    pub adc: H::Adc,
    pub dac: H::Dac,
    pub system: H::System,
    pub inputs: H::Inputs,
    pub clock: &'a H::Clock,
    pub audio: H::Audio,
    pub cdc: &'a mut dyn hal::Cdc,
    pub uart: &'a mut dyn Serial,
    /// The caller owns the console and its wire for the lifetime of the port.
    pub console: &'a mut Option<(Console, Wire<'a>)>,
}
/// Called before USB/ADC startup on hardware, or before simulated reset completes.
pub fn load_config<B: Profile<N>, const N: usize>(state: &mut AppState<N>, flash: &impl Flash) {
    let mut config = B::DEFAULT;
    let _ = Storage::new(B::LAYOUT).recall_config(flash, &mut config);
    state.init(&config);
}

struct Settings<'a, B: Profile<N>, const N: usize> {
    graph: &'a mut Graph<B, N>,
    measurement: &'a mut Measurements,
}
impl<B: Profile<N>, const N: usize> PlotHooks for Settings<'_, B, N> {
    fn update_grid(&mut self, start: u32, stop: u32) {
        self.graph.update_grid(start, stop)
    }
    fn request_to_draw_marker(&mut self, t: &[Trace; 4], index: u16) {
        self.graph.request_to_draw_marker(t, index)
    }
    fn trace_defaults(&self, kind: u8) -> (f32, f32) {
        self.graph.trace_defaults(kind)
    }
}
impl<B: Profile<N>, const N: usize> SettingsHooks<N> for Settings<'_, B, N> {
    fn set_measure_mode(&mut self, state: &mut AppState<N>, mode: u8) {
        self.measurement.mode(state, self.graph, mode)
    }
}

/// The five RTC words used to restore the saved instrument settings at startup.
pub fn read_backup(rtc: &impl RtcControl) -> [u32; app::BACKUP_WORDS] {
    let mut words = [0; app::BACKUP_WORDS];
    for (i, word) in words.iter_mut().enumerate() {
        let Ok(value) = rtc.backup_word(i as u8) else {
            return [0; app::BACKUP_WORDS];
        };
        *word = value;
    }
    words
}

/// Initialize the instrument and queue its first full redraw. The caller draws
/// before the first loop step, after this function has released its stack frame.
#[inline(never)]
pub fn boot<'a, H: Hal<N>, const N: usize>(
    app: &mut AppState<N>,
    mut hw: Hardware<'a, H, N>,
) -> Port<'a, H, N> {
    let mut storage = Storage::new(H::Board::LAYOUT);
    // The retained constructor makes flash config visible to early C readers.
    // RTC registers are readable here, after rtc_init has enabled their clocks.
    let backup = read_backup(&hw.rtc);
    let startup = app.load_config(&storage, &hw.flash, &backup);
    app.load_slot(
        &mut storage,
        &hw.flash,
        startup,
        &mut Settings {
            graph: hw.graph,
            measurement: hw.measurements,
        },
    );
    hw.audio.reference(app.config.if_frequency);
    let mode = BandMode::from_raw(app.config.band_mode.into());
    let synth = Si5351::new(
        mode,
        app.config.crystal_frequency,
        app.config.harmonic_threshold,
        app.config.if_frequency,
    );
    let mut port = Port::<H, N> {
        measurements: hw.measurements,
        graph: hw.graph,
        card: SdCard::c_compat(),
        ui: vna_core::ui::Ui::new(H::Board::UI),
        ui_font: vna_core::gfx::FontKind::Normal,
        ui_fg: vna_core::gfx::Pixel::BLACK,
        ui_bg: vna_core::gfx::Pixel::BLACK,
        touch: hw.touch,
        input_bits: 0,
        flip_redraw_pending: false,
        workspace: Some(hw.workspace),
        console: None,
        servicing_console: false,
        storage,
        panel: Lcd::with_panel(H::Board::panel(), hw.lcd_reset),
        synth,
        rf_failed: false,
        rf_requested_hz: vna_drivers::si5351::XTAL_FREQ_DEFAULT,
        flash: hw.flash,
        rtc: hw.rtc,
        adc: hw.adc,
        dac: hw.dac,
        system: hw.system,
        inputs: hw.inputs,
        i2c: hw.i2c,
        spi: hw.spi,
        audio: hw.audio,
        clock: hw.clock,
        last_battery: -1,
        command_break: false,
    };
    let _ = port.panel.init(&mut port.spi, port.clock);
    port.draw_boot(app);
    if H::Board::CAPS.backlight_dac {
        let brightness = app.config.brightness;
        vna_core::ui::screens::set_brightness(
            &mut commands::Device::new(app, &mut port),
            brightness,
        );
    }
    port.init_rf_synth();
    H::start_console(port.clock);
    let _ = port.card.initialize(&mut port.spi, port.clock);
    port.init_rf_codec();
    port.clock.delay(Ticks::from_ms(200));
    port.audio.start();
    H::working_i2c(&mut port.i2c);
    if app.vna_mode(app::vna_mode::FLIP_DISPLAY) {
        port.panel.set_flip(&mut port.spi, true);
    }
    let mut device = commands::Device::new(app, &mut port);
    vna_core::ui::input::touch_prepare_sense(&mut device);
    H::start_touch_timer(&mut device.port.adc);
    vna_core::ui::input::touch_start_watchdog(&mut device);
    port.graph.init();
    port.console = Some(hw.console.insert((
        Console::default(),
        Wire::new(hw.cdc, hw.uart, port.clock, commands::connection(app)),
    )));
    app.request_to_redraw(app::redraw::PLOT | app::redraw::ALL);
    port
}

impl<H: Hal<N>, const N: usize> Port<'_, H, N> {
    fn apply_properties(&mut self, app: &mut AppState<N>) {
        app.update_frequencies(self);
        self.measurements
            .mode(app, self.graph, app.props.measurement);
    }
}

/// Run one firmware pass. Hardware repeats it on the instrument thread.
pub fn step<H: Hal<N>, const N: usize>(app: &mut AppState<N>, port: &mut Port<'_, H, N>) {
    sweep::loop_step(app, port);
}
