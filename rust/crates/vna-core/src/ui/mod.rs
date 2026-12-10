//! The front panel: lever, touch panel, menus, keypad and file browser of ui.c
//! and vna_modules/vna_browser.c. Locators name the C baseline (`cb6427c`).
//!
//! The UI runs on the one instrument thread. Every loop that waits for the
//! lever, the touch panel or a time-out calls [`Host::wait`] on each pass, so
//! the console, a remote touch and the sweep requests are served while the UI
//! waits (DECISION.md section 1, "Which waits are service points"). README.md
//! in this directory lists each C loop and the wait that replaces it.
//!
//! All state is in [`Ui`]. The image owns one `Ui` beside its application state
//! and lends both through [`Host`], so a UI function takes one pointer.

pub mod browser;
pub mod callbacks;
pub mod draw;
pub mod input;
pub mod keypad;
pub mod menu;
pub mod menu_data;
pub mod normal;
pub mod screens;

use crate::app::{AppState, PlotHooks, op, redraw, sweep_mode};

/// The pin modes of `vna-hal`, which the touch sampling gives to its lines.
pub use vna_hal::PinMode;

/// `systime_t` ticks in a millisecond (`CH_CFG_ST_FREQUENCY` is 100 kHz, chconf.h:51).
pub const TICKS_PER_MS: u32 = 100;

/// `IDLE_WAIT` of DECISION.md section 1: the wait of a pass in which C spins.
pub const IDLE_WAIT: u32 = TICKS_PER_MS;

/// `ui_mode`, ui.c:71-76.
pub mod mode {
    pub const NORMAL: u8 = 0;
    pub const MENU: u8 = 1;
    pub const KEYPAD: u8 = 2;
    pub const BROWSER: u8 = 3;
}

/// The screen layout that the UI takes from nanovna.h, per board.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Board {
    /// The H4 image: seven save slots, 401 points and the brightness item.
    pub h4: bool,
    /// `LCD_WIDTH` and `LCD_HEIGHT`, nanovna.h:537-538 and 592-593.
    pub lcd_width: u16,
    pub lcd_height: u16,
    /// `AREA_WIDTH_NORMAL` and `AREA_HEIGHT_NORMAL`, nanovna.h:568-569 and 623-624.
    pub area_width: u16,
    pub area_height: u16,
    /// `MENU_BUTTON_WIDTH`, nanovna.h:661: 7 pixels and twelve characters.
    pub menu_button_width: u16,
    /// `FONT_WIDTH` and `FONT_GET_HEIGHT` of the normal font, nanovna.h:700-735.
    pub font_width: u8,
    pub font_height: u8,
    /// The image has a second, smaller font for crowded menu buttons
    /// (`_USE_FONT_ != _USE_SMALL_FONT_`, ui.c:3040).
    pub small_font: bool,
    /// `OFFSETX` and `HEIGHT`, nanovna.h:550-560 and 605-615: the left edge
    /// and the height of the plot grid.
    pub offset_x: u8,
    pub grid_height: u16,
    /// `FREQUENCIES_XPOS2` and `FREQUENCIES_XPOS3`, nanovna.h:586-587 and
    /// 641-642: where the second frequency and the centre text begin.
    pub frequencies_x2: u16,
    pub frequencies_x3: u16,
    /// `MARKER_PICKUP_DISTANCE`, nanovna.h:541 and 596.
    pub marker_pickup: u8,
    /// `BOARD_NAME`, board.h.
    pub name: &'static [u8],
}

/// NanoVNA-H: 320x240, font 6x10.
pub const H: Board = Board {
    h4: false,
    lcd_width: 320,
    lcd_height: 240,
    area_width: 310,
    area_height: 233,
    menu_button_width: 79,
    font_width: 6,
    font_height: 10,
    small_font: true,
    offset_x: 10,
    grid_height: 232,
    frequencies_x2: 205,
    frequencies_x3: 130,
    marker_pickup: 20,
    name: b"NanoVNA-H",
};

/// NanoVNA-H4: 480x320, font 7x11.
pub const H4: Board = Board {
    h4: true,
    lcd_width: 480,
    lcd_height: 320,
    area_width: 465,
    area_height: 305,
    menu_button_width: 91,
    font_width: 7,
    font_height: 11,
    small_font: false,
    offset_x: 15,
    grid_height: 304,
    frequencies_x2: 326,
    frequencies_x3: 206,
    marker_pickup: 30,
    name: b"NanoVNA-H 4",
};

/// The four lines of the resistive panel (board.h: `GPIOA_XP` 6, `GPIOA_YP` 7,
/// `GPIOB_XN` 0, `GPIOB_YN` 1).
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum TouchLine {
    XP,
    XN,
    YP,
    YN,
}

/// The two ADC inputs of the panel (`ADC_TOUCH_X`, `ADC_TOUCH_Y`, hardware.h:31-35).
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum TouchAxis {
    X,
    Y,
}

/// One argument of a text pattern: the argument type of `vna_core::fmt` (T07).
pub use crate::fmt::Arg;

/// Buffer for a generated save name, including its final zero byte.
pub const FILE_NAME_BYTES: usize = crate::files::SAVE_NAME_BYTES + 1;

/// Buffer for an existing 8.3 name on H or long name on H4.
pub use crate::files::ENTRY_NAME_BYTES;

/// What [`Host::save_file`] reports, for the message of ui.c:2208-2216.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum FileSaved {
    /// The file is written and closed. Its name has this many bytes.
    Name(u8),
    /// The file was not created, not written in full or not closed.
    WriteFailed,
    /// The scan in memory lacks a channel of the format
    /// (`TOUCHSTONE_MISSING_CHANNEL`); no file was created.
    MissingChannel,
    /// The active grid is incomplete or needs audio before it can be exported.
    TraceUnavailable,
}

/// What [`Host::browser_file`] reports of a file that a loader has read.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct FileLoaded {
    /// The text of vna_browser.c:122-134 for a load that is not clean
    /// (`files::browser::LoadReport::message` of T09b).
    pub error: Option<&'static [u8]>,
    /// The file did not close (`sd_close_file`, vna_browser.c:126).
    pub close_failed: bool,
    /// Remeasurement did not complete after the load.
    pub trace_unavailable: bool,
    /// The bytes of the file name.
    pub name: u8,
}

/// What [`Host::browser_file`] reports of a browser file action
/// (vna_browser.c:103-161).
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum BrowserFile {
    /// Mounting the card failed (`f_mount != FR_OK`, vna_browser.c:151). C
    /// releases the SD claim before ending measurement I/O on this path.
    MountFailed,
    /// The card mounted, and no file was loaded (no directory, no such file,
    /// deleted, format without a loader, or `f_open` failed). C ends
    /// measurement I/O before releasing the SD claim on this path.
    None,
    /// A loader ran on the file; `name` holds the file name.
    Loaded(FileLoaded),
}

/// What the UI needs outside its own state. One implementation per image.
///
/// Each group names the module that owns the real interface. Where that module
/// had not landed when this was written, the methods are the narrowest ones
/// the UI needs, and the image adapts them.
pub trait Host<const POINTS: usize> {
    /// The board constants of this image.
    const BOARD: Board;
    /// The plot hooks that the setters of [`AppState`] take.
    type Plot: PlotHooks;

    fn app(&mut self) -> &mut AppState<POINTS>;
    /// The application state and the plot hooks, for a setter that takes both.
    fn app_plot(&mut self) -> (&mut AppState<POINTS>, &mut Self::Plot);
    fn ui(&mut self) -> &mut Ui;

    // ---- Service point and time: `vna_core::sweep` (T06) ----

    /// `chVTGetSystemTimeX`: system ticks, 10 us each.
    fn now(&self) -> u32;
    /// The one wait function. It serves the console and a remote touch, then
    /// sleeps `ticks` (above zero). The application and UI state may have
    /// changed when it returns.
    fn wait(&mut self, ticks: u32);
    /// `operation_requested`, ui.c:66: the pending bits of [`op`].
    fn requests(&self) -> u8;
    /// `operation_requested = OP_NONE`, ui.c:4076.
    fn clear_requests(&mut self);
    /// A recognized lever event or pressed touch can hold the panel until release.
    fn begin_input(&mut self) {}
    /// `shell_ui_claim`, main.c:257: set `flag` in `sweep_mode` and cancel a
    /// stored console command, which then answers `err: busy`.
    fn ui_claim(&mut self, flag: u8);
    /// `cal_collect`, main.c: measure one calibration standard (0 load, 1 open,
    /// 2 short, 3 through, 4 isolation). It sweeps and returns when done.
    fn cal_collect(&mut self, standard: u8);

    // ---- Lever and touch panel: `vna-hal` A10 (T01) ----

    /// `READ_BUTTONS`, ui.c:49, as bits of [`input::button`].
    fn buttons(&mut self) -> u8;
    /// `palSetPadMode` of one panel line: `GpioPin::configure`. C sets the
    /// level of a line before it makes the line an output, so an output mode
    /// names the level that the line already has.
    fn touch_mode(&mut self, line: TouchLine, mode: PinMode);
    /// `palSetPad` or `palClearPad` of one panel line: `GpioPin::set_high`.
    fn touch_drive(&mut self, line: TouchLine, high: bool);
    /// `adc_single_read`, hardware.h:42.
    fn touch_sample(&mut self, axis: TouchAxis) -> u16;
    /// `adc_start_analog_watchdog` and `adc_stop_analog_watchdog`.
    fn touch_watchdog(&mut self, enabled: bool);

    // ---- Display: `vna_core::gfx` and the LCD driver (E7) ----

    /// `lcd_set_colors`: palette indices of the text and the background.
    fn lcd_colors(&mut self, foreground: u8, background: u8);
    /// `lcd_set_background`.
    fn lcd_background(&mut self, background: u8);
    /// `lcd_fill` with the background colour.
    fn lcd_fill(&mut self, x: i16, y: i16, width: i16, height: i16);
    /// `lcd_printf(x, y, "%s", text)`: text with its colour and line codes.
    fn lcd_text(&mut self, x: i16, y: i16, text: &[u8]);
    /// `lcd_printf`: format `pattern` with `args` as `vna_core::fmt` does and
    /// draw the text.
    fn lcd_print(&mut self, x: i16, y: i16, pattern: &[u8], args: &[Arg<'_>]);
    /// `lcd_set_font`: the small font or the normal one. Called only where
    /// [`Board::small_font`] is set.
    fn lcd_font(&mut self, small: bool);
    /// `lcd_blitBitmap`: a bitmap of `width` by `height` pixels. A row is
    /// whole bytes, the left pixel in the high bit of the first byte.
    fn lcd_bitmap(&mut self, x: i16, y: i16, width: u8, height: u8, bitmap: &[u8]);
    /// `lcd_drawfont`: one 16x22 glyph of the numeric font (`KP_*`, nanovna.h:795).
    fn lcd_digit(&mut self, glyph: u8, x: i16, y: i16);
    /// `lcd_drawchar_size`: one character of the normal font, enlarged.
    fn lcd_char_size(&mut self, character: u8, x: i16, y: i16, size: u8);
    /// `lcd_drawstring_size`.
    fn lcd_text_size(&mut self, text: &[u8], x: i16, y: i16, size: u8);
    /// `lcd_set_flip`.
    fn lcd_set_flip(&mut self, flip: bool);
    /// `lcd_clear_screen`: fill the screen with the background colour.
    fn lcd_clear(&mut self);
    /// `lcd_line` in the foreground colour.
    fn lcd_line(&mut self, x0: i16, y0: i16, x1: i16, y1: i16);
    /// `dac_setvalue_ch2`: the DAC code of the backlight, `Dac::write`. Called
    /// only where [`Board::h4`] is set.
    fn backlight(&mut self, code: u16);

    // ---- Text: `vna_core::fmt` (T07) and the console number parser (T03) ----

    /// `plot_printf`: `fmt::format_buf` with the decimal sign of
    /// `VNA_MODE_SEPARATOR` (`DIGIT_SEPARATOR`, nanovna.h:1425). Format into
    /// `out`, keep room for the final zero byte as C does, and return the
    /// number of bytes written.
    fn format(&mut self, out: &mut [u8], pattern: &[u8], args: &[Arg<'_>]) -> usize;
    /// `my_atof`, common.c:72.
    fn parse_float(&mut self, text: &[u8]) -> f32;
    /// `my_atoui`, common.c:50.
    fn parse_uint(&mut self, text: &[u8]) -> u32;

    // ---- Plot: `vna_core::plot` (T08b) ----

    /// `set_area_size`, plot.c.
    fn set_area_size(&mut self, width: u16, height: u16);
    /// `request_to_draw_cells_behind_menu`, plot.c.
    fn request_to_draw_cells_behind_menu(&mut self);
    /// `ui_redraw_after_flip`, main.c:269: redraw all, or after the SD work.
    fn redraw_after_flip(&mut self);
    /// `get_trace_typename`, plot.c. `smith` is a Smith format, or -1.
    fn trace_type_name(&mut self, kind: u8, smith: i8) -> &'static [u8];
    /// `get_smith_format_names`, plot.c.
    fn smith_format_name(&mut self, format: u8) -> &'static [u8];
    /// `trace_info_list[kind].symbol`, plot.c: the unit of a trace type.
    fn trace_symbol(&mut self, kind: u8) -> &'static [u8];
    /// `trace_info_list[kind].get_value_cb` applied to one measured point.
    /// `None` where the type has no scalar value (the polar and Smith charts).
    fn trace_value(&mut self, kind: u8, channel: u8, index: u16) -> Option<f32>;
    /// `groupdelay_from_array`, plot.c, at one measured point.
    fn group_delay(&mut self, channel: u8, index: u16) -> f32;
    /// `marker_search`, plot.c.
    fn marker_search(&mut self);
    /// `marker_search_dir`, plot.c: -1 searches left and 1 right.
    fn marker_search_dir(&mut self, from: u16, direction: i8);
    /// `getStoredTraces` and `toogleStoredTrace`, plot.c.
    fn stored_traces(&mut self) -> u8;
    fn toggle_stored_trace(&mut self, index: u8);
    /// `distance_to_index`, plot.c:1051: the squared distance in pixels from
    /// a point of the plot area to a measured point of a trace.
    fn distance_to_index(&mut self, trace: u8, index: u16, x: i16, y: i16) -> i32;
    /// `search_nearest_index`, plot.c:1058: the measured point of a trace
    /// nearest to a point of the plot area, or -1 when none is near. The
    /// point is an `int` pair in C, which plot.c:1063 narrows to `int16_t`.
    fn search_nearest_index(&mut self, x: i32, y: i32, trace: i8) -> i32;
    /// `redraw_marker`, plot.c:1641: invalidate a marker and its text.
    fn redraw_marker(&mut self, marker: i8);

    // ---- Measure modules: `vna_core::measure` (T08d) ----

    /// `plot_set_measure_mode`, plot.c. It sets `props.measurement`.
    fn set_measure_mode(&mut self, mode: u8);
    /// `real_cable_len`, vna_measure.c.
    fn cable_length(&mut self) -> f32;
    fn set_cable_length(&mut self, metres: f32);

    // ---- Stored settings: `vna_core::storage` (T05) ----

    /// `cal_done`, main.c.
    fn cal_done(&mut self);
    /// `cal_eterm_defaults`, main.c.
    fn cal_eterm_defaults(&mut self);
    /// `load_properties`, data_storage.c.
    fn load_properties(&mut self, slot: u8);
    /// `caldata_save`, data_storage.c: true when the slot was written.
    fn save_slot(&mut self, slot: u8) -> bool;
    /// `config_save`, data_storage.c: true when the page was written.
    fn save_config(&mut self) -> bool;
    /// `clear_all_config_prop_data`, data_storage.c.
    fn clear_config_and_slots(&mut self);
    /// `get_properties`, data_storage.c: the start and stop frequency of a
    /// valid slot.
    fn slot_range(&mut self, slot: u8) -> Option<(u32, u32)>;
    /// `lastsaveid`, data_storage.c: the slot in use, or `NO_SAVE_SLOT`.
    fn last_save_slot(&mut self) -> u16;
    /// `lastsaveid = NO_SAVE_SLOT`, ui.c:792.
    fn detach_save_slot(&mut self);

    // ---- Synthesizer: the si5351 driver (T02) ----

    /// `si5351_set_power`, for the value that [`AppState::set_power`] returns.
    fn synth_power(&mut self, drive: u8);
    /// Apply a drive requested by the power menu or the calibration range.
    fn request_power(&mut self, value: u8) {
        if let Some(drive) = self.app().set_power(value) {
            self.synth_power(drive);
        }
    }
    /// `si5351_set_frequency_offset`. It sets `config.if_frequency`.
    fn set_frequency_offset(&mut self, offset: i32);
    /// `si5351_set_band_mode`.
    fn set_band_mode(&mut self, mode: u8);
    /// `si5351_set_tcxo`. It sets `config.crystal_frequency`.
    fn set_tcxo(&mut self, frequency: u32);

    // ---- System: console transport (T03), RTC and reset (T01) ----

    /// `shell_update_speed`, main.c. It sets `config.serial_speed`.
    fn update_serial_speed(&mut self, baud: u32);
    /// `shell_reset_console`, main.c.
    fn reset_console(&mut self);
    /// `NVIC_SystemReset`. It does not return on the target.
    fn system_reset(&mut self);
    /// `boardDFUEnter`: `SystemControl::enter_dfu`. It does not return on the
    /// target.
    fn enter_dfu(&mut self);
    /// `info_about[index]`, main.c:160: a line of the version screen, `None`
    /// at the end of the list.
    fn info_line(&mut self, index: u8) -> Option<&'static [u8]>;
    /// `adc_vbat_read`: the battery voltage in millivolts.
    fn battery_millivolts(&mut self) -> i16;
    /// `rtc_clock_output_enabled` and `rtc_clock_output_toggle`, ui.c:2800.
    fn rtc_output(&mut self) -> bool;
    fn toggle_rtc_output(&mut self);
    /// `rtc_get_dr_bcd` and `rtc_get_tr_bcd`, hardware.h:107: date and time
    /// in BCD without the weekday and the reserved bits (masks 0x00ff1f3f
    /// and 0x007f7f7f). The time register is read first.
    fn rtc_bcd(&mut self) -> (u32, u32);
    /// `rtc_set_time(dr, tr)`.
    fn set_rtc_bcd(&mut self, date: u32, time: u32);
    /// `rtc_get_cal` and `rtc_set_cal`, in ppm.
    fn rtc_trim(&mut self) -> f32;
    fn set_rtc_trim(&mut self, ppm: f32);
    /// `rtc_get_dr_bin` and `rtc_get_tr_bin`, rtc_v2.c:22: date 0x00YYMMDD
    /// and time 0x00HHMMSS with binary fields. The time register is read
    /// first.
    fn rtc_binary(&mut self) -> (u32, u32);
    /// The RTC runs from the 32.768 kHz crystal (`STM32_RTCSEL_LSE` in
    /// `RCC->BDCR`, ui.c:722), not from the internal oscillator.
    fn rtc_on_crystal(&mut self) -> bool;

    // ---- SD card: `vna_core::files` (T09b), the claim and the plot ----

    /// `shell_ui_release_sd`, main.c:276: the end of the claim `UI_BUSY`,
    /// then the redraw that a display flip asked for during the claim.
    fn ui_release_sd(&mut self);
    /// `draw_all`, plot.c:1779: draw now what is requested.
    fn draw_all(&mut self);
    /// The directory walk of `browser_draw_page`, vna_browser.c:219-244
    /// (`files::browser::page`): mount the card and count the files of the
    /// format `kind` ([`browser::format`]) in the order of the directory,
    /// capped at `u16::MAX` (65,535; COMPAT `compat-browser-count-cap`).
    /// `file` gets each file from number `first` on, up to the files of one
    /// page ([`browser::files_per_page`]) and strictly below ordinal 65,535:
    /// its place on the page from zero and its name. The calls come in the
    /// order of the directory; they may come after the walk. With
    /// `count_known` the walk may end with the page. Return
    /// `Some(count.min(u16::MAX))`, or `None` when there is no card or no
    /// directory (C: "NO CARD").
    ///
    /// Adapter notes:
    /// - `files::browser::page` returns `usize` whereas C stores `uint16_t`
    ///   (`vna_browser.c:20`, which wraps as `u16`). Under
    ///   `compat-browser-count-cap`, cap `usize` with
    ///   `count.min(u16::MAX as usize) as u16` (not a wrapping `as u16`) and
    ///   stop delivering files at ordinal 65,535; `draw_page` still preserves
    ///   `Ui::page_drawn` through the erase loop if a count ever wraps.
    /// - `files::browser::page` returns `Err` on a directory read error in the
    ///   middle of the walk, whereas C ends the loop quietly
    ///   (`vna_browser.c:232`); mapping every `Err` to `None` displays
    ///   `"NO CARD"`.
    /// - `draw_file` sets the menu background only when `place == 0` and has
    ///   no guard for `place >= files_per_page`, so calling `file` out of
    ///   order or with `place >= files_per_page` draws off the grid (no panic,
    ///   wrong layout).
    fn browser_page(
        &mut self,
        kind: u8,
        first: u16,
        count_known: bool,
        file: fn(&mut Self, u16, &[u8]),
    ) -> Option<u16>;
    /// `browser_run_file_io` with its mount, vna_browser.c:105-138 and 151
    /// (`files::browser::delete` and `load`): mount the card, find file number
    /// `index` of the format `kind`, and either remove it (`delete`) or load
    /// it. Returns [`BrowserFile::MountFailed`] if `f_mount` fails (so the UI
    /// preserves C's release order: SD claim before measurement I/O),
    /// [`BrowserFile::None`] if the card mounted and no loader ran (no
    /// directory, no such file, removed file, format without a loader, or
    /// `f_open` failed), or [`BrowserFile::Loaded`] with `name` filled.
    ///
    /// Adapter notes:
    /// - After finding the file and before opening it, C sets display colours
    ///   to foreground on background (`lcd_set_colors(LCD_FG_COLOR,
    ///   LCD_BG_COLOR)`, 1 on 0, `vna_browser.c:117`) for loaders that draw
    ///   and for the subsequent `lcd_clear_screen()` on a loader error; this
    ///   method owns that call at the same point.
    /// - When the loader itself succeeds and only `sd_close_file` fails
    ///   (`vna_browser.c:125-128`), pass `FileLoaded { error: Some(b"File
    ///   loaded"), close_failed: true, .. }` (as `files::browser::LoadReport::
    ///   message` produces).
    fn browser_file(
        &mut self,
        kind: u8,
        index: u16,
        delete: bool,
        name: &mut [u8; ENTRY_NAME_BYTES],
    ) -> BrowserFile;
    /// The file part of `ui_save_file`, ui.c:2191-2222 (`files::create`):
    /// name the file from the keypad text ([`Ui::keypad_buffer`]) with
    /// `named` and from the clock without, prepare a Touchstone export,
    /// create, write and close the file, and restore the domain mode after
    /// an export in the time domain. `name` gets the name of a written file.
    fn save_file(&mut self, kind: u8, named: bool, name: &mut [u8; FILE_NAME_BYTES]) -> FileSaved;
}

/// The statics of ui.c:51-190, 2900 and vna_browser.c:20-23. 60 bytes; the
/// same C objects take 75 (the menu stack is five pointers there, the keypad
/// layout is a pointer, and `page_count` is stored beside `file_count`).
#[derive(Clone, Copy, Debug)]
pub struct Ui {
    /// `last_button_down_ticks` and `last_button_repeat_ticks`, ui.c:52-53.
    pub(crate) button_down_ticks: u32,
    pub(crate) button_repeat_ticks: u32,
    /// `menu_stack`, ui.c:2900: the first item of the menu at each level.
    pub(crate) menu_stack: [u16; menu::STACK_DEPTH],
    /// `last_touch_x` and `last_touch_y`, ui.c:64-65: raw ADC values, or LCD
    /// pixels while a remote touch is active.
    pub(crate) touch_x: i16,
    pub(crate) touch_y: i16,
    /// `menu_button_height`, ui.c:69.
    pub(crate) menu_button_height: u16,
    /// `last_button`, ui.c:51.
    pub(crate) buttons: u8,
    /// `touch_status_flag`, ui.c:62: the ADC watchdog is armed.
    pub(crate) touch_watchdog: bool,
    /// `last_touch_status`, ui.c:63.
    pub(crate) touch_down: bool,
    /// `touch_remote`, ui.c:400: one of [`input::remote`].
    pub(crate) touch_remote: u8,
    /// `ui_mode`, ui.c:185: one of [`mode`].
    pub(crate) mode: u8,
    /// `menu_current_level`, ui.c:189.
    pub(crate) menu_level: u8,
    /// `selection`, ui.c:190.
    pub(crate) selection: i8,
    /// `keypad_mode`, ui.c:187: a row of [`keypad::MODES`].
    pub(crate) keypad_mode: u8,
    /// `keyboard_temp`, ui.c:2167: the sweep ran when a save began.
    pub(crate) keyboard_temp: bool,
    /// `kp_buf`, ui.c:181: the keypad text and its final zero byte.
    pub(crate) kp_buf: [u8; keypad::BUFFER],
    /// `browser_mode`, vna_browser.c:23, and `save_retry_notice`, ui.c:2168:
    /// bits of `browser::flag`.
    pub(crate) file_flags: u8,
    /// Number of file buttons painted by `browser::draw_file` on the current
    /// `draw_page` pass; preserved through the erase loop. Fits in alignment
    /// padding (0 B growth).
    pub(crate) page_drawn: u8,
    /// Active untimed waits that can advance on remote touch or release.
    pub(crate) input_wait_depth: u8,
    /// A recognized input started in the current UI pass.
    handling_input: bool,
    /// `file_count`, vna_browser.c:20: the files of the format on the card,
    /// zero until the first page is drawn. `page_count` follows from it.
    pub(crate) file_count: u16,
    /// `current_page`, vna_browser.c:22, from one.
    pub(crate) page: u16,
}

// C: 77 B in ui.o, of which the browser and the save notice have 9 B.
const _: () = assert!(core::mem::size_of::<Ui>() == 60);

impl Ui {
    /// The C initializers. `board` gives the first menu button height
    /// (`MENU_BUTTON_HEIGHT(MENU_BUTTON_MIN)`, ui.c:69).
    pub const fn new(board: Board) -> Self {
        Self {
            button_down_ticks: 0,
            button_repeat_ticks: 0,
            menu_stack: [menu_data::menu::TOP, 0, 0, 0, 0],
            touch_x: 0,
            touch_y: 0,
            menu_button_height: board.area_height / menu::BUTTON_MIN,
            buttons: 0,
            touch_watchdog: false,
            touch_down: false,
            touch_remote: input::remote::NONE,
            mode: mode::NORMAL,
            menu_level: 0,
            selection: -1,
            keypad_mode: 0,
            keyboard_temp: false,
            kp_buf: [0; keypad::BUFFER],
            file_flags: 0,
            page_drawn: 0,
            input_wait_depth: 0,
            handling_input: false,
            file_count: 0,
            page: 0,
        }
    }

    pub const fn mode(&self) -> u8 {
        self.mode
    }

    pub const fn menu_level(&self) -> u8 {
        self.menu_level
    }

    pub const fn selection(&self) -> i8 {
        self.selection
    }

    /// The first item of the current menu.
    pub fn current_menu(&self) -> u16 {
        self.menu_stack
            .get(self.menu_level as usize)
            .copied()
            .unwrap_or(menu_data::menu::TOP)
    }

    pub const fn menu_button_height(&self) -> u16 {
        self.menu_button_height
    }

    /// Move the menu or keypad focus, as the lever does.
    pub fn set_selection(&mut self, selection: i8) {
        self.selection = selection;
    }

    /// `last_button`, ui.c:51: the lever at the last check, bits of
    /// [`input::button`].
    pub const fn last_buttons(&self) -> u8 {
        self.buttons
    }

    /// A remote finger must be able to reach the UI during an untimed input wait.
    pub fn waiting_for_input(&self) -> bool {
        self.input_wait_depth != 0
    }

    pub fn handling_input(&self) -> bool {
        self.handling_input
    }

    /// The last touch: x, y, the remote state of [`input::remote`], whether
    /// the panel was pressed, and whether the ADC watchdog is armed.
    pub const fn touch_state(&self) -> (i16, i16, u8, bool, bool) {
        (
            self.touch_x,
            self.touch_y,
            self.touch_remote,
            self.touch_down,
            self.touch_watchdog,
        )
    }

    /// The file browser and the save notice: `file_count` and `current_page`
    /// (vna_browser.c:20-22), then `browser_mode` in bits 0 and 1 and
    /// `save_retry_notice` (ui.c:2168) in bit 2.
    pub const fn browser_state(&self) -> (u16, u16, u8) {
        (self.file_count, self.page, self.file_flags)
    }

    /// `keyboard_temp`, ui.c:2167: a save from the menu paused the sweep.
    pub const fn save_paused_sweep(&self) -> bool {
        self.keyboard_temp
    }

    /// `kp_buf`, ui.c:181, with the bytes after the text.
    pub const fn keypad_buffer(&self) -> &[u8; keypad::BUFFER] {
        &self.kp_buf
    }

    /// The keypad mode, a row of [`keypad::MODES`].
    pub const fn keypad_mode(&self) -> u8 {
        self.keypad_mode
    }

    /// The keypad text up to its final zero byte.
    pub fn keypad_text(&self) -> &[u8] {
        let end = self.kp_buf.iter().position(|&byte| byte == 0);
        self.kp_buf.get(..end.unwrap_or(0)).unwrap_or(&[])
    }
}

/// `ui_mode_normal`, ui.c:3795.
pub fn mode_normal<const POINTS: usize, H: Host<POINTS>>(host: &mut H) {
    let mode = host.ui().mode;
    if mode == mode::NORMAL {
        return;
    }
    host.set_area_size(H::BOARD.area_width, H::BOARD.area_height);
    if mode == mode::MENU {
        host.request_to_draw_cells_behind_menu();
    } else {
        // The keypad and the browser cover the whole screen.
        host.app().request_to_redraw(redraw::ALL);
    }
    host.ui().mode = mode::NORMAL;
}

/// `ui_process`, ui.c:4058. Returns whether this pass handled input.
pub fn process<const POINTS: usize, H: Host<POINTS>>(host: &mut H) -> bool {
    browser::retry_notices(host);
    if host.requests() & op::LEVER != 0 {
        let status = input::btn_check(host);
        if status != 0 {
            host.ui().handling_input = true;
            host.begin_input();
            let mode = host.ui().mode;
            match mode {
                mode::NORMAL => normal::lever(host, status),
                mode::MENU => menu::lever(host, status),
                mode::KEYPAD => keypad::lever(host, status),
                _ => browser::lever(host, status),
            }
        }
    }
    // C reads the requests again: the lever pass can last long enough for a touch.
    if host.requests() & op::TOUCH != 0 {
        let status = input::touch_check(host);
        if status == input::touch::PRESSED || status == input::touch::DOWN {
            host.ui().handling_input = true;
            host.begin_input();
            let (x, y) = input::touch_position(host);
            let mode = host.ui().mode;
            match mode {
                mode::NORMAL => normal::touch(host, x, y),
                mode::MENU => menu::touch(host, x, y),
                mode::KEYPAD => keypad::touch(host, x, y),
                _ => browser::touch(host, x, y),
            }
        }
    }
    input::touch_start_watchdog(host);
    host.clear_requests();
    core::mem::take(&mut host.ui().handling_input)
}

/// The console command `touchcal` (main.c:2583): `ui_touch_cal_exec`, then
/// the four words that the command prints. The command requests the redraw
/// of the whole screen after its print.
pub fn touch_calibration<const POINTS: usize, H: Host<POINTS>>(host: &mut H) -> [i16; 4] {
    screens::touch_cal_exec(host);
    host.app().config.touch_calibration
}

/// The console command `touchtest` (main.c:2595): `ui_touch_draw_test`. The
/// command redraws nothing afterwards, as in C.
pub fn touch_test<const POINTS: usize, H: Host<POINTS>>(host: &mut H) {
    screens::touch_draw_test(host);
}

/// The console command `msg` (main.c:3129): `ui_message_box` with the
/// arguments in the order of the command, delay, text and header.
pub fn message<const POINTS: usize, H: Host<POINTS>>(
    host: &mut H,
    delay_ms: u32,
    text: Option<&[u8]>,
    header: Option<&[u8]>,
) {
    draw::message_box(host, header, text, delay_ms);
}

/// The console commands `touch` and `release` (main.c:3036-3049):
/// `remote_touch_set`. `x` and `y` are LCD pixels, or -1 to keep the last
/// one. The result is the request that the caller raises ([`op::TOUCH`]), as
/// C calls `handle_touch_interrupt`.
pub fn remote_touch<const POINTS: usize, H: Host<POINTS>>(
    host: &mut H,
    pressed: bool,
    x: i16,
    y: i16,
) -> u8 {
    let state = if pressed {
        input::remote::PRESS
    } else {
        input::remote::RELEASE
    };
    input::remote_touch_set(host, state, x, y)
}

/// The part of `touch_check` that C runs when a UI wait has consumed a remote
/// touch (ui.c:496-499): the console is released for the next event.
pub(crate) fn claim_remote_modal<const POINTS: usize, H: Host<POINTS>>(host: &mut H) {
    let flags = host.app().sweep_mode() & (sweep_mode::UI_MODE | sweep_mode::REMOTE_MODAL);
    if flags == sweep_mode::UI_MODE {
        host.ui_claim(sweep_mode::REMOTE_MODAL);
    }
}
