use crate::{Audio, Hal, Profile, commands::Device};
use vna_core::{
    app::{AppState, DmaRecovery, sweep_mode},
    console::{Console, wire::Wire},
    plot::Board as _,
    storage::H4_POINTS,
    sweep::{self, Acquisition, Instrument as _},
    ui,
};
use vna_drivers::{
    lcd::Lcd,
    si5351::{DriveStrength, Si5351, sweep_start_delay},
    tlv320aic3204::{Channel, Tlv320Aic3204},
};
use vna_hal::{Address7, I2c, I2cError, InputEdges, Monotonic, SystemControl, Ticks};

/// Synth-output settle between `init_rf_synth` and the codec reset
/// on H4; see `init_rf_codec`.
const MCLK_SETTLE_MS: u32 = 20;

fn rfdbg_hex(nibble: u8) -> u8 {
    let nibble = nibble & 15;
    if nibble < 10 {
        b'0' + nibble
    } else {
        b'a' + nibble - 10
    }
}

#[inline(never)]
fn rfdbg_put(line: &mut [u8], at: usize, value: u32) {
    let mut shift = 32;
    for slot in line.iter_mut().skip(at).take(8) {
        shift -= 4;
        *slot = rfdbg_hex((value >> shift) as u8);
    }
}

fn rfdbg_note(error: Option<I2cError>, first: &mut u8) {
    if *first == b'-' {
        *first = match error {
            Some(I2cError::Nack) => b'N',
            Some(I2cError::Timeout) => b'T',
            Some(I2cError::Bus) => b'B',
            None => b'-',
        };
    }
}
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
    pub(crate) rf_failed: bool,
    pub(crate) rf_requested_hz: u32,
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
    fn latch_rf_failure(&mut self) {
        if N == H4_POINTS {
            self.rf_failed = true;
            self.synth.reset_cache();
        }
    }

    /// Temporary diagnostic behind the `rfdbg` console command
    /// (H4 warm-reset RF failure; removal tracked in COMPAT.md):
    /// cold-vs-warm register truth from the two parts an MCU reset
    /// does not reset. Read-only on the bus: the only writes are
    /// codec page selects, and the codec is left on page 1, the
    /// page `Tlv320Aic3204::select` assumes, exactly as
    /// `write_reg` restores it. Register numbers and values print
    /// as two hex digits; a failed read prints `--` and the first
    /// I2C error kind (`N`/`T`/`B`) lands in the board line. Each
    /// transfer ends with `take_error`, so the port latch is
    /// clear on exit even after a fault. The audio idle-callback
    /// flag is omitted on purpose: it can only be read by
    /// consuming it (`Acquisition::take_idle_callback`), which
    /// would steal DMA-recovery readiness, and it is cleared on
    /// every take/cancel, so it is not a since-boot latch.
    pub(crate) fn rf_debug(&mut self, emit: &mut dyn FnMut(&[u8]) -> bool) {
        if N != H4_POINTS {
            return;
        }
        // Sample MCU state before the first transfer below: any
        // transfer sets PE and clears ISR flags, which would hide
        // exactly the warm-reset state this line exists to expose.
        // `x` packs, most significant digit first: the PB8/PB9
        // AFRH byte (PB9 high nibble, PB8 low), the PB8/PB9 MODER
        // nibble (PB9 high pair, PB8 low), one digit holding PB9
        // IDR, PB8 IDR, CFGR3 I2C1SW (bit 4) and CR1 PE as bits
        // 3..0, then ISR bits 15:0 (BUSY, OVR, ARLO, BERR, TCR,
        // TC, STOPF, NACKF, RXNE, TXIS, TXE in bits 15,10..0).
        // `t` is the full TIMINGR. Labels are terse to fund the
        // I2C runtime recovery under the flash ceiling.
        let mcu = self.i2c.rfdbg_mcu();
        let mut line = *b"rfdbg x=00000000 t=00000000\r\nsi";
        rfdbg_put(
            &mut line,
            8,
            (mcu.gpiob_afrh & 0xff) << 24
                | ((mcu.gpiob_moder >> 16) & 15) << 20
                | ((mcu.gpiob_idr >> 8) & 3) << 18
                | ((mcu.cfgr3 >> 4) & 1) << 17
                | (mcu.cr1 & 1) << 16
                | mcu.isr & 0xffff,
        );
        rfdbg_put(&mut line, 19, mcu.timingr);
        emit(&line);
        let mut err = b'-';
        self.rfdbg_regs(
            vna_drivers::si5351::ADDRESS,
            &[0, 3],
            emit,
            &mut err,
        );
        emit(b"\r\nc0");
        self.rfdbg_page(0, &mut err);
        // Trimmed to PLL/clock and ADC-power registers (4, 5,
        // 27, 81) to fund the I2C runtime recovery under the
        // flash ceiling; earlier trims dropped the page 1 line
        // and the routing/gain registers for the MCU line.
        self.rfdbg_regs(
            vna_drivers::tlv320aic3204::ADDRESS,
            &[4, 5, 27, 81],
            emit,
            &mut err,
        );
        self.rfdbg_page(1, &mut err);
        let mut line = *b"\r\nb f=0 e=-\r\n";
        line[6] = b'0' + self.rf_failed as u8;
        line[10] = err;
        emit(&line);
    }

    #[inline(never)]
    fn rfdbg_page(&mut self, page: u8, err: &mut u8) {
        self.i2c
            .write(vna_drivers::tlv320aic3204::ADDRESS, &[0, page]);
        rfdbg_note(self.i2c.take_error(), err);
    }

    #[inline(never)]
    fn rfdbg_regs(
        &mut self,
        address: Address7,
        regs: &[u8],
        emit: &mut dyn FnMut(&[u8]) -> bool,
        err: &mut u8,
    ) {
        for &reg in regs {
            let mut value = [0u8; 1];
            self.i2c.write_read(address, &[reg], &mut value);
            let mut field = [b' ', rfdbg_hex(reg >> 4), rfdbg_hex(reg), b'=', b'-', b'-'];
            match self.i2c.take_error() {
                None => {
                    field[4] = rfdbg_hex(value[0] >> 4);
                    field[5] = rfdbg_hex(value[0]);
                }
                error => rfdbg_note(error, err),
            }
            emit(&field);
        }
    }

    pub(crate) fn init_rf_synth(&mut self) {
        if N == H4_POINTS {
            if self.synth.init_h4(&mut self.i2c, self.clock).is_err() {
                self.latch_rf_failure();
            }
        } else {
            let mode = self.synth.band_mode();
            let _ = self.synth.init(&mut self.i2c, self.clock, mode);
        }
    }

    pub(crate) fn init_rf_codec(&mut self) {
        if N == H4_POINTS {
            // MCLK settle (deliberate difference): `init_rf_synth`
            // just reprogrammed the Si5351 output the codec PLL
            // locks to (C `si5351_init`, si5351.c:151; the codec
            // reset in C tlv320aic3204_init, tlv320aic3204.c:358-366,
            // follows its own synth init with no stated settle).
            // Cold, the codec PLL starts only at INIT_PAIRS, on an
            // already-running clock. Warm, that PLL was running
            // through the reprogram glitch, so give the synth
            // output 20 ms to be a clean, final-frequency clock
            // before the power-down/reset restarts the codec clock
            // tree against it. Here, not at the boot call site, so
            // `recover_rf` gets the same settle on every retry.
            if !self.rf_failed {
                self.clock.delay(Ticks::from_ms(MCLK_SETTLE_MS));
            }
            if !self.rf_failed && Tlv320Aic3204::init_h4(&mut self.i2c, self.clock).is_err() {
                self.latch_rf_failure();
            }
        } else {
            let _ = Tlv320Aic3204::init(&mut self.i2c);
        }
    }

    pub(crate) fn set_rf_power(&mut self, power: u8) {
        if N == H4_POINTS {
            self.set_frequency(self.rf_requested_hz, power);
        } else {
            let _ = self
                .synth
                .set_power(&mut self.i2c, self.clock, DriveStrength::from_raw(power));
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
    const BOUND_DMA: bool = N == H4_POINTS;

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

    fn rf_failed(&self) -> bool {
        N == H4_POINTS && self.rf_failed
    }

    fn set_frequency(&mut self, hz: u32, power: u8) -> u32 {
        if N == H4_POINTS {
            if hz != 0 {
                self.rf_requested_hz = hz;
            }
            if self.rf_failed {
                return 0;
            }
        }
        match self.synth.set_frequency(
            &mut self.i2c,
            self.clock,
            hz,
            DriveStrength::from_raw(power),
        ) {
            Ok(delay) => delay.systime_ticks(H::Board::TARGET),
            Err(_) => {
                self.latch_rf_failure();
                0
            }
        }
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
        if !self.rf_failed() && Tlv320Aic3204::select(&mut self.i2c, channel).is_err() {
            self.latch_rf_failure();
        }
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

    #[inline(never)]
    fn recover_rf(&mut self, app: &mut AppState<N>) {
        if N == H4_POINTS && app.try_begin_measurement_io() {
            app.prepare_rf_recovery();
            // The failed synth may have stopped MCLK, so the retry cannot
            // require a DMA callback. Discard readiness from before the reset.
            self.acquisition().take_idle_callback();
            self.rf_failed = false;
            H::initial_i2c(&mut self.i2c);
            self.init_rf_synth();
            self.init_rf_codec();
            if !self.rf_failed {
                self.clock.delay(Ticks::from_ms(200));
            }
            H::working_i2c(&mut self.i2c);
            if app.dma_recovery() == DmaRecovery::Verify
                && app.sweep_mode() & sweep_mode::ENABLE == 0
            {
                self.set_rf_power(app.props.power);
            }
            app.end_measurement_io();
        }
        self.clock.delay(Ticks::from_ms(10));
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
