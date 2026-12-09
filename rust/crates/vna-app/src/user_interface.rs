//! Front-panel integration for the T08c input and menu engine.
use crate::{
    Hal, Port, Profile,
    commands::Device,
    display::{Platform, UiDraw},
};
use vna_core::{
    app::{self, AppState, vna_mode},
    console::backend::{StorageControl, SynthControl, System},
    fmt, gfx, plot,
    storage::{self, Properties},
    ui::{self, Host, TouchAxis, TouchLine},
};
use vna_drivers::si5351::{BandMode, DriveStrength};
use vna_hal::{
    Adc, AdcWatchdog, Dac, EdgeEvent, Flash, GpioPin, InputEdges, Monotonic, PinMode, RtcControl,
    Ticks,
};

impl<H: Hal<N>, const N: usize> Port<'_, H, N> {
    fn latch_inputs(&mut self) {
        while let Some(event) = self.inputs.poll() {
            self.input_bits |= match event {
                EdgeEvent::Edge { input, .. } => H::input_request(input),
                EdgeEvent::Overflow => app::op::LEVER | app::op::TOUCH,
            };
        }
    }
    #[inline(never)]
    pub(crate) fn process_input(&mut self, state: &mut AppState<N>) {
        self.latch_inputs();
        let handled_input = ui::process(&mut Device::new(state, self));
        // The THRESHOLD keypad writes the shared configuration during this pass.
        self.sync_threshold(state.config.harmonic_threshold);
        if !handled_input && state.sweep_mode() & app::sweep_mode::UI_MODE != 0 {
            // No front-panel handler owns the workspace at this service point.
            self.service_nested(state);
        }
    }
}

impl<'io, H: Hal<N>, const N: usize> Host<N> for Device<'_, 'io, H, N> {
    const BOARD: ui::Board = H::Board::UI;
    type Plot = Port<'io, H, N>;
    fn app(&mut self) -> &mut AppState<N> {
        self.state
    }
    fn app_plot(&mut self) -> (&mut AppState<N>, &mut Self::Plot) {
        (self.state, self.port)
    }
    fn ui(&mut self) -> &mut ui::Ui {
        &mut self.port.ui
    }
    fn now(&self) -> u32 {
        self.port.clock.now().0
    }
    fn wait(&mut self, ticks: u32) {
        self.port.service_nested(self.state);
        self.port.clock.delay(Ticks(ticks));
        self.port.latch_inputs();
    }
    fn requests(&self) -> u8 {
        self.port.input_bits
    }
    fn clear_requests(&mut self) {
        self.port.input_bits = 0;
        self.port.command_break = false;
    }
    fn begin_input(&mut self) {
        if let Some((console, wire)) = self.port.idle_console()
            && console.cancel_pending_workspace(self, wire).is_err()
        {
            self.port.command_break = true;
        }
    }
    fn ui_claim(&mut self, flag: u8) {
        self.state.set_sweep_mode(flag);
        if let Some((console, wire)) = self.port.idle_console()
            && console.cancel_pending(self, wire).is_err()
        {
            self.port.command_break = true;
        }
    }
    fn buttons(&mut self) -> u8 {
        H::buttons(&self.port.inputs)
    }
    fn cal_collect(&mut self, standard: u8) {
        StorageControl::calibrate(self, standard);
    }
    fn touch_mode(&mut self, line: TouchLine, mode: PinMode) {
        self.port.touch[line as usize].configure(mode);
    }
    fn touch_drive(&mut self, line: TouchLine, high: bool) {
        self.port.touch[line as usize].set_high(high);
    }
    fn touch_sample(&mut self, axis: TouchAxis) -> u16 {
        self.port.adc.sample(H::touch_channel(axis))
    }
    fn touch_watchdog(&mut self, enabled: bool) {
        self.port.adc.set_touch_watchdog(enabled);
    }
    fn lcd_colors(&mut self, fg: u8, bg: u8) {
        let colors = gfx::ColorState::new(&self.state.config.palette);
        self.port.ui_fg = colors.palette_color(fg);
        self.port.ui_bg = colors.palette_color(bg);
    }
    fn lcd_background(&mut self, bg: u8) {
        self.port.ui_bg = gfx::ColorState::new(&self.state.config.palette).palette_color(bg);
    }
    fn lcd_fill(&mut self, x: i16, y: i16, width: i16, height: i16) {
        if width > 0 && height > 0 {
            self.port.fill(
                self.state,
                x as u16,
                y as u16,
                width as u16,
                height as u16,
                self.port.ui_bg,
            );
        }
    }
    fn lcd_font(&mut self, small: bool) {
        self.port.ui_font = if small {
            gfx::FontKind::Small
        } else {
            gfx::FontKind::Normal
        };
    }
    fn lcd_text(&mut self, x: i16, y: i16, bytes: &[u8]) {
        self.port.draw_text(&mut self.draw, self.state, x, y, bytes);
    }
    fn lcd_bitmap(&mut self, x: i16, y: i16, width: u8, height: u8, bits: &[u8]) {
        self.port.draw_ui(
            &mut self.draw,
            self.state,
            x,
            y,
            UiDraw::Bitmap(width, height, bits),
        );
    }
    fn lcd_digit(&mut self, glyph: u8, x: i16, y: i16) {
        self.port
            .draw_ui(&mut self.draw, self.state, x, y, UiDraw::Digit(glyph));
    }
    fn lcd_char_size(&mut self, ch: u8, x: i16, y: i16, size: u8) {
        self.port.draw_ui(
            &mut self.draw,
            self.state,
            x,
            y,
            UiDraw::Character(ch, size),
        );
    }
    fn lcd_text_size(&mut self, bytes: &[u8], x: i16, y: i16, size: u8) {
        self.port.draw_ui(
            &mut self.draw,
            self.state,
            x,
            y,
            UiDraw::ScaledText(bytes, size),
        );
    }
    fn lcd_set_flip(&mut self, flip: bool) {
        self.port.panel.set_flip(&mut self.port.spi, flip);
    }
    fn lcd_print(&mut self, x: i16, y: i16, pattern: &[u8], args: &[fmt::Arg<'_>]) {
        let decimal = if self.state.vna_mode(vna_mode::SEPARATOR) {
            fmt::Decimal::Comma
        } else {
            fmt::Decimal::Dot
        };
        self.port
            .draw_print(&mut self.draw, self.state, x, y, pattern, args, decimal);
    }
    fn lcd_clear(&mut self) {
        let (w, h) = H::Board::CAPS.lcd_size;
        self.port.fill(self.state, 0, 0, w, h, self.port.ui_bg);
    }
    fn lcd_line(&mut self, x0: i16, y0: i16, x1: i16, y1: i16) {
        self.port
            .draw_ui(&mut self.draw, self.state, x0, y0, UiDraw::Line(x1, y1));
    }
    fn backlight(&mut self, code: u16) {
        if H::Board::CAPS.backlight_dac {
            self.port.dac.write(H::BACKLIGHT_CHANNEL, code);
        }
    }
    fn distance_to_index(&mut self, trace: u8, index: u16, x: i16, y: i16) -> i32 {
        if self.state.trace_unavailable() {
            return i32::MAX;
        }
        self.port.graph.distance_to_index(trace.into(), index, x, y)
    }
    fn search_nearest_index(&mut self, x: i32, y: i32, trace: i8) -> i32 {
        if self.state.trace_unavailable() {
            return -1;
        }
        usize::try_from(trace)
            .ok()
            .and_then(|t| {
                self.port
                    .graph
                    .search_nearest_index(self.state.props.sweep_points, x, y, t)
            })
            .map_or(-1, i32::from)
    }
    fn redraw_marker(&mut self, marker: i8) {
        self.port.draw_plot(self.state, Some(marker));
    }
    fn enter_dfu(&mut self) {
        System::request_reset(self, true);
    }
    fn info_line(&mut self, index: u8) -> Option<&'static [u8]> {
        H::Board::INFO
            .split(|&b| b == b'\n')
            .nth(usize::from(index))?
            .strip_suffix(b"\r")
    }
    fn battery_millivolts(&mut self) -> i16 {
        self.port.adc.vbat().unwrap_or(-1)
    }
    fn rtc_binary(&mut self) -> (u32, u32) {
        self.port.rtc.read_bcd().binary()
    }
    fn rtc_on_crystal(&mut self) -> bool {
        H::rtc_on_crystal()
    }
    fn format(&mut self, out: &mut [u8], pattern: &[u8], args: &[fmt::Arg<'_>]) -> usize {
        let decimal = if self.state.vna_mode(vna_mode::SEPARATOR) {
            fmt::Decimal::Comma
        } else {
            fmt::Decimal::Dot
        };
        fmt::format_buf(out, pattern, args, decimal).unwrap_or(0)
    }
    fn parse_float(&mut self, bytes: &[u8]) -> f32 {
        fmt::parse::float(bytes)
    }
    fn parse_uint(&mut self, bytes: &[u8]) -> u32 {
        fmt::parse::unsigned(bytes)
    }
    fn set_area_size(&mut self, width: u16, height: u16) {
        self.port.graph.set_area_size(width, height);
    }
    fn request_to_draw_cells_behind_menu(&mut self) {
        self.port
            .graph
            .request_to_draw_cells_behind_menu(self.state);
    }
    fn redraw_after_flip(&mut self) {
        self.port.flip_redraw_pending = true;
    }
    fn trace_type_name(&mut self, kind: u8, smith: i8) -> &'static [u8] {
        plot::type_name(kind, smith as u8)
    }
    fn smith_format_name(&mut self, format: u8) -> &'static [u8] {
        plot::smith_format_name(format)
    }
    fn trace_symbol(&mut self, kind: u8) -> &'static [u8] {
        plot::symbol(kind)
    }
    fn trace_value(&mut self, kind: u8, channel: u8, index: u16) -> Option<f32> {
        if self.state.trace_unavailable()
            || kind >= plot::kind::COUNT
            || matches!(kind, plot::kind::SMITH | plot::kind::POLAR)
        {
            return None;
        }
        Some(plot::value::<Platform<N>, N>(
            kind,
            self.state,
            channel,
            usize::from(index),
        ))
    }
    fn group_delay(&mut self, channel: u8, index: u16) -> f32 {
        plot::value::<Platform<N>, N>(plot::kind::DELAY, self.state, channel, usize::from(index))
    }
    fn marker_search(&mut self) {
        self.port.graph.marker_search(self.state);
    }
    fn marker_search_dir(&mut self, from: u16, direction: i8) {
        self.port
            .graph
            .marker_search_dir(self.state, from as i16, direction.into());
    }
    fn stored_traces(&mut self) -> u8 {
        self.port.graph.stored_traces()
    }
    fn toggle_stored_trace(&mut self, _: u8) {
        self.port.graph.toggle_stored_trace(self.state);
    }
    fn set_measure_mode(&mut self, mode: u8) {
        self.port
            .measurements
            .mode(self.state, self.port.graph, mode);
    }
    fn cable_length(&mut self) -> f32 {
        self.port.measurements.0.cable_length
    }
    fn set_cable_length(&mut self, metres: f32) {
        self.port.measurements.0.cable_length = metres;
    }
    fn cal_done(&mut self) {
        StorageControl::calibrate(self, 5);
    }
    fn cal_eterm_defaults(&mut self) {
        let _ = self.state.props.defaults();
    }
    fn load_properties(&mut self, slot: u8) {
        StorageControl::recall_slot(self, slot);
    }
    fn save_slot(&mut self, slot: u8) -> bool {
        StorageControl::save_slot(self, slot)
    }
    fn save_config(&mut self) -> bool {
        StorageControl::save_config(self)
    }
    fn clear_config_and_slots(&mut self) {
        StorageControl::clear_config_and_slots(self);
    }
    fn slot_range(&mut self, slot: u8) -> Option<(u32, u32)> {
        let address = H::Board::LAYOUT.slot_address(slot.into())?;
        let bytes = self.port.flash.view(address, Properties::<N>::SIZE).ok()?;
        let (words, padding) = bytes.as_chunks::<4>();
        let [magic, start, stop, rest @ .., checksum] = words else {
            return None;
        };
        let magic = u32::from_le_bytes(*magic);
        if !padding.is_empty() || magic != storage::PROPERTIES_MAGIC {
            return None;
        }
        let sum = words[1..3].iter().chain(rest).fold(magic, |sum, word| {
            storage::checksum_step(sum, &[u32::from_le_bytes(*word)])
        });
        (sum == u32::from_le_bytes(*checksum))
            .then(|| (u32::from_le_bytes(*start), u32::from_le_bytes(*stop)))
    }
    fn last_save_slot(&mut self) -> u16 {
        self.port
            .storage
            .last_slot()
            .unwrap_or(storage::NO_SAVE_SLOT)
    }
    fn detach_save_slot(&mut self) {
        self.port.storage.detach();
    }
    fn synth_power(&mut self, drive: u8) {
        let _ = self.port.synth.set_power(
            &mut self.port.i2c,
            self.port.clock,
            DriveStrength::from_raw(drive),
        );
    }
    fn set_frequency_offset(&mut self, offset: i32) {
        SynthControl::set_offset(self, offset);
    }
    fn set_band_mode(&mut self, mode: u8) {
        let mode = BandMode::from_raw(mode.into());
        self.port.synth.set_band_mode(mode);
        self.state.config.band_mode = mode as u8;
    }
    fn set_tcxo(&mut self, hz: u32) {
        SynthControl::set_tcxo(self, hz);
    }
    fn update_serial_speed(&mut self, baud: u32) {
        if let Some((_, wire)) = self.port.idle_console() {
            let _ = wire.serial_baud(baud);
        }
        System::update_serial_speed(self, baud);
    }
    fn reset_console(&mut self) {
        self.port.service_nested(self.state);
    }
    fn system_reset(&mut self) {
        System::request_reset(self, false);
    }
    fn rtc_output(&mut self) -> bool {
        self.port.rtc.output_512hz()
    }
    fn toggle_rtc_output(&mut self) {
        self.port
            .rtc
            .set_output_512hz(!self.port.rtc.output_512hz());
    }
    fn rtc_bcd(&mut self) -> (u32, u32) {
        System::rtc_bcd(self)
    }
    fn set_rtc_bcd(&mut self, date: u32, time: u32) {
        if !System::set_rtc_bcd(self, date, time) {
            ui::message(self, 2000, Some(b"WRITE FAILED"), Some(b"RTC"));
        }
    }
    fn rtc_trim(&mut self) -> f32 {
        self.port.rtc.trim_ppm()
    }
    fn set_rtc_trim(&mut self, ppm: f32) {
        System::set_rtc_ppm(self, ppm);
    }
    fn ui_release_sd(&mut self) {
        self.state.clear_sweep_mode(app::sweep_mode::UI_BUSY);
        if self.port.flip_redraw_pending {
            vna_core::sweep::Frontend::draw_all(self.port, self.state);
        }
    }
    fn draw_all(&mut self) {
        // Screenshot saving has left the menu and still owns the display workspace.
        // Paint the plot before the codec borrows that workspace and reads GRAM.
        self.port.flip_redraw_pending = false;
        self.port.draw(self.state);
    }
    fn browser_page(
        &mut self,
        kind: u8,
        first: u16,
        known: bool,
        draw: fn(&mut Self, u16, &[u8]),
    ) -> Option<u16> {
        self.files_page(kind, first, known, draw)
    }
    fn browser_file(
        &mut self,
        kind: u8,
        index: u16,
        delete: bool,
        name: &mut [u8; ui::ENTRY_NAME_BYTES],
    ) -> ui::BrowserFile {
        self.open_browser_file(kind, index, delete, name)
    }
    fn save_file(
        &mut self,
        kind: u8,
        named: bool,
        name: &mut [u8; ui::FILE_NAME_BYTES],
    ) -> ui::FileSaved {
        self.save_browser_file(kind, named, name)
    }
}
