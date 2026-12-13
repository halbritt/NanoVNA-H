//! Command adapters for the single instrument thread.
use crate::{Audio, Hal, Port, Profile};
use vna_core::app::AppState;
use vna_core::{
    app::{Stimulus, redraw, sweep_mode, vna_mode},
    cal,
    console::{backend::*, dispatch::Activity},
    gfx::color::Pixel,
    plot, sweep,
};
use vna_hal::Monotonic;
use vna_hal::{Adc, RtcControl, SystemControl};

pub(super) struct Device<'a, 'io, H: Hal<N>, const N: usize> {
    pub state: &'a mut AppState<N>,
    pub port: &'a mut Port<'io, H, N>,
    pub draw: crate::display::DrawScratch<'a>,
}

impl<'a, 'io, H: Hal<N>, const N: usize> Device<'a, 'io, H, N> {
    pub fn new(state: &'a mut AppState<N>, port: &'a mut Port<'io, H, N>) -> Self {
        Self {
            state,
            port,
            draw: crate::display::DrawScratch::Full,
        }
    }

    pub(super) fn request_power(&mut self, value: u8) {
        let changed = self.state.set_power(value);
        // H4 can pause after changing the stored drive without tuning the
        // hardware. The driver cache determines whether the drive is current.
        let paused_h4 = N == vna_core::storage::H4_POINTS
            && self.state.sweep_mode() & sweep_mode::ENABLE == 0;
        if let Some(drive) = changed.or(paused_h4.then_some(self.state.props.power)) {
            self.port.set_rf_power(drive);
        }
    }
}

pub(super) fn connection<const N: usize>(state: &AppState<N>) -> Connection {
    if state.vna_mode(vna_mode::CONNECTION) {
        Connection::Serial
    } else {
        Connection::Usb
    }
}

impl<H: Hal<N>, const N: usize> DispatchControl for Device<'_, '_, H, N> {
    fn activity(&self) -> Activity {
        let mut activity = Activity::from_sweep_mode(
            self.state.sweep_mode(),
            self.state.measurement_io_active(),
            self.state.direct_command_active(),
        );
        activity.set(Activity::INPUT_WAIT, self.port.ui.waiting_for_input());
        activity.set(Activity::HANDLING_INPUT, self.port.ui.handling_input());
        activity
    }
    fn break_sweep(&mut self) {
        self.port.command_break = true;
    }
    fn set_console_command_active(&mut self, active: bool) {
        self.state.set_direct_command_active(active);
    }
}

impl<H: Hal<N>, const N: usize> SweepControl for Device<'_, '_, H, N> {
    fn acquisition_status(&self) -> AcquisitionStatus {
        use vna_core::app::DmaRecovery;
        match self.state.dma_recovery() {
            DmaRecovery::Idle => AcquisitionStatus::Ready,
            DmaRecovery::DisplayGrid | DmaRecovery::FrozenGrid => {
                AcquisitionStatus::TraceUnavailable
            }
            DmaRecovery::Verify => AcquisitionStatus::VerifyDma,
        }
    }
    fn grid(&self) -> SweepGrid {
        let grid = self.state.props.sweep();
        SweepGrid {
            start: grid.start,
            stop: grid.stop,
            points: grid.points,
        }
    }
    fn point_count(&self) -> u16 {
        self.state.props.sweep_points
    }
    fn frequency(&self, i: u16) -> u32 {
        self.state.frequency(i)
    }
    fn data(&self, array: u8, point: u16) -> [f32; 2] {
        let row = match array {
            0 | 1 => self.state.measured.get(usize::from(array)),
            2..=6 => self
                .state
                .props
                .calibration_data
                .get(usize::from(array - 2)),
            _ => None,
        };
        row.and_then(|r| r.get(usize::from(point)))
            .copied()
            .unwrap_or([0.0; 2])
    }
    fn bandwidth(&self) -> u16 {
        self.state.config.bandwidth
    }
    fn power(&self) -> u8 {
        self.state.props.power
    }
    fn smoothing(&self) -> u8 {
        self.state.smooth_factor()
    }
    fn electrical_delay(&self, channel: u8) -> f32 {
        self.state
            .props
            .electrical_delay
            .get(usize::from(channel))
            .copied()
            .unwrap_or(0.)
    }
    fn s21_offset(&self) -> f32 {
        self.state.props.transmission_offset
    }
    fn change_sweep(&mut self, change: SweepChange) {
        match change {
            SweepChange::Pause => self.state.pause_sweep(),
            SweepChange::Resume => {
                if self.state.sweep_mode() & sweep_mode::SCAN_GRID == 0 {
                    self.state.update_frequencies(self.port);
                }
                self.state.resume_sweep(self.port);
            }
            SweepChange::Frequency { mode, hz } => {
                if let Some(s) = Stimulus::from_index(mode.into()) {
                    self.state.set_sweep_frequency(self.port, s, hz);
                }
            }
            SweepChange::Points(n) => self
                .state
                .set_sweep_points(self.port, n.min(N as u32) as u16),
            SweepChange::Bandwidth(n) => self.state.set_bandwidth(n),
            SweepChange::Power(p) => self.request_power(p),
            SweepChange::Smoothing(n) => self.state.set_smooth_factor(n.min(8) as u8),
            SweepChange::ElectricalDelay { channel, seconds } => {
                self.state.set_electrical_delay(channel.into(), seconds)
            }
            SweepChange::S21Offset(n) => self.state.set_s21_offset(n),
        }
    }
    fn scan(&mut self, s: &Scan) {
        let channels = if s.explicit_mask {
            (s.mask >> 1) & 3
        } else {
            3
        };
        let grid = cal::Grid {
            start: s.start,
            stop: s.stop,
            points: s.points,
        };
        sweep::scan(self.state, self.port, grid, channels, s.mask);
    }
    fn dump(&mut self, lane: Option<bool>) -> Option<&[[u8; 2]; 192]> {
        use sweep::Instrument;
        self.port.select_channel(0);
        if self.port.rf_failed() {
            return None;
        }
        let (scratch, _) = self.port.workspace.as_deref_mut()?.cells();
        let (pairs, _) = scratch.as_chunks_mut::<2>();
        let samples = pairs.first_chunk_mut::<192>()?;
        samples.fill([0; 2]);
        if !self.port.audio.capture(
            self.port.clock.now().0,
            Port::<H, N>::SWEEP_START_DELAY,
            self.state.config.bandwidth,
            lane,
            samples,
            &mut self.port.system,
        ) {
            self.state.dma_capture_timed_out();
            return None;
        }
        Some(samples)
    }
}

impl<H: Hal<N>, const N: usize> StorageControl for Device<'_, '_, H, N> {
    fn cal_flags(&self) -> u16 {
        self.state.props.calibration_status
    }
    fn calibrate(&mut self, option: u8) {
        use cal::Standard::*;
        match option {
            0..=4 => sweep::cal_collect(
                self.state,
                self.port,
                [Load, Open, Short, Thru, Isolation][usize::from(option)],
            ),
            5 => {
                let grid = self.state.props.sweep();
                if self.state.props.finish(grid).is_ok() {
                    self.port.storage.detach();
                    self.state.request_to_redraw(redraw::BACKUP);
                }
            }
            6 if cal::can_apply(self.state.props.calibration_status)
                && self.state.props.defaults().is_ok() =>
            {
                self.state.props.calibration_status |= cal::APPLY
            }
            7 => self.state.props.calibration_status &= !cal::APPLY,
            8 => self.state.props.calibration_status = 0,
            _ => {}
        }
        self.state.request_to_redraw(redraw::CAL_STATUS);
    }
    fn save_config(&mut self) -> bool {
        self.port
            .storage
            .save_config(&mut self.port.flash, &mut self.state.config)
            .is_ok()
    }
    fn clear_config_and_slots(&mut self) -> bool {
        self.port.storage.clear(&mut self.port.flash).is_ok()
    }
    fn save_slot(&mut self, slot: u8) -> bool {
        self.state.restore_sweep_grid(self.port);
        self.state.request_to_redraw(redraw::CAL_STATUS);
        self.port
            .storage
            .save_slot(&mut self.port.flash, slot.into(), &mut self.state.props)
            .is_ok()
    }
    fn recall_slot(&mut self, slot: u8) -> bool {
        let loaded = self
            .port
            .storage
            .recall_slot(&self.port.flash, slot.into(), &mut self.state.props)
            .is_ok();
        if loaded {
            self.state.clear_sweep_mode(sweep_mode::SCAN_GRID);
        }
        self.port.apply_properties(self.state);
        loaded
    }
}

impl<H: Hal<N>, const N: usize> UiControl for Device<'_, '_, H, N> {
    fn trace(&self, index: u8) -> Trace {
        let t = self
            .state
            .props
            .traces
            .get(usize::from(index))
            .copied()
            .unwrap_or_default();
        Trace {
            enabled: t.enabled != 0,
            name: plot::type_name(t.kind, t.smith_format),
            channel: t.channel,
            scale: t.scale,
            reference: t.reference_position,
        }
    }
    fn marker(&self, index: u8) -> Marker {
        let m = self
            .state
            .props
            .markers
            .get(usize::from(index))
            .copied()
            .unwrap_or_default();
        Marker {
            enabled: m.enabled != 0,
            index: m.index,
            hz: self.state.marker_frequency(index.into()),
        }
    }
    fn palette_rgb(&self, i: u8) -> u32 {
        self.state
            .config
            .palette
            .get(usize::from(i))
            .map_or(0, |&p| Pixel(p).to_hex())
    }
    fn change_plot(&mut self, change: PlotChange) {
        match change {
            PlotChange::DisableAllTraces => {
                for i in 0..4 {
                    self.state.set_trace_enable(i, false);
                }
            }
            PlotChange::DisableTrace(i) => self.state.set_trace_enable(i.into(), false),
            PlotChange::TraceType {
                trace,
                kind,
                channel,
            } => {
                self.state
                    .set_trace_type(self.port, trace.into(), kind, channel);
                self.state.set_trace_enable(trace.into(), true);
            }
            PlotChange::SmithFormat { trace, format } => {
                if let Some(t) = self.state.props.traces.get_mut(usize::from(trace)) {
                    t.smith_format = format;
                }
            }
            PlotChange::Scale { trace, scale } => self.state.set_trace_scale(trace.into(), scale),
            PlotChange::Reference { trace, reference } => {
                self.state.set_trace_refpos(trace.into(), reference)
            }
            PlotChange::AllMarkers(on) => {
                self.state.props.active_marker = if on { 0 } else { -1 };
                for m in &mut self.state.props.markers {
                    m.enabled = u8::from(on);
                }
            }
            PlotChange::MarkerEnabled { marker, enabled } => {
                if let Some(m) = self.state.props.markers.get_mut(usize::from(marker)) {
                    m.enabled = u8::from(enabled);
                    if enabled {
                        self.state.props.active_marker = marker as i8;
                    } else if self.state.props.active_marker == marker as i8 {
                        self.state.props.active_marker = -1;
                    }
                }
            }
            PlotChange::MarkerIndex { marker, index } => {
                if let Some(m) = self.state.props.markers.get_mut(usize::from(marker)) {
                    m.enabled = 1;
                    self.state.props.active_marker = marker as i8;
                    self.state.set_marker_index(self.port, marker as i8, index);
                }
            }
            PlotChange::Measure(mode) => {
                self.port
                    .measurements
                    .mode(self.state, self.port.graph, mode)
            }
            PlotChange::Palette { index, rgb } => {
                if let Some(p) = self.state.config.palette.get_mut(usize::from(index)) {
                    *p = Pixel::from_hex(rgb).0;
                }
            }
            PlotChange::Transform(index) => {
                use vna_core::app::props_mode::*;
                let (bits, value) = match index {
                    0 => (DOMAIN_MODE, DOMAIN_TIME),
                    1 => (DOMAIN_MODE, DOMAIN_FREQ),
                    2 => (TD_FUNC, TD_FUNC_LOWPASS_IMPULSE),
                    3 => (TD_FUNC, TD_FUNC_LOWPASS_STEP),
                    4 => (TD_FUNC, TD_FUNC_BANDPASS),
                    5 => (TD_WINDOW, TD_WINDOW_MINIMUM),
                    6 => (TD_WINDOW, TD_WINDOW_NORMAL),
                    7 => (TD_WINDOW, TD_WINDOW_MAXIMUM),
                    _ => return,
                };
                if bits == DOMAIN_MODE && self.state.props.mode & DOMAIN_MODE != value {
                    self.state.config.lever_mode = vna_core::app::LM_MARKER;
                }
                self.state.props.mode = (self.state.props.mode & !bits) | value;
            }
        }
        self.state.request_to_redraw(redraw::ALL);
    }
    fn touch_calibration(&mut self) -> [i16; 4] {
        let corners = vna_core::ui::touch_calibration(self);
        self.state.request_to_redraw(redraw::ALL);
        corners
    }
    fn touch_test(&mut self) {
        vna_core::ui::touch_test(self);
    }
    fn message(&mut self, delay: u32, text: Option<&[u8]>, header: Option<&[u8]>) {
        vna_core::ui::message(self, delay, text, header);
    }
    fn refresh(&mut self, enabled: Option<bool>) {
        if let Some(on) = enabled {
            if on {
                self.state.set_sweep_mode(sweep_mode::REMOTE);
            } else {
                self.state.clear_sweep_mode(sweep_mode::REMOTE);
            }
        }
        self.state.request_to_redraw(redraw::ALL);
    }
    fn remote_touch(&mut self, pressed: bool, x: i16, y: i16) {
        use vna_core::ui::input::{remote, remote_touch_set};
        let flag = if pressed {
            remote::PRESS
        } else {
            remote::RELEASE
        };
        self.port.input_bits |= remote_touch_set(self, flag, x, y);
    }
}

impl<H: Hal<N>, const N: usize> SynthControl for Device<'_, '_, H, N> {
    fn rf_debug(&mut self, emit: &mut dyn FnMut(&[u8]) -> bool) {
        self.port.rf_debug(emit);
    }
    fn offset(&self) -> i32 {
        self.port.synth.if_offset()
    }
    fn tcxo(&self) -> u32 {
        self.port.synth.xtal_freq()
    }
    fn threshold(&self) -> u32 {
        self.state.config.harmonic_threshold
    }
    fn set_frequency(&mut self, hz: u32) {
        let _ = sweep::Instrument::set_frequency(self.port, hz, self.state.props.power);
    }
    fn set_offset(&mut self, hz: i32) {
        self.port.synth.set_frequency_offset(hz);
        self.state.config.if_frequency = hz;
        self.port.audio.reference(hz);
    }
    fn set_tcxo(&mut self, hz: u32) {
        self.port.synth.set_tcxo(hz);
        self.state.config.crystal_frequency = self.port.synth.xtal_freq();
    }
    fn set_threshold(&mut self, hz: u32) {
        self.state.config.harmonic_threshold = hz;
        self.port.sync_threshold(hz);
    }
}

impl<H: Hal<N>, const N: usize> System for Device<'_, '_, H, N> {
    fn connection(&self) -> Connection {
        connection(self.state)
    }
    fn serial_speed(&self) -> u32 {
        self.state.config.serial_speed
    }
    fn update_serial_speed(&mut self, baud: u32) {
        self.state.config.serial_speed = baud;
    }
    fn battery_mv(&self) -> i16 {
        self.port.last_battery
    }
    fn battery_offset(&self) -> i16 {
        self.state.config.battery_offset as i16
    }
    fn set_battery_offset(&mut self, offset: i16) {
        self.state.config.battery_offset = offset as u16;
    }
    fn rtc_bcd(&self) -> (u32, u32) {
        let raw = self.port.rtc.read_bcd();
        (raw.date, raw.time)
    }
    fn set_rtc_bcd(&mut self, date: u32, time: u32) -> bool {
        self.port.rtc.write_bcd(date, time)
    }
    fn set_rtc_ppm(&mut self, ppm: f32) {
        let _ = self.port.rtc.set_trim_ppm(ppm);
    }
    fn configure(&mut self, mode: u8, value: u32) {
        vna_core::ui::callbacks::apply_vna_mode(self, mode.into(), value.min(2) as u8);
    }
    fn request_reset(&mut self, dfu: bool) {
        if dfu {
            self.port.system.enter_dfu()
        } else {
            self.port.system.reset()
        }
    }
    fn version(&self) -> &[u8] {
        crate::VERSION.as_bytes()
    }
    fn info(&self) -> &[u8] {
        H::Board::INFO
    }
}

impl<H: Hal<N>, const N: usize> DisplayRead for Device<'_, '_, H, N> {
    fn capture(&mut self) -> Result<&mut dyn ScreenRead, FrameError> {
        Ok(self)
    }
}

impl<H: Hal<N>, const N: usize> ScreenRead for Device<'_, '_, H, N> {
    fn dimensions(&self) -> (u16, u16) {
        H::Board::CAPS.lcd_size
    }
    fn palette(&self) -> [u16; 32] {
        self.state.config.palette
    }
    fn row(&mut self, y: u16) -> Result<(&[u8], &mut [u8]), FrameError> {
        let (w, h) = self.dimensions();
        if y >= h {
            return Err(FrameError);
        }
        let (pixels, work) = self
            .port
            .workspace
            .as_deref_mut()
            .ok_or(FrameError)?
            .cells();
        let row = pixels.get_mut(..usize::from(w) * 2).ok_or(FrameError)?;
        // The first workspace cell starts on a four-byte boundary. u16 accepts
        // every bit pattern, and the display transfer borrows this cell exclusively.
        let (_, words, _) = unsafe { row.align_to_mut::<u16>() };
        self.port
            .panel
            .read_memory(&mut self.port.spi, 0, y, w, 1, work, words)
            .map_err(|_| FrameError)?;
        #[cfg(target_endian = "big")]
        for word in words {
            *word = word.to_le();
        }
        Ok((row, work))
    }
}

impl<H: Hal<N>, const N: usize> vna_core::console::ScriptHost for Device<'_, '_, H, N> {
    fn with_script_wire(
        &mut self,
        operation: &mut vna_core::console::ScriptOperation<'_>,
    ) -> Result<(), vna_core::console::wire::Error> {
        let (_, wire) = self
            .port
            .idle_console()
            .ok_or(vna_core::console::wire::Error::InvalidTransfer)?;
        self.port.servicing_console = true;
        let result = operation(self, wire);
        self.port.servicing_console = false;
        result
    }
}

impl<H: Hal<N>, const N: usize> Port<'_, H, N> {
    pub(crate) fn service_nested(&mut self, state: &mut AppState<N>) {
        self.service_at::<true>(state)
    }

    pub(crate) fn service_top(&mut self, state: &mut AppState<N>) {
        self.service_at::<false>(state)
    }

    #[inline(never)]
    fn service_at<const NESTED: bool>(&mut self, state: &mut AppState<N>) {
        let Some((console, wire)) = self.idle_console() else {
            return;
        };
        self.servicing_console = true;
        if !NESTED {
            self.command_break = false;
        }
        self.last_battery = self.adc.vbat().unwrap_or(-1);
        let mut dev = Device::new(state, self);
        let result = if NESTED {
            console.poll_nested(&mut dev, wire, H::Board::CAPS)
        } else {
            console.dispatch(&mut dev, wire, H::Board::CAPS)
        };
        if result.is_err() {
            dev.port.command_break = true;
        }
        if wire.connection() != connection(dev.state)
            && console.poll_nested(&mut dev, wire, H::Board::CAPS).is_err()
        {
            dev.port.command_break = true;
        }
        self.servicing_console = false;
    }
}
