//! Author check of the UI against ui.c, event by event, for both boards.
//!
//! A script of lever, touch and setup events runs twice: against ui.c compiled
//! for the host (`src/ui/oracle.c`, the pinned baseline) and against
//! `vna_core::ui` with the recording host below. Each side prints every
//! display call, every wait, every call into another module and, after each
//! event, the UI and application state. The two records must be equal line
//! for line. Expected values come from the C program only.
//!
//! Where the UI calls another module through `ui::Host`, both sides use the
//! same stand-in (see the oracle). The setters of `AppState` run for real on
//! both sides and the state lines compare their effect.

mod t08c_common;

use std::collections::BTreeSet;
use std::io::{Read, Write};
use std::process::{Command, Stdio};
use std::sync::Mutex;

use t08c_common::{MENUS, build_oracle, menu_name, unhex};
use vna_core::app::{
    AppState, H_DEFAULT_CONFIG, H4_DEFAULT_CONFIG, PlotHooks, redraw, sweep_mode, vna_mode,
};
use vna_core::cal;
use vna_core::fmt::Decimal;
use vna_core::storage::{Config, H_POINTS, H4_POINTS, Trace};
use vna_core::ui::{
    self, Arg, Board, BrowserFile, FILE_NAME_BYTES, FileLoaded, FileSaved, Host, PinMode,
    TouchAxis, TouchLine, Ui, browser, callbacks, draw, input, keypad, menu, screens,
};

/// Limits of one script on both sides. An input that the script never gives
/// leaves a wait loop of the UI running, on the C side and on the Rust side,
/// and each pass adds lines to the record. The largest script of this file
/// stays far below every limit; a script that passes one fails.
const WAITS: u32 = 200_000;
const RECORD_LINES: usize = 2_000_000;
const RECORD_BYTES: u64 = 256 << 20;

/// The tests compile and run C programs. One runs at a time, so the file
/// loads the machine with one test thread and one C process however the test
/// binary is started.
static ONE_AT_A_TIME: Mutex<()> = Mutex::new(());

fn one_at_a_time() -> std::sync::MutexGuard<'static, ()> {
    ONE_AT_A_TIME
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
}

/// What the oracle prints about plot.c for the stand-ins of the Rust host.
#[derive(Clone, Default)]
struct PlotTables {
    /// The rows of `vna_mode_data`: the mode bits that C can change.
    mode_bits: u16,
    has_value: Vec<bool>,
    defaults: Vec<(f32, f32)>,
    symbols: Vec<&'static [u8]>,
    type_names: Vec<&'static [u8]>,
    smith_names: Vec<&'static [u8]>,
    smith_type_names: Vec<&'static [u8]>,
    /// The lines of `info_about`.
    info: Vec<&'static [u8]>,
}

fn leak(hex: &str) -> &'static [u8] {
    Box::leak(unhex(hex).into_boxed_slice())
}

struct Plot {
    defaults: Vec<(f32, f32)>,
}

impl PlotHooks for Plot {
    fn update_grid(&mut self, _start: u32, _stop: u32) {}

    fn request_to_draw_marker(&mut self, _traces: &[Trace; 4], _index: u16) {}

    fn trace_defaults(&self, kind: u8) -> (f32, f32) {
        self.defaults[kind as usize]
    }
}

#[derive(Clone, Copy)]
enum Input {
    Buttons(u8),
    Touch(u16, u16),
    Untouch,
    Remote(u8, i16, i16),
    /// The console command `marker off` (main.c:2550) while the UI is in a
    /// loop. Only for the tests of the port alone: the oracle has no such
    /// command.
    MarkersOff,
}

/// Deliberate faults for the negative controls.
#[derive(Clone, Copy, Default, PartialEq)]
enum Fault {
    #[default]
    None,
    /// The host already swaps the lever under a flipped display, which undoes
    /// the swap of the UI: the UI then acts as one that does not swap.
    LeverNotSwapped,
    /// `browser_page` wraps `count as u16` instead of capping at `u16::MAX`,
    /// testing that `browser::draw_page` keeps `page_drawn` through the erase
    /// loop rather than erasing painted slots from the wrapped count.
    BrowserCountWraps,
}

struct TestHost<const POINTS: usize, const H4: bool> {
    app: Box<AppState<POINTS>>,
    ui: Ui,
    plot: Plot,
    tables: PlotTables,
    log: Vec<String>,
    now: u32,
    sleeps: u32,
    requests: u8,
    schedule: Vec<(u32, Option<Input>)>,
    buttons: u8,
    touch_down: bool,
    touch_x: u16,
    touch_y: u16,
    yp_pulldown: bool,
    /// The level last given to each panel line, by `TouchLine`.
    levels: [Option<bool>; 4],
    save_fails: bool,
    slot_mask: u32,
    last_slot: u16,
    stored: u8,
    rtc_output: bool,
    rtc_cal: f32,
    rtc_tr: u32,
    rtc_dr: u32,
    /// `RCC->BDCR`, which names the clock of the RTC.
    bdcr: u32,
    battery: i16,
    cable: f32,
    /// The marker index of each `marker_search_dir`. The record leaves it
    /// out where C reads it outside the marker array.
    search_from: Vec<u16>,
    /// The ticks of each wait, for a test that sets `ticks_only`: the wait
    /// then keeps the clock and the record as they are.
    waited: Vec<u32>,
    ticks_only: bool,
    fault: Fault,
    /// The scripted SD card, as the oracle has it: whether it mounts, how
    /// many files of each format it has, and what the file half reports.
    card: bool,
    card_files: u32,
    card_load: u8,
    card_close: bool,
    card_open: bool,
    card_save: bool,
    card_restore: bool,
    /// `touchstone_capture_t`, nanovna.h:1487: what the export finds.
    capture: u8,
    /// The directory reads of every walk, as `f_readdir` of the oracle
    /// counts them.
    dir_reads: u32,
    /// Tracks `AppState::measurement_io_active` so transitions from active to
    /// inactive record `"end_io"` in the exact order of `end_measurement_io`.
    io_active: bool,
}

/// `file_opt[].ext`, ui.c:2141-2152.
const EXTENSIONS: [&[u8]; 7] = [b"s1p", b"s2p", b"bmp", b"tif", b"cal", b"bin", b"cmd"];
/// `rtc_get_FAT` of the oracle: the name of a file on the board without
/// long names.
const RTC_FAT: u32 = 0x5d88_a2c0;
/// `FF_LFN_BUF`, ffconf: the name buffer of `ui_save_file`.
const SAVE_NAME: usize = 32;

fn hex(text: &[u8]) -> String {
    if text.is_empty() {
        return "-".to_owned();
    }
    text.iter().map(|byte| format!("{byte:02x}")).collect()
}

/// The stand-in for the formatter, as `host_vrender` of the oracle: a
/// conversion prints as its specification and the raw argument. An argument
/// of the wrong type for its conversion is an error, as it is in
/// `vna_core::fmt`.
fn render(pattern: &[u8], args: &[Arg<'_>]) -> Vec<u8> {
    let mut out = Vec::new();
    let mut args = args.iter();
    let mut i = 0;
    while i < pattern.len() {
        let byte = pattern[i];
        i += 1;
        if byte != b'%' {
            out.push(byte);
            continue;
        }
        let start = i;
        while i < pattern.len() && b"-+ .0123456789bj".contains(&pattern[i]) {
            i += 1;
        }
        if i >= pattern.len() {
            break;
        }
        let conversion = pattern[i];
        i += 1;
        if conversion == b'%' {
            out.push(b'%');
            continue;
        }
        let arg = args.next().expect("an argument for each conversion");
        let value = match (conversion, arg) {
            (b's', Arg::Str(text)) => {
                out.extend_from_slice(text);
                continue;
            }
            (b's', Arg::NullStr) => {
                out.extend_from_slice(b"(null)");
                continue;
            }
            (b'd' | b'D' | b'i' | b'I', Arg::Signed(value)) => value.to_string(),
            (b'f' | b'F', Arg::Float(value)) => format!("{:08x}", value.to_bits()),
            (b'q' | b'u' | b'U' | b'x' | b'X' | b'o' | b'O', Arg::Unsigned(value)) => {
                value.to_string()
            }
            (b'c', Arg::Char(value)) => value.to_string(),
            (_, other) => panic!(
                "%{} with {} in {:?}",
                conversion as char,
                match other {
                    Arg::Signed(_) => "a signed number",
                    Arg::Unsigned(_) => "an unsigned number",
                    Arg::Float(_) => "a float",
                    Arg::Char(_) => "a character",
                    Arg::Str(_) => "a text",
                    Arg::NullStr => "a null text",
                },
                String::from_utf8_lossy(pattern)
            ),
        };
        out.push(b'{');
        out.extend_from_slice(&pattern[start..i]);
        out.push(b':');
        out.extend_from_slice(value.as_bytes());
        out.push(b'}');
    }
    out
}

/// The leading decimal number of a keypad text, as `strtof` reads it.
fn number_prefix(text: &[u8]) -> &str {
    let mut end = 0;
    let mut seen_period = false;
    for (i, &byte) in text.iter().enumerate() {
        let ok = match byte {
            b'-' => i == 0,
            b'.' if !seen_period => {
                seen_period = true;
                true
            }
            b'0'..=b'9' => true,
            _ => false,
        };
        if !ok {
            break;
        }
        end = i + 1;
    }
    std::str::from_utf8(&text[..end]).unwrap()
}

impl<const POINTS: usize, const H4: bool> TestHost<POINTS, H4> {
    fn new(config: &Config, tables: &PlotTables, fault: Fault) -> Self {
        let mut app = Box::new(AppState::zeroed());
        let mut plot = Plot {
            defaults: tables.defaults.clone(),
        };
        app.init(config);
        app.load_default_properties();
        app.update_frequencies(&mut plot);
        Self {
            app,
            ui: Ui::new(Self::BOARD),
            plot,
            tables: tables.clone(),
            log: Vec::new(),
            now: 0,
            sleeps: 0,
            requests: 0,
            schedule: Vec::new(),
            buttons: 0,
            touch_down: false,
            touch_x: 0,
            touch_y: 0,
            yp_pulldown: false,
            levels: [None; 4],
            save_fails: false,
            slot_mask: 0,
            // `lastsaveid` of C starts at zero (data_storage.c).
            last_slot: 0,
            stored: 0,
            rtc_output: false,
            rtc_cal: 0.0,
            rtc_tr: 0x0012_3456,
            rtc_dr: 0x0024_a915,
            bdcr: 0,
            battery: 4123,
            cable: 0.0,
            search_from: Vec::new(),
            waited: Vec::new(),
            ticks_only: false,
            fault,
            card: false,
            card_files: 0,
            card_load: 0,
            card_close: false,
            card_open: false,
            card_save: false,
            card_restore: false,
            capture: 0,
            dir_reads: 0,
            io_active: false,
        }
    }

    /// Record `"end_io"` whenever `AppState::end_measurement_io` clears the
    /// reservation, matching `host_end_io` in `oracle.c` so the ordering with
    /// `release_sd`, display calls and message boxes is compared line for line.
    fn sync_io(&mut self) {
        let active = self.app.measurement_io_active();
        if self.io_active && !active {
            self.io_active = false;
            self.push_record("end_io".to_owned());
        } else {
            self.io_active = active;
        }
    }

    fn push_record(&mut self, line: String) {
        assert!(
            self.log.len() < RECORD_LINES,
            "the record passed {RECORD_LINES} lines; the last: {:?}",
            &self.log[self.log.len() - 12..]
        );
        self.log.push(line);
    }

    /// Add a line to the record. The record has a size limit: a loop of the
    /// UI or of this host that does not end fails the test instead of
    /// filling the memory of the machine.
    fn record(&mut self, line: String) {
        self.sync_io();
        self.push_record(line);
    }

    fn apply_schedule(&mut self) {
        for i in 0..self.schedule.len() {
            let (at, input) = &mut self.schedule[i];
            if (self.now.wrapping_sub(*at) as i32) < 0 {
                continue;
            }
            match input.take() {
                Some(Input::Buttons(mask)) => self.buttons = mask,
                Some(Input::Touch(x, y)) => {
                    self.touch_down = true;
                    self.touch_x = x;
                    self.touch_y = y;
                }
                Some(Input::Untouch) => self.touch_down = false,
                Some(Input::Remote(state, x, y)) => {
                    // The console commands `touch` (1) and `release` (2).
                    // Each raises the touch request, as C does in
                    // `handle_touch_interrupt`.
                    assert!(state == 1 || state == 2, "remote {state}");
                    self.requests |= ui::remote_touch(self, state == 1, x, y);
                }
                Some(Input::MarkersOff) => {
                    let props = &mut self.app.props;
                    props.active_marker = -1;
                    for marker in &mut props.markers {
                        marker.enabled = 0;
                    }
                }
                None => {}
            }
        }
    }

    fn state(&self) -> String {
        let ui = &self.ui;
        let app = &self.app;
        let (props, config) = (&app.props, &app.config);
        let (tx, ty, remote, down, watchdog) = ui.touch_state();
        let mut line = format!(
            "state mode={} level={} menu={} sel={} bh={} km={} kt={} lb={} tx={} ty={} tr={} td={} wd={} kp={}",
            ui.mode(),
            ui.menu_level(),
            menu_name(ui.current_menu()),
            ui.selection(),
            ui.menu_button_height(),
            ui.keypad_mode(),
            ui.save_paused_sweep() as u8,
            ui.last_buttons(),
            tx,
            ty,
            remote,
            down as u8,
            watchdog as u8,
            ui.keypad_buffer()
                .iter()
                .map(|byte| format!("{byte:02x}"))
                .collect::<String>(),
        );
        line += &format!(
            " | sm={:02x} rq={:04x} vm={:04x} lm={} bw={} bm={} if={} ser={} xtal={} thr={} vbat={} mr={:08x} br={}",
            app.sweep_mode(),
            app.redraw_requests(),
            config.mode,
            config.lever_mode,
            config.bandwidth,
            config.band_mode,
            config.if_frequency,
            config.serial_speed,
            config.crystal_frequency,
            config.harmonic_threshold,
            config.battery_offset,
            config.measurement_resistance.to_bits(),
            config.brightness,
        );
        let [x0, y0, x1, y1] = config.touch_calibration;
        line += &format!(" tc={x0},{y0},{x1},{y1}");
        line += &format!(
            " | f0={} f1={} pts={} cs={:04x} pm={:04x} ct={} am={} pv={} pw={} cpw={} ms={} vf={} ed={:08x},{:08x} \
             vd={:08x} s21={:08x} vq={} sf={} ls={} cable={:08x} st={} rtc={}",
            props.sweep_start,
            props.sweep_stop,
            props.sweep_points,
            props.calibration_status,
            props.mode,
            props.current_trace,
            props.active_marker,
            props.previous_marker,
            props.power,
            props.calibration_power,
            props.measurement,
            props.velocity_factor,
            props.electrical_delay[0].to_bits(),
            props.electrical_delay[1].to_bits(),
            props.delay_step.to_bits(),
            props.transmission_offset.to_bits(),
            props.frequency_step,
            app.smooth_factor(),
            self.last_slot,
            self.cable.to_bits(),
            self.stored,
            self.rtc_output as u8,
        );
        let (files, page, flags) = ui.browser_state();
        line += &format!(
            " | fc={files} pg={page} ff={flags} io={} dr={}",
            app.measurement_io_active() as u8,
            self.dir_reads
        );
        for (t, trace) in props.traces.iter().enumerate() {
            line += &format!(
                " | T{t} {},{},{},{},{:08x},{:08x}",
                trace.enabled,
                trace.kind,
                trace.channel,
                trace.smith_format,
                trace.scale.to_bits(),
                trace.reference_position.to_bits()
            );
        }
        for (m, marker) in props.markers.iter().enumerate() {
            line += &format!(
                " | M{m} {},{},{}",
                marker.enabled, marker.index, marker.frequency
            );
        }
        line
    }

    fn poke(&mut self, name: &str, value: i64) {
        let float = f32::from_bits(value as u32);
        let props = &mut self.app.props;
        let config = &mut self.app.config;
        match name {
            "current_trace" => props.current_trace = value as i8,
            "active_marker" => props.active_marker = value as i8,
            "previous_marker" => props.previous_marker = value as i8,
            "cal_status" => props.calibration_status = value as u16,
            "props_mode" => props.mode = value as u16,
            "sweep_mode" => {
                let old = self.app.sweep_mode();
                self.app.clear_sweep_mode(old);
                self.app.set_sweep_mode(value as u8);
            }
            "vna_mode" => config.mode = value as u16,
            "lever_mode" => config.lever_mode = value as u8,
            "power" => props.power = value as u8,
            "cal_power" => props.calibration_power = value as u8,
            "measure" => props.measurement = value as u8,
            "lastsave" => self.last_slot = value as u16,
            "slot_mask" => self.slot_mask = value as u32,
            "save_result" => self.save_fails = value != 0,
            "band_mode" => config.band_mode = value as u8,
            "bandwidth" => config.bandwidth = value as u16,
            "serial_speed" => config.serial_speed = value as u32,
            "if_freq" => config.if_frequency = value as i32,
            "brightness" => config.brightness = value as u8,
            "var_freq" => props.frequency_step = value as u32,
            "velocity" => props.velocity_factor = value as u8,
            "rtc_out" => self.rtc_output = value != 0,
            "stored" => self.stored = value as u8,
            "rtc_tr" => self.rtc_tr = value as u32,
            "rtc_dr" => self.rtc_dr = value as u32,
            "cal_points" => props.calibration_points = value as u16,
            "cal_f0" => props.calibration_start = value as u32,
            "cal_f1" => props.calibration_stop = value as u32,
            "redraw" => {
                self.app.take_redraw_requests();
                self.app.request_to_redraw(value as u16);
            }
            "selection" => self.ui.set_selection(value as i8),
            "bdcr" => self.bdcr = value as u32,
            "vbat_mv" => self.battery = value as i16,
            "xtal" => config.crystal_frequency = value as u32,
            "f0" => props.sweep_start = value as u32,
            "f1" => props.sweep_stop = value as u32,
            "edelay0" => props.electrical_delay[0] = float,
            "edelay1" => props.electrical_delay[1] = float,
            "var_delay" => props.delay_step = float,
            "cable" => self.cable = float,
            "rtc_cal" => self.rtc_cal = float,
            "s21" => props.transmission_offset = float,
            "measure_r" => config.measurement_resistance = float,
            "card" => self.card = value != 0,
            "card_files" => self.card_files = value as u32,
            "card_load" => self.card_load = value as u8,
            "card_close" => self.card_close = value != 0,
            "card_open" => self.card_open = value != 0,
            "card_save" => self.card_save = value != 0,
            "card_restore" => self.card_restore = value != 0,
            "capture" => self.capture = value as u8,
            "direct" => self.app.set_direct_command_active(value != 0),
            other => panic!("no field {other}"),
        }
    }

    /// Run one script line, as `run_events` of the oracle does.
    fn command(&mut self, line: &str) {
        self.record(format!("> {line}"));
        let mut words: Vec<&str> = line.split_whitespace().collect();
        let mut delay = 0;
        if words[0] == "at" {
            delay = words[1].parse::<u32>().unwrap();
            words.drain(..2);
        }
        let number = |i: usize| -> i64 {
            let Some(word) = words.get(i) else { return 0 };
            match word.strip_prefix("0x") {
                Some(hex) => i64::from_str_radix(hex, 16).unwrap(),
                None => word.parse().unwrap(),
            }
        };
        let menu_index = |name: &str| {
            MENUS
                .iter()
                .find(|(menu, _)| *menu == name)
                .unwrap_or_else(|| panic!("no menu {name}"))
                .1
        };
        match words[0] {
            "buttons" | "touch" | "untouch" | "remote" | "markers_off" => {
                let input = match words[0] {
                    "markers_off" => Input::MarkersOff,
                    "buttons" => Input::Buttons(number(1) as u8),
                    "touch" => Input::Touch(number(1) as u16, number(2) as u16),
                    "remote" => Input::Remote(number(1) as u8, number(2) as i16, number(3) as i16),
                    _ => Input::Untouch,
                };
                self.schedule.push((self.now + delay * 100, Some(input)));
                self.apply_schedule();
            }
            "poke" => self.poke(words[1], number(2)),
            "trace" => {
                let trace = &mut self.app.props.traces[number(1) as usize];
                let value = number(3);
                match words[2] {
                    "enabled" => trace.enabled = value as u8,
                    "type" => trace.kind = value as u8,
                    "channel" => trace.channel = value as u8,
                    "smith" => trace.smith_format = value as u8,
                    "scale" => trace.scale = f32::from_bits(value as u32),
                    _ => trace.reference_position = f32::from_bits(value as u32),
                }
            }
            "marker" => {
                let marker = &mut self.app.props.markers[number(1) as usize];
                let value = number(3);
                match words[2] {
                    "enabled" => marker.enabled = value as u8,
                    "index" => marker.index = value as u16,
                    _ => marker.frequency = value as u32,
                }
            }
            "fill" => {
                for channel in 0..2 {
                    for i in 0..POINTS {
                        self.app.measured[channel][i] = [
                            (i as i32 - 20) as f32 * 0.125 * (channel + 1) as f32,
                            i as f32 * 0.5,
                        ];
                    }
                }
            }
            "set" => menu::set_submenu(self, menu_index(words[1])),
            "push" => menu::push_submenu(self, menu_index(words[1])),
            "mode_menu" => menu::mode_menu(self),
            "mode_normal" => ui::mode_normal(self),
            "keypad" => keypad::mode_keypad(self, number(1) as u8),
            "process" => {
                self.requests = number(1) as u8;
                ui::process(self);
                let state = self.state();
                self.record(state);
            }
            "draw" => draw::menu(self, number(1) as u32),
            "msg" => {
                let a = number(1);
                let text: Option<&[u8]> = if a & 0x10000 != 0 {
                    None
                } else {
                    Some(b"Text")
                };
                ui::message(self, (a & 0xffff) as u32, text, Some(b"Head"));
            }
            "touchcal" => {
                let calibration = ui::touch_calibration(self);
                assert_eq!(calibration, self.app.config.touch_calibration);
                let state = self.state();
                self.record(state);
            }
            "touchtest" => {
                ui::touch_test(self);
                let state = self.state();
                self.record(state);
            }
            // `lcd_setBrightness` is a function of the H4 image only.
            "brightness" if H4 => screens::set_brightness(self, number(1) as u8),
            "brightness" => {}
            "apply_mode" => callbacks::apply_vna_mode(self, number(1) as u16, number(2) as u8),
            "advance" => {
                self.now += number(1) as u32 * 100;
                self.apply_schedule();
            }
            "state" => {
                let state = self.state();
                self.record(state);
            }
            other => panic!("no command {other}"),
        }
    }
}

/// The plot of both test hosts, as `host_distance_model` of the oracle:
/// point `index` of trace `trace` is at x = 2 * index + 5 * trace and
/// y = 60 + 40 * trace in the plot area. The result is the squared distance.
fn plot_model(trace: i32, index: i32, x: i32, y: i32) -> i32 {
    let (dx, dy) = (x - (2 * index + 5 * trace), y - (60 + 40 * trace));
    dx * dx + dy * dy
}

fn line_name(line: TouchLine) -> &'static str {
    match line {
        TouchLine::XP => "XP",
        TouchLine::XN => "XN",
        TouchLine::YP => "YP",
        TouchLine::YN => "YN",
    }
}

impl<const POINTS: usize, const H4: bool> Host<POINTS> for TestHost<POINTS, H4> {
    const BOARD: Board = if H4 { ui::H4 } else { ui::H };
    type Plot = Plot;

    fn app(&mut self) -> &mut AppState<POINTS> {
        self.sync_io();
        &mut self.app
    }
    fn app_plot(&mut self) -> (&mut AppState<POINTS>, &mut Plot) {
        self.sync_io();
        (&mut self.app, &mut self.plot)
    }
    fn ui(&mut self) -> &mut Ui {
        self.sync_io();
        &mut self.ui
    }

    fn now(&self) -> u32 {
        self.now
    }
    fn wait(&mut self, ticks: u32) {
        assert!(ticks > 0 && ticks % 100 == 0);
        if self.ticks_only {
            assert!(self.waited.len() < 16, "{:?}", self.waited);
            self.waited.push(ticks);
            return;
        }
        // A wait loop whose input never comes fails the test at once.
        self.sleeps += 1;
        assert!(
            self.sleeps <= WAITS,
            "more than {WAITS} waits in one script; the last lines: {:?}",
            &self.log[self.log.len().saturating_sub(12)..]
        );
        self.record(format!("sleep {}", ticks / 100));
        self.now += ticks;
        self.apply_schedule();
    }
    fn requests(&self) -> u8 {
        self.requests
    }
    fn clear_requests(&mut self) {
        self.requests = 0;
    }
    fn ui_claim(&mut self, flag: u8) {
        self.record(format!("claim {flag}"));
        self.app.set_sweep_mode(flag);
    }
    fn cal_collect(&mut self, standard: u8) {
        self.record(format!("cal_collect {standard}"));
        self.app.props.calibration_status |= 1 << standard;
    }

    fn buttons(&mut self) -> u8 {
        let mut buttons = self.buttons;
        let levers = buttons & 5;
        if self.fault == Fault::LeverNotSwapped
            && levers != 0
            && levers != 5
            && self.app.vna_mode(vna_mode::FLIP_DISPLAY)
        {
            buttons ^= 5;
        }
        buttons
    }
    fn touch_mode(&mut self, line: TouchLine, mode: PinMode) {
        if line == TouchLine::YP {
            self.yp_pulldown = mode == PinMode::InputPullDown;
        }
        // The level that an output mode names is the level that the UI gave
        // the line just before, as C does with `palSetPad` and `palClearPad`.
        if let PinMode::OutputLow | PinMode::OutputHigh = mode {
            let level = self.levels[line as usize];
            assert_eq!(
                level,
                Some(mode == PinMode::OutputHigh),
                "{line:?} {mode:?}"
            );
        }
        let mode = match mode {
            PinMode::Input => "in",
            PinMode::InputPullDown => "pd",
            PinMode::Analog => "an",
            PinMode::OutputLow | PinMode::OutputHigh => "out",
            PinMode::InputPullUp => panic!("the panel has no pull-up line"),
        };
        self.record(format!("pin {} mode {mode}", line_name(line)));
    }
    fn touch_drive(&mut self, line: TouchLine, high: bool) {
        self.levels[line as usize] = Some(high);
        self.record(format!("pin {} {}", line_name(line), high as u8));
    }
    fn touch_sample(&mut self, axis: TouchAxis) -> u16 {
        let (name, value) = match axis {
            TouchAxis::X => ('X', self.touch_x),
            TouchAxis::Y if self.yp_pulldown => ('Y', if self.touch_down { 3000 } else { 0 }),
            TouchAxis::Y => ('Y', self.touch_y),
        };
        self.record(format!("adc {name} {value}"));
        value
    }
    fn touch_watchdog(&mut self, enabled: bool) {
        self.record(format!("wdg {}", enabled as u8));
    }

    fn lcd_colors(&mut self, foreground: u8, background: u8) {
        self.record(format!("colors {foreground} {background}"));
    }
    fn lcd_background(&mut self, background: u8) {
        self.record(format!("bg {background}"));
    }
    fn lcd_fill(&mut self, x: i16, y: i16, width: i16, height: i16) {
        self.record(format!("fill {x} {y} {width} {height}"));
    }
    fn lcd_text(&mut self, x: i16, y: i16, text: &[u8]) {
        self.record(format!("text {x} {y} {}", hex(text)));
    }
    fn lcd_font(&mut self, small: bool) {
        assert!(Self::BOARD.small_font);
        self.record(format!("font {}", small as u8));
    }
    fn lcd_bitmap(&mut self, x: i16, y: i16, width: u8, height: u8, bitmap: &[u8]) {
        self.record(format!("bitmap {x} {y} {width} {height} {}", hex(bitmap)));
    }
    fn lcd_digit(&mut self, glyph: u8, x: i16, y: i16) {
        self.record(format!("digit {glyph} {x} {y}"));
    }
    fn lcd_char_size(&mut self, character: u8, x: i16, y: i16, size: u8) {
        self.record(format!("char {character} {x} {y} {size}"));
    }
    fn lcd_text_size(&mut self, text: &[u8], x: i16, y: i16, size: u8) {
        self.record(format!("textsize {} {x} {y} {size}", hex(text)));
    }
    fn lcd_set_flip(&mut self, flip: bool) {
        self.record(format!("flip {}", flip as u8));
    }
    fn lcd_print(&mut self, x: i16, y: i16, pattern: &[u8], args: &[Arg<'_>]) {
        // As `format`: the formatter of the firmware accepts the pattern
        // with these arguments, and the record takes the stand-in.
        let mut real = [0; 128];
        let accepted = vna_core::fmt::format_buf(&mut real, pattern, args, Decimal::Dot);
        assert!(
            accepted.is_ok(),
            "{:?}: {accepted:?}",
            String::from_utf8_lossy(pattern)
        );
        self.record(format!("text {x} {y} {}", hex(&render(pattern, args))));
    }
    fn lcd_clear(&mut self) {
        self.record("clear".to_owned());
    }
    fn lcd_line(&mut self, x0: i16, y0: i16, x1: i16, y1: i16) {
        self.record(format!("line {x0} {y0} {x1} {y1}"));
    }
    fn backlight(&mut self, code: u16) {
        assert!(H4, "the H board has no backlight control");
        self.record(format!("backlight {code}"));
    }

    fn format(&mut self, out: &mut [u8], pattern: &[u8], args: &[Arg<'_>]) -> usize {
        // The formatter of the firmware accepts the pattern with these
        // arguments. What it prints is the formatter's own check (T07).
        let mut real = [0; 64];
        let accepted = vna_core::fmt::format_buf(&mut real, pattern, args, Decimal::Dot);
        assert!(
            accepted.is_ok(),
            "{:?}: {accepted:?}",
            String::from_utf8_lossy(pattern)
        );
        let text = render(pattern, args);
        let length = text.len().min(out.len() - 1);
        out[..length].copy_from_slice(&text[..length]);
        out[length] = 0;
        length
    }
    fn parse_float(&mut self, text: &[u8]) -> f32 {
        self.record(format!("atof {}", hex(text)));
        number_prefix(text).parse().unwrap_or(0.0)
    }
    fn parse_uint(&mut self, text: &[u8]) -> u32 {
        self.record(format!("atoui {}", hex(text)));
        let digits = number_prefix(text);
        let digits = digits.split('.').next().unwrap();
        digits.parse::<u64>().unwrap_or(0) as u32
    }

    fn set_area_size(&mut self, width: u16, height: u16) {
        self.record(format!("area {width} {height}"));
    }
    fn request_to_draw_cells_behind_menu(&mut self) {
        self.record("cells_behind_menu".to_owned());
    }
    fn redraw_after_flip(&mut self) {
        self.record("redraw_after_flip".to_owned());
    }
    fn trace_type_name(&mut self, kind: u8, smith: i8) -> &'static [u8] {
        if smith < 0 {
            self.tables.type_names[kind as usize]
        } else {
            assert_eq!(kind, 3);
            self.tables.smith_type_names[smith as usize]
        }
    }
    fn smith_format_name(&mut self, format: u8) -> &'static [u8] {
        self.tables.smith_names[format as usize]
    }
    fn trace_symbol(&mut self, kind: u8) -> &'static [u8] {
        self.tables.symbols[kind as usize]
    }
    fn trace_value(&mut self, kind: u8, channel: u8, index: u16) -> Option<f32> {
        if !self.tables.has_value[kind as usize] {
            return None;
        }
        self.record(format!("value {index}"));
        Some(self.app.measured[channel as usize][index as usize][0])
    }
    fn group_delay(&mut self, channel: u8, index: u16) -> f32 {
        self.record(format!("group_delay {index}"));
        self.app.measured[channel as usize][index as usize][1] * 1e-9
    }
    fn marker_search(&mut self) {
        self.record("marker_search".to_owned());
    }
    fn marker_search_dir(&mut self, from: u16, direction: i8) {
        self.search_from.push(from);
        if self.app.props.active_marker < 0 {
            self.record(format!("marker_search_dir - {direction}"));
        } else {
            self.record(format!("marker_search_dir {from} {direction}"));
        }
    }
    fn distance_to_index(&mut self, trace: u8, index: u16, x: i16, y: i16) -> i32 {
        let distance = plot_model(trace as i32, index as i32, x as i32, y as i32);
        self.record(format!("distance {trace} {index} {x} {y} {distance}"));
        distance
    }
    fn search_nearest_index(&mut self, x: i32, y: i32, trace: i8) -> i32 {
        let mut nearest = -1;
        let mut least = Self::BOARD.marker_pickup as i32 * Self::BOARD.marker_pickup as i32;
        for index in 0..self.app.props.sweep_points as i32 {
            // plot.c:1063 gives the point to a function of `int16_t`.
            let distance = plot_model(trace as i32, index, x as i16 as i32, y as i16 as i32);
            if distance < least {
                least = distance;
                nearest = index;
            }
        }
        self.record(format!("nearest {x} {y} {trace} {nearest}"));
        nearest
    }
    fn redraw_marker(&mut self, marker: i8) {
        self.record(format!("redraw_marker {marker}"));
    }
    fn stored_traces(&mut self) -> u8 {
        self.stored
    }
    fn toggle_stored_trace(&mut self, index: u8) {
        self.record(format!("toggle_stored {index}"));
        self.stored ^= 1 << index;
    }

    fn set_measure_mode(&mut self, mode: u8) {
        self.record(format!("measure_mode {mode}"));
        self.app.props.measurement = mode;
    }
    fn cable_length(&mut self) -> f32 {
        self.cable
    }
    fn set_cable_length(&mut self, metres: f32) {
        self.cable = metres;
    }

    fn cal_done(&mut self) {
        self.record("cal_done".to_owned());
        self.app.props.calibration_status |= cal::APPLY;
    }
    fn cal_eterm_defaults(&mut self) {
        self.record("eterm_defaults".to_owned());
    }
    fn load_properties(&mut self, slot: u8) {
        self.record(format!("load_properties {slot}"));
    }
    fn save_slot(&mut self, slot: u8) -> bool {
        self.record(format!("save_slot {slot}"));
        if !self.save_fails {
            self.last_slot = slot as u16;
        }
        !self.save_fails
    }
    fn save_config(&mut self) -> bool {
        self.record("save_config".to_owned());
        !self.save_fails
    }
    fn clear_config_and_slots(&mut self) {
        self.record("clear_config".to_owned());
    }
    fn slot_range(&mut self, slot: u8) -> Option<(u32, u32)> {
        self.record(format!("slot_range {slot}"));
        let slot = slot as u32;
        (self.slot_mask >> slot & 1 != 0)
            .then_some((1_000_000 * (slot + 1), 2_000_000 * (slot + 1) + 1))
    }
    fn last_save_slot(&mut self) -> u16 {
        self.last_slot
    }
    fn detach_save_slot(&mut self) {
        self.last_slot = 0xffff;
    }

    fn synth_power(&mut self, drive: u8) {
        self.record(format!("synth_power {drive}"));
    }
    fn set_frequency_offset(&mut self, offset: i32) {
        self.record(format!("freq_offset {offset}"));
        self.app.config.if_frequency = offset;
    }
    fn set_band_mode(&mut self, mode: u8) {
        self.record(format!("band_mode {mode}"));
    }
    fn set_tcxo(&mut self, frequency: u32) {
        self.record(format!("tcxo {frequency}"));
        self.app.config.crystal_frequency = frequency;
    }

    fn update_serial_speed(&mut self, baud: u32) {
        self.record(format!("serial_speed {baud}"));
        self.app.config.serial_speed = baud;
    }
    fn reset_console(&mut self) {
        self.record("reset_console".to_owned());
    }
    fn system_reset(&mut self) {
        self.record("system_reset".to_owned());
    }
    fn enter_dfu(&mut self) {
        self.record("dfu".to_owned());
    }
    fn info_line(&mut self, index: u8) -> Option<&'static [u8]> {
        self.tables.info.get(index as usize).copied()
    }
    fn battery_millivolts(&mut self) -> i16 {
        self.record("battery".to_owned());
        self.battery
    }
    fn rtc_binary(&mut self) -> (u32, u32) {
        // `rtc_get_tr_bin` and `rtc_get_dr_bin`, rtc_v2.c:22-33, as the oracle.
        let (tr, dr) = (self.rtc_tr, self.rtc_dr);
        let time = (tr & 0x000f_0f0f) + ((tr & 0x0070_7070) >> 1) + ((tr & 0x0070_7070) >> 3);
        let date = (dr & 0x000f_0f0f) + ((dr & 0x00f0_1030) >> 1) + ((dr & 0x00f0_1030) >> 3);
        (date, time)
    }
    fn rtc_on_crystal(&mut self) -> bool {
        // `STM32_RTCSEL_MASK` and `STM32_RTCSEL_LSE` as the oracle has them.
        self.bdcr & (3 << 8) == 1 << 8
    }
    fn rtc_output(&mut self) -> bool {
        self.rtc_output
    }
    fn toggle_rtc_output(&mut self) {
        self.rtc_output = !self.rtc_output;
        self.record("rtc_toggle".to_owned());
    }
    fn rtc_bcd(&mut self) -> (u32, u32) {
        // The masks of `rtc_get_dr_bcd` and `rtc_get_tr_bcd`, hardware.h:107.
        (self.rtc_dr & 0x00ff_1f3f, self.rtc_tr & 0x007f_7f7f)
    }
    fn set_rtc_bcd(&mut self, date: u32, time: u32) {
        self.record(format!("rtc_set {date:08x} {time:08x}"));
    }
    fn rtc_trim(&mut self) -> f32 {
        self.rtc_cal
    }
    fn set_rtc_trim(&mut self, ppm: f32) {
        self.record(format!("rtc_trim {:08x}", ppm.to_bits()));
        self.rtc_cal = ppm;
    }

    fn ui_release_sd(&mut self) {
        self.record(format!(
            "release_sd {}",
            self.app.measurement_io_active() as u8
        ));
        self.app.clear_sweep_mode(sweep_mode::UI_BUSY);
    }
    fn draw_all(&mut self) {
        self.record("draw_all".to_owned());
    }
    // The three methods below are the file half, as the stand-ins of the
    // oracle have it: FatFs with the scripted card, and the savers and
    // loaders. A read of the directory gives one name or its end.
    fn browser_page(
        &mut self,
        kind: u8,
        first: u16,
        count_known: bool,
        file: fn(&mut Self, u16, &[u8]),
    ) -> Option<u16> {
        if !self.card {
            return None;
        }
        let extension = EXTENSIONS[kind as usize];
        self.record(format!("opendir {}", String::from_utf8_lossy(extension)));
        let end = first as u32 + browser::files_per_page(&Self::BOARD) as u32;
        let mut count = 0;
        loop {
            self.dir_reads += 1;
            assert!(self.dir_reads <= DIR_READS, "runaway directory walk");
            if count >= self.card_files {
                break;
            }
            // COMPAT `compat-browser-count-cap`: cap visible ordinals at
            // `u16::MAX` (65,535), behaving as C does with 65,535 files.
            if count >= first as u32 && count < end && count < u16::MAX as u32 {
                file(
                    self,
                    (count - first as u32) as u16,
                    &card_file(count, extension),
                );
            }
            count += 1;
            if count_known && count == end {
                break;
            }
        }
        if self.fault == Fault::BrowserCountWraps {
            Some(count as u16)
        } else {
            Some(count.min(u16::MAX as u32) as u16)
        }
    }
    fn browser_file(
        &mut self,
        kind: u8,
        index: u16,
        delete: bool,
        name: &mut [u8; vna_core::ui::ENTRY_NAME_BYTES],
    ) -> BrowserFile {
        if !self.card {
            return BrowserFile::MountFailed;
        }
        let extension = EXTENSIONS[kind as usize];
        self.record(format!("opendir {}", String::from_utf8_lossy(extension)));
        // One read for each file up to the wanted one, or for each file and
        // the end of the directory.
        self.dir_reads += (index as u32).min(self.card_files) + 1;
        if index as u32 >= self.card_files {
            return BrowserFile::None;
        }
        let file = card_file(index as u32, extension);
        if delete {
            self.record(format!("unlink {}", hex(&file)));
            self.card_files -= 1;
            return BrowserFile::None;
        }
        if kind == browser::format::BIN {
            return BrowserFile::None;
        }
        self.record("colors 1 0".to_owned());
        self.record(format!("open {} r", hex(&file)));
        if self.card_open {
            return BrowserFile::None;
        }
        self.record(format!("load {kind} {}", hex(&file)));
        let cal = kind == browser::format::CAL;
        let error: Option<&'static [u8]> = match self.card_load {
            1 if !cal => Some(b"Read err: remeasured"),
            1 if self.card_restore => Some(b"Read err: slot restored"),
            1 => Some(b"Read err: uncalibrated"),
            2 => Some(b"Bad CRC! Loaded"),
            3 => Some(b"Format err"),
            4 => Some(b"Read err"),
            _ if self.card_close => Some(b"File loaded"),
            _ => None,
        };
        name[..file.len()].copy_from_slice(&file);
        BrowserFile::Loaded(FileLoaded {
            error,
            close_failed: self.card_close,
            trace_unavailable: false,
            name: file.len() as u8,
        })
    }
    fn save_file(&mut self, kind: u8, named: bool, name: &mut [u8; FILE_NAME_BYTES]) -> FileSaved {
        let extension = EXTENSIONS[kind as usize];
        let mut text = if named {
            let typed = *self.ui.keypad_buffer();
            let length = typed.iter().position(|&byte| byte == 0).unwrap();
            render(b"%s.%s", &[Arg::Str(&typed[..length]), Arg::Str(extension)])
        } else if H4 {
            let (date, time) = self.rtc_bcd();
            render(
                b"VNA_%06x_%06x.%s",
                &[
                    Arg::Unsigned(date),
                    Arg::Unsigned(time),
                    Arg::Str(extension),
                ],
            )
        } else {
            render(b"%08x.%s", &[Arg::Unsigned(RTC_FAT), Arg::Str(extension)])
        };
        text.truncate(SAVE_NAME - 1);
        let touchstone = kind <= browser::format::S2P;
        if touchstone && self.capture == 2 {
            return FileSaved::MissingChannel;
        }
        let mut saved = false;
        if self.card {
            self.record(format!("open {} w", hex(&text)));
            if !self.card_open {
                self.record(format!("save {kind}"));
                saved = !self.card_save && !self.card_close;
            }
        }
        if touchstone && self.capture == 1 {
            self.app.request_to_redraw(redraw::PLOT);
        }
        if !saved {
            return FileSaved::WriteFailed;
        }
        name[..text.len()].copy_from_slice(&text);
        FileSaved::Name(text.len() as u8)
    }
}

/// The limit of directory reads in a script, as `HOST_DIR_READS` of the oracle.
const DIR_READS: u32 = 1_000_000;

/// File `index` of a format on the scripted card, as `f_readdir` of the
/// oracle names it.
fn card_file(index: u32, extension: &[u8]) -> Vec<u8> {
    let mut name = format!("F{index:04}.").into_bytes();
    name.extend_from_slice(extension);
    name
}

/// One board: its oracle executable and what it printed about plot.c.
struct Bench {
    target: &'static str,
    executable: std::path::PathBuf,
    tables: PlotTables,
}

impl Bench {
    fn new(target: &'static str) -> Self {
        let executable = build_oracle(target, "events");
        let output = Command::new(&executable).output().unwrap();
        assert!(output.status.success(), "{target}: table dump failed");
        let mut tables = PlotTables::default();
        for line in String::from_utf8(output.stdout).unwrap().lines() {
            let fields: Vec<&str> = line.split('\t').collect();
            let float = |i: usize| f32::from_bits(u32::from_str_radix(fields[i], 16).unwrap());
            match fields[0] {
                "trace" => {
                    tables.has_value.push(fields[2] == "1");
                    tables.defaults.push((float(3), float(4)));
                    tables.symbols.push(leak(fields[5]));
                    tables.type_names.push(leak(fields[6]));
                }
                "modes" => tables.mode_bits = fields[1].parse().unwrap(),
                "smith" => {
                    tables.smith_names.push(leak(fields[2]));
                    tables.smith_type_names.push(leak(fields[3]));
                }
                "info" => {
                    assert_eq!(fields[1].parse(), Ok(tables.info.len()));
                    tables.info.push(leak(fields[2]));
                }
                _ => {}
            }
        }
        assert!(!tables.has_value.is_empty() && !tables.smith_names.is_empty());
        Self {
            target,
            executable,
            tables,
        }
    }

    /// The record of the C program for a script.
    fn c_record(&self, script: &str) -> Vec<String> {
        let mut child = Command::new(&self.executable)
            .arg("events")
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .spawn()
            .unwrap();
        let mut stdin = child.stdin.take().unwrap();
        let text = script.to_owned();
        let writer = std::thread::spawn(move || stdin.write_all(text.as_bytes()));
        // The record is read up to its size limit and no further: the oracle
        // stops itself after `WAITS` waits, and a program that still writes
        // without end is killed here.
        let mut record = Vec::new();
        let stdout = child.stdout.take().unwrap();
        stdout
            .take(RECORD_BYTES + 1)
            .read_to_end(&mut record)
            .unwrap();
        let too_long = record.len() as u64 > RECORD_BYTES;
        if too_long {
            child.kill().unwrap();
        }
        let status = child.wait().unwrap();
        let _ = writer.join().unwrap();
        let record = String::from_utf8_lossy(&record);
        assert!(
            status.success() && !too_long,
            "{}: the C oracle failed ({status:?}, record of {} bytes) after: {}",
            self.target,
            record.len(),
            record
                .lines()
                .rev()
                .take(6)
                .map(|line| &line[..line.len().min(160)])
                .collect::<Vec<_>>()
                .join(" / ")
        );
        record.lines().map(str::to_owned).collect()
    }

    /// The record of `vna_core::ui` for a script.
    fn rust_record(&self, script: &str, fault: Fault) -> Vec<String> {
        fn run<const POINTS: usize, const H4: bool>(
            config: &Config,
            tables: &PlotTables,
            script: &str,
            fault: Fault,
        ) -> Vec<String> {
            let mut host = TestHost::<POINTS, H4>::new(config, tables, fault);
            // As the oracle: `touch_init` without its timer.
            input::touch_prepare_sense(&mut host);
            input::touch_start_watchdog(&mut host);
            for line in script.lines() {
                if !line.is_empty() && !line.starts_with('#') {
                    host.command(line);
                }
            }
            host.log
        }
        if self.target == "F303" {
            run::<H4_POINTS, true>(&H4_DEFAULT_CONFIG, &self.tables, script, fault)
        } else {
            run::<H_POINTS, false>(&H_DEFAULT_CONFIG, &self.tables, script, fault)
        }
    }

    /// Compare the two records of a script. `reached` takes the first word
    /// of every line of the C record: what the script made ui.c do.
    fn check(&self, name: &str, script: &str, reached: &mut BTreeSet<String>) {
        // For a failure under study: T08C_DUMP names a directory that takes
        // each script, to run by hand against the oracle.
        if let Some(directory) = std::env::var_os("T08C_DUMP") {
            let file = std::path::Path::new(&directory).join(name.replace(' ', "_"));
            std::fs::write(file, script).unwrap();
        }
        let c = self.c_record(script);
        let rust = self.rust_record(script, Fault::None);
        if let Some(difference) = describe_difference(self.target, &c, &rust) {
            panic!("{name}: {difference}");
        }
        for line in &c {
            let word = line.split(' ').next().unwrap();
            if !reached.contains(word) {
                reached.insert(word.to_owned());
            }
        }
    }
}

/// The first line where the two records differ, with what leads to it.
fn describe_difference(target: &str, c: &[String], rust: &[String]) -> Option<String> {
    let at = first_difference(c, rust)?;
    let context: Vec<&str> = c[at.saturating_sub(8)..at.min(c.len())]
        .iter()
        .map(String::as_str)
        .collect();
    Some(format!(
        "{target}: line {at} of {} (C) and {} (Rust)\n  after: {}\n  C:    {}\n  Rust: {}",
        c.len(),
        rust.len(),
        context.join("\n         "),
        c.get(at).map_or("(end)", String::as_str),
        rust.get(at).map_or("(end)", String::as_str),
    ))
}

/// Fail when a scenario did not make ui.c do what it is there to cover: a
/// script that no longer reaches a call would compare nothing about it.
fn assert_reached(target: &str, reached: &BTreeSet<String>, expected: &[&str]) {
    let missing: Vec<&&str> = expected
        .iter()
        .filter(|word| !reached.contains(**word))
        .collect();
    assert!(missing.is_empty(), "{target}: never reached {missing:?}");
}

/// The index of the first line where two records differ.
fn first_difference(c: &[String], rust: &[String]) -> Option<usize> {
    (0..c.len().max(rust.len())).find(|&i| c.get(i) != rust.get(i))
}

impl Drop for Bench {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.executable);
    }
}

const BOARDS: [(&str, Board, [i16; 4]); 2] = [
    ("F072", ui::H, [530, 795, 3460, 3350]),
    ("F303", ui::H4, [380, 665, 3600, 3450]),
];

/// One lever event. A push is served when pressed and again when released.
/// A direction held through its handler repeats (ui.c:3091), so it is
/// released while the handler runs: one step.
fn lever(script: &mut String, mask: u8) {
    if mask == 2 {
        script.push_str("buttons 2\nprocess 1\nbuttons 0\nprocess 1\n");
    } else {
        script.push_str(&format!("buttons {mask}\nat 60 buttons 0\nprocess 1\n"));
    }
}

/// A tap by the console: `touch x y` and `release` before the UI serves it.
fn tap(script: &mut String, x: i32, y: i32) {
    script.push_str(&format!("remote 1 {x} {y}\nremote 2 -1 -1\nprocess 2\n"));
}

/// Application states that take the callbacks through their branches.
const PRESETS: [&str; 5] = [
    "",
    // No current trace, sweep paused, an interpolated calibration in use,
    // time domain with the minimum window, lever on the electrical delay.
    "poke current_trace -1\npoke sweep_mode 0\npoke cal_status 0x7ff\npoke props_mode 0x1cb\n\
     poke lever_mode 4\npoke power 2\npoke cal_power 1\npoke cal_points 51\npoke cal_f0 1000000\n\
     poke cal_f1 30000000\npoke slot_mask 0x15\npoke lastsave 2\npoke var_freq 12500\n\
     poke var_delay 0x3089705f\npoke cable 0x3fc00000\npoke rtc_out 1\npoke stored 1\n\
     poke vna_mode 0x7ef\npoke measure 3\npoke save_result 1\npoke band_mode 0\n",
    // An SWR trace on S21, markers 1 and 3 with marker 3 active, maximum window.
    "fill\ntrace 0 type 6\ntrace 0 channel 1\nmarker 0 enabled 0\nmarker 1 enabled 1\n\
     marker 1 index 30\nmarker 1 freq 270000000\nmarker 3 enabled 1\nmarker 3 index 70\n\
     marker 3 freq 630000000\npoke active_marker 3\npoke previous_marker 1\npoke props_mode 0x10\n\
     poke cal_status 0x10f\npoke measure 6\npoke band_mode 2\npoke slot_mask 0x7f\n\
     poke serial_speed 115200\npoke if_freq 8000\npoke bandwidth 39\n",
    // A Smith trace with an S21-only marker format, then a nano-unit type.
    "fill\ntrace 0 type 3\ntrace 0 smith 9\ntrace 1 type 3\ntrace 1 channel 1\ntrace 1 smith 10\n\
     poke current_trace 1\ntrace 2 type 18\npoke props_mode 0x0a\npoke active_marker -1\n\
     poke previous_marker -1\nmarker 0 enabled 0\npoke measure 7\npoke power 255\n\
     poke cal_status 0x0e1\n",
    // A capacitance trace (nano units) as the current one, one marker only.
    "fill\ntrace 2 type 19\ntrace 2 enabled 1\npoke current_trace 2\npoke previous_marker -1\n\
     poke props_mode 0x08\npoke vna_mode 0x2\npoke measure 1\npoke cal_status 0x00e\n",
];

/// A menu item that opens a screen which lasts until an input: the inputs
/// that end the screen, scheduled before the click that opens it. The push
/// that opens the screen is released and pushed again for a new click.
fn screen_inputs(callback_data: (&str, u8), calibration: [i16; 4]) -> String {
    let [x0, y0, x1, y1] = calibration;
    match callback_data {
        // The touch calibration: a touch of each of the two marks.
        ("menu_config_cb", 0) => format!(
            "at 100 touch {} {}\nat 300 untouch\nat 500 touch {} {}\nat 700 untouch\n",
            x0 + 40,
            y0 + 30,
            x1 - 50,
            y1 - 20
        ),
        // The touch test, the version screen and the brightness item.
        ("menu_config_cb", 1 | 2) | ("menu_brightness_acb", _) => {
            "at 200 buttons 0\nat 400 buttons 2\nat 600 buttons 0\n".to_owned()
        }
        _ => String::new(),
    }
}

/// The menu and the position of the button with a C callback and data.
fn find_button(bench: &Bench, callback: &str, data: u8) -> Option<(String, usize)> {
    menu_buttons(bench).into_iter().find_map(|(name, buttons)| {
        let position = buttons
            .iter()
            .position(|(c, d)| c == callback && *d == data)?;
        Some((name, position))
    })
}

/// The C callback name and data of each button of a menu, from the oracle
/// table dump, so the script can leave out the items of later milestones.
fn menu_buttons(bench: &Bench) -> Vec<(String, Vec<(String, u8)>)> {
    let output = Command::new(&bench.executable).output().unwrap();
    let mut menus: Vec<(String, Vec<(String, u8)>)> = Vec::new();
    for line in String::from_utf8(output.stdout).unwrap().lines() {
        let fields: Vec<&str> = line.split('\t').collect();
        if fields[0] != "walk" {
            continue;
        }
        let button = (fields[6].to_owned(), fields[4].parse().unwrap());
        match menus.last_mut() {
            Some((name, buttons)) if name == fields[1] => buttons.push(button),
            _ => menus.push((fields[1].to_owned(), vec![button])),
        }
    }
    menus
}

/// Every button of every menu, drawn and clicked with the lever, in each
/// application state of `PRESETS`. A keypad that opens is left by its first
/// key with an empty entry, which cancels.
#[test]
fn every_menu_item_matches_c() {
    // matrix: UI-NAV H,H4 [query,set,effect]
    // matrix: UI-TRACE H,H4 [query,set,effect]
    // matrix: UI-S11FMT H,H4 [query,set,effect]
    // matrix: UI-S21FMT H,H4 [query,set,effect]
    // matrix: UI-MARKERS H,H4 [query,set,effect]
    // matrix: UI-SMITH H,H4 [query,set,effect]
    // matrix: UI-STIMULUS H,H4 [query,set,effect]
    // matrix: UI-BW H,H4 [query,set,effect]
    // matrix: UI-TIME H,H4 [query,set,effect]
    // matrix: UI-CAL H,H4 [query,set,effect]
    // matrix: UI-SLOTS H,H4 [query,set,effect]
    // matrix: UI-MEASURE H,H4 [query,set]
    // matrix: MEAS-CABLE H,H4 [query,set]
    // matrix: MEAS-XTAL H,H4 [query,set]
    // matrix: UI-CONFIG H,H4 [query,set,effect]
    // matrix: UI-EXPERT H,H4 [query,set,effect]
    // matrix: UI-BRIGHT H4 [query,set]
    let _one = one_at_a_time();
    for (target, _, calibration) in BOARDS {
        let bench = Bench::new(target);
        let menus = menu_buttons(&bench);
        let mut reached = BTreeSet::new();
        for (preset, setup) in PRESETS.iter().enumerate() {
            for (name, buttons) in &menus {
                let mut script = String::new();
                for (position, (callback, data)) in buttons.iter().enumerate() {
                    // Each item starts from the state of the preset: an item
                    // before it may have reset what this one needs.
                    script += &format!(
                        "{setup}mode_normal\nset {name}\nmode_menu\npoke selection {position}\n"
                    );
                    script += &screen_inputs((callback, *data), calibration);
                    lever(&mut script, 2);
                }
                bench.check(
                    &format!("{target} preset {preset} {name}"),
                    &script,
                    &mut reached,
                );
            }
        }
        // Every stand-in that a menu item can call was called.
        assert_reached(
            target,
            &reached,
            &[
                "area",
                "band_mode",
                "battery",
                "cal_collect",
                "cal_done",
                "cells_behind_menu",
                "clear",
                "clear_config",
                "dfu",
                "eterm_defaults",
                "flip",
                "freq_offset",
                "group_delay",
                "bitmap",
                "load_properties",
                "marker_search",
                "marker_search_dir",
                "measure_mode",
                "release_sd",
                "redraw_after_flip",
                "reset_console",
                "rtc_toggle",
                "save_config",
                "save_slot",
                "serial_speed",
                "slot_range",
                "sleep",
                "synth_power",
                "system_reset",
                "text",
                "toggle_stored",
                "value",
            ],
        );
    }
}

/// The menus whose items depend on the type, the channel or the Smith format
/// of the current trace.
const TYPE_MENUS: [&str; 10] = [
    "menu_display",
    "menu_scale",
    "menu_formatS11",
    "menu_formatS21",
    "menu_format2",
    "menu_format3",
    "menu_format4",
    "menu_marker_s11smith",
    "menu_marker_s21smith",
    "menu_marker_ops",
];

/// Each trace type on each channel, and the Smith chart with each of its
/// marker formats: every button of the menus of `TYPE_MENUS`, drawn and
/// clicked with that trace as the current one.
#[test]
fn every_trace_type_matches_c() {
    // matrix: UI-TRACE H,H4 [query,set]
    // matrix: UI-S11FMT H,H4 [query,set]
    // matrix: UI-S21FMT H,H4 [query,set]
    // matrix: UI-SMITH H,H4 [query,set]
    let _one = one_at_a_time();
    for (target, _, _) in BOARDS {
        let bench = Bench::new(target);
        let menus = menu_buttons(&bench);
        let mut reached = BTreeSet::new();
        let types = bench.tables.has_value.len();
        let smith_formats = bench.tables.smith_names.len();
        assert_eq!((types, smith_formats), (30, 13), "{target}");
        let mut found_menus = 0;
        for kind in 0..types {
            // `TRC_SMITH` is type 3 (nanovna.h); the oracle prints its names.
            let formats = if kind == 3 { smith_formats } else { 1 };
            for channel in 0..2 {
                for smith in 0..formats {
                    let setup = format!(
                        "fill\ntrace 0 type {kind}\ntrace 0 channel {channel}\ntrace 0 smith {smith}\n\
                         poke current_trace 0\nmarker 1 enabled 1\npoke previous_marker 1\n"
                    );
                    let mut script = String::new();
                    found_menus = 0;
                    for (name, buttons) in &menus {
                        if !TYPE_MENUS.contains(&name.as_str()) {
                            continue;
                        }
                        found_menus += 1;
                        for position in 0..buttons.len() {
                            script += &format!(
                                "{setup}mode_normal\nset {name}\nmode_menu\npoke selection {position}\n"
                            );
                            lever(&mut script, 2);
                        }
                    }
                    bench.check(
                        &format!("{target} type {kind} channel {channel} smith {smith}"),
                        &script,
                        &mut reached,
                    );
                }
            }
        }
        assert_eq!(found_menus, TYPE_MENUS.len(), "{target}");
        assert_reached(
            target,
            &reached,
            &["group_delay", "value", "text", "bitmap"],
        );
    }
}

/// Each measurement mode and each band mode: every button of the menus that
/// hold an item which depends on one of them.
#[test]
fn every_measure_and_band_mode_matches_c() {
    // matrix: UI-MEASURE H,H4 [query,set]
    // matrix: MEAS-CABLE H,H4 [query,set]
    // matrix: MEAS-XTAL H,H4 [query,set]
    // matrix: UI-EXPERT H,H4 [query,set]
    let _one = one_at_a_time();
    const CALLBACKS: [&str; 3] = ["menu_measure_cb", "menu_measure_acb", "menu_band_sel_acb"];
    for (target, _, _) in BOARDS {
        let bench = Bench::new(target);
        let menus = menu_buttons(&bench);
        let mut reached = BTreeSet::new();
        let mut scripts = 0;
        // `MEASURE_END` is 8 (the rows of `menu_measure_list`, ui.c); the
        // band modes are the three names of `menu_band_sel_acb`.
        for measure in 0..8 {
            let setup = format!(
                "fill\npoke measure {measure}\npoke band_mode {}\n",
                measure % 3
            );
            for (name, buttons) in &menus {
                if !buttons
                    .iter()
                    .any(|(callback, _)| CALLBACKS.contains(&callback.as_str()))
                {
                    continue;
                }
                let mut script = String::new();
                for (position, _) in buttons.iter().enumerate() {
                    script += &format!(
                        "{setup}mode_normal\nset {name}\nmode_menu\npoke selection {position}\n"
                    );
                    lever(&mut script, 2);
                }
                bench.check(
                    &format!("{target} measure {measure} {name}"),
                    &script,
                    &mut reached,
                );
                scripts += 1;
            }
        }
        assert!(scripts >= 8 * 7, "{target}: {scripts} scripts");
        assert_reached(target, &reached, &["band_mode", "measure_mode"]);
    }
}

/// The default number of sweep points of a board, from the C state line.
fn default_points(bench: &Bench) -> i32 {
    let record = bench.c_record("state\n");
    let state = record.last().unwrap();
    let at = state
        .find(" pts=")
        .expect("the state line names the points")
        + 5;
    state[at..].split(' ').next().unwrap().parse().unwrap()
}

/// The index of the first line at or after `from` that is `line` and comes
/// directly after a line that starts with `after`.
fn line_after(record: &[String], from: usize, after: &str, line: &str) -> usize {
    (from.max(1)..record.len())
        .find(|&i| record[i] == line && record[i - 1].starts_with(after))
        .unwrap_or_else(|| panic!("no {line:?} after {after:?}"))
}

/// The lever over the plot (`ui_normal_lever`): the marker with its held
/// repeat, the two frequencies in both sweep notations with every branch of
/// the 1-2-5 step and every limit, the electrical delay, and the click.
#[test]
fn normal_lever_matches_c() {
    // matrix: UI-LEVER H,H4 [set,effect]
    // matrix: UI-MARKERS H,H4 [set,effect]
    // matrix: UI-STIMULUS H,H4 [set]
    // matrix: UI-TIME H,H4 [set]
    use vna_core::app::{
        FREQUENCY_MAX, FREQUENCY_MIN, LM_EDELAY, LM_FREQ_0, LM_FREQ_1, LM_MARKER, LM_SEARCH,
        props_mode,
    };
    let _one = one_at_a_time();
    for (target, _, _) in BOARDS {
        let bench = Bench::new(target);
        let mut reached = BTreeSet::new();
        let last = default_points(&bench) - 1;

        // The marker. The two directions are masks 1 and 4.
        let mut script = format!(
            "poke lever_mode {LM_MARKER}\nmarker 0 enabled 1\npoke active_marker 0\nstate\n"
        );
        for start in [2, last - 2] {
            for masks in [[1, 1, 1, 4, 5], [4, 4, 4, 1, 5]] {
                script += &format!("marker 0 index {start}\n");
                for mask in masks {
                    lever(&mut script, mask);
                }
            }
        }
        // Held: the step grows with the passes, up to and against each end.
        for start in [0, last / 2, last] {
            for mask in [1, 4] {
                script += &format!(
                    "marker 0 index {start}\nbuttons {mask}\nat 2600 buttons 0\nprocess 1\nprocess 1\n"
                );
            }
        }
        // Another marker is the active one.
        script += "marker 2 enabled 1\nmarker 2 index 7\npoke active_marker 2\n";
        lever(&mut script, 1);
        lever(&mut script, 4);
        // Without an active marker, and with one that is off, nothing moves
        // and the handler does not wait for the release.
        script += "poke active_marker -1\n";
        lever(&mut script, 1);
        script += "advance 100\npoke active_marker 0\nmarker 0 enabled 0\n";
        lever(&mut script, 4);
        script += "advance 100\nmarker 0 enabled 1\n";
        // A click opens the menu, with a direction or without.
        lever(&mut script, 2);
        script += "mode_normal\nbuttons 3\nat 60 buttons 0\nprocess 1\nprocess 1\nmode_normal\n";
        script += "buttons 6\nat 700 buttons 0\nprocess 1\nprocess 1\nmode_normal\n";
        // Lever modes without a handler in this build.
        for mode in [LM_SEARCH, LM_EDELAY + 1, 255] {
            script += &format!("poke lever_mode {mode}\n");
            lever(&mut script, 1);
            script += "advance 100\n";
        }
        // The display flipped: the two directions change places.
        script += &format!("poke vna_mode 0x90\npoke lever_mode {LM_MARKER}\nmarker 0 index 10\n");
        lever(&mut script, 1);
        lever(&mut script, 4);
        bench.check(&format!("{target} lever marker"), &script, &mut reached);
        assert_reached(target, &reached, &["redraw_marker", "sleep"]);

        // The frequencies. `step_round` takes a quarter of the span, so the
        // spans give it each decade and each side of its 1, 2 and 5 limits.
        let quarters = [
            0u32,
            1,
            2,
            3,
            4,
            5,
            6,
            9,
            10,
            11,
            19,
            20,
            21,
            49,
            50,
            51,
            99,
            100,
            101,
            341,
            6_791,
            10_942,
            399_999_999,
            400_000_000,
            400_000_001,
            (FREQUENCY_MAX - FREQUENCY_MIN) / 4,
        ];
        let mut ranges: Vec<(u32, u32)> = quarters
            .iter()
            .map(|quarter| (FREQUENCY_MIN, FREQUENCY_MIN + 4 * quarter))
            .collect();
        ranges.extend([
            (50_000, 900_000_000),
            (FREQUENCY_MIN, FREQUENCY_MAX),
            (FREQUENCY_MAX, FREQUENCY_MAX),
            (FREQUENCY_MAX - 3, FREQUENCY_MAX),
            (1_000_000_000, 1_000_010_000),
        ]);
        let mut script = String::new();
        let start_stop = 0;
        let centre_span = props_mode::TD_CENTER_SPAN;
        let step = |script: &mut String, mode: u16, lever_mode: u8, jog: u32, f0: u32, f1: u32| {
            for mask in [1, 4, 5] {
                *script += &format!(
                    "poke props_mode {mode}\npoke lever_mode {lever_mode}\npoke var_freq {jog}\n\
                     poke f0 {f0}\npoke f1 {f1}\n"
                );
                lever(script, mask);
            }
        };
        for lever_mode in [LM_FREQ_0, LM_FREQ_1] {
            // The jog steps: none, a usual one, one that passes each limit
            // from the range in use, and one above the highest frequency.
            for jog in [0, 12_500, 700, FREQUENCY_MAX - FREQUENCY_MIN, 3_000_000_000] {
                for &(f0, f1) in &ranges {
                    if jog != 0 && f1 - f0 > 40 && f1 != FREQUENCY_MAX && f0 != 50_000 {
                        continue;
                    }
                    step(&mut script, start_stop, lever_mode, jog, f0, f1);
                }
            }
        }
        // Centre and span. Without a jog step the span itself goes through
        // `step_round`: four times up, and down to the next step below.
        let spans = [
            0u32,
            1,
            2,
            3,
            4,
            5,
            6,
            10,
            11,
            20,
            21,
            50,
            51,
            100,
            101,
            341,
            6_791,
            10_942,
            123_456_789,
            400_000_000,
            499_999_999,
            500_000_000,
            500_000_001,
            1_600_000_000,
        ];
        for lever_mode in [LM_FREQ_0, LM_FREQ_1] {
            for jog in [0, 12_500, 2_100_000_000] {
                for span in spans {
                    let f0 = 1_000_000_000 - span / 2;
                    step(&mut script, centre_span, lever_mode, jog, f0, f0 + span);
                }
                step(
                    &mut script,
                    centre_span,
                    lever_mode,
                    jog,
                    FREQUENCY_MIN,
                    FREQUENCY_MAX,
                );
                step(
                    &mut script,
                    centre_span,
                    lever_mode,
                    jog,
                    FREQUENCY_MIN,
                    FREQUENCY_MIN + 8,
                );
            }
        }
        // A held lever changes the frequency once, at its release.
        script += &format!(
            "poke props_mode 0\npoke lever_mode {LM_FREQ_0}\npoke var_freq 0\npoke f0 50000\n\
             poke f1 900000000\nbuttons 1\nat 900 buttons 0\nprocess 1\nprocess 1\n"
        );
        bench.check(&format!("{target} lever frequency"), &script, &mut reached);

        // The electrical delay: a fifth of the value, or the jog step, on
        // the channel of the current trace.
        let mut script = format!("poke lever_mode {LM_EDELAY}\n");
        for trace in [
            "poke current_trace 0\ntrace 0 channel 0\n",
            "poke current_trace 0\ntrace 0 channel 1\n",
            "poke current_trace -1\n",
            "poke current_trace 1\ntrace 1 channel 1\n",
        ] {
            // 1 ns, -1 ns, zero, minus zero and 250 ps; jog steps of 0 and 100 ps.
            for delay in [0x3089_705fu32, 0xb089_705f, 0, 0x8000_0000, 0x2f89_705f] {
                for jog in [0u32, 0x2edb_e6ff] {
                    for mask in [1, 4, 5] {
                        script += &format!(
                            "{trace}poke edelay0 {delay}\npoke edelay1 {}\npoke var_delay {jog}\n",
                            delay ^ 0x8000_0000
                        );
                        lever(&mut script, mask);
                    }
                }
            }
        }
        script += "buttons 4\nat 900 buttons 0\nprocess 1\nprocess 1\n";
        bench.check(&format!("{target} lever delay"), &script, &mut reached);
    }
}

/// The touch panel over the plot (`ui_normal_touch`): a marker picked up and
/// dragged, the screenshot, the lever mode with its keypads, and the menu.
#[test]
fn normal_touch_matches_c() {
    // matrix: UI-TOUCH H,H4 [set,effect]
    // matrix: UI-REMOTE H,H4 [set]
    // matrix: UI-MARKERS H,H4 [set,effect]
    // matrix: UI-STIMULUS H,H4 [set]
    // matrix: UI-TIME H,H4 [set]
    use vna_core::app::{LM_EDELAY, LM_FREQ_0, LM_FREQ_1, LM_MARKER, props_mode};
    let _one = one_at_a_time();
    for (target, board, calibration) in BOARDS {
        let bench = Bench::new(target);
        let mut reached = BTreeSet::new();
        let (width, height) = (board.lcd_width as i32, board.lcd_height as i32);
        let (ox, pickup) = (board.offset_x as i32, board.marker_pickup as i32);
        // Two traces with two markers. In the plot of the test hosts marker
        // 0 is at (40, 60) and (45, 100), marker 1 at (80, 60) and (85, 100).
        let setup = "mode_normal\ntrace 0 enabled 1\ntrace 1 enabled 1\ntrace 2 enabled 0\n\
                     trace 3 enabled 0\nmarker 0 enabled 1\nmarker 0 index 20\nmarker 1 enabled 1\n\
                     marker 1 index 40\nmarker 2 enabled 0\nmarker 3 enabled 0\npoke active_marker 0\n\
                     poke previous_marker -1\npoke current_trace 0\npoke sweep_mode 1\n";
        let panel = |x: i32, y: i32, flip: bool| {
            let (x, y) = if flip {
                (width - 1 - x, height - 1 - y)
            } else {
                (x, y)
            };
            format!(
                "{} {}",
                raw(x, calibration[0], calibration[2], board.lcd_width),
                raw(y, calibration[1], calibration[3], board.lcd_height)
            )
        };

        // A marker picked up and dragged by the console: along its trace,
        // away from it, back, and held in one place.
        let mut script = format!(
            "{setup}poke lever_mode {LM_FREQ_0}\npoke props_mode {}\nremote 1 {} 63\n\
             at 120 remote 1 {} 61\nat 300 remote 1 {} 200\nat 500 remote 1 {} 58\n\
             at 700 remote 2 -1 -1\nprocess 2\nprocess 2\n",
            props_mode::TD_MARKER_TRACK,
            ox + 42,
            ox + 60,
            ox + 60,
            ox + 7
        );
        // The extremes of the console's `touch` (`int16_t`, ui.c:401). C
        // subtracts `OFFSETX` in `int`. The pickup gives the result to a
        // parameter of `int16_t` (nanovna.h:1123), so it wraps there; the
        // drag gives it to `search_nearest_index` as `int` (plot.c:1058).
        // One axis at a time: with both at an extreme, the sum of
        // plot.c:1055 overflows `int`, which has no defined result.
        for (x, y) in [
            (-32768, 61),
            (ox - 32769, 61),
            (ox - 32768, 61),
            (32767, 61),
            (ox + 40, -32768),
            (ox + 40, 32767),
        ] {
            script += setup;
            tap(&mut script, x, y);
            script += "process 2\nmode_normal\n";
        }
        script += &format!(
            "{setup}remote 1 {} 63\nat 120 remote 1 -32768 61\nat 240 remote 1 32767 61\n\
             at 360 remote 1 {} -32768\nat 480 remote 1 {} 32767\nat 600 remote 1 {} 61\n\
             at 800 remote 2 -1 -1\nprocess 2\nprocess 2\n",
            ox + 42,
            ox + 60,
            ox + 60,
            ox + 60
        );
        // The nearest marker is another one, on the second trace.
        script += &format!(
            "{setup}remote 1 {} 103\nat 150 remote 1 {} 99\nat 400 remote 2 -1 -1\nprocess 2\nprocess 2\n",
            ox + 86,
            ox + 120
        );
        // Two markers at the same distance: the first one is taken.
        script += &format!("{setup}marker 1 index 22\n");
        tap(&mut script, ox + 42, 65);
        script += "process 2\n";
        // The pickup distance is a strict limit, in each direction.
        for (dx, dy) in [
            (pickup, 0),
            (pickup - 1, 0),
            (0, -pickup),
            (0, 1 - pickup),
            (-pickup, 0),
        ] {
            script += &format!("{setup}marker 1 enabled 0\n");
            tap(&mut script, ox + 40 + dx, 60 + dy);
            script += "process 2\nmode_normal\n";
        }
        // No marker is on, and the first trace is off.
        script += &format!("{setup}marker 0 enabled 0\nmarker 1 enabled 0\n");
        tap(&mut script, ox + 41, 61);
        script += &format!("process 2\n{setup}trace 0 enabled 0\n");
        tap(&mut script, ox + 41, 61);
        script += "process 2\nmode_normal\n";
        // The panel, with the display normal and flipped: picked up, dragged
        // and released; and a touch that ends before the drag loop reads it.
        for flip in [false, true] {
            script += &format!("{setup}poke vna_mode {}\n", if flip { 0x90 } else { 0x10 });
            script += &format!(
                "touch {}\nat 200 touch {}\nat 380 touch {}\nat 600 untouch\nprocess 2\nprocess 2\n",
                panel(ox + 43, 58, flip),
                panel(ox + 90, 64, flip),
                panel(ox + 90, 150, flip)
            );
            script += &format!(
                "{setup}touch {}\nat 3 untouch\nprocess 2\nprocess 2\n",
                panel(ox + 84, 97, flip)
            );
        }
        script += "poke vna_mode 0x10\n";
        bench.check(&format!("{target} touch marker"), &script, &mut reached);
        assert_reached(
            target,
            &reached,
            &["distance", "nearest", "redraw_marker", "sleep", "adc"],
        );

        // Negative control: the drag without the wait of a pass that moved
        // the marker is found at that pass.
        let c = bench.c_record(&script);
        let mut rust = bench.rust_record(&script, Fault::None);
        assert_eq!(first_difference(&c, &rust), None);
        let wait = line_after(&rust, 0, "redraw_marker", "sleep 1");
        rust.remove(wait);
        assert_eq!(first_difference(&c, &rust), Some(wait), "{target}");

        // The frequency line: a screenshot between the two frequencies, the
        // lever mode on each of them, and the limits of the three areas.
        let (grid, x2, x3) = (
            board.grid_height as i32,
            board.frequencies_x2 as i32,
            board.frequencies_x3 as i32,
        );
        let mut script = String::new();
        for (mode, sweep) in [(0x10, 1), (0x11, 1), (0x11, 0)] {
            for (x, y) in [
                (x3 - 1, grid),
                (x3, grid),
                (x3, grid - 1),
                ((x2 + x3) / 2, grid + 3),
                (x2, grid),
                (x2 + 1, grid),
                (x3 - 1, grid + 1),
                (x2 + 1, grid + 1),
                (x2, height - 1),
            ] {
                script += &format!(
                    "{setup}poke vna_mode {mode}\npoke sweep_mode {sweep}\npoke lever_mode {LM_MARKER}\n"
                );
                tap(&mut script, x, y);
                script += "process 2\n";
            }
        }
        // The lever mode: the first touch gives the lever to a value, the
        // second opens its keypad. Frequency and time domain, both sweep
        // notations, with an electrical delay and without one.
        for mode in [
            0,
            props_mode::TD_CENTER_SPAN,
            props_mode::DOMAIN_TIME,
            props_mode::DOMAIN_TIME | props_mode::TD_CENTER_SPAN,
        ] {
            for delay in [0u32, 0x3089_705f] {
                for (x, y) in [
                    (x3 - 2, grid + 2),
                    (x2 + 2, grid + 2),
                    (5, 10),
                    (width - 5, 10),
                    (width / 2 - 1, 29),
                    (width / 2, 29),
                    (width / 2 - 1, 30),
                ] {
                    for lever_mode in [LM_MARKER, LM_FREQ_0, LM_FREQ_1, LM_EDELAY] {
                        script += &format!(
                            "{setup}marker 0 enabled 0\nmarker 1 enabled 0\npoke props_mode {mode}\n\
                             poke edelay0 {delay}\npoke lever_mode {lever_mode}\npoke vna_mode 0x10\n"
                        );
                        tap(&mut script, x, y);
                        script += "process 2\n";
                        tap(&mut script, x, y);
                        script += "process 2\n";
                    }
                }
            }
        }
        // Anywhere else: the menu, after the release. By the console, also
        // while a console command waits for the UI, and by the panel with
        // the display normal and flipped.
        script += setup;
        tap(&mut script, ox + 150, 150);
        script += &format!("process 2\n{setup}poke sweep_mode 0x81\n");
        tap(&mut script, ox + 150, 150);
        script += "process 2\npoke sweep_mode 1\n";
        for flip in [false, true] {
            script += &format!("{setup}poke vna_mode {}\n", if flip { 0x90 } else { 0x10 });
            script += &format!(
                "touch {}\nat 300 untouch\nprocess 2\nprocess 2\n",
                panel(ox + 150, 150, flip)
            );
            script += &format!(
                "{setup}touch {}\nat 300 untouch\nprocess 2\nprocess 2\n",
                panel(x3 - 3, grid + 3, flip)
            );
        }
        bench.check(&format!("{target} touch areas"), &script, &mut reached);
        assert_reached(target, &reached, &["release_sd", "digit", "area", "claim"]);
    }
}

/// The screens: touch calibration, touch test, version and, on the H4, the
/// brightness. The DFU screen is an item of `every_menu_item_matches_c`.
#[test]
fn screens_match_c() {
    // matrix: UI-LEVER H,H4 [set]
    // matrix: UI-TOUCH H,H4 [set,effect]
    // matrix: UI-REMOTE H,H4 [set]
    // matrix: UI-CONFIG H,H4 [query,set,effect]
    // matrix: UI-BRIGHT H4 [query,set,effect]
    // matrix: BRD-LCD-H4 H4 [query,set,effect]
    let _one = one_at_a_time();
    for (target, board, calibration) in BOARDS {
        let bench = Bench::new(target);
        let mut reached = BTreeSet::new();
        let (width, height) = (board.lcd_width as i32, board.lcd_height as i32);
        let panel = |x: i32, y: i32| {
            format!(
                "{} {}",
                raw(x, calibration[0], calibration[2], board.lcd_width),
                raw(y, calibration[1], calibration[3], board.lcd_height)
            )
        };

        // The touch calibration, as the console command starts it: by the
        // panel with the display normal and flipped, and by the console.
        for (name, flip, inputs) in [
            (
                "panel",
                false,
                "at 100 touch 611 702\nat 300 untouch\nat 500 touch 3312 3207\nat 700 untouch\n",
            ),
            (
                "panel flipped",
                true,
                "at 100 touch 3312 3207\nat 250 touch 3300 3200\nat 300 untouch\nat 500 touch 611 702\n\
                 at 700 untouch\n",
            ),
            (
                "console",
                false,
                "at 100 remote 1 33 44\nat 200 remote 2 -1 -1\nat 300 remote 1 280 200\n\
                 at 400 remote 2 -1 -1\n",
            ),
        ] {
            let mut script = String::from("state\n");
            if flip {
                script += "poke vna_mode 0x90\n";
            }
            script += inputs;
            // A touch with the new calibration follows.
            script += &format!(
                "touchcal\ntouch {}\nat 200 untouch\nprocess 2\nprocess 2\n",
                panel(100, 100)
            );
            bench.check(
                &format!("{target} touch calibration {name}"),
                &script,
                &mut reached,
            );
        }
        assert_reached(target, &reached, &["clear", "bitmap", "text", "adc"]);

        // The touch test: lines of a drag by the panel and by the console, a
        // click that comes during a drag and is not seen, and the click
        // that ends the test.
        let mut script = String::new();
        for flip in [false, true] {
            script += &format!("poke vna_mode {}\n", if flip { 0x90 } else { 0x10 });
            script += &format!(
                "at 100 touch {}\nat 260 touch {}\nat 420 touch {}\nat 600 untouch\n\
                 at 800 touch {}\nat 860 buttons 2\nat 930 buttons 0\nat 1000 untouch\n\
                 at 1200 remote 1 50 60\nat 1400 remote 1 80 90\nat 1600 remote 2 -1 -1\n\
                 at 1800 buttons 2\nat 1900 buttons 0\ntouchtest\n",
                panel(40, 50),
                panel(120, 90),
                panel(width - 30, height - 40),
                panel(10, 10)
            );
        }
        // A click with no touch before it, and a direction, which is no click.
        script +=
            "at 100 buttons 1\nat 200 buttons 0\nat 300 buttons 2\nat 400 buttons 0\ntouchtest\n";
        bench.check(&format!("{target} touch test"), &script, &mut reached);
        assert_reached(target, &reached, &["line"]);

        // Negative control: the outer loop of the touch test without the
        // wait of one pass is found at that pass.
        let c = bench.c_record(&script);
        let mut rust = bench.rust_record(&script, Fault::None);
        assert_eq!(first_difference(&c, &rust), None);
        let start = rust
            .iter()
            .position(|line| line.ends_with("touchtest"))
            .unwrap();
        let wait = (start..rust.len()).find(|&i| rust[i] == "sleep 1").unwrap();
        rust.remove(wait);
        assert_eq!(first_difference(&c, &rust), Some(wait), "{target}");

        // The version screen, from its menu item: the clock and the battery
        // about three times a second, until a click, a touch of the panel
        // or a touch by the console.
        let (menu, position) = find_button(&bench, "menu_config_cb", 2).unwrap();
        let open = format!("mode_normal\nset {menu}\nmode_menu\npoke selection {position}\n");
        let mut script = String::new();
        for (pokes, inputs, after) in [
            (
                "",
                "at 200 buttons 0\nat 1100 buttons 2\nat 1200 buttons 0\n".to_owned(),
                "",
            ),
            (
                "poke bdcr 0x100\npoke vbat_mv -5\npoke rtc_tr 0x235959\npoke rtc_dr 0x99f231\n\
                 poke xtal 26000123\n",
                format!("at 700 touch {}\nat 900 untouch\n", panel(100, 100)),
                "advance 300\nprocess 2\n",
            ),
            (
                "poke bdcr 0x200\npoke vbat_mv 32767\npoke rtc_tr 0\npoke rtc_dr 0x2101\n",
                "at 500 remote 1 10 10\nat 600 remote 2 -1 -1\n".to_owned(),
                "advance 300\nprocess 2\n",
            ),
            (
                "poke bdcr 0x300\npoke vbat_mv 999\npoke vna_mode 0x90\n",
                "at 200 buttons 0\nat 250 buttons 2\nat 300 buttons 0\n".to_owned(),
                "",
            ),
        ] {
            script += pokes;
            script += &open;
            script += &inputs;
            lever(&mut script, 2);
            script += after;
        }
        bench.check(&format!("{target} version"), &script, &mut reached);
        assert_reached(target, &reached, &["battery", "textsize"]);

        // `lcd_setBrightness`, as the start-up of the H4 image calls it.
        let mut script = String::new();
        for percent in [0, 1, 50, 99, 100, 255] {
            script += &format!("brightness {percent}\n");
        }
        // The brightness item of the H4 menu: steps in both directions, a
        // held lever to each end, both directions at once, and the click
        // that ends it.
        let item = find_button(&bench, "menu_brightness_acb", 0);
        assert_eq!(item.is_some(), board.h4, "{target}");
        if let Some((menu, position)) = &item {
            for (start, inputs) in [
                (
                    95,
                    "at 300 buttons 1\nat 360 buttons 0\nat 700 buttons 1\nat 760 buttons 0\n\
                      at 1100 buttons 4\nat 1160 buttons 0\nat 1500 buttons 2\nat 1600 buttons 0\n",
                ),
                (
                    10,
                    "at 300 buttons 4\nat 2200 buttons 0\nat 2600 buttons 1\nat 6000 buttons 0\n\
                      at 6400 buttons 5\nat 6460 buttons 0\nat 6800 buttons 2\nat 6900 buttons 0\n",
                ),
                (0, "at 300 buttons 2\nat 400 buttons 0\n"),
            ] {
                script += &format!(
                    "poke brightness {start}\nmode_normal\nset {menu}\nmode_menu\npoke selection {position}\n\
                     at 200 buttons 0\n{inputs}"
                );
                lever(&mut script, 2);
            }
        }
        bench.check(&format!("{target} brightness"), &script, &mut reached);
        if board.h4 {
            assert_reached(target, &reached, &["backlight"]);
            // Negative control: the outer loop of the brightness item
            // without the wait of one pass is found at that pass.
            let c = bench.c_record(&script);
            let mut rust = bench.rust_record(&script, Fault::None);
            assert_eq!(first_difference(&c, &rust), None);
            let wait = rust.iter().position(|line| line == "sleep 1").unwrap();
            rust.remove(wait);
            assert_eq!(first_difference(&c, &rust), Some(wait), "{target}");
            brightness_click_ends_the_steps(&bench, target, item.as_ref().unwrap(), &mut reached);
        } else {
            assert!(!reached.contains("backlight"), "{target}");
        }
    }
}

/// The H4 brightness item uses `input::btn_wait_step` (lead, 2026-12-08;
/// COMPAT `compat-lever-rule-long-tick`): its step loop ends at a click event
/// with the push stored only when `dt >= 500 ms`, returning to the outer loop
/// where a later step or click works normally.
///
/// Every path that ends in C is compared with C to its end (including a
/// way-out at sample 2 before 500 ms and a push while a direction is held).
/// Paths that never end in C (push+direction released with no way-out, and a
/// long push with the push stored) are checked in the port alone.
fn brightness_click_ends_the_steps(
    bench: &Bench,
    target: &str,
    item: &(String, usize),
    reached: &mut BTreeSet<String>,
) {
    let (menu, position) = item;
    // The click on the menu item opens the screen; its push is released
    // after 200 ms, and `inputs` come while the screen is open.
    let script = |inputs: &str| {
        let mut script = format!(
            "poke brightness 50\nmode_normal\nset {menu}\nmode_menu\npoke selection {position}\n\
             at 200 buttons 0\n{inputs}"
        );
        lever(&mut script, 2);
        script
    };
    // The port alone: without a way out these scripts have no end in C.
    let port = |inputs: &str| bench.rust_record(&script(inputs), Fault::None);
    let shown = |record: &[String]| {
        let steps = record.iter().filter(|line| line.starts_with("backlight "));
        steps.count()
    };
    // The item is closed (normal mode) and the stored value is `value`.
    let closed = |record: &[String], value: u8| {
        let last = record.last().unwrap();
        assert!(last.starts_with("state mode=0 "), "{target}: {last}");
        assert!(last.contains(&format!(" br={value} ")), "{target}: {last}");
    };

    // Push and down in one sample, released 60 ms later, then C's way out at
    // pass 2 (~410 ms < 500 ms): push down again with the other direction
    // gives zero in C and in the port, and a click closes the item. Equal to
    // C to its end.
    let inputs = "at 300 buttons 3\nat 360 buttons 0\n";
    let way_out = "at 700 buttons 6\nat 760 buttons 0\nat 1100 buttons 2\nat 1200 buttons 0\n";
    bench.check(
        &format!("{target} brightness way out"),
        &script(&format!("{inputs}{way_out}")),
        reached,
    );

    // Push kept down while the direction is released or changed before 500 ms:
    // C reads every 10 ms while the contacts match the stored state and returns
    // zero at the first read that sees the direction change (dt < 500 ms).
    for (label, change) in [
        ("push kept down, direction released", 2),
        ("push kept down, direction changed", 6),
    ] {
        bench.check(
            &format!("{target} brightness {label}"),
            &script(&format!(
                "at 300 buttons 3\nat 600 buttons {change}\nat 700 buttons 0\n\
                 at 1100 buttons 2\nat 1200 buttons 0\n"
            )),
            reached,
        );
    }

    // L5 read-based way out: released at 360 ms, same contacts (3) pressed
    // again at 600 ms so pass 2 re-enters the 10 ms read loop inside
    // `btn_wait_release`, then direction released at 750 ms (dt ~ 440 ms < 500
    // ms, between pass boundaries). Equal to C to its end.
    bench.check(
        &format!("{target} brightness way out via 10 ms read"),
        &script(
            "at 300 buttons 3\nat 360 buttons 0\nat 600 buttons 3\nat 750 buttons 2\n\
             at 850 buttons 0\nat 1200 buttons 2\nat 1300 buttons 0\n",
        ),
        reached,
    );

    // Without a way out C never ends. The port repeats until the first sample
    // with dt >= 500 ms (pass 3, ~620 ms), leaves the step loop back to the
    // outer loop, and closes on the click at 1100 ms with the stepped value.
    // R47 LOW-2 (b): `button_down_ticks` is unchanged at the exit, so the
    // outer loop's immediate `btn_check` after `IDLE_WAIT` takes zero `sleep 2`
    // debounce waits (two consecutive `sleep 1` lines after the last `sleep 10`).
    let rust = port(&format!("{inputs}at 1100 buttons 2\nat 1200 buttons 0\n"));
    assert_eq!(shown(&rust), 3, "{target}: passes until dt >= 500 ms");
    let last_sleep10 = rust.iter().rposition(|line| line == "sleep 10").unwrap();
    assert_eq!(
        &rust[last_sleep10 + 1..=last_sleep10 + 2],
        ["sleep 1", "sleep 1"],
        "{target}: no debounce waits in outer btn_check right after exit"
    );
    closed(&rust, 45);

    // Push and up stay down for more than 500 ms (long push with push stored).
    // The long-push event does not end the step loop; the first click event
    // after the release at 1500 ms does, and the click at 1900 ms closes it.
    let rust = port("at 300 buttons 6\nat 1500 buttons 0\nat 1900 buttons 2\nat 2000 buttons 0\n");
    assert_eq!(
        shown(&rust),
        5,
        "{target}: passes while held and at release"
    );
    closed(&rust, 55);

    // R47 LOW-2 (a): push released while up stays down after 500 ms (no end
    // in C). Must exit the step loop at the first read after 1500 ms when the
    // push opens, not wait until up is released at 2500 ms.
    let rust = port(
        "at 300 buttons 6\nat 1500 buttons 4\nat 2500 buttons 0\n\
         at 2900 buttons 2\nat 3000 buttons 0\n",
    );
    assert_eq!(
        shown(&rust),
        5,
        "{target}: exits step loop on push release while direction stays down"
    );
    closed(&rust, 55);

    // A push that comes while a direction is held leaves no push in the
    // stored state, and this path is as in C to its end: passes without a
    // step while the push is down, then the steps of the held direction go
    // on, and the item is open until the click at the end.
    let held_push = script(
        "at 300 buttons 1\nat 400 buttons 3\nat 600 buttons 1\nat 1500 buttons 0\n\
         at 1900 buttons 2\nat 2000 buttons 0\n",
    );
    bench.check(
        &format!("{target} brightness push while held"),
        &held_push,
        reached,
    );
    let rust = bench.rust_record(&held_push, Fault::None);
    assert!(shown(&rust) > 4, "{target}: the steps go on after the push");
    let last = rust.last().unwrap();
    assert!(last.starts_with("state mode=0 "), "{target}: {last}");
}

/// The value of one field of a state line: `sel` for `sel=3`, `M0` for the
/// word after `M0`.
fn field<'a>(state: &'a str, key: &str) -> &'a str {
    let words: Vec<&str> = state.split(' ').collect();
    for (i, word) in words.iter().enumerate() {
        if let Some(value) = word
            .strip_prefix(key)
            .and_then(|rest| rest.strip_prefix('='))
        {
            return value;
        }
        if *word == key {
            return words[i + 1];
        }
    }
    panic!("no field {key} in {state}");
}

/// The one place where the port leaves ui.c on purpose (lead, 2026-12-08;
/// COMPAT `compat-lever-rule-long-tick`): every step loop over the lever ends
/// at the first click event with the push stored whose `dt`, counted from the
/// lever sample that began the loop (`btn_check`, ui.c:272), is 500 ms or more
/// (`input::btn_wait_step`).
///
/// `btn_wait_release` gives the click event when the push differs from the
/// stored lever state, and `DOWN_LONG` when the push is down at `dt >= 500 ms`,
/// storing nothing in either case (ui.c:297-300). With the push in the stored
/// state, C can return zero only while `dt < 500 ms` (push down, kept or
/// pressed again, with a changed direction); once `dt >= 500 ms`, no caller
/// acts on `CLICK` or `DOWN_LONG` and the loop never ends: the menu
/// (ui.c:3091-3102), the keypad (ui.c:3778-3787), the marker lever
/// (ui.c:3816-3823), the waits of the frequency lever (ui.c:3865-3879) and of
/// the delay lever (ui.c:3897), and the file browser
/// (vna_modules/vna_browser.c:348-357).
///
/// For each loop: plain step, way-out before 500 ms (push kept down or pressed
/// again, including mid-pass 10 ms reads), and push-while-held are compared
/// with C to the end; port-only scripts check the release without a way-out, a
/// long push (700 ms) with the push stored, releasing the push while the
/// direction stays down after 500 ms, and an immediate next `btn_check`
/// confirming `button_down_ticks` is unchanged at the exit, pinning step
/// fields, `lb` (stored lever contacts), and exact `sleep 10` / `sleep 2`
/// counts. Menu boundary cases at 455 ms (C ends) and 465 ms (C never ends)
/// are checked on both boards.
#[test]
fn step_loops_end_at_the_release_of_the_push() {
    // matrix: UI-LEVER H,H4 [set]
    // matrix: SD-BROWSER H,H4 [set]
    use vna_core::app::{LM_EDELAY, LM_FREQ_0, LM_MARKER};
    let _one = one_at_a_time();
    // A click with the push released again, and the same click with the
    // push still down when the next line runs.
    let released = "buttons 2\nprocess 1\nbuttons 0\nprocess 1\n";
    let held = "buttons 2\nprocess 1\n";
    let sleep10 = |record: &[String]| record.iter().filter(|line| *line == "sleep 10").count();
    let sleep2 = |record: &[String]| record.iter().filter(|line| *line == "sleep 2").count();
    // The plot with a lever mode. The click on a selection past the last
    // item closes the menu (ui.c:3084).
    let plot = |mode: u8| {
        format!(
            "mode_normal\npoke lever_mode {mode}\nmarker 0 enabled 1\npoke active_marker 0\n\
             poke edelay0 0x3089705f\nmode_menu\npoke selection 99\n"
        )
    };
    // Name, the lines up to the click, whether a click comes before the
    // lever sample, the contacts of that sample without the push, expected
    // `sleep 10` counts for the short release (100 ms) and long push (700 ms)
    // port-only scripts, and the fields of the state that the step sets.
    let loops: [(&str, String, bool, u8, usize, usize, &[&str]); 6] = [
        (
            "menu",
            "mode_menu\npoke selection 1\n".to_owned(),
            true,
            1,
            5,
            43,
            &["mode", "level", "menu", "sel"],
        ),
        (
            "keypad, push and direction in one sample",
            "keypad 0\n".to_owned(),
            false,
            1,
            5,
            43,
            &["mode", "km", "sel", "kp"],
        ),
        (
            "keypad",
            "keypad 0\npoke selection 2\n".to_owned(),
            true,
            4,
            5,
            43,
            &["mode", "km", "sel", "kp"],
        ),
        (
            "marker lever",
            plot(LM_MARKER),
            true,
            4,
            51,
            68,
            &["mode", "M0"],
        ),
        (
            "frequency lever",
            plot(LM_FREQ_0),
            true,
            4,
            51,
            68,
            &["mode", "f0", "f1"],
        ),
        (
            "delay lever",
            plot(LM_EDELAY),
            true,
            4,
            51,
            68,
            &["mode", "ed"],
        ),
    ];
    for (target, _, _) in BOARDS {
        let bench = Bench::new(target);
        let menus = menu_buttons(&bench);
        // Open the browser with five files without entering any step loop
        // (zero `sleep 10` waits).
        let open_browser = format!(
            "poke card 1\npoke card_files 5\n{}{released}",
            menu_item(&menus, "menu_sdcard_browse_cb", 0)
        );
        let all_loops: Vec<(&str, String, bool, u8, usize, usize, &[&str])> = loops
            .iter()
            .cloned()
            .chain([
                (
                    "browser, push and direction in one sample",
                    open_browser.clone(),
                    false,
                    1,
                    5,
                    43,
                    &["mode", "sel", "pg", "ff"][..],
                ),
                (
                    "browser",
                    format!("{open_browser}poke selection 3\n"),
                    true,
                    4,
                    5,
                    43,
                    &["mode", "sel", "pg", "ff"][..],
                ),
            ])
            .collect();
        let mut reached = BTreeSet::new();
        let mut menu_plain = None;
        for (name, set_up, click, direction, short_waits, long_waits, fields) in &all_loops {
            let label = format!("{target} {name}");
            let pushed = direction | 2;
            let other = (direction ^ 5) | 2;
            let (with_push, without_push) = if *click {
                (format!("{set_up}{held}"), format!("{set_up}{released}"))
            } else {
                (set_up.clone(), set_up.clone())
            };

            // Part 1: one step without the push: the state that the loop must leave.
            let plain_script =
                format!("{without_push}buttons {direction}\nat 100 buttons 0\nprocess 1\nstate\n");
            bench.check(&format!("{label} step"), &plain_script, &mut reached);
            let plain = bench.rust_record(&plain_script, Fault::None);
            let expected = plain.last().unwrap();
            if *name == "menu" {
                menu_plain = Some(expected.clone());
            }

            // Part 2: the lever sample stores the push with the direction, both
            // are released 100 ms later, and at 150 ms (< 500 ms) the push is
            // down again with the other direction. C returns zero and ends; the
            // port matches C line for line to the end.
            let inputs = format!("{with_push}buttons {pushed}\nat 100 buttons 0\n");
            bench.check(
                &format!("{label} way out"),
                &format!("{inputs}at 150 buttons {other}\nat 400 buttons 0\nprocess 1\nstate\n"),
                &mut reached,
            );

            // R41 extension (L5): push kept down while the direction is
            // released or switched to the other direction before 500 ms, plus
            // releasing and pressing the same contacts again to re-enter the
            // 10 ms read loop inside `btn_wait_release` before releasing the
            // direction at 260 ms (mid-pass, dt < 500 ms). All equal C to the
            // end.
            bench.check(
                &format!("{label} push kept down, direction released"),
                &format!(
                    "{with_push}buttons {pushed}\nat 60 buttons 2\nat 400 buttons 0\nprocess 1\nstate\n"
                ),
                &mut reached,
            );
            bench.check(
                &format!("{label} push kept down, direction changed"),
                &format!(
                    "{with_push}buttons {pushed}\nat 60 buttons {other}\nat 400 buttons 0\nprocess 1\nstate\n"
                ),
                &mut reached,
            );
            bench.check(
                &format!("{label} way out via 10 ms read"),
                &format!(
                    "{inputs}at 150 buttons {pushed}\nat 260 buttons 2\nat 400 buttons 0\nprocess 1\nstate\n"
                ),
                &mut reached,
            );

            // Part 3: the port alone without a way out (no end in C). Ends at
            // the exact first sample with dt >= 500 ms, preserving step fields
            // and leaving `lb` at the pushed contacts.
            let alone = bench.rust_record(&format!("{inputs}process 1\nstate\n"), Fault::None);
            let state = alone.last().unwrap();
            for key in *fields {
                assert_eq!(field(state, key), field(expected, key), "{label}: {key}");
            }
            assert_eq!(field(state, "lb"), pushed.to_string(), "{label}: lb");
            assert_eq!(sleep10(&alone), *short_waits, "{label}: short waits");

            // L1: long push (700 ms) with the push stored (no end in C). Must
            // not end on `DOWN_LONG` while the push is still down; ends at the
            // first click event after release at 700 ms.
            let long = bench.rust_record(
                &format!("{with_push}buttons {pushed}\nat 700 buttons 0\nprocess 1\nstate\n"),
                Fault::None,
            );
            let state = long.last().unwrap();
            for key in *fields {
                assert_eq!(
                    field(state, key),
                    field(expected, key),
                    "{label} long: {key}"
                );
            }
            assert_eq!(field(state, "lb"), pushed.to_string(), "{label} long: lb");
            assert_eq!(sleep10(&long), *long_waits, "{label} long: waits");

            // R47 LOW-2 (a): push released while the direction stays down
            // after 500 ms (no end in C). Must exit at the first read after
            // 700 ms when the push opens, not wait until 1200 ms.
            let dir_kept = bench.rust_record(
                &format!(
                    "{with_push}buttons {pushed}\nat 700 buttons {direction}\n\
                     at 1200 buttons 0\nprocess 1\nstate\n"
                ),
                Fault::None,
            );
            let state = dir_kept.last().unwrap();
            for key in *fields {
                assert_eq!(
                    field(state, key),
                    field(expected, key),
                    "{label} dir kept: {key}"
                );
            }
            assert_eq!(
                field(state, "lb"),
                pushed.to_string(),
                "{label} dir kept: lb"
            );
            assert_eq!(sleep10(&dir_kept), *long_waits, "{label} dir kept: waits");

            // R47 LOW-2 (b): `button_down_ticks` is unchanged at the port-only
            // exit, so an immediate next `process 1` enters `btn_check` with
            // `dt >= 500 ms > DEBOUNCE_TICKS` and emits zero `sleep 2` waits
            // while updating `lb` to 0.
            let after_exit = bench.rust_record(
                &format!("{inputs}process 1\nprocess 1\nstate\n"),
                Fault::None,
            );
            assert_eq!(
                sleep2(&after_exit),
                sleep2(&alone),
                "{label} after exit: no debounce waits"
            );
            let state = after_exit.last().unwrap();
            assert_eq!(field(state, "lb"), "0", "{label} after exit: lb");

            // Part 4: a push that comes while the direction is held leaves no
            // push in the stored state: C to the end.
            let script = format!(
                "{without_push}buttons {direction}\nat 150 buttons {pushed}\nat 300 buttons {direction}\n\
                 at 900 buttons 0\nprocess 1\nstate\n"
            );
            bench.check(&format!("{label} push while held"), &script, &mut reached);
        }

        // Menu boundary cases around dt = 500 ms: the fourth pass samples at
        // 484 ms (dt = 430 ms < 500 ms), so the other direction at 455 ms
        // (t = 477 ms) still ends in C and the port matches C to the end; from
        // 465 ms (t = 487 ms) pass 5 samples at dt = 540 ms >= 500 ms so C
        // never ends, while the port sees `DOWN_LONG` at pass 5 and ends on
        // the release at pass 6.
        let menu_base = format!("mode_menu\npoke selection 1\n{held}buttons 3\nat 100 buttons 0\n");
        bench.check(
            &format!("{target} menu way out at 455 ms"),
            &format!("{menu_base}at 455 buttons 6\nat 600 buttons 0\nprocess 1\nstate\n"),
            &mut reached,
        );
        let late = bench.rust_record(
            &format!("{menu_base}at 465 buttons 6\nat 600 buttons 0\nprocess 1\nstate\n"),
            Fault::None,
        );
        let late_state = late.last().unwrap();
        let expected_menu = menu_plain.as_deref().unwrap();
        for key in ["mode", "level", "menu", "sel"] {
            assert_eq!(
                field(late_state, key),
                field(expected_menu, key),
                "{target} menu 465 ms: {key}"
            );
        }
        assert_eq!(field(late_state, "lb"), "3", "{target} menu 465 ms: lb");
        assert_eq!(sleep10(&late), 6, "{target} menu 465 ms: waits");

        // Push and direction in one sample is a click for the menu
        // (ui.c:3083), with an end in C.
        bench.check(
            &format!("{target} menu, push and direction in one sample"),
            "mode_menu\npoke selection 1\nbuttons 3\nat 100 buttons 0\nprocess 1\nstate\n",
            &mut reached,
        );
        assert_reached(
            target,
            &reached,
            &["sleep", "area", "cells_behind_menu", "redraw_marker"],
        );
    }
}

/// The lever in a menu: steps, held repeat, leaving past either end, a long
/// push, and the swap of the two directions under a flipped display.
#[test]
fn menu_lever_matches_c() {
    // matrix: UI-NAV H,H4 [set,effect]
    // matrix: UI-LEVER H,H4 [set,effect]
    let _one = one_at_a_time();
    for (target, _, _) in BOARDS {
        let bench = Bench::new(target);
        // A step up from the first button leaves the menu.
        let mut script = String::from("set menu_stimulus\nmode_menu\n");
        lever(&mut script, 1);
        // Down the menu one step at a time, then held for the repeat.
        script += "mode_menu\n";
        for _ in 0..3 {
            lever(&mut script, 4);
        }
        script += "buttons 4\nat 900 buttons 0\nprocess 1\nprocess 1\n";
        // Up again by steps.
        for _ in 0..3 {
            lever(&mut script, 1);
        }
        // Held until the selection passes the last button: the menu closes
        // and the loop ends with the lever still down.
        script += "buttons 4\nprocess 1\nbuttons 0\nprocess 1\n";
        // Both directions at once, and the push held (a long push).
        script += "mode_menu\nbuttons 5\nat 400 buttons 0\nprocess 1\nprocess 1\n";
        script += "buttons 4\nat 150 buttons 6\nat 800 buttons 0\nprocess 1\nprocess 1\n";
        // The same steps with the display flipped.
        script += "poke vna_mode 0x90\nmode_menu\n";
        lever(&mut script, 4);
        lever(&mut script, 4);
        lever(&mut script, 1);
        script += "buttons 1\nat 700 buttons 0\nprocess 1\nprocess 1\n";
        let mut reached = BTreeSet::new();
        bench.check(&format!("{target} lever"), &script, &mut reached);
        assert_reached(target, &reached, &["sleep", "area", "cells_behind_menu"]);

        // Negative control: a lever that is not swapped under the flip is
        // found, at the first lever step after the display is flipped.
        let c = bench.c_record(&script);
        let unswapped = bench.rust_record(&script, Fault::LeverNotSwapped);
        let flipped = c.iter().position(|line| line == "> poke vna_mode 0x90");
        let found = first_difference(&c, &unswapped).expect("an unswapped lever must differ");
        let next_event = c[found..]
            .iter()
            .position(|line| line.starts_with("> process"));
        assert!(found > flipped.unwrap(), "{target}: line {found}");
        let events_between = c[flipped.unwrap()..found]
            .iter()
            .filter(|line| line.starts_with("> process"))
            .count();
        assert_eq!(events_between, 1, "{target}: line {found}");
        assert!(next_event.is_some());

        // Negative control: a wait loop without its service wait is found.
        // The Rust record loses the wait of one pass of the release loop.
        let mut rust = bench.rust_record(&script, Fault::None);
        assert_eq!(first_difference(&c, &rust), None);
        let wait = rust.iter().position(|line| line == "sleep 10").unwrap();
        rust.remove(wait);
        assert_eq!(first_difference(&c, &rust), Some(wait));
    }
}

/// The raw ADC value that the stored calibration maps to a pixel.
fn raw(pixel: i32, low: i16, high: i16, size: u16) -> i32 {
    let span = size as i32 - 1 - 32;
    low as i32 + ((pixel - 16) * (high as i32 - low as i32) + span - 1) / span
}

/// The touch panel in a menu: a press on each button and beside the menu, by
/// the panel and by the console, with the display normal and flipped.
#[test]
fn menu_touch_matches_c() {
    // matrix: UI-NAV H,H4 [set,effect]
    // matrix: UI-TOUCH H,H4 [set,effect]
    // matrix: UI-REMOTE H,H4 [set]
    let _one = one_at_a_time();
    for (target, board, calibration) in BOARDS {
        let bench = Bench::new(target);
        let mut script = String::new();
        let x = board.lcd_width as i32 - 20;
        for flip in [false, true] {
            if flip {
                script += "poke vna_mode 0x90\n";
            }
            for menu in ["menu_top", "menu_stimulus", "menu_bandwidth"] {
                for y in [3, 40, 100, 170, 228] {
                    script += &format!("mode_normal\nset {menu}\nmode_menu\n");
                    // The panel: pressed for a few passes of the release loop.
                    let (rx, ry) = (
                        raw(x, calibration[0], calibration[2], board.lcd_width),
                        raw(y, calibration[1], calibration[3], board.lcd_height),
                    );
                    script += &format!("touch {rx} {ry}\nat 4 untouch\nprocess 2\nprocess 2\n");
                    // The console.
                    script += &format!("mode_normal\nset {menu}\nmode_menu\n");
                    tap(&mut script, x, y);
                    script += "process 2\n";
                }
            }
            // A console tap while a console command waits for the UI
            // (`SWEEP_UI_MODE`) claims the console for the handler.
            script += "mode_normal\nset menu_top\nmode_menu\npoke sweep_mode 0x81\n";
            tap(&mut script, x, 40);
            script += "process 2\npoke sweep_mode 0x01\n";
            // Beside the menu: back to the plot. A press that is held is
            // served once, and its release is another event.
            script += "mode_normal\nset menu_top\nmode_menu\n";
            tap(&mut script, 50, 50);
            script += "mode_menu\nremote 1 60 60\nat 7 remote 2 -1 -1\nprocess 2\nprocess 2\n";
        }
        let mut reached = BTreeSet::new();
        bench.check(&format!("{target} touch"), &script, &mut reached);
        assert_reached(
            target,
            &reached,
            &["adc", "pin", "wdg", "claim", "sleep", "bitmap"],
        );

        // Negative control: the spin loop of `touch_wait_release` without its
        // service wait is found at the first pass that lost its wait.
        let c = bench.c_record(&script);
        let mut rust = bench.rust_record(&script, Fault::None);
        let wait = rust.iter().position(|line| line == "sleep 1").unwrap();
        rust.remove(wait);
        assert_eq!(first_difference(&c, &rust), Some(wait));
    }
}

/// The centre of a keypad button.
fn key_centre(board: Board, layout: u8, id: i32) -> (i32, i32) {
    let [left, top, width, height] = keypad::grid(board, layout);
    let [position, _] = keypad::button(layout, id);
    (
        left + (position >> 4) as i32 * width + width / 2,
        top + (position & 0x0f) as i32 * height + height / 2,
    )
}

/// The button of a layout that carries a glyph or character.
fn key_id(layout: u8, glyph: u8) -> Option<i32> {
    (0..keypad::size(layout)).find(|&id| keypad::button(layout, id)[1] == glyph)
}

/// Every keypad mode: entries by touch and by lever, with each key of the
/// layout, completed by each key that ends an entry, and abandoned.
#[test]
fn keypad_matches_c() {
    // matrix: UI-LEVER H,H4 [set]
    // matrix: UI-TOUCH H,H4 [set]
    // matrix: UI-KEYPAD H,H4 [query,set,effect]
    // matrix: UI-STIMULUS H,H4 [set]
    // matrix: UI-TIME H,H4 [set]
    // matrix: UI-MEASURE H,H4 [set]
    // matrix: MEAS-CABLE H,H4 [set]
    // matrix: MEAS-XTAL H,H4 [set]
    // matrix: UI-CONFIG H,H4 [set]
    // matrix: UI-EXPERT H,H4 [set]
    let _one = one_at_a_time();
    use keypad::key;
    let entries: [&[u8]; 9] = [
        &[1, 2, key::PERIOD, 5],
        &[key::MINUS, 3, key::PERIOD, key::PERIOD, 7, key::MINUS, 4],
        &[
            9,
            9,
            9,
            9,
            9,
            9,
            9,
            9,
            9,
            9,
            9,
            9,
            9,
            key::MINUS,
            key::BS,
            key::BS,
        ],
        // Emptied again: the key that ends an entry then abandons it.
        &[4, 5, key::BS, key::BS],
        &[2, 3, 1, 2, 3, 1, 5, 9],
        &[9, 9, 0, 2, 3, 1],
        &[0, 0, 0, 0, 0, 0],
        &[2, key::PERIOD, 5, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0],
        &[key::PERIOD, 0, 1],
    ];
    let enders = [
        key::X1,
        key::ENTER,
        key::PERCENT,
        key::KILO,
        key::MEGA,
        key::GIGA,
        key::MILLI,
        key::MICRO,
        key::NANO,
        key::PICO,
    ];
    for (target, board, _) in BOARDS {
        let bench = Bench::new(target);
        let mut reached = BTreeSet::new();
        for (mode, entry) in keypad::MODES.iter().enumerate() {
            let layout = entry.layout;
            let mut script = String::from(
                "fill\npoke var_freq 2500\npoke var_delay 0x3089705f\npoke cable 0x40200000\n",
            );
            if layout == keypad::layout::TEXT {
                // A name by touch, corrected, then abandoned from the empty
                // entry. Named saves with a card are covered in
                // `save_file_matches_c`.
                script += &format!("keypad {mode}\nstate\n");
                for &character in b"AB_9\x1a\x1aZQWERTYUIOPASDFGHJKLZXCV\x1a" {
                    let (x, y) = key_centre(board, layout, key_id(layout, character).unwrap());
                    tap(&mut script, x, y);
                }
                script += "mode_normal\n";
                // The enter key on an empty entry abandons it; after a name
                // it gives the name to `save_file`.
                script += &format!("keypad {mode}\n");
                let (x, y) = key_centre(board, layout, key_id(layout, key::TEXT_ENTER).unwrap());
                tap(&mut script, x, y);
                script += &format!("keypad {mode}\n");
                for &character in b"N7" {
                    let (kx, ky) = key_centre(board, layout, key_id(layout, character).unwrap());
                    tap(&mut script, kx, ky);
                }
                tap(&mut script, x, y);
                // The lever over the text keys, then a click on one.
                script += &format!("keypad {mode}\n");
                for mask in [4, 4, 1, 1, 1, 4] {
                    lever(&mut script, mask);
                }
                lever(&mut script, 2);
                // A click may end the entry, so the keypad opens again
                // before the lever is held for the repeat.
                script += &format!("keypad {mode}\n");
                script += "buttons 4\nat 800 buttons 0\nprocess 1\nprocess 1\nmode_normal\n";
                bench.check(&format!("{target} keypad {mode}"), &script, &mut reached);
                continue;
            }
            for trace_kind in [0, 6] {
                script += &format!("trace 0 type {trace_kind}\n");
                for digits in entries {
                    for ender in enders {
                        let Some(end) = key_id(layout, ender) else {
                            continue;
                        };
                        script += &format!("keypad {mode}\n");
                        for &glyph in digits {
                            // A key that the layout lacks is left out.
                            if let Some(id) = key_id(layout, glyph) {
                                let (x, y) = key_centre(board, layout, id);
                                tap(&mut script, x, y);
                            }
                        }
                        let (x, y) = key_centre(board, layout, end);
                        tap(&mut script, x, y);
                        script += "mode_normal\n";
                    }
                }
            }
            // The backspace key on an empty entry abandons it. A touch below
            // the keys does nothing; its release is served as an event.
            script += &format!("keypad {mode}\n");
            let (x, y) = key_centre(board, layout, key_id(layout, key::BS).unwrap());
            tap(&mut script, x, y);
            script += &format!("keypad {mode}\n");
            tap(&mut script, 5, board.lcd_height as i32 - 5);
            script += "process 2\n";
            // The lever: over the keys in both directions with a held repeat,
            // a click on the focused key, and the entry ended by the lever.
            // A click may end the entry, so the keypad opens again after it.
            for mask in [4, 4, 4, 1, 1, 1, 1, 1] {
                lever(&mut script, mask);
            }
            lever(&mut script, 2);
            script += &format!("keypad {mode}\n");
            script += "buttons 1\nat 1200 buttons 0\nprocess 1\nprocess 1\n";
            lever(&mut script, 2);
            script += &format!("keypad {mode}\n");
            script += "buttons 4\nat 1500 buttons 0\nprocess 1\nprocess 1\n";
            lever(&mut script, 2);
            script += "mode_normal\n";
            bench.check(&format!("{target} keypad {mode}"), &script, &mut reached);
        }
        // Every stand-in that a keypad entry can call was called.
        assert_reached(
            target,
            &reached,
            &[
                "atof",
                "atoui",
                "char",
                "digit",
                "release_sd",
                "rtc_set",
                "rtc_trim",
                "tcxo",
                "textsize",
            ],
        );
    }
}

/// The message box, the mode bits and the redraw of single buttons.
#[test]
fn message_box_and_modes_match_c() {
    // matrix: UI-REMOTE H,H4 [set]
    // matrix: UI-EXPERT H,H4 [query,set,effect]
    let _one = one_at_a_time();
    for (target, _, calibration) in BOARDS {
        let bench = Bench::new(target);
        let mut script = String::from("state\nmsg 2000\nstate\nmsg 0x10005\nstate\n");
        // Without a delay the box waits for a click or a press.
        script += "at 180 buttons 2\nmsg 0\nstate\nbuttons 0\nprocess 1\n";
        script += &format!(
            "at 120 touch {} {}\nat 400 untouch\nmsg 0\nstate\nadvance 500\nprocess 2\n",
            calibration[0] + 500,
            calibration[1] + 500
        );
        script += "remote 1 10 10\nmsg 0\nstate\nremote 2 -1 -1\nprocess 2\n";
        // A timed box completes although a remote press is pending. The tap
        // is then served by the menu, beside its buttons.
        script += "set menu_top\nmode_menu\nremote 1 10 10\npoke sweep_mode 0x91\nmsg 300\nstate\n";
        script += "remote 2 -1 -1\nprocess 2\nprocess 2\n";
        // Every mode bit: clear, set and toggle, twice. C has no row, and so
        // no defined behaviour, for a bit beyond its table.
        assert_eq!(bench.tables.mode_bits, vna_mode::USB_UID + 1, "{target}");
        for index in 0..bench.tables.mode_bits {
            for operation in [0, 1, 1, 2, 2, 0] {
                script += &format!("apply_mode {index} {operation}\nstate\n");
            }
        }
        // Single buttons of a menu, as the lever redraws them.
        script += "set menu_display\nmode_menu\ndraw 0x5\ndraw 0x8000\ndraw 0\n";
        script += "set menu_trace\npoke selection 1\ndraw 0xffff\n";
        let mut reached = BTreeSet::new();
        bench.check(
            &format!("{target} message box and modes"),
            &script,
            &mut reached,
        );
        assert_reached(
            target,
            &reached,
            &[
                "flip",
                "marker_search",
                "redraw_after_flip",
                "reset_console",
                "sleep",
            ],
        );
    }
}

/// Inputs for which the C source has no defined result. The oracle cannot
/// give the expected values: a host build divides by zero with a signal and
/// reads outside its arrays. The values here are what each firmware image
/// does where that is known (the README names the instructions), and a
/// fixed result where C reads memory that is not part of the object.
#[test]
fn inputs_without_a_defined_c_result() {
    use vna_core::app::{LM_EDELAY, LM_MARKER};
    fn run<const POINTS: usize, const H4: bool>(config: &Config) {
        let tables = PlotTables::default();
        let board = TestHost::<POINTS, H4>::BOARD;
        let new = || TestHost::<POINTS, H4>::new(config, &tables, Fault::None);

        // `touch_position` with equal calibration corners divides by zero
        // (ui.c:609, 611). Both images give zero for every dividend, which
        // is the pixel of the calibration offset: `__divsi3` of libgcc on
        // the H and the `sdiv` instruction on the H4.
        let pixel = input::CALIBRATION_OFFSET as i16;
        assert_eq!(pixel, 16);
        for flip in [false, true] {
            for raw in [1500, 500, 1000] {
                let mut host = new();
                host.app.config.touch_calibration = [1000; 4];
                if flip {
                    host.app.config.mode |= 1 << vna_mode::FLIP_DISPLAY;
                }
                input::touch_prepare_sense(&mut host);
                host.touch_down = true;
                host.touch_x = raw;
                host.touch_y = raw;
                assert_eq!(input::touch_check(&mut host), input::touch::PRESSED);
                let expected = if flip {
                    (
                        board.lcd_width as i16 - 1 - pixel,
                        board.lcd_height as i16 - 1 - pixel,
                    )
                } else {
                    (pixel, pixel)
                };
                assert_eq!(
                    input::touch_position(&mut host),
                    expected,
                    "h4 {H4} flip {flip} raw {raw}"
                );
            }
        }

        // `apply_VNA_mode` with a bit beyond the rows of `vna_mode_data`
        // reads the redraw flags past the table (ui.c:1090). The port changes
        // the bit as C does, requests the backup redraw only and calls no
        // other module. A bit that the 16-bit mode word does not have
        // changes nothing.
        for index in vna_mode::USB_UID + 1..40 {
            for operation in [0, 1, 2, 2] {
                let mut host = new();
                host.app.take_redraw_requests();
                let before = host.app.config.mode;
                let bit = 1u16.checked_shl(index as u32).unwrap_or(0);
                let after = match operation {
                    0 => before & !bit,
                    1 => before | bit,
                    _ => before ^ bit,
                };
                callbacks::apply_vna_mode(&mut host, index, operation);
                assert_eq!(host.app.config.mode, after, "bit {index}");
                let requested = if after == before { 0 } else { redraw::BACKUP };
                assert_eq!(host.app.redraw_requests(), requested, "bit {index}");
                assert!(host.log.is_empty(), "bit {index}: {:?}", host.log);
            }
        }

        // `menu_marker_search_dir_cb` without an active marker reads
        // `markers[-1].index` (ui.c:1287). The port searches from point 0.
        let mut position = 0;
        let mut index = Some(ui::menu_data::menu::MARKER);
        let mut searches = 0;
        while let Some(at) = index {
            if menu::item_at(at).reference() == Some(ui::menu_data::cb::MARKER_SEARCH_DIR_CB) {
                let mut host = new();
                host.app.props.active_marker = -1;
                menu::set_submenu(&mut host, ui::menu_data::menu::MARKER);
                menu::mode_menu(&mut host);
                menu::invoke(&mut host, position);
                assert_eq!(host.search_from, [0], "h4 {H4} button {position}");
                searches += 1;
            }
            position += 1;
            index = menu::next_item(board.h4, at);
        }
        assert_eq!(searches, 2, "h4 {H4}");

        // The console switches the markers off (`marker off`, main.c:2550)
        // while the lever moves the active marker. On its next pass C reads
        // `markers[-1].index` (ui.c:3817). The port steps from point 0 for
        // the marker that is not there: `set_marker_index` ignores it, the
        // host is asked to redraw marker -1, which plot.c:1642 ignores, and
        // the loop ends at the release of the lever.
        let markers = |host: &TestHost<POINTS, H4>| -> Vec<(u8, u16, u32)> {
            let markers = host.app.props.markers.iter();
            markers.map(|m| (m.enabled, m.index, m.frequency)).collect()
        };
        let count = |host: &TestHost<POINTS, H4>, line: &str| {
            host.log.iter().filter(|entry| *entry == line).count()
        };
        let setup = [
            "mode_normal",
            "trace 0 enabled 1",
            "trace 1 enabled 0",
            "trace 2 enabled 0",
            "trace 3 enabled 0",
            "marker 0 enabled 1",
            "marker 0 index 20",
            "marker 1 enabled 0",
            "marker 2 enabled 0",
            "marker 3 enabled 0",
            "poke active_marker 0",
            "poke current_trace 0",
        ];
        let mut host = new();
        for line in setup {
            host.command(line);
        }
        host.command(&format!("poke lever_mode {LM_MARKER}"));
        let before = markers(&host);
        for line in [
            "buttons 4",
            "at 300 markers_off",
            "at 1500 buttons 0",
            "process 1",
        ] {
            host.command(line);
        }
        let after = markers(&host);
        assert_eq!(host.app.props.active_marker, -1, "h4 {H4}");
        // One step before the console command, none after it.
        assert_eq!((after[0].0, after[0].1), (0, 21), "h4 {H4}");
        assert_eq!(after[1..], before[1..], "h4 {H4}");
        assert_eq!(count(&host, "redraw_marker 0"), 1, "h4 {H4}");
        // The held lever repeats from 500 ms to its release at 1500 ms.
        assert!(count(&host, "redraw_marker -1") > 5, "h4 {H4}");
        assert_eq!(host.ui.mode(), ui::mode::NORMAL, "h4 {H4}");

        // The same during a drag (ui.c:3939): C compares `markers[-1].index`
        // with the point under the touch. The port takes that point as new
        // on each pass. Nothing changes, and the pass waits `IDLE_WAIT`,
        // 1 ms, where a pass without a new point waits 50 ms.
        let ox = board.offset_x as i32;
        let mut host = new();
        for line in setup {
            host.command(line);
        }
        for line in [
            format!("remote 1 {} 63", ox + 42),
            format!("at 120 remote 1 {} 61", ox + 60),
            "at 300 markers_off".to_owned(),
            "at 500 remote 2 -1 -1".to_owned(),
            "process 2".to_owned(),
        ] {
            host.command(&line);
        }
        let after = markers(&host);
        assert_eq!(host.app.props.active_marker, -1, "h4 {H4}");
        // Picked up at point 21, dragged to point 30, then switched off.
        assert_eq!((after[0].0, after[0].1), (0, 30), "h4 {H4}");
        assert_eq!(after[1..], before[1..], "h4 {H4}");
        assert_eq!(count(&host, "redraw_marker 0"), 2, "h4 {H4}");
        let off = host
            .log
            .iter()
            .position(|line| line == "redraw_marker -1")
            .unwrap();
        let passes = host.log[off..]
            .iter()
            .filter(|line| *line == "redraw_marker -1")
            .count();
        assert!(passes > 100, "h4 {H4}: {passes}");
        assert!(count(&host, "sleep 50") > 0, "h4 {H4}");
        assert!(!host.log[off..].contains(&"sleep 50".to_owned()), "h4 {H4}");
        assert_eq!(host.ui.mode(), ui::mode::NORMAL, "h4 {H4}");

        // `lever_edelay` with the current trace on a channel above 1
        // (ui.c:3886-3896): C reads `_electrical_delay[ch]` past the two
        // delays, and `set_electrical_delay` writes there. The port reads
        // the delay of `channel & 1`; `set_electrical_delay` ignores the
        // channel. No delay changes, nothing is requested, and no other
        // module is called.
        for channel in [2, 3, 255] {
            for jog in [0.0, 1.0e-10] {
                for buttons in [1, 4] {
                    let mut host = new();
                    for line in setup {
                        host.command(line);
                    }
                    host.command(&format!("trace 0 channel {channel}"));
                    host.command(&format!("poke lever_mode {LM_EDELAY}"));
                    let delays = [1.0e-9f32, -2.0e-9];
                    host.app.props.electrical_delay = delays;
                    host.app.props.delay_step = jog;
                    host.app.take_redraw_requests();
                    host.log.clear();
                    host.command(&format!("buttons {buttons}"));
                    host.command("at 60 buttons 0");
                    host.command("process 1");
                    let name = format!("h4 {H4} channel {channel} jog {jog} buttons {buttons}");
                    assert_eq!(host.app.props.electrical_delay, delays, "{name}");
                    assert_eq!(host.app.redraw_requests(), 0, "{name}");
                    let other: Vec<&String> = host
                        .log
                        .iter()
                        .filter(|line| {
                            // The record of the script line, the waits for
                            // the release, the touch watchdog that every
                            // `ui_process` starts again, and the state.
                            !["> ", "sleep ", "wdg ", "state "]
                                .iter()
                                .any(|prefix| line.starts_with(prefix))
                        })
                        .collect();
                    assert!(other.is_empty(), "{name}: {other:?}");
                    assert_eq!(host.ui.mode(), ui::mode::NORMAL, "{name}");
                }
            }
        }

        // `1 << selection` without a selection (ui.c:3092): the shift count
        // is -1, and the Thumb shift of both images gives zero. A lever step
        // from no selection draws the one button that takes the focus.
        let mut host = new();
        menu::mode_menu(&mut host);
        host.ui.set_selection(-1);
        host.log.clear();
        host.buttons = 4;
        host.schedule
            .push((host.now + 60 * 100, Some(Input::Buttons(0))));
        host.requests = 1;
        ui::process(&mut host);
        assert_eq!(host.ui.selection(), 0, "h4 {H4}");
        let labels = host
            .log
            .iter()
            .filter(|line| line.starts_with("text "))
            .count();
        assert_eq!(labels, 1, "h4 {H4}: {:?}", host.log);

        // `browser_draw_page` with 5 or more files fewer than the current page
        // starts at (`count - first <= -5`, vna_browser.c:253-259): C reads
        // before `browser_btn[]` (undefined). The port clamps `place` at
        // `-key::FILE` (-4) so it fills `browser_btn[0..=3]` and then every
        // file slot `0..per_page` in order without out-of-bounds access.
        // (`count - first` in `-4..=-1` is defined in C and compared line for
        // line in `browser_matches_c`.)
        let per_page = browser::files_per_page(&board);
        for shrunk in [per_page - 5, 3] {
            let mut host = new();
            host.command("poke card 1");
            host.command(&format!("poke card_files {}", per_page + 2));
            browser::mode_browser(&mut host, browser::format::S1P);
            // Turn to page 2 (`first == per_page`).
            for line in [
                "poke selection 1",
                "buttons 2",
                "process 1",
                "buttons 0",
                "process 1",
            ] {
                host.command(line);
            }
            // Shrink the card below `first`, enter delete mode and click slot 0
            // on page 2 so `draw_page(2)` recounts with `count < first`.
            host.command(&format!("poke card_files {shrunk}"));
            for line in [
                "poke selection 3",
                "buttons 2",
                "process 1",
                "buttons 0",
                "process 1",
            ] {
                host.command(line);
            }
            host.log.clear();
            for line in [
                "poke selection 4",
                "buttons 2",
                "process 1",
                "buttons 0",
                "process 1",
                "state",
            ] {
                host.command(line);
            }
            assert_eq!(host.ui.mode(), ui::mode::BROWSER, "h4 {H4} shrunk {shrunk}");
            let state = host.log.last().unwrap();
            assert_eq!(
                field(state, "fc"),
                shrunk.to_string(),
                "h4 {H4} shrunk {shrunk}: {state}"
            );
            assert_eq!(field(state, "pg"), "2", "h4 {H4} shrunk {shrunk}: {state}");
            // Exact ordered erase fills before the footer: `browser_btn[0..=3]`
            // followed by all `per_page` file slots (no extra negative-index
            // fills, killing an unclamped `count - first`).
            let footer = format!("fill 0 {} {} 20", board.lcd_height - 20, board.lcd_width);
            let footer_at = host.log.iter().position(|line| line == &footer).unwrap();
            let fills: Vec<&str> = host.log[..footer_at]
                .iter()
                .filter(|line| line.starts_with("fill "))
                .map(String::as_str)
                .collect();
            let expected_fills: Vec<String> = (-4..per_page)
                .map(|place| {
                    let [x, y, w, h, _] = browser::button_position(&board, 4 + place);
                    format!("fill {x} {y} {w} {h}")
                })
                .collect();
            assert_eq!(fills, expected_fills, "h4 {H4} shrunk {shrunk}");
            // Only the four bottom buttons and the `- 2 | 1 -` page indicator
            // are drawn as text; no file name is drawn on the empty page.
            let texts: Vec<&String> = host
                .log
                .iter()
                .filter(|line| line.starts_with("text "))
                .collect();
            assert_eq!(texts.len(), 5, "h4 {H4} shrunk {shrunk}: {texts:?}");
            let page_hex = hex(b"- {u:2} | {u:1} -");
            assert!(
                texts.last().unwrap().ends_with(&page_hex),
                "h4 {H4} shrunk {shrunk}: {:?}",
                texts.last()
            );
        }

        // COMPAT `compat-browser-count-cap`: directories with 65,535, 65,536
        // or 65,537 files. The adapter caps the count at 65,535 (`u16::MAX`),
        // and `draw_page` keeps `page_drawn` through the erase loop so no
        // painted slot is erased. At 65,536 C wraps `uint16_t file_count` to 0
        // and prints `- 1 | 0 -`; Rust behaves as with 65,535 files throughout.
        let last_page = (65_535 + per_page - 1) / per_page;
        let last_files = 65_535 - (last_page - 1) * per_page;
        assert_eq!(last_files, 15, "h4 {H4}");
        let footer = format!("fill 0 {} {} 20", board.lcd_height - 20, board.lcd_width);
        for total in [65_535u32, 65_536, 65_537] {
            let mut host = new();
            host.command("poke card 1");
            host.command(&format!("poke card_files {total}"));
            host.log.clear();
            browser::mode_browser(&mut host, browser::format::S1P);
            host.command("state");
            let state = host.log.last().unwrap();
            assert_eq!(field(state, "fc"), "65535", "h4 {H4} total {total}");
            assert_eq!(field(state, "pg"), "1", "h4 {H4} total {total}");
            // All `per_page` file buttons drawn, zero file slots erased.
            let page1_hex = hex(format!("- {{u:1}} | {{u:{last_page}}} -").as_bytes());
            assert!(
                host.log.iter().any(|line| line.ends_with(&page1_hex)),
                "h4 {H4} total {total}: missing page 1 header"
            );
            let last_file0 = hex(format!("F{:04}.s1p", per_page - 1).as_bytes());
            assert!(
                host.log.iter().any(|line| line.ends_with(&last_file0)),
                "h4 {H4} total {total}: missing last file on page 1"
            );
            let first_slot = browser::button_position(&board, 4);
            let slot0_fill = format!(
                "fill {} {} {} {}",
                first_slot[0], first_slot[1], first_slot[2], first_slot[3]
            );
            let footer_at = host.log.iter().position(|line| line == &footer).unwrap();
            assert!(
                !host.log[..footer_at].contains(&slot0_fill),
                "h4 {H4} total {total}: painted slot 0 was erased"
            );

            // Wrap left to the last page (`first = 65,520`): 15 files painted
            // (`F65520.s1p..F65534.s1p`) and slots `15..per_page` erased.
            host.log.clear();
            for line in [
                "poke selection 0",
                "buttons 2",
                "process 1",
                "buttons 0",
                "process 1",
                "state",
            ] {
                host.command(line);
            }
            let state = host.log.last().unwrap();
            assert_eq!(field(state, "fc"), "65535", "h4 {H4} total {total} last");
            assert_eq!(
                field(state, "pg"),
                last_page.to_string(),
                "h4 {H4} total {total} last"
            );
            let last_page_hex =
                hex(format!("- {{u:{last_page}}} | {{u:{last_page}}} -").as_bytes());
            assert!(
                host.log.iter().any(|line| line.ends_with(&last_page_hex)),
                "h4 {H4} total {total}: missing last page header"
            );
            assert!(
                host.log
                    .iter()
                    .any(|line| line.ends_with(&hex(b"F65534.s1p"))),
                "h4 {H4} total {total}: missing F65534.s1p"
            );
            assert!(
                !host
                    .log
                    .iter()
                    .any(|line| line.ends_with(&hex(b"F65535.s1p"))),
                "h4 {H4} total {total}: ordinal 65535 must not be shown"
            );
            let footer_at = host.log.iter().position(|line| line == &footer).unwrap();
            for place in last_files..per_page {
                let [x, y, w, h, _] = browser::button_position(&board, 4 + place);
                let fill = format!("fill {x} {y} {w} {h}");
                assert!(
                    host.log[..footer_at].contains(&fill),
                    "h4 {H4} total {total}: missing erase {fill} for slot {place}"
                );
            }
        }
        // R51b LOW-1 (b): card grows past 65,535 while the browser is open
        // (`file_count` already known at 65,535, card now 65,540): ordinals
        // >= 65,535 are still never shown (C paints F65535..F65539 on its
        // last page; Rust erases slots `15..per_page`).
        {
            let mut host = new();
            host.command("poke card 1");
            host.command("poke card_files 65535");
            browser::mode_browser(&mut host, browser::format::S1P);
            host.command("poke card_files 65540");
            host.log.clear();
            for line in [
                "poke selection 0",
                "buttons 2",
                "process 1",
                "buttons 0",
                "process 1",
                "state",
            ] {
                host.command(line);
            }
            assert!(
                host.log
                    .iter()
                    .any(|line| line.ends_with(&hex(b"F65534.s1p"))),
                "h4 {H4} grew past 65535: missing F65534.s1p"
            );
            for ord in 65_535u32..65_540 {
                let name = hex(format!("F{ord:04}.s1p").as_bytes());
                assert!(
                    !host.log.iter().any(|line| line.ends_with(&name)),
                    "h4 {H4} grew past 65535: ordinal {ord} must not be shown"
                );
            }
            let footer_at = host.log.iter().position(|line| line == &footer).unwrap();
            for place in last_files..per_page {
                let [x, y, w, h, _] = browser::button_position(&board, 4 + place);
                let fill = format!("fill {x} {y} {w} {h}");
                assert!(
                    host.log[..footer_at].contains(&fill),
                    "h4 {H4} grew past 65535: missing erase {fill} for slot {place}"
                );
            }
        }
        // Even if an adapter returns a wrapped `u16` count after painting page
        // 1 (65,536 -> 0, 65,537 -> 1), `draw_page` keeps `page_drawn` through
        // the erase loop and erases zero painted slots.
        for total in [65_536u32, 65_537] {
            let mut host = TestHost::<POINTS, H4>::new(config, &tables, Fault::BrowserCountWraps);
            host.command("poke card 1");
            host.command(&format!("poke card_files {total}"));
            host.log.clear();
            browser::mode_browser(&mut host, browser::format::S1P);
            let footer_at = host.log.iter().position(|line| line == &footer).unwrap();
            for place in 0..per_page {
                let [x, y, w, h, _] = browser::button_position(&board, 4 + place);
                let fill = format!("fill {x} {y} {w} {h}");
                assert!(
                    !host.log[..footer_at].contains(&fill),
                    "h4 {H4} wrapped {total}: painted slot {place} was erased"
                );
            }
        }
    }
    run::<H_POINTS, false>(&H_DEFAULT_CONFIG);
    run::<H4_POINTS, true>(&H4_DEFAULT_CONFIG);
}

/// A timed message box with a delay that the tick counter cannot hold waits
/// as long as the counter can, once. The firmware multiplies the delay by
/// 100,000 in 32 bits (ui.c:571), so C waits another time from 42,950 ms on.
#[test]
fn message_box_delay_is_limited_to_the_tick_counter() {
    for (delay, ticks) in [
        (2_000, 200_000),
        (42_949_672, 4_294_967_200),
        (42_949_673, 4_294_967_200),
        (u32::MAX, 4_294_967_200),
    ] {
        let mut host = TestHost::<H_POINTS, false>::new(
            &H_DEFAULT_CONFIG,
            &PlotTables::default(),
            Fault::None,
        );
        host.ticks_only = true;
        draw::message_box(&mut host, None, None, delay);
        assert_eq!(host.waited, [ticks], "delay {delay}");
    }
}

/// `sweep_mode` bits that the scripts name by value stay what C defines.
#[test]
fn script_constants_match_the_port() {
    assert_eq!(sweep_mode::ENABLE, 0x01);
    assert_eq!(sweep_mode::REMOTE_MODAL, 0x10);
    assert_eq!(sweep_mode::UI_MODE, 0x80);
    assert_eq!(vna_mode::FLIP_DISPLAY, 7);
    assert_eq!(
        cal::APPLY | cal::INTERPOLATED | cal::ENHANCED_RESPONSE,
        0x700
    );
}

/// The script that puts the focus on the first menu item with this callback
/// and data.
fn menu_item(menus: &[(String, Vec<(String, u8)>)], callback: &str, data: u8) -> String {
    for (name, buttons) in menus {
        for (position, (item, item_data)) in buttons.iter().enumerate() {
            if item == callback && *item_data == data {
                return format!("mode_normal\nset {name}\nmode_menu\npoke selection {position}\n");
            }
        }
    }
    panic!("no item {callback} {data}");
}

/// The file formats with a browse item: `menu_sdcard_browse`, ui.c.
fn browse_formats(menus: &[(String, Vec<(String, u8)>)]) -> Vec<u8> {
    let mut formats: Vec<u8> = menus
        .iter()
        .flat_map(|(_, buttons)| buttons.iter())
        .filter(|(callback, _)| callback == "menu_sdcard_browse_cb")
        .map(|(_, data)| *data)
        .collect();
    formats.sort_unstable();
    formats.dedup();
    formats
}

/// The file browser against vna_modules/vna_browser.c: pages, the lever, the
/// touch, the loads with every result of the file half, the picture viewer,
/// the delete mode, a card that goes away and the import that waits for a
/// console command.
#[test]
fn browser_matches_c() {
    // matrix: UI-LEVER H,H4 [set]
    // matrix: UI-TOUCH H,H4 [set]
    // matrix: UI-REMOTE H,H4 [set]
    // matrix: SD-BROWSER H,H4 [query,set,error,effect]
    let _one = one_at_a_time();
    for (target, board, _) in BOARDS {
        let bench = Bench::new(target);
        let menus = menu_buttons(&bench);
        let formats = browse_formats(&menus);
        assert_eq!(formats, [0, 1, 2, 4, 6], "{target}");
        let per_page = (board.lcd_width as i32 / 160) * 10;
        let (width, height) = (board.lcd_width as i32, board.lcd_height as i32);
        let row = (height - 20) / 10;
        let open = |format: u8, files: i32| {
            let mut script = format!("poke card 1\npoke card_files {files}\n");
            script += &menu_item(&menus, "menu_sdcard_browse_cb", format);
            lever(&mut script, 2);
            script + "state\n"
        };
        let mut reached = BTreeSet::new();

        // The pages and the lever, for every format with a browse item and
        // for a card without a file, with one, with a full page, with a
        // second page and with a full last page.
        for &format in &formats {
            for files in [0, 1, per_page, per_page + 3, 2 * per_page, 2 * per_page + 1] {
                let mut script = open(format, files);
                // Up over the four buttons and the files, past the last one.
                for _ in 0..per_page + 6 {
                    lever(&mut script, 4);
                }
                script += "state\n";
                for _ in 0..7 {
                    lever(&mut script, 1);
                }
                script += "state\n";
                // The focus is on the last button. To the right arrow: three
                // pages on, with the wrap to the first page.
                script += "poke selection 1\n";
                for _ in 0..3 {
                    lever(&mut script, 2);
                    script += "state\n";
                }
                // The left arrow: back, with the wrap to the last page.
                script += "poke selection 0\n";
                for _ in 0..2 {
                    lever(&mut script, 2);
                    script += "state\n";
                }
                // A direction held: the focus repeats.
                script += "buttons 4\nat 900 buttons 0\nprocess 1\nstate\n";
                // The exit button.
                script += "poke selection 2\n";
                lever(&mut script, 2);
                script += "state\nprocess 1\n";
                bench.check(
                    &format!("{target} browser pages {format} {files}"),
                    &script,
                    &mut reached,
                );
            }
        }

        // The touch: a grid over the screen and the edges of the buttons, on
        // the first page of two. A file loads and the browser closes, so
        // each tap has its own browser.
        let mut xs: Vec<i32> = (0..width).step_by(37).collect();
        xs.extend([
            35,
            36,
            159,
            160,
            width / 2 - 1,
            width / 2,
            width - 37,
            width - 36,
            width - 1,
        ]);
        let mut ys: Vec<i32> = (0..height).step_by(row as usize * 3 + 1).collect();
        ys.extend([row - 1, row, height - 21, height - 20, height - 1]);
        for &y in &ys {
            let mut script = String::new();
            for &x in &xs {
                script += &open(0, per_page + 3);
                tap(&mut script, x, y);
                script += "state\nprocess 2\nstate\n";
            }
            bench.check(
                &format!("{target} browser touch row {y}"),
                &script,
                &mut reached,
            );
        }
        // The second page has three files: a tap beside them does nothing.
        let mut script = open(0, per_page + 3);
        script += "poke selection 1\n";
        lever(&mut script, 2);
        for (x, y) in [
            (10, 5),
            (10, 2 * row + 5),
            (10, 3 * row + 5),
            (width - 10, 5),
            (width - 10, height - 5),
        ] {
            tap(&mut script, x, y);
            script += "state\n";
        }
        bench.check(
            &format!("{target} browser touch page 2"),
            &script,
            &mut reached,
        );

        // What a load reports, for a Touchstone file, a calibration file and
        // a command file: the clean load, the four texts of the loaders, a
        // file that does not close and one that does not open.
        for format in [0u8, 4, 6] {
            let mut script = String::new();
            for (load, close, restore, opens) in [
                (0, 0, 0, 0),
                (1, 0, 0, 0),
                (1, 0, 1, 0),
                (2, 0, 0, 0),
                (3, 0, 0, 0),
                (4, 0, 0, 0),
                (0, 1, 0, 0),
                (1, 1, 0, 0),
                (3, 1, 1, 0),
                (0, 0, 0, 1),
            ] {
                script += &format!(
                    "poke card_load {load}\npoke card_close {close}\npoke card_restore {restore}\n\
                     poke card_open {opens}\n"
                );
                script += &open(format, per_page + 3);
                // The third file, by the lever.
                script += "poke selection 6\n";
                lever(&mut script, 2);
                script += "state\nprocess 1\nstate\n";
            }
            bench.check(
                &format!("{target} browser load {format}"),
                &script,
                &mut reached,
            );
        }

        // The pictures: after the load the lever and the touch go to the
        // next and the previous file, around both ends, and a click or a
        // touch of the middle closes. With a loader error the box stays
        // 100 ms.
        for tiff in [0, 1] {
            for load in [0, 3] {
                let mut script = format!("poke vna_mode {}\npoke card_load {load}\n", tiff << 9);
                script += &open(2, 3);
                script += "poke selection 4\n";
                // Down from the first file to the last, down, up, up to the
                // first again, then the click.
                for (at, mask) in [(600, 1), (1400, 1), (2200, 4), (3000, 4), (3800, 2)] {
                    script += &format!("at {at} buttons {mask}\nat {} buttons 0\n", at + 110);
                }
                lever(&mut script, 2);
                script += "state\nprocess 1\nstate\n";
                // By touch: the left third, the right third twice, the middle.
                script += &open(2, 3);
                script += "poke selection 5\n";
                for (at, x) in [
                    (600, 5),
                    (1500, width - 5),
                    (2400, width * 2 / 3),
                    (3300, width / 3),
                ] {
                    script += &format!("at {at} remote 1 {x} 50\nat {} remote 2 -1 -1\n", at + 150);
                }
                lever(&mut script, 2);
                script += "state\nprocess 2\nprocess 1\nstate\n";
                // The edges of the thirds.
                for (x, exits) in [(width / 3 - 1, false), (width * 2 / 3 - 1, true)] {
                    script += &open(2, 3);
                    script += "poke selection 5\nat 200 buttons 0\n";
                    script += &format!("at 600 remote 1 {x} 50\nat 750 remote 2 -1 -1\n");
                    if !exits {
                        script += "at 1500 buttons 2\nat 1610 buttons 0\n";
                    }
                    lever(&mut script, 2);
                    script += "state\nprocess 2\nprocess 1\nstate\n";
                }
                bench.check(
                    &format!("{target} browser pictures {tiff} {load}"),
                    &script,
                    &mut reached,
                );
            }
        }

        // The delete mode: on and off, a file of the first page, the one
        // file of the last page (the page then has no file), a file that is
        // not there, and a card that went away.
        let mut script = open(0, per_page + 1);
        script += "poke selection 3\n";
        lever(&mut script, 2);
        script += "state\n";
        lever(&mut script, 2);
        script += "state\n";
        lever(&mut script, 2);
        script += "state\npoke selection 5\n";
        lever(&mut script, 2);
        script += "state\n";
        // To the second page, which has one file now... none: the delete
        // took it. Add one and delete it there.
        script += "poke card_files {more}\npoke selection 1\n";
        let mut script = script.replace("{more}", &(per_page + 1).to_string());
        lever(&mut script, 2);
        script += "state\npoke selection 3\n";
        lever(&mut script, 2);
        script += "poke selection 4\n";
        lever(&mut script, 2);
        script += "state\n";
        // The page has no file. A click on a place without a file closes
        // the browser, as in C.
        script += "poke selection 4\n";
        lever(&mut script, 2);
        script += "state\n";
        // A card without the file that the page shows.
        script += &open(0, 5);
        script += "poke selection 3\n";
        lever(&mut script, 2);
        script += "poke card_files 2\npoke selection 8\n";
        lever(&mut script, 2);
        script += "state\n";
        // No card at the delete, and no card at a load.
        script += &open(0, 5);
        script += "poke selection 3\n";
        lever(&mut script, 2);
        script += "poke card 0\npoke selection 5\n";
        lever(&mut script, 2);
        script += "state\nprocess 1\nstate\n";
        script += &open(0, 5);
        script += "poke card 0\npoke selection 5\n";
        lever(&mut script, 2);
        script += "state\n";
        // No card at a page turn.
        script += &open(0, per_page + 5);
        script += "poke card 0\npoke selection 1\n";
        lever(&mut script, 2);
        script += "state\nprocess 1\nstate\n";
        bench.check(
            &format!("{target} browser delete and no card"),
            &script,
            &mut reached,
        );

        // An import while a console command runs: the browser stays and
        // says so once the command is over. A picture is not an import.
        for format in [0u8, 1, 4] {
            let mut script = open(format, 5);
            script += "poke direct 1\npoke selection 5\n";
            lever(&mut script, 2);
            script +=
                "state\nprocess 1\nstate\npoke direct 0\nprocess 1\nstate\nprocess 1\nstate\n";
            lever(&mut script, 2);
            script += "state\n";
            // The notice is for the browser: outside of it nothing shows,
            // and a new browser forgets it.
            script += &open(format, 5);
            script += "poke direct 1\npoke selection 5\n";
            lever(&mut script, 2);
            script += "poke selection 2\n";
            lever(&mut script, 2);
            script += "state\npoke direct 0\nprocess 1\nstate\n";
            script += &open(format, 5);
            script += "process 1\nstate\n";
            bench.check(
                &format!("{target} browser import retry {format}"),
                &script,
                &mut reached,
            );
        }
        for format in [2u8, 6] {
            let mut script = open(format, 5);
            script += "poke direct 1\npoke selection 5\n";
            if format == 2 {
                script += "at 200 buttons 0\nat 800 buttons 2\nat 910 buttons 0\n";
            }
            lever(&mut script, 2);
            script += "state\nprocess 1\nstate\npoke direct 0\nprocess 1\nstate\n";
            bench.check(
                &format!("{target} browser direct {format}"),
                &script,
                &mut reached,
            );
        }

        // Mount-failure vs open-failure release boundary (vna_browser.c:151-160):
        // on a failed mount during an import C releases SD with `io=1` before
        // clearing the measurement reservation; on a failed open (or non-import)
        // C releases SD with `io=0`.
        let mut mount_fail = open(0, 5);
        mount_fail += "poke card 0\npoke selection 5\n";
        lever(&mut mount_fail, 2);
        mount_fail += "state\n";
        bench.check(
            &format!("{target} browser mount fail release order"),
            &mount_fail,
            &mut reached,
        );
        let mount_rec = bench.rust_record(&mount_fail, Fault::None);
        assert!(
            mount_rec.iter().any(|line| line == "release_sd 1"),
            "{target}: failed mount must release SD with io=1"
        );
        let mut open_fail = open(0, 5);
        open_fail += "poke card_open 1\npoke selection 5\n";
        lever(&mut open_fail, 2);
        open_fail += "state\n";
        bench.check(
            &format!("{target} browser open fail release order"),
            &open_fail,
            &mut reached,
        );
        let open_rec = bench.rust_record(&open_fail, Fault::None);
        assert!(
            !open_rec.iter().any(|line| line == "release_sd 1"),
            "{target}: failed open must release SD with io=0"
        );

        // 65,535 files: full C vs Rust match on page 1, last page (first =
        // 65,520, 15 files F65520..F65534), and opening F65534.s1p.
        let mut max_files = open(0, 65_535);
        max_files += "poke selection 0\n";
        lever(&mut max_files, 2);
        max_files += "state\npoke selection 18\n";
        lever(&mut max_files, 2);
        max_files += "state\n";
        bench.check(
            &format!("{target} browser 65535 files"),
            &max_files,
            &mut reached,
        );

        // Stale last page at 65,521 files (R51 high finding): wrap left to the
        // final page at `first = 65,520`, delete its sole file `F65520.s1p`,
        // re-enable DEL, and click empty slot 16 (ordinal 65,536). Rust checks
        // full width before narrowing to `u16`, so `F0000.s1p` is never
        // unlinked (C's `(uint16_t)sel` passes the guard and walks all 65,520
        // entries without unlinking).
        let mut stale = open(0, 65_521);
        stale += "poke selection 0\n";
        lever(&mut stale, 2);
        stale += "poke selection 3\n";
        lever(&mut stale, 2);
        stale += "poke selection 4\n";
        lever(&mut stale, 2);
        stale += "state\npoke selection 3\n";
        lever(&mut stale, 2);
        stale += "poke selection 20\n";
        lever(&mut stale, 2);
        stale += "state\n";
        let c_stale = bench.c_record(&stale);
        let r_stale = bench.rust_record(&stale, Fault::None);
        fn unlinks(rec: &[String]) -> Vec<&str> {
            rec.iter()
                .filter(|line| line.starts_with("unlink "))
                .map(String::as_str)
                .collect()
        }
        let expected_unlink = format!("unlink {}", hex(b"F65520.s1p"));
        assert_eq!(
            unlinks(&c_stale),
            vec![expected_unlink.as_str()],
            "{target} C"
        );
        assert_eq!(
            unlinks(&r_stale),
            vec![expected_unlink.as_str()],
            "{target} Rust"
        );
        let (c_end, r_end) = (c_stale.last().unwrap(), r_stale.last().unwrap());
        for key in ["mode", "fc", "pg", "ff", "sel"] {
            assert_eq!(field(r_end, key), field(c_end, key), "{target} stale {key}");
        }
        assert_eq!(field(r_end, "fc"), "65520", "{target}");
        let r_opendirs = r_stale.iter().filter(|l| l.starts_with("opendir ")).count();
        let c_opendirs = c_stale.iter().filter(|l| l.starts_with("opendir ")).count();
        assert_eq!((r_opendirs, c_opendirs), (5, 6), "{target} stale opendirs");

        // R51b LOW-1 (a): busy-console behavior on stale last-page slot 16
        // (ordinal 65,536, `direct = 1`). C's `(uint16_t)sel` passes the guard
        // and sets `BROWSER_IMPORT_RETRY`, keeping the browser (and DEL) open
        // and printing `Busy. Retry` once `direct = 0`. Rust treats the slot
        // as empty: DEL mode leaves DEL and redraws (`ff=0, sel=-1`), normal
        // mode closes (`mode=0`), neither shows `Busy. Retry`.
        let busy_hex = hex(b"Busy. Retry");
        let count_busy = |rec: &[String]| rec.iter().filter(|l| l.ends_with(&busy_hex)).count();
        for del_mode in [true, false] {
            let mut busy_stale = open(0, 65_521);
            busy_stale += "poke selection 0\n";
            lever(&mut busy_stale, 2);
            busy_stale += "poke selection 3\n";
            lever(&mut busy_stale, 2);
            busy_stale += "poke selection 4\n";
            lever(&mut busy_stale, 2);
            if del_mode {
                busy_stale += "poke selection 3\n";
                lever(&mut busy_stale, 2);
            }
            busy_stale += "poke direct 1\npoke selection 20\n";
            lever(&mut busy_stale, 2);
            busy_stale += "poke direct 0\nprocess 1\nstate\n";
            let c_rec = bench.c_record(&busy_stale);
            let r_rec = bench.rust_record(&busy_stale, Fault::None);
            let (c_end, r_end) = (c_rec.last().unwrap(), r_rec.last().unwrap());
            assert_eq!(
                count_busy(&c_rec),
                1,
                "{target} busy stale C del={del_mode}"
            );
            assert_eq!(
                count_busy(&r_rec),
                0,
                "{target} busy stale Rust del={del_mode}"
            );
            if del_mode {
                assert_eq!(field(c_end, "ff"), "1", "{target} C DEL kept");
                assert_eq!(field(r_end, "ff"), "0", "{target} Rust DEL cleared");
                assert_eq!(field(c_end, "sel"), "20", "{target} C sel kept");
                assert_eq!(field(r_end, "sel"), "-1", "{target} Rust sel reset");
            } else {
                assert_eq!(field(c_end, "mode"), "3", "{target} C stays in browser");
                assert_eq!(field(r_end, "mode"), "0", "{target} Rust closes browser");
            }
        }

        // MEDIUM-2: second page partly full (`files = per_page + 8`, buttons
        // `4..=11`): turn to page 2 by touching `RIGHT` (leaving `selection =
        // -1`), lever down from `-1` (wraps to last file button `11`), lever up
        // from `11` (wraps to `0`), and touch on the first empty slot after the
        // last file (button `12`, ignored). Kills `files` in place of
        // `files % per_page` in `last_button`.
        let mut partial = open(0, per_page + 8);
        let [rx, ry, rw, rh, _] = browser::button_position(&board, 1);
        tap(&mut partial, rx + rw / 2, ry + rh / 2);
        partial += "state\n";
        lever(&mut partial, 1);
        partial += "state\n";
        lever(&mut partial, 4);
        partial += "state\n";
        let [ex, ey, ew, eh, _] = browser::button_position(&board, 4 + 8);
        tap(&mut partial, ex + ew / 2, ey + eh / 2);
        partial += "state\n";
        bench.check(
            &format!("{target} browser partial page 2"),
            &partial,
            &mut reached,
        );

        // `count < first` for 1 to 4 files short (`count - first` in `-4..=-1`,
        // vna_browser.c:253-259 with `browser_get_button_pos` :50): C indexes
        // `browser_btn[0..=3]` (defined) and fills those bottom button
        // rectangles before the file slots and footer; the port matches C line
        // for line on both boards.
        for short in 1..=4 {
            let shrunk = per_page - short;
            let mut script = open(0, per_page + 2);
            script += "poke selection 1\n";
            lever(&mut script, 2);
            script += &format!("poke card_files {shrunk}\npoke selection 3\n");
            lever(&mut script, 2);
            script += "poke selection 4\n";
            lever(&mut script, 2);
            script += "state\n";
            bench.check(
                &format!("{target} browser count below first -{short}"),
                &script,
                &mut reached,
            );
        }

        // Negative controls: the picture viewer without its 100 ms service wait
        // (`vna_browser.c:188`), and `ui_browser_touch` without a 1 ms release
        // wait (`vna_browser.c:334`), are each found at that exact line.
        let mut viewer_script = format!("poke vna_mode 0\npoke card_load 0\n{}", open(2, 3));
        viewer_script += "poke selection 4\nat 200 buttons 0\nat 600 buttons 2\nat 710 buttons 0\n";
        lever(&mut viewer_script, 2);
        viewer_script += "state\n";
        let c = bench.c_record(&viewer_script);
        let mut rust = bench.rust_record(&viewer_script, Fault::None);
        assert_eq!(first_difference(&c, &rust), None, "{target} viewer");
        let wait = rust.iter().position(|line| line == "sleep 100").unwrap();
        rust.remove(wait);
        assert_eq!(first_difference(&c, &rust), Some(wait), "{target} viewer");

        let mut touch_script = open(0, per_page + 3);
        touch_script += &format!(
            "remote 1 10 {}\nat 4 remote 2 -1 -1\nprocess 2\nstate\nprocess 2\nstate\n",
            height - 5
        );
        let c = bench.c_record(&touch_script);
        let mut rust = bench.rust_record(&touch_script, Fault::None);
        assert_eq!(first_difference(&c, &rust), None, "{target} touch");
        let wait = rust.iter().position(|line| line == "sleep 1").unwrap();
        rust.remove(wait);
        assert_eq!(first_difference(&c, &rust), Some(wait), "{target} touch");

        // Every stand-in of the file half was reached, and the notice.
        assert_reached(
            target,
            &reached,
            &[
                "opendir",
                "open",
                "load",
                "unlink",
                "release_sd",
                "end_io",
                "claim",
                "clear",
            ],
        );
    }
}

/// The save flow against `ui_save_file`, ui.c:2170, from the menu items
/// (both automatic names and named saves via the text keypad) and from the
/// normal-mode screenshot touch: the name, what the file half reports, the
/// sweep that the save paused, the screenshot redraw, and the save that waits
/// for a console command.
#[test]
fn save_file_matches_c() {
    // matrix: UI-KEYPAD H,H4 [set,error,effect]
    // matrix: SD-NAMES H,H4 [set,error]
    use keypad::key;
    let _one = one_at_a_time();
    for (target, board, _) in BOARDS {
        let bench = Bench::new(target);
        let menus = menu_buttons(&bench);
        let mut formats: Vec<u8> = menus
            .iter()
            .flat_map(|(_, buttons)| buttons.iter())
            .filter(|(callback, _)| callback == "menu_sdcard_cb")
            .map(|(_, data)| *data)
            .collect();
        formats.sort_unstable();
        formats.dedup();
        assert_eq!(formats, [0, 1, 2, 4, 5], "{target}");
        let mut reached = BTreeSet::new();
        let text_layout = keypad::layout::TEXT;
        let enter_key = key_centre(
            board,
            text_layout,
            key_id(text_layout, key::TEXT_ENTER).unwrap(),
        );
        let name_keys: Vec<(i32, i32)> = b"A1"
            .iter()
            .map(|&ch| key_centre(board, text_layout, key_id(text_layout, ch).unwrap()))
            .collect();
        for &format in &formats {
            let mut script = String::new();
            // Automatic names, with the TIFF mode for the screenshot; the
            // sweep runs or is paused.
            for (mode, sweep) in [(0x001, 0x05), (0x001, 0x04), (0x201, 0x05)] {
                for (card, opens, save, close, capture) in [
                    (0, 0, 0, 0, 0),
                    (1, 0, 0, 0, 0),
                    (1, 1, 0, 0, 0),
                    (1, 0, 1, 0, 0),
                    (1, 0, 0, 1, 0),
                    (1, 0, 0, 0, 1),
                    (1, 0, 0, 0, 2),
                    (0, 0, 0, 0, 1),
                ] {
                    script += &format!(
                        "poke vna_mode {mode}\npoke sweep_mode {sweep}\npoke card {card}\n\
                         poke card_open {opens}\npoke card_save {save}\npoke card_close {close}\n\
                         poke capture {capture}\npoke redraw 0\n"
                    );
                    script += &menu_item(&menus, "menu_sdcard_cb", format);
                    lever(&mut script, 2);
                    script += "state\nprocess 1\nstate\n";
                }
            }
            // Named saves via the text keypad (`VNA_MODE_AUTO_NAME` off): clean
            // write, write failure, missing channel, time-domain restore, and
            // busy console (`direct = 1`), plus empty-name cancel.
            for mode in [0x000u16, 0x200] {
                if mode == 0x200 && format != 2 {
                    continue;
                }
                for (card, save, capture, direct) in [
                    (1, 0, 0, 0),
                    (1, 1, 0, 0),
                    (1, 0, 1, 0),
                    (1, 0, 2, 0),
                    (1, 0, 0, 1),
                ] {
                    script += &format!(
                        "poke vna_mode {mode}\npoke sweep_mode 0x05\npoke card {card}\n\
                         poke card_open 0\npoke card_save {save}\npoke card_close 0\n\
                         poke capture {capture}\npoke direct {direct}\npoke redraw 0\n"
                    );
                    script += &menu_item(&menus, "menu_sdcard_cb", format);
                    lever(&mut script, 2);
                    for &(kx, ky) in &name_keys {
                        tap(&mut script, kx, ky);
                    }
                    tap(&mut script, enter_key.0, enter_key.1);
                    script += "state\nprocess 1\nstate\npoke direct 0\nprocess 1\nstate\n";
                }
                // Confirm on an empty name cancels without writing a file.
                script += &format!(
                    "poke vna_mode {mode}\npoke sweep_mode 0x05\npoke card 1\n\
                     poke card_open 0\npoke card_save 0\npoke card_close 0\n\
                     poke capture 0\npoke direct 0\npoke redraw 0\n"
                );
                script += &menu_item(&menus, "menu_sdcard_cb", format);
                lever(&mut script, 2);
                tap(&mut script, enter_key.0, enter_key.1);
                script += "state\n";
            }
            // A console command has the measurement: the files of the
            // measurement wait and say so later; the others are written.
            script += "poke vna_mode 1\npoke sweep_mode 0x05\npoke card 1\npoke card_open 0\n\
                       poke card_save 0\npoke card_close 0\npoke capture 0\npoke direct 1\n";
            script += &menu_item(&menus, "menu_sdcard_cb", format);
            lever(&mut script, 2);
            script +=
                "state\nprocess 1\nstate\npoke direct 0\nprocess 1\nstate\nprocess 1\nstate\n";
            bench.check(&format!("{target} save {format}"), &script, &mut reached);
        }
        // Normal-mode screenshot touch on the frequency line with a card
        // present: BMP and TIFF, both auto-named and named via the text keypad.
        let sx = (board.frequencies_x2 as i32 + board.frequencies_x3 as i32) / 2;
        let sy = board.grid_height as i32 + 3;
        let mut shot = String::new();
        for mode in [0x011u16, 0x211, 0x010, 0x210] {
            shot += &format!(
                "mode_normal\npoke vna_mode {mode}\npoke sweep_mode 0x05\npoke card 1\n\
                 poke card_open 0\npoke card_save 0\npoke card_close 0\npoke capture 0\n\
                 poke direct 0\npoke redraw 0\n"
            );
            tap(&mut shot, sx, sy);
            shot += "process 2\nstate\n";
            if mode & 1 == 0 {
                for &(kx, ky) in &name_keys {
                    tap(&mut shot, kx, ky);
                }
                tap(&mut shot, enter_key.0, enter_key.1);
                shot += "state\n";
            }
        }
        bench.check(
            &format!("{target} touch screenshot card"),
            &shot,
            &mut reached,
        );
        // LOW-3 (a): save refused because the console holds measurement I/O,
        // then the browser opens (`mode_browser` must preserve `SAVE_RETRY`),
        // then the console finishes: the retry notice displays once, as in C.
        let mut save_then_browse = String::from(
            "poke vna_mode 1\npoke sweep_mode 0x05\npoke card 1\npoke card_files 3\n\
             poke card_open 0\npoke card_save 0\npoke card_close 0\npoke capture 0\n\
             poke direct 1\n",
        );
        save_then_browse += &menu_item(&menus, "menu_sdcard_cb", 0);
        lever(&mut save_then_browse, 2);
        save_then_browse += "state\n";
        save_then_browse += &menu_item(&menus, "menu_sdcard_browse_cb", 0);
        lever(&mut save_then_browse, 2);
        save_then_browse += "state\npoke direct 0\nprocess 1\nstate\nprocess 1\nstate\n";
        bench.check(
            &format!("{target} save retry across mode_browser"),
            &save_then_browse,
            &mut reached,
        );
        let retry_rec = bench.rust_record(&save_then_browse, Fault::None);
        let retry_hex = hex(b"Busy. Retry");
        assert_eq!(
            retry_rec
                .iter()
                .filter(|line| line.ends_with(&retry_hex))
                .count(),
            1,
            "{target}: save retry notice must show once after mode_browser"
        );

        assert_reached(
            target,
            &reached,
            &["open", "save", "release_sd", "end_io", "claim", "draw_all"],
        );
    }
}
