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
    self, Arg, Board, Host, PinMode, TouchAxis, TouchLine, Ui, callbacks, draw, input, keypad, menu,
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
}

/// Deliberate faults for the negative controls.
#[derive(Clone, Copy, Default, PartialEq)]
enum Fault {
    #[default]
    None,
    /// The host already swaps the lever under a flipped display, which undoes
    /// the swap of the UI: the UI then acts as one that does not swap.
    LeverNotSwapped,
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
    cable: f32,
    /// The marker index of each `marker_search_dir`. The record leaves it
    /// out where C reads it outside the marker array.
    search_from: Vec<u16>,
    /// The ticks of each wait, for a test that sets `ticks_only`: the wait
    /// then keeps the clock and the record as they are.
    waited: Vec<u32>,
    ticks_only: bool,
    fault: Fault,
}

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
            cable: 0.0,
            search_from: Vec::new(),
            waited: Vec::new(),
            ticks_only: false,
            fault,
        }
    }

    /// Add a line to the record. The record has a size limit: a loop of the
    /// UI or of this host that does not end fails the test instead of
    /// filling the memory of the machine.
    fn record(&mut self, line: String) {
        assert!(
            self.log.len() < RECORD_LINES,
            "the record passed {RECORD_LINES} lines; the last: {:?}",
            &self.log[self.log.len() - 12..]
        );
        self.log.push(line);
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
                    input::remote_touch_set(self, state, x, y);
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
            "var_delay" => props.delay_step = float,
            "cable" => self.cable = float,
            "rtc_cal" => self.rtc_cal = float,
            "s21" => props.transmission_offset = float,
            "measure_r" => config.measurement_resistance = float,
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
            "buttons" | "touch" | "untouch" | "remote" => {
                let input = match words[0] {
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
                draw::message_box(self, Some(b"Head"), text, (a & 0xffff) as u32);
            }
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
        &mut self.app
    }
    fn app_plot(&mut self) -> (&mut AppState<POINTS>, &mut Plot) {
        (&mut self.app, &mut self.plot)
    }
    fn ui(&mut self) -> &mut Ui {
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

    fn pending_screen(&mut self, screen: u8, argument: u8) {
        self.record(format!("pending screen {screen} {argument}"));
    }
    fn pending_lever(&mut self, mode: u8, status: u8) {
        self.record(format!("pending lever {mode} {status}"));
    }
    fn pending_touch(&mut self, mode: u8, x: i16, y: i16) {
        self.record(format!("pending touch {mode} {x} {y}"));
    }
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

/// Menu items whose action is a screen or flow of a later milestone.
fn later_milestone(menu: &str, callback_data: (&str, u8)) -> bool {
    let _ = menu;
    matches!(
        callback_data,
        ("menu_config_cb", 0..=2)
            | ("menu_dfu_cb", _)
            | ("menu_brightness_acb", _)
            | ("menu_sdcard_browse_cb", _)
    )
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
    let _one = one_at_a_time();
    for (target, _, _) in BOARDS {
        let bench = Bench::new(target);
        let menus = menu_buttons(&bench);
        let mut reached = BTreeSet::new();
        for (preset, setup) in PRESETS.iter().enumerate() {
            for (name, buttons) in &menus {
                let mut script = String::new();
                for (position, (callback, data)) in buttons.iter().enumerate() {
                    if later_milestone(name, (callback, *data)) {
                        continue;
                    }
                    // Each item starts from the state of the preset: an item
                    // before it may have reset what this one needs.
                    script += &format!(
                        "{setup}mode_normal\nset {name}\nmode_menu\npoke selection {position}\n"
                    );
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
                "cal_collect",
                "cal_done",
                "cells_behind_menu",
                "clear_config",
                "eterm_defaults",
                "flip",
                "freq_offset",
                "group_delay",
                "bitmap",
                "load_properties",
                "marker_search",
                "marker_search_dir",
                "measure_mode",
                "pending",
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
                for (position, (callback, data)) in buttons.iter().enumerate() {
                    if later_milestone(name, (callback, *data)) {
                        continue;
                    }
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

/// The lever in a menu: steps, held repeat, leaving past either end, a long
/// push, and the swap of the two directions under a flipped display.
#[test]
fn menu_lever_matches_c() {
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
                // entry. The save itself is a later milestone.
                script += &format!("keypad {mode}\nstate\n");
                for &character in b"AB_9\x1a\x1aZQWERTYUIOPASDFGHJKLZXCV\x1a" {
                    let (x, y) = key_centre(board, layout, key_id(layout, character).unwrap());
                    tap(&mut script, x, y);
                }
                script += "mode_normal\n";
                // The enter key on an empty entry abandons it; after a name
                // it gives the name to the save, which is a later milestone.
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
                "atof", "atoui", "char", "digit", "pending", "rtc_set", "rtc_trim", "tcxo",
                "textsize",
            ],
        );
    }
}

/// The message box, the mode bits and the redraw of single buttons.
#[test]
fn message_box_and_modes_match_c() {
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
    fn run<const POINTS: usize, const H4: bool>(config: &Config) {
        let tables = PlotTables::default();
        let board = TestHost::<POINTS, H4>::BOARD;
        let new = || TestHost::<POINTS, H4>::new(config, &tables, Fault::None);

        // `touch_position` with equal calibration corners divides by zero
        // (ui.c:609, 611). H: libgcc gives the largest value of the sign of
        // the dividend, which the clamp makes pixel 0, and zero for a zero
        // dividend, which is the calibration offset. H4: `sdiv` gives zero.
        for flip in [false, true] {
            for (raw, h_pixel) in [(1500, 0), (500, 0), (1000, 16)] {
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
                let pixel = if H4 { 16 } else { h_pixel };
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
