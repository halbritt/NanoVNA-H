use crate::{Audio, Hal, Profile, commands::Device};
use vna_core::{
    app::{AppState, sweep_mode},
    console::{Console, wire::Wire},
    plot::Board as _,
    sweep::{self, Acquisition},
    ui,
};
use vna_drivers::{
    lcd::Lcd,
    si5351::{DriveStrength, Si5351, sweep_start_delay},
    tlv320aic3204::{Channel, Tlv320Aic3204},
};
use vna_hal::{InputEdges, Monotonic, SystemControl};
pub struct Port<'io, H: Hal<N>, const N: usize> {
    pub(crate) measurements: &'io mut crate::Measurements,
    pub(crate) graph: &'io mut crate::Graph<H::Board, N>,
    pub(crate) workspace: Option<&'io mut vna_hal::workspace::HWorkspace>,
    pub(crate) ui: vna_core::ui::Ui,
    pub(crate) ui_font: vna_core::gfx::FontKind,
    pub(crate) ui_fg: vna_core::gfx::Pixel,
    pub(crate) ui_bg: vna_core::gfx::Pixel,
    pub(crate) touch: [H::Pin; 4],
    pub(crate) flip_redraw_pending: bool,
    pub(crate) input_bits: u8,
    pub(crate) card: vna_drivers::sd::SdCard,
    pub(crate) audio: H::Audio,
    pub(crate) clock: &'io H::Clock,
    pub(crate) console: Option<&'io (Console, Wire<'io>)>,
    pub(crate) servicing_console: bool,
    pub(crate) flash: H::Flash,
    pub(crate) storage: vna_core::storage::Storage<N>,
    pub(crate) rtc: H::Rtc,
    pub(crate) adc: H::Adc,
    pub(crate) dac: H::Dac,
    pub(crate) last_battery: i16,
    pub(crate) command_break: bool,
    pub(crate) i2c: H::I2c,
    pub(crate) spi: H::Spi,
    pub(crate) panel: Lcd<H::Pin, <H::Board as Profile<N>>::Panel>,
    pub(crate) synth: Si5351,
    pub(crate) system: H::System,
    pub(crate) inputs: H::Inputs,
}

impl<'io, H: Hal<N>, const N: usize> Port<'io, H, N> {
    pub(crate) fn idle_console(&self) -> Option<&'io (Console, Wire<'io>)> {
        self.console.filter(|_| !self.servicing_console)
    }

    pub(crate) fn sync_threshold(&mut self, threshold: u32) {
        if self.synth.harmonic_threshold() != threshold {
            self.synth.set_harmonic_threshold(threshold);
            self.synth.reset_cache();
        }
    }
    fn progress(&mut self, app: &mut AppState<N>, from: u16, width: u16, color: u16) {
        // OFFSETX + CELLOFFSETX, main.c:1366.
        self.fill(
            app,
            H::Board::OFFSET_X as u16 + 5 + from,
            0,
            width,
            1,
            vna_core::gfx::Pixel(color),
        );
    }
}

impl<H: Hal<N>, const N: usize> sweep::Instrument<N> for Port<'_, H, N> {
    type Accumulator = <H::Audio as Audio>::Sums;
    const SWEEP_START_DELAY: u32 = sweep_start_delay(H::Board::TARGET).0;
    const CHANNEL_CHANGE_DELAY: u32 = 20;
    const PLOT_WIDTH: u16 = H::Board::WIDTH as u16;
    const BOUND_DMA: bool = N == vna_core::storage::H4_POINTS;

    fn acquisition(&self) -> &Acquisition<Self::Accumulator> {
        self.audio.gate()
    }
    fn now(&self) -> u32 {
        self.clock.now().0
    }
    fn operation_requested(&mut self) -> bool {
        self.command_break || self.input_bits != 0 || self.inputs.pending()
    }

    fn yield_after_point(&self) -> bool {
        self.console
            .is_some_and(|(console, _)| console.waiting_for_point())
    }

    fn set_frequency(&mut self, hz: u32, power: u8) -> u32 {
        self.synth
            .set_frequency(
                &mut self.i2c,
                self.clock,
                hz,
                DriveStrength::from_raw(power),
            )
            .map_or(0, |delay| delay.systime_ticks(H::Board::TARGET))
    }

    fn harmonic_level(&self, hz: u32) -> u32 {
        u32::from(self.synth.harmonic_level(hz))
    }
    fn select_channel(&mut self, channel: u8) {
        let channel = if channel == 0 {
            Channel::Reflection
        } else {
            Channel::Transmission
        };
        let _ = Tlv320Aic3204::select(&mut self.i2c, channel);
    }

    fn scanning(&mut self, active: bool) {
        H::drive_scan_led(&mut self.system, !active);
    }
    fn draw_progress(&mut self, app: &mut AppState<N>, from: u16, width: u16) {
        self.progress(
            app,
            from,
            width,
            app.config.palette[vna_core::gfx::ColorId::SweepLine as usize],
        );
    }
    fn erase_progress(&mut self, app: &mut AppState<N>, width: u16) {
        self.progress(
            app,
            0,
            width,
            app.config.palette[vna_core::gfx::ColorId::Grid as usize],
        );
    }
    fn poll_console(&mut self, app: &mut AppState<N>) -> bool {
        self.service_nested(app);
        self.idle_console()
            .is_some_and(|(console, _)| console.has_pending())
    }
    fn idle(&mut self) {
        self.system.idle();
    }
    fn wait_for_interrupt(&mut self) {
        self.system.wait_for_interrupt();
    }
    fn sleep_dma_ticks(&mut self, ticks: u32) {
        self.system.sleep_dma_ticks(vna_hal::Ticks(ticks));
    }
}

impl<H: Hal<N>, const N: usize> sweep::Frontend<N> for Port<'_, H, N> {
    fn console_break_pending(&self) -> bool {
        self.console
            .is_some_and(|(console, _)| console.break_pending())
    }

    fn console_wait_break_pending(&self) -> bool {
        self.idle_console()
            .is_some_and(|(console, _)| console.wait_break_pending())
    }

    fn run_console_commands(&mut self, app: &mut AppState<N>) {
        self.service_top(app);
    }
    fn transform_domain(&mut self, app: &mut AppState<N>, mask: u16) {
        if let Some(work) = self.workspace.as_deref_mut() {
            H::Board::transform(app, mask, work);
        }
    }
    fn ui_process(&mut self, app: &mut AppState<N>) {
        self.process_input(app);
    }
    fn request_battery_redraw(&mut self, app: &mut AppState<N>) {
        self.graph.request_battery_redraw(app, self.last_battery);
    }
    fn draw_all(&mut self, app: &mut AppState<N>) {
        let flip = self.flip_redraw_pending;
        if flip && app.sweep_mode() & sweep_mode::UI_BUSY != 0 {
            return;
        }
        self.flip_redraw_pending = false;
        self.draw(app);
        if flip && self.ui.mode() == ui::mode::MENU {
            ui::menu::draw(&mut Device::new(app, self), u32::MAX);
        }
    }
}
