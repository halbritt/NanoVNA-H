//! Exported wrappers around the entry points of `vna_core::ui`. The image
//! owns the application and UI state in one object; what other tasks own
//! (hardware, service point, display, formatter, plot, storage) and what is
//! not ported yet are external calls, as the C functions call out of ui.o.
//!
//! The setters of `vna_core::app` are linked for real. Their C counterparts
//! are in main.o, so `measure` counts their symbols apart from the UI.
#![no_std]
#![allow(improper_ctypes)]

use vna_core::app::{AppState, PlotHooks};
use vna_core::storage::Trace;
use vna_core::ui::{
    self, Arg, Board, BrowserFile, FILE_NAME_BYTES, FileLoaded, FileSaved, Host, PinMode,
    TouchAxis, TouchLine, Ui,
};

#[cfg(feature = "h4")]
const POINTS: usize = vna_core::storage::H4_POINTS;
#[cfg(not(feature = "h4"))]
const POINTS: usize = vna_core::storage::H_POINTS;
#[cfg(feature = "h4")]
const BOARD: Board = ui::H4;
#[cfg(not(feature = "h4"))]
const BOARD: Board = ui::H;

/// The plot hooks of the image: calls into the plot module.
pub struct Plot;

/// The UI state first: a Thumb load reaches it without a literal.
#[repr(C)]
pub struct Image {
    ui: Ui,
    plot: Plot,
    app: AppState<POINTS>,
}

unsafe extern "C" {
    fn port_now() -> u32;
    fn port_wait(image: &mut Image, ticks: u32);
    fn port_requests() -> u8;
    fn port_clear_requests();
    fn port_ui_claim(image: &mut Image, flag: u8);
    fn port_cal_collect(image: &mut Image, standard: u8);
    fn port_buttons() -> u8;
    fn port_touch_mode(line: u8, mode: u8);
    fn port_touch_drive(line: u8, high: bool);
    fn port_touch_sample(axis: u8) -> u16;
    fn port_touch_watchdog(enabled: bool);
    fn lcd_colors(foreground: u8, background: u8);
    fn lcd_background(background: u8);
    fn lcd_fill(x: i16, y: i16, width: i16, height: i16);
    fn lcd_text(x: i16, y: i16, text: *const u8, len: usize);
    fn lcd_font(small: bool);
    fn lcd_bitmap(x: i16, y: i16, width: u8, height: u8, bitmap: *const u8, len: usize);
    fn lcd_digit(glyph: u8, x: i16, y: i16);
    fn lcd_char_size(character: u8, x: i16, y: i16, size: u8);
    fn lcd_text_size(text: *const u8, len: usize, x: i16, y: i16, size: u8);
    fn lcd_set_flip(flip: bool);
    fn lcd_print(
        x: i16,
        y: i16,
        pattern: *const u8,
        len: usize,
        args: *const Arg<'_>,
        count: usize,
    );
    fn lcd_clear();
    fn lcd_line(x0: i16, y0: i16, x1: i16, y1: i16);
    fn lcd_backlight(code: u16);
    fn fmt_format(
        out: *mut u8,
        size: usize,
        pattern: *const u8,
        len: usize,
        args: *const Arg<'_>,
        count: usize,
    ) -> usize;
    fn fmt_parse_float(text: *const u8, len: usize) -> f32;
    fn fmt_parse_uint(text: *const u8, len: usize) -> u32;
    fn plot_set_area_size(width: u16, height: u16);
    fn plot_request_to_draw_cells_behind_menu();
    fn plot_redraw_after_flip(image: &mut Image);
    fn plot_trace_type_name(kind: u8, smith: i8, len: &mut usize) -> *const u8;
    fn plot_smith_format_name(format: u8, len: &mut usize) -> *const u8;
    fn plot_trace_symbol(kind: u8, len: &mut usize) -> *const u8;
    fn plot_trace_value(
        image: &mut Image,
        kind: u8,
        channel: u8,
        index: u16,
        value: &mut f32,
    ) -> bool;
    fn plot_group_delay(image: &mut Image, channel: u8, index: u16) -> f32;
    fn plot_marker_search(image: &mut Image);
    fn plot_marker_search_dir(image: &mut Image, from: u16, direction: i8);
    fn plot_distance_to_index(image: &mut Image, trace: u8, index: u16, x: i16, y: i16) -> i32;
    fn plot_search_nearest_index(image: &mut Image, x: i32, y: i32, trace: i8) -> i32;
    fn plot_redraw_marker(image: &mut Image, marker: i8);
    fn plot_stored_traces() -> u8;
    fn plot_toggle_stored_trace(index: u8);
    fn plot_update_grid(start: u32, stop: u32);
    fn plot_request_to_draw_marker(traces: &[Trace; 4], index: u16);
    fn plot_trace_defaults(kind: u8, pair: &mut [f32; 2]);
    fn measure_set_mode(image: &mut Image, mode: u8);
    fn measure_cable_length() -> f32;
    fn measure_set_cable_length(metres: f32);
    fn store_cal_done(image: &mut Image);
    fn store_cal_eterm_defaults(image: &mut Image);
    fn store_load_properties(image: &mut Image, slot: u8);
    fn store_save_slot(image: &mut Image, slot: u8) -> bool;
    fn store_save_config(image: &mut Image) -> bool;
    fn store_clear_config_and_slots();
    fn store_slot_range(slot: u8, range: &mut [u32; 2]) -> bool;
    fn store_last_save_slot() -> u16;
    fn store_detach_save_slot();
    fn synth_power(drive: u8);
    fn synth_set_frequency_offset(image: &mut Image, offset: i32);
    fn synth_set_band_mode(mode: u8);
    fn synth_set_tcxo(image: &mut Image, frequency: u32);
    fn sys_update_serial_speed(image: &mut Image, baud: u32);
    fn sys_reset_console();
    fn sys_reset();
    fn sys_enter_dfu();
    fn sys_info_line(index: u8, len: &mut usize) -> *const u8;
    fn sys_battery_millivolts() -> i16;
    fn rtc_binary(pair: &mut [u32; 2]);
    fn rtc_on_crystal() -> bool;
    fn rtc_output() -> bool;
    fn rtc_toggle_output();
    fn rtc_bcd(pair: &mut [u32; 2]);
    fn rtc_set_bcd(date: u32, time: u32);
    fn rtc_trim() -> f32;
    fn rtc_set_trim(ppm: f32);
    fn port_ui_release_sd(image: &mut Image);
    fn plot_draw_all(image: &mut Image);
    fn files_browser_page(
        image: &mut Image,
        kind: u8,
        first: u16,
        count_known: bool,
        file: fn(&mut Image, u16, &[u8]),
    ) -> i32;
    fn files_browser_file(
        image: &mut Image,
        kind: u8,
        index: u16,
        delete: bool,
        name: &mut [u8; vna_core::ui::ENTRY_NAME_BYTES],
        loaded: &mut FileLoaded,
    ) -> u8;
    fn files_save(
        image: &mut Image,
        kind: u8,
        named: bool,
        name: &mut [u8; FILE_NAME_BYTES],
    ) -> i32;
}

impl PlotHooks for Plot {
    fn update_grid(&mut self, start: u32, stop: u32) {
        unsafe { plot_update_grid(start, stop) }
    }
    fn request_to_draw_marker(&mut self, traces: &[Trace; 4], index: u16) {
        unsafe { plot_request_to_draw_marker(traces, index) }
    }
    fn trace_defaults(&self, kind: u8) -> (f32, f32) {
        let mut pair = [0.0; 2];
        unsafe { plot_trace_defaults(kind, &mut pair) };
        (pair[0], pair[1])
    }
}

/// A text that another module owns.
fn text(pointer: *const u8, len: usize) -> &'static [u8] {
    unsafe { core::slice::from_raw_parts(pointer, len) }
}

impl Host<POINTS> for Image {
    const BOARD: Board = BOARD;
    type Plot = Plot;

    fn app(&mut self) -> &mut AppState<POINTS> {
        &mut self.app
    }
    fn app_plot(&mut self) -> (&mut AppState<POINTS>, &mut Plot) {
        (&mut self.app, &mut self.plot)
    }
    fn ui(&mut self) -> &mut Ui {
        &mut self.ui
    }
    fn now(&self) -> u32 {
        unsafe { port_now() }
    }
    fn wait(&mut self, ticks: u32) {
        unsafe { port_wait(self, ticks) }
    }
    fn requests(&self) -> u8 {
        unsafe { port_requests() }
    }
    fn clear_requests(&mut self) {
        unsafe { port_clear_requests() }
    }
    fn ui_claim(&mut self, flag: u8) {
        unsafe { port_ui_claim(self, flag) }
    }
    fn cal_collect(&mut self, standard: u8) {
        unsafe { port_cal_collect(self, standard) }
    }
    fn buttons(&mut self) -> u8 {
        unsafe { port_buttons() }
    }
    fn touch_mode(&mut self, line: TouchLine, mode: PinMode) {
        unsafe { port_touch_mode(line as u8, mode as u8) }
    }
    fn touch_drive(&mut self, line: TouchLine, high: bool) {
        unsafe { port_touch_drive(line as u8, high) }
    }
    fn touch_sample(&mut self, axis: TouchAxis) -> u16 {
        unsafe { port_touch_sample(axis as u8) }
    }
    fn touch_watchdog(&mut self, enabled: bool) {
        unsafe { port_touch_watchdog(enabled) }
    }
    fn lcd_colors(&mut self, foreground: u8, background: u8) {
        unsafe { lcd_colors(foreground, background) }
    }
    fn lcd_background(&mut self, background: u8) {
        unsafe { lcd_background(background) }
    }
    fn lcd_fill(&mut self, x: i16, y: i16, width: i16, height: i16) {
        unsafe { lcd_fill(x, y, width, height) }
    }
    fn lcd_text(&mut self, x: i16, y: i16, text: &[u8]) {
        unsafe { lcd_text(x, y, text.as_ptr(), text.len()) }
    }
    fn lcd_font(&mut self, small: bool) {
        unsafe { lcd_font(small) }
    }
    fn lcd_bitmap(&mut self, x: i16, y: i16, width: u8, height: u8, bitmap: &[u8]) {
        unsafe { lcd_bitmap(x, y, width, height, bitmap.as_ptr(), bitmap.len()) }
    }
    fn lcd_digit(&mut self, glyph: u8, x: i16, y: i16) {
        unsafe { lcd_digit(glyph, x, y) }
    }
    fn lcd_char_size(&mut self, character: u8, x: i16, y: i16, size: u8) {
        unsafe { lcd_char_size(character, x, y, size) }
    }
    fn lcd_text_size(&mut self, text: &[u8], x: i16, y: i16, size: u8) {
        unsafe { lcd_text_size(text.as_ptr(), text.len(), x, y, size) }
    }
    fn lcd_set_flip(&mut self, flip: bool) {
        unsafe { lcd_set_flip(flip) }
    }
    fn lcd_print(&mut self, x: i16, y: i16, pattern: &[u8], args: &[Arg<'_>]) {
        unsafe {
            lcd_print(
                x,
                y,
                pattern.as_ptr(),
                pattern.len(),
                args.as_ptr(),
                args.len(),
            )
        }
    }
    fn lcd_clear(&mut self) {
        unsafe { lcd_clear() }
    }
    fn lcd_line(&mut self, x0: i16, y0: i16, x1: i16, y1: i16) {
        unsafe { lcd_line(x0, y0, x1, y1) }
    }
    fn backlight(&mut self, code: u16) {
        unsafe { lcd_backlight(code) }
    }
    fn format(&mut self, out: &mut [u8], pattern: &[u8], args: &[Arg<'_>]) -> usize {
        unsafe {
            fmt_format(
                out.as_mut_ptr(),
                out.len(),
                pattern.as_ptr(),
                pattern.len(),
                args.as_ptr(),
                args.len(),
            )
        }
    }
    fn parse_float(&mut self, text: &[u8]) -> f32 {
        unsafe { fmt_parse_float(text.as_ptr(), text.len()) }
    }
    fn parse_uint(&mut self, text: &[u8]) -> u32 {
        unsafe { fmt_parse_uint(text.as_ptr(), text.len()) }
    }
    fn set_area_size(&mut self, width: u16, height: u16) {
        unsafe { plot_set_area_size(width, height) }
    }
    fn request_to_draw_cells_behind_menu(&mut self) {
        unsafe { plot_request_to_draw_cells_behind_menu() }
    }
    fn redraw_after_flip(&mut self) {
        unsafe { plot_redraw_after_flip(self) }
    }
    fn trace_type_name(&mut self, kind: u8, smith: i8) -> &'static [u8] {
        let mut len = 0;
        text(unsafe { plot_trace_type_name(kind, smith, &mut len) }, len)
    }
    fn smith_format_name(&mut self, format: u8) -> &'static [u8] {
        let mut len = 0;
        text(unsafe { plot_smith_format_name(format, &mut len) }, len)
    }
    fn trace_symbol(&mut self, kind: u8) -> &'static [u8] {
        let mut len = 0;
        text(unsafe { plot_trace_symbol(kind, &mut len) }, len)
    }
    fn trace_value(&mut self, kind: u8, channel: u8, index: u16) -> Option<f32> {
        let mut value = 0.0;
        unsafe { plot_trace_value(self, kind, channel, index, &mut value) }.then_some(value)
    }
    fn group_delay(&mut self, channel: u8, index: u16) -> f32 {
        unsafe { plot_group_delay(self, channel, index) }
    }
    fn marker_search(&mut self) {
        unsafe { plot_marker_search(self) }
    }
    fn marker_search_dir(&mut self, from: u16, direction: i8) {
        unsafe { plot_marker_search_dir(self, from, direction) }
    }
    fn distance_to_index(&mut self, trace: u8, index: u16, x: i16, y: i16) -> i32 {
        unsafe { plot_distance_to_index(self, trace, index, x, y) }
    }
    fn search_nearest_index(&mut self, x: i32, y: i32, trace: i8) -> i32 {
        unsafe { plot_search_nearest_index(self, x, y, trace) }
    }
    fn redraw_marker(&mut self, marker: i8) {
        unsafe { plot_redraw_marker(self, marker) }
    }
    fn stored_traces(&mut self) -> u8 {
        unsafe { plot_stored_traces() }
    }
    fn toggle_stored_trace(&mut self, index: u8) {
        unsafe { plot_toggle_stored_trace(index) }
    }
    fn set_measure_mode(&mut self, mode: u8) {
        unsafe { measure_set_mode(self, mode) }
    }
    fn cable_length(&mut self) -> f32 {
        unsafe { measure_cable_length() }
    }
    fn set_cable_length(&mut self, metres: f32) {
        unsafe { measure_set_cable_length(metres) }
    }
    fn cal_done(&mut self) {
        unsafe { store_cal_done(self) }
    }
    fn cal_eterm_defaults(&mut self) {
        unsafe { store_cal_eterm_defaults(self) }
    }
    fn load_properties(&mut self, slot: u8) {
        unsafe { store_load_properties(self, slot) }
    }
    fn save_slot(&mut self, slot: u8) -> bool {
        unsafe { store_save_slot(self, slot) }
    }
    fn save_config(&mut self) -> bool {
        unsafe { store_save_config(self) }
    }
    fn clear_config_and_slots(&mut self) {
        unsafe { store_clear_config_and_slots() }
    }
    fn slot_range(&mut self, slot: u8) -> Option<(u32, u32)> {
        let mut range = [0; 2];
        unsafe { store_slot_range(slot, &mut range) }.then_some((range[0], range[1]))
    }
    fn last_save_slot(&mut self) -> u16 {
        unsafe { store_last_save_slot() }
    }
    fn detach_save_slot(&mut self) {
        unsafe { store_detach_save_slot() }
    }
    fn synth_power(&mut self, drive: u8) {
        unsafe { synth_power(drive) }
    }
    fn set_frequency_offset(&mut self, offset: i32) {
        unsafe { synth_set_frequency_offset(self, offset) }
    }
    fn set_band_mode(&mut self, mode: u8) {
        unsafe { synth_set_band_mode(mode) }
    }
    fn set_tcxo(&mut self, frequency: u32) {
        unsafe { synth_set_tcxo(self, frequency) }
    }
    fn update_serial_speed(&mut self, baud: u32) {
        unsafe { sys_update_serial_speed(self, baud) }
    }
    fn reset_console(&mut self) {
        unsafe { sys_reset_console() }
    }
    fn system_reset(&mut self) {
        unsafe { sys_reset() }
    }
    fn enter_dfu(&mut self) {
        unsafe { sys_enter_dfu() }
    }
    fn info_line(&mut self, index: u8) -> Option<&'static [u8]> {
        let mut len = 0;
        let pointer = unsafe { sys_info_line(index, &mut len) };
        (!pointer.is_null()).then(|| text(pointer, len))
    }
    fn battery_millivolts(&mut self) -> i16 {
        unsafe { sys_battery_millivolts() }
    }
    fn rtc_binary(&mut self) -> (u32, u32) {
        let mut pair = [0; 2];
        unsafe { rtc_binary(&mut pair) };
        (pair[0], pair[1])
    }
    fn rtc_on_crystal(&mut self) -> bool {
        unsafe { rtc_on_crystal() }
    }
    fn rtc_output(&mut self) -> bool {
        unsafe { rtc_output() }
    }
    fn toggle_rtc_output(&mut self) {
        unsafe { rtc_toggle_output() }
    }
    fn rtc_bcd(&mut self) -> (u32, u32) {
        let mut pair = [0; 2];
        unsafe { rtc_bcd(&mut pair) };
        (pair[0], pair[1])
    }
    fn set_rtc_bcd(&mut self, date: u32, time: u32) {
        unsafe { rtc_set_bcd(date, time) }
    }
    fn rtc_trim(&mut self) -> f32 {
        unsafe { rtc_trim() }
    }
    fn set_rtc_trim(&mut self, ppm: f32) {
        unsafe { rtc_set_trim(ppm) }
    }
    fn ui_release_sd(&mut self) {
        unsafe { port_ui_release_sd(self) }
    }
    fn draw_all(&mut self) {
        unsafe { plot_draw_all(self) }
    }
    fn browser_page(
        &mut self,
        kind: u8,
        first: u16,
        count_known: bool,
        file: fn(&mut Self, u16, &[u8]),
    ) -> Option<u16> {
        let count = unsafe { files_browser_page(self, kind, first, count_known, file) };
        (count >= 0).then_some(count as u16)
    }
    fn browser_file(
        &mut self,
        kind: u8,
        index: u16,
        delete: bool,
        name: &mut [u8; vna_core::ui::ENTRY_NAME_BYTES],
    ) -> BrowserFile {
        let mut loaded = FileLoaded {
            error: None,
            close_failed: false,
            trace_unavailable: false,
            name: 0,
        };
        match unsafe { files_browser_file(self, kind, index, delete, name, &mut loaded) } {
            0 => BrowserFile::MountFailed,
            2 => BrowserFile::Loaded(loaded),
            _ => BrowserFile::None,
        }
    }
    fn save_file(&mut self, kind: u8, named: bool, name: &mut [u8; FILE_NAME_BYTES]) -> FileSaved {
        match unsafe { files_save(self, kind, named, name) } {
            -2 => FileSaved::MissingChannel,
            -1 => FileSaved::WriteFailed,
            length => FileSaved::Name(length as u8),
        }
    }
}

macro_rules! export {
    ($($name:ident($image:ident $(, $arg:ident: $ty:ty)*) $(-> $ret:ty)? $body:block)+) => {
        $(#[unsafe(no_mangle)]
        pub extern "C" fn $name($image: &mut Image $(, $arg: $ty)*) $(-> $ret)? $body)+
    };
}

export! {
    // What other modules call in ui.o, of the part that is ported: main.c
    // calls `ui_process` (:308), `ui_enter_dfu` (:645), `apply_VNA_mode`
    // (:699), `ui_touch_cal_exec` (:2588), `ui_touch_draw_test` (:2599),
    // `touch_position` (:2717), `remote_touch_set` (:3039, :3049),
    // `ui_message_box` (:3139) and, on the H4, `lcd_setBrightness` (:3640).
    // Every other ported function is called inside ui.o only, and is reached
    // here through `ui::process` as it is in the image.
    t08c_ui_process(image) { ui::process(image); }
    t08c_remote_touch(image, pressed: bool, x: i16, y: i16) -> u8 { ui::remote_touch(image, pressed, x, y) }
    t08c_apply_vna_mode(image, index: u16, operation: u8) { ui::callbacks::apply_vna_mode(image, index, operation) }
    t08c_touch_position(image, out: &mut [i16; 2]) { let (x, y) = ui::input::touch_position(image); *out = [x, y]; }
    // `ui_touch_cal_exec`. The four words that `ui::touch_calibration` gives
    // the console are read in main.o in C (main.c:2590), so the probe does
    // not store them.
    t08c_touch_calibration(image) { let _ = ui::touch_calibration(image); }
    t08c_touch_test(image) { ui::touch_test(image) }
    t08c_enter_dfu(image) { ui::screens::enter_dfu(image) }
}

/// `lcd_setBrightness`, ui.c:1426, as the start-up of the H4 image calls it.
#[cfg(feature = "h4")]
#[unsafe(no_mangle)]
pub extern "C" fn t08c_set_brightness(image: &mut Image, percent: u8) {
    ui::screens::set_brightness(image, percent);
}

/// `ui_message_box`, ui.c:542, with both texts.
#[unsafe(no_mangle)]
pub extern "C" fn t08c_message_box(
    image: &mut Image,
    header: *const u8,
    header_len: usize,
    body: *const u8,
    body_len: usize,
    delay_ms: u32,
) {
    ui::message(
        image,
        delay_ms,
        Some(text(body, body_len)),
        Some(text(header, header_len)),
    );
}

#[panic_handler]
fn panic(_: &core::panic::PanicInfo<'_>) -> ! {
    loop {}
}
