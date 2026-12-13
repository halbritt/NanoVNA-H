#[path = "t07_console/effects.rs"]
mod effects;

use effects::CommandEffects;

use std::{
    cell::{Cell, RefCell},
    collections::VecDeque,
    fs::{self, File},
    io::Write,
    path::{Path, PathBuf},
    process::Command as Process,
    sync::atomic::{AtomicUsize, Ordering},
};
use vna_core::console::{
    self,
    backend::*,
    dispatch::{Activity, Admission, COMMANDS, lookup},
    input::{Echo, Line, Tokens},
    wire::{Error as WireError, Wire},
};
use vna_hal::{
    Cdc, Monotonic, Ticks, Uart,
    board::{H, H4},
};

#[derive(Default)]
struct TestClock(Cell<Ticks>);

impl Monotonic for TestClock {
    fn now(&self) -> Ticks {
        self.0.get()
    }

    fn delay(&self, span: Ticks) {
        self.0.set(self.now().wrapping_add(span));
    }
}

struct CdcPort<'a> {
    input: VecDeque<u8>,
    output: &'a RefCell<Vec<u8>>,
    cap: usize,
    scan_input: Option<&'static [u8]>,
}

impl Cdc for CdcPort<'_> {
    fn reset(&mut self, _: bool) {
        self.input.clear();
    }

    fn connected(&self) -> bool {
        true
    }

    fn generation(&self) -> u32 {
        0
    }

    fn read(&mut self, dst: &mut [u8]) -> usize {
        if let Some(byte) = self.input.pop_front() {
            dst[0] = byte;
            1
        } else {
            0
        }
    }

    fn write(&mut self, src: &[u8], _: Ticks) -> usize {
        if src.first() == Some(&0x87) {
            if let Some(input) = self.scan_input.take() {
                self.input.extend(input);
            }
        }
        let count = src.len().min(self.cap);
        self.output.borrow_mut().extend_from_slice(&src[..count]);
        count
    }
}

#[derive(Default)]
struct SerialPort {
    output: Vec<u8>,
    input: VecDeque<u8>,
    baud: u32,
    read_timeouts: Vec<Ticks>,
    write_timeouts: Vec<Ticks>,
}
impl Uart for SerialPort {
    type Error = ();

    fn read(&mut self, dst: &mut [u8], timeout: Ticks) -> usize {
        self.read_timeouts.push(timeout);
        if let Some(byte) = self.input.pop_front() {
            dst[0] = byte;
            1
        } else {
            0
        }
    }

    fn write(&mut self, src: &[u8], timeout: Ticks) -> usize {
        self.write_timeouts.push(timeout);
        self.output.push(src[0]);
        1
    }

    fn set_baud(&mut self, baud: u32) -> Result<(), ()> {
        self.baud = baud;
        Ok(())
    }

    fn reset(&mut self) {
        self.input.clear();
    }
}

struct Fixture<'io> {
    connection: Connection,
    activity: Activity,
    breaks: u8,
    file_offset: usize,
    last_frequency_change: Option<(u8, u32)>,
    grid: Cell<SweepGrid>,
    mutations: Cell<u32>,
    baud: Cell<u32>,
    capture: Capture,
    message_active: Option<bool>,
    script_console: Option<(console::Console, Wire<'io>)>,
    remote_events: Vec<bool>,
    fail_capture: bool,
    dump_samples: Option<[[u8; 2]; 192]>,
    dump_lane: Option<Option<bool>>,
    power: u8,
    delay: [f32; 2],
    offset_db: f32,
    trace_enabled: bool,
    trace_scale: f32,
    sweeping: bool,
    refresh_enabled: bool,
    reset_requested: Option<bool>,
    touch_test_requested: bool,
    flash_written: bool,
    saved_slots: [Option<u8>; 8],
    uart_sent: Vec<u8>,
    uart_read_timeouts: Vec<Ticks>,
    uart_write_timeouts: Vec<Ticks>,
    oracle_info: Option<String>,
    effects: Option<CommandEffects>,
}
impl Fixture<'_> {
    fn new(mode: u8, compressed: bool) -> Self {
        let activity = match mode {
            1 => Activity::UI | Activity::WORKSPACE_BUSY,
            2 => Activity::MEASUREMENT_IO,
            3 => Activity::UI | Activity::REMOTE_MODAL,
            _ => Activity::default(),
        };
        Self {
            connection: Connection::Usb,
            activity,
            breaks: 0,
            file_offset: 0,
            last_frequency_change: None,
            grid: Cell::new(SweepGrid {
                start: 1_000_000,
                stop: 21_000_000,
                points: 21,
            }),
            mutations: Cell::new(0),
            baud: Cell::new(115200),
            capture: Capture {
                workspace: vna_hal::workspace::HWorkspace::new(),
                dimensions: H.lcd_size,
                all_literals: false,
                compressed,
                short_row: false,
            },
            message_active: None,
            script_console: None,
            remote_events: Vec::new(),
            fail_capture: false,
            dump_samples: Some([[0; 2]; 192]),
            dump_lane: None,
            power: 255,
            delay: [0.0; 2],
            offset_db: 0.0,
            trace_enabled: false,
            trace_scale: 10.0,
            sweeping: false,
            refresh_enabled: false,
            reset_requested: None,
            touch_test_requested: false,
            flash_written: false,
            saved_slots: [None; 8],
            uart_sent: Vec::new(),
            uart_read_timeouts: Vec::new(),
            uart_write_timeouts: Vec::new(),
            oracle_info: None,
            effects: None,
        }
    }
    fn change(&self) {
        self.mutations.set(self.mutations.get() + 1);
    }
}
impl console::ScriptHost for Fixture<'_> {
    fn with_script_wire(
        &mut self,
        operation: &mut console::ScriptOperation<'_>,
    ) -> Result<(), WireError> {
        let Some((console, mut wire)) = self.script_console.take() else {
            return Err(WireError::InvalidTransfer);
        };
        let result = operation(self, &mut wire);
        self.script_console = Some((console, wire));
        result
    }
}

impl DispatchControl for Fixture<'_> {
    fn activity(&self) -> Activity {
        self.activity
    }
    fn break_sweep(&mut self) {
        self.breaks += 1;
    }
    fn set_console_command_active(&mut self, active: bool) {
        self.activity.set(Activity::CONSOLE_COMMAND_ACTIVE, active);
    }
}
impl SweepControl for Fixture<'_> {
    fn grid(&self) -> SweepGrid {
        self.effects
            .as_ref()
            .map_or_else(|| self.grid.get(), CommandEffects::grid)
    }
    fn point_count(&self) -> u16 {
        self.grid().points
    }
    fn frequency(&self, i: u16) -> u32 {
        let grid = self.grid();
        grid.start
            + if grid.points <= 1 {
                0
            } else {
                u32::from(i) * (grid.stop - grid.start) / u32::from(grid.points - 1)
            }
    }
    fn data(&self, array: u8, _: u16) -> [f32; 2] {
        match array {
            0 => [0.25, -0.5],
            1 => [0.125, 0.375],
            _ => [0.0; 2],
        }
    }
    fn bandwidth(&self) -> u16 {
        self.effects.as_ref().map_or(0, |e| e.app.config.bandwidth)
    }
    fn power(&self) -> u8 {
        self.power
    }
    fn smoothing(&self) -> u8 {
        self.effects.as_ref().map_or(0, |e| e.app.smooth_factor())
    }
    fn electrical_delay(&self, channel: u8) -> f32 {
        self.delay[usize::from(channel)]
    }
    fn s21_offset(&self) -> f32 {
        self.offset_db
    }
    fn change_sweep(&mut self, change: SweepChange) {
        if let Some(effects) = &mut self.effects {
            effects.change_sweep(change);
        }
        match change {
            SweepChange::Frequency { mode, hz } => self.last_frequency_change = Some((mode, hz)),
            SweepChange::Power(power) => self.power = power,
            SweepChange::ElectricalDelay { channel, seconds } => {
                self.delay[usize::from(channel)] = seconds
            }
            SweepChange::S21Offset(offset) => self.offset_db = offset,
            SweepChange::Resume => self.sweeping = true,
            SweepChange::Pause => self.sweeping = false,
            _ => {}
        }
        self.change();
    }
    fn scan(&mut self, scan: &Scan) {
        self.change();
        self.grid.set(SweepGrid {
            start: scan.start,
            stop: scan.stop,
            points: scan.points,
        });
    }
    fn dump(&mut self, lane: Option<bool>) -> Option<&[[u8; 2]; 192]> {
        self.dump_lane = Some(lane);
        self.dump_samples.as_ref()
    }
}
impl StorageControl for Fixture<'_> {
    fn cal_flags(&self) -> u16 {
        self.effects
            .as_ref()
            .map_or(0, |e| e.app.props.calibration_status)
    }
    fn calibrate(&mut self, operation: u8) {
        if let Some(effects) = &mut self.effects {
            effects.calibrate(operation);
        }
        self.change();
    }
    fn save_config(&mut self) -> bool {
        self.flash_written = true;
        if let Some(effects) = &mut self.effects {
            effects.config_saved = true;
        }
        true
    }
    fn clear_config_and_slots(&mut self) -> bool {
        if let Some(effects) = &mut self.effects {
            effects.config_saved = false;
            self.saved_slots.fill(None);
        }
        true
    }
    fn save_slot(&mut self, slot: u8) -> bool {
        self.saved_slots[usize::from(slot)] = Some(self.power);
        true
    }
    fn recall_slot(&mut self, slot: u8) -> bool {
        if let Some(power) = self.saved_slots[usize::from(slot)] {
            self.power = power;
            true
        } else {
            false
        }
    }
}
impl UiControl for Fixture<'_> {
    fn trace(&self, index: u8) -> Trace {
        Trace {
            enabled: self.trace_enabled && index == 0,
            name: b"LOGMAG",
            channel: 0,
            scale: self.trace_scale,
            reference: 0.0,
        }
    }
    fn marker(&self, _: u8) -> Marker {
        Marker {
            enabled: false,
            index: 0,
            hz: 0,
        }
    }
    fn palette_rgb(&self, _: u8) -> u32 {
        0
    }
    fn change_plot(&mut self, change: PlotChange) {
        if let Some(effects) = &mut self.effects {
            effects.change_plot(change);
        }
        if let PlotChange::Scale { trace: 0, scale } = change {
            self.trace_scale = scale;
        }
        self.change();
    }
    fn touch_calibration(&mut self) -> [i16; 4] {
        [320, 480, 3600, 3500]
    }
    fn touch_test(&mut self) {
        self.touch_test_requested = true;
        self.change();
    }
    fn message(&mut self, delay: u32, text: Option<&[u8]>, header: Option<&[u8]>) {
        if let Some(effects) = &mut self.effects {
            effects.message = Some((delay, text.map(<[u8]>::to_vec), header.map(<[u8]>::to_vec)));
        }
        self.message_active = Some(self.activity.intersects(Activity::CONSOLE_COMMAND_ACTIVE));
        self.change();
        if delay == 0
            && let Some((console, mut wire)) = self.script_console.take()
        {
            let remote = self.activity.intersects(Activity::REMOTE_MODAL);
            self.activity.set(Activity::REMOTE_MODAL, true);
            for _ in 0..3 {
                assert!(console.poll(self, &mut wire, &H).is_ok());
            }
            self.activity.set(Activity::REMOTE_MODAL, remote);
            self.script_console = Some((console, wire));
        }
    }
    fn refresh(&mut self, enabled: Option<bool>) {
        if let Some(enabled) = enabled {
            self.refresh_enabled = enabled;
        }
        self.change();
    }
    fn remote_touch(&mut self, pressed: bool, x: i16, y: i16) {
        if let Some(effects) = &mut self.effects {
            effects.touch = Some((pressed, x, y));
        }
        self.remote_events.push(pressed);
        self.change();
    }
}
impl SynthControl for Fixture<'_> {
    fn rf_debug(&mut self, emit: &mut dyn FnMut(&[u8]) -> bool) {
        emit(b"rfdbg stub\r\n");
    }
    fn offset(&self) -> i32 {
        self.effects.as_ref().map_or(12000, |e| e.offset)
    }
    fn tcxo(&self) -> u32 {
        self.effects.as_ref().map_or(26_000_000, |e| e.tcxo)
    }
    fn threshold(&self) -> u32 {
        self.effects
            .as_ref()
            .map_or(300_000_110, |e| e.app.config.harmonic_threshold)
    }
    fn set_frequency(&mut self, hz: u32) {
        if let Some(effects) = &mut self.effects {
            effects.frequency = hz;
        }
        self.change();
    }
    fn set_offset(&mut self, hz: i32) {
        if let Some(effects) = &mut self.effects {
            effects.offset = hz;
        }
        self.change();
    }
    fn set_tcxo(&mut self, hz: u32) {
        if let Some(effects) = &mut self.effects {
            effects.tcxo = hz;
        }
        self.change();
    }
    fn set_threshold(&mut self, hz: u32) {
        if let Some(effects) = &mut self.effects {
            effects.app.config.harmonic_threshold = hz;
        }
        self.change();
    }
}
impl System for Fixture<'_> {
    fn connection(&self) -> Connection {
        self.connection
    }
    fn serial_speed(&self) -> u32 {
        self.baud.get()
    }
    fn update_serial_speed(&mut self, baud: u32) {
        self.baud.set(baud);
    }
    fn battery_mv(&self) -> i16 {
        4000
    }
    fn battery_offset(&self) -> i16 {
        450
    }
    fn set_battery_offset(&mut self, _: i16) {
        self.change();
    }
    fn rtc_bcd(&self) -> (u32, u32) {
        self.effects.as_ref().map_or((0, 0), |e| e.rtc)
    }
    fn set_rtc_bcd(&mut self, date: u32, time: u32) -> bool {
        if let Some(effects) = &mut self.effects {
            effects.rtc = (date, time);
        }
        self.change();
        true
    }
    fn set_rtc_ppm(&mut self, ppm: f32) {
        if let Some(effects) = &mut self.effects {
            effects.rtc_ppm = ppm;
        }
        self.change();
    }
    fn configure(&mut self, mode: u8, operation: u32) {
        if let Some(effects) = &mut self.effects {
            effects.configure(mode, operation);
        }
        self.change();
    }
    fn request_reset(&mut self, dfu: bool) {
        self.reset_requested = Some(dfu);
        self.change();
    }
    fn version(&self) -> &[u8] {
        b"1.2.50"
    }
    fn info(&self) -> &[u8] {
        self.oracle_info
            .as_deref()
            .unwrap_or("fixture\r\n")
            .as_bytes()
    }
}

impl SdFiles for Fixture<'_> {
    fn check_mount(&mut self) -> Result<(), SdError> {
        Ok(())
    }
    fn list(
        &mut self,
        pattern: &[u8],
        emit: &mut dyn FnMut(&[u8], u32) -> bool,
    ) -> Result<(), SdError> {
        if pattern == b"*.s1p" {
            emit(b"trace1.s1p", 17);
        }
        Ok(())
    }
    fn read(
        &mut self,
        name: &[u8],
        mode: vna_core::files::shell::ReadMode,
        emit: &mut dyn FnMut(&[u8]) -> bool,
    ) -> Result<(), SdError> {
        assert_eq!(mode, vna_core::files::shell::ReadMode::Legacy, "cb6427c fixture");
        if let Some(effects) = &mut self.effects {
            return effects.read_file(name, emit);
        }
        self.file_offset = 0;
        let data = b"abc123";
        if emit(&(data.len() as u32).to_le_bytes()) {
            for chunk in data.chunks(2) {
                self.file_offset += chunk.len();
                if !emit(chunk) {
                    break;
                }
            }
        }
        self.change();
        Ok(())
    }
    fn remove(&mut self, name: &[u8]) -> Result<(), SdError> {
        if let Some(effects) = &mut self.effects {
            return effects.delete_file(name);
        }
        Ok(())
    }
}

struct Capture {
    workspace: vna_hal::workspace::HWorkspace,
    dimensions: (u16, u16),
    all_literals: bool,
    compressed: bool,
    short_row: bool,
}

impl ScreenRead for Capture {
    fn dimensions(&self) -> (u16, u16) {
        self.dimensions
    }

    fn palette(&self) -> [u16; 32] {
        let mut palette = core::array::from_fn(|i| 0x1234 + i as u16);
        if !self.all_literals {
            // Two consecutive unmatched pixels become two zero indices.
            palette[2..4].fill(0xffff);
        }
        palette
    }

    fn row(&mut self, y: u16) -> Result<(&[u8], &mut [u8]), FrameError> {
        let (pixels, scratch) = self.workspace.cells();
        let row = &mut pixels[..usize::from(self.dimensions.0) * 2];
        // The C fixture fills only the first row of a two-row raw read.
        if self.compressed || y % 2 == 0 {
            for (i, pixel) in row.chunks_exact_mut(2).enumerate() {
                let color = if self.all_literals { i % 32 } else { i };
                pixel.copy_from_slice(&(0x1234 + color as u16).to_le_bytes());
            }
        } else {
            row.fill(0);
        }
        let row = if self.short_row {
            &row[..row.len() - 2]
        } else {
            row
        };
        Ok((row, scratch))
    }
}
impl DisplayRead for Fixture<'_> {
    fn capture(&mut self) -> Result<&mut dyn ScreenRead, FrameError> {
        if self.fail_capture {
            return Err(FrameError);
        }
        Ok(&mut self.capture)
    }
}

struct Scratch(PathBuf);
impl Drop for Scratch {
    fn drop(&mut self) {
        fs::remove_dir_all(&self.0).unwrap();
    }
}

const DUMP_SAMPLE_PATTERN: [i16; 12] = [
    i16::MIN,
    -32767,
    -257,
    -256,
    -1,
    0,
    1,
    128,
    255,
    256,
    32766,
    i16::MAX,
];
const DUMP_TRANSCRIPT_MODE: u8 = 4;

const EXTENDED_MODE: u8 = 5;
const EFFECTS_MODE: u8 = 6;
const CONTINUE_MODE: u8 = 128;

struct Oracle {
    scratch: Scratch,
    exe: PathBuf,
}

fn c_oracle(target: &str) -> Oracle {
    static RUN: AtomicUsize = AtomicUsize::new(0);
    let here = Path::new(env!("CARGO_MANIFEST_DIR"));
    let helper = concat!(env!("CARGO_MANIFEST_DIR"), "/../../checks/c-baseline");
    let printed = Process::new(helper).output().unwrap();
    assert!(
        printed.status.success(),
        "{helper} failed: {}",
        String::from_utf8_lossy(&printed.stderr)
    );
    let baseline = PathBuf::from(String::from_utf8(printed.stdout).unwrap().trim_end());
    let temp = Path::new(env!("CARGO_TARGET_TMPDIR"));
    let run = RUN.fetch_add(1, Ordering::Relaxed);
    let scratch = Scratch(temp.join(format!("t07-console-{}-{run}", std::process::id())));
    fs::create_dir_all(&scratch.0).unwrap();
    let c_fixture =
        fs::read_to_string(baseline.join("tests/host/test_wi7_save_export_import.c")).unwrap();
    assert_eq!(c_fixture.matches("int main(void) {").count(), 1);
    let wait_hook = "void host_wfi_hook(void) {";
    assert_eq!(c_fixture.matches(wait_hook).count(), 1);
    let font_stub = "void lcd_set_font(int type) { (void)type; }";
    assert_eq!(c_fixture.matches(font_stub).count(), 1);
    let pattern = DUMP_SAMPLE_PATTERN
        .map(|value| value.to_string())
        .join(", ");
    // The host has no audio IRQ. Feed interleaved samples into the pinned
    // firmware's dump copier while its real command waits for samples.
    let dump_wait = format!(
        r#"{wait_hook}
  if (dump_len > 0) {{
    const audio_sample_t pattern[] = {{{pattern}}};
    audio_sample_t frames[2 * ARRAY_COUNT(pattern)];
    for (size_t i = 0; i < ARRAY_COUNT(pattern); ++i) {{
      frames[2 * i] = pattern[i];
      frames[2 * i + 1] = pattern[(i + 1) % ARRAY_COUNT(pattern)];
    }}
    while (dump_len > 0) duplicate_buffer_to_dump(frames, ARRAY_COUNT(frames));
    wait_count = 0;
    return;
  }}"#
    );
    let mut c_fixture = c_fixture
        .replace("int main(void) {", "int wi7_test_main(void) {")
        .replace(wait_hook, &dump_wait);
    // The pinned handlers run unchanged. Replace the host fixture's
    // peripheral boundaries so modal commands can return and be observed.
    let main_include = "#include \"../../main.c\"";
    assert_eq!(c_fixture.matches(main_include).count(), 1);
    let main_hooks = r#"
#define NVIC_SystemReset oracle_reset
#define si5351_set_frequency oracle_frequency
#define si5351_set_frequency_offset oracle_offset
#define si5351_set_tcxo oracle_tcxo
#define remote_touch_set oracle_touch
#define rtc_set_time oracle_rtc_set_time
#define rtc_set_cal oracle_rtc_set_cal
#define ui_message_box oracle_message
static FRESULT oracle_sd_open(FIL *, const TCHAR *, BYTE);
static FRESULT oracle_sd_close_file(void);
static FRESULT oracle_sd_unlink(const TCHAR *);
#define f_open oracle_sd_open
#define sd_close_file oracle_sd_close_file
#define f_unlink oracle_sd_unlink
#define ui_enter_dfu oracle_enter_dfu
#define ui_touch_cal_exec oracle_touchcal
#define ui_touch_draw_test oracle_touchtest
#define sdReadTimeout oracle_serial_read
#define sdWriteTimeout oracle_serial_write
#define streamWrite oracle_stream_write
#define draw_all oracle_draw_all
"#;
    let main_unhooks = r#"
#undef draw_all
#undef streamWrite
#undef sdWriteTimeout
#undef sdReadTimeout
#undef ui_touch_draw_test
#undef ui_touch_cal_exec
#undef ui_enter_dfu
#undef f_unlink
#undef sd_close_file
#undef f_open
#undef ui_message_box
#undef rtc_set_cal
#undef rtc_set_time
#undef remote_touch_set
#undef si5351_set_tcxo
#undef si5351_set_frequency_offset
#undef si5351_set_frequency
#undef NVIC_SystemReset
"#;
    c_fixture = c_fixture.replace(
        main_include,
        &format!("{main_hooks}\n{main_include}\n{main_unhooks}"),
    );
    let storage_include = "#include \"../../data_storage.c\"";
    assert_eq!(c_fixture.matches(storage_include).count(), 1);
    c_fixture = c_fixture.replace(
        storage_include,
        "#define flash_erase_pages oracle_flash_erase\n#include \"../../data_storage.c\"\n#undef flash_erase_pages",
    );
    let empty_findnext =
        "FRESULT f_findnext(DIR *dp, FILINFO *fno) { (void)dp; (void)fno; return FR_NO_FILE; }";
    assert_eq!(c_fixture.matches(empty_findnext).count(), 1);
    c_fixture = c_fixture.replace(empty_findnext, "");

    let exe = scratch.0.join("oracle");
    let mut command = Process::new("cc");
    command.env("SOURCE_DATE_EPOCH", "0");
    command.args(["-std=c11", "-O2", "-Wno-int-to-pointer-cast"]);
    if target == "F303" {
        command.arg("-DNANOVNA_F303");
        // Match the existing host font stubs and the H4-only DAC calls.
        c_fixture = c_fixture.replace(font_stub, "");
        c_fixture.push_str(
            "\nconst uint8_t x7x11b_bits[256 * 11] = {0};\n\
             void dac_init(void) {}\n\
             void dac_setvalue_ch2(uint16_t value) { (void)value; }\n",
        );
    }
    fs::write(scratch.0.join("oracle_fixture.c"), c_fixture).unwrap();
    let compiled = command
        .arg("-I")
        .arg(baseline.join("tests/host"))
        .arg("-I")
        .arg(&baseline)
        .arg("-I")
        .arg(baseline.join("tests/host/stubs"))
        .arg("-I")
        .arg(baseline.join(format!("NANOVNA_STM32_{target}")))
        .arg("-I")
        .arg(&scratch.0)
        .arg(here.join("tests/t07_console_oracle.c"))
        .arg("-lm")
        .arg("-o")
        .arg(&exe)
        .output()
        .unwrap();
    assert!(
        compiled.status.success(),
        "{}",
        String::from_utf8_lossy(&compiled.stderr)
    );
    Oracle { scratch, exe }
}

impl Oracle {
    fn run(&self, cases: &[(u8, &[u8])]) -> std::process::Output {
        let path = self.scratch.0.join("input");
        let mut input = File::create(&path).unwrap();
        for (mode, line) in cases {
            input
                .write_all(&[*mode, line.len().try_into().unwrap()])
                .unwrap();
            input.write_all(line).unwrap();
        }
        drop(input);
        // A fault in one host C case must leave the other cases runnable.
        Process::new("timeout")
            .arg("10s")
            .arg(&self.exe)
            .stdin(File::open(path).unwrap())
            .output()
            .unwrap()
    }
}

fn transcripts_for(target: &str, cases: &[(u8, &[u8])]) -> Vec<u8> {
    let output = c_oracle(target).run(cases);
    assert!(
        output.status.success(),
        "{:?}: {}",
        output.status,
        String::from_utf8_lossy(&output.stderr)
    );
    output.stdout
}

fn command_bytes(mode: u8, line: &[u8]) -> Vec<u8> {
    command_bytes_for(&H, mode, line)
}

fn command_bytes_for(board: &vna_hal::board::Capabilities, mode: u8, line: &[u8]) -> Vec<u8> {
    let mut fixture = Fixture::new(mode, line == b"capture compressed");
    fixture.capture.dimensions = board.lcd_size;
    command_bytes_with_fixture(&mut fixture, board, line)
}

fn command_bytes_with_fixture(
    fixture: &mut Fixture<'_>,
    board: &vna_hal::board::Capabilities,
    line: &[u8],
) -> Vec<u8> {
    let (result, bytes) = run_command_with_fixture(fixture, board, line);
    assert!(
        result.is_ok(),
        "command {:?}",
        String::from_utf8_lossy(line)
    );
    bytes
}

fn poll_and_dispatch(
    console: &console::Console,
    fixture: &mut Fixture<'_>,
    wire: &Wire<'_>,
    board: &vna_hal::board::Capabilities,
) -> Result<(), WireError> {
    console.poll(fixture, wire, board)?;
    console.dispatch(fixture, wire, board)
}

fn run_command_with_fixture(
    fixture: &mut Fixture<'_>,
    board: &vna_hal::board::Capabilities,
    line: &[u8],
) -> (Result<(), WireError>, Vec<u8>) {
    let output = RefCell::new(Vec::new());
    let mut input = VecDeque::new();
    if line != b"@region" {
        input.extend(line);
        input.push_back(b'\r');
    }
    let mut usb = CdcPort {
        input,
        output: &output,
        cap: 7,
        scan_input: None,
    };
    let mut uart = SerialPort::default();
    if line.starts_with(b"usart ") {
        uart.input.extend(b"UART reply\r\n");
    }
    let clock = TestClock::default();
    let wire = Wire::new(&mut usb, &mut uart, &clock, Connection::Usb);
    let console = console::Console::default();
    if line == b"@region" {
        assert!(console.poll(fixture, &wire, board).is_ok());
        output.borrow_mut().clear();
        let result = console.send_region(
            &wire,
            Region {
                x: -1,
                y: 2,
                width: 3,
                height: 4,
                fill: true,
                pixels: &[0x34, 0x12],
            },
        );
        return (result, output.into_inner());
    }
    let result = poll_and_dispatch(&console, fixture, &wire, board);
    fixture.uart_sent = uart.output;
    fixture.uart_read_timeouts = uart.read_timeouts;
    fixture.uart_write_timeouts = uart.write_timeouts;
    let transcript = output.into_inner();
    // The C oracle returns only the handler bytes. Check the Rust framing too.
    let prefix = [console::wire::GREETING, console::wire::PROMPT, line, b"\r\n"].concat();
    let reply = transcript
        .strip_prefix(prefix.as_slice())
        .expect("greeting and echo");
    let bytes = reply
        .strip_suffix(console::wire::PROMPT)
        .expect("command prompt");
    (result, bytes.to_vec())
}

#[test]
fn dump_replies_and_lanes_match_c() {
    // matrix: CMD-dump H,H4 [query,set]
    let cases: [(&[u8], Option<bool>); 3] = [
        (b"dump", None),
        (b"dump 1", Some(false)),
        (b"dump 0", Some(true)),
    ];
    for (target, board) in [("F072", &H), ("F303", &H4)] {
        let reference =
            transcripts_for(target, &cases.map(|(line, _)| (DUMP_TRANSCRIPT_MODE, line)));
        let mut remaining = reference.as_slice();
        for (line, lane) in cases {
            let expected = take_transcript(&mut remaining);
            let mut fixture = Fixture::new(0, false);
            let shift = usize::from(lane.unwrap_or(false));
            let samples = std::array::from_fn(|i| {
                DUMP_SAMPLE_PATTERN[(i + shift) % DUMP_SAMPLE_PATTERN.len()].to_le_bytes()
            });
            fixture.dump_samples = Some(samples);
            let actual = command_bytes_with_fixture(&mut fixture, board, line);
            assert_eq!(fixture.dump_lane, Some(lane), "{target} {line:?}");
            assert_eq!(actual, expected, "{target} {line:?}");
        }
        assert!(remaining.is_empty());

        let mut fixture = Fixture::new(0, false);
        fixture.dump_samples = None;
        let (result, bytes) = run_command_with_fixture(&mut fixture, board, b"dump");
        assert!(
            matches!(result, Err(WireError::InvalidTransfer)),
            "{target}"
        );
        assert_eq!(fixture.dump_lane, Some(None), "{target}");
        assert!(bytes.is_empty(), "{target}");
    }
}

#[test]
fn compressed_h4_literal_row_uses_the_full_c_capacity() {
    // matrix: CMD-capture H4 [query]
    let mut fixture = Fixture::new(0, true);
    fixture.capture.dimensions = (H4.lcd_size.0, 1);
    fixture.capture.all_literals = true;
    fixture.capture.workspace.cells().1.fill(0xff);
    let bytes = command_bytes_with_fixture(&mut fixture, &H4, b"capture compressed");
    assert_eq!(&bytes[..10], b"BM\xe0\x01\x01\0\x08\x01\x40\0");
    assert_eq!(&bytes[74..76], &485u16.to_le_bytes());
    // C emits the first literal alone and then at most 128 per packet.
    let mut expected = vec![0, 0];
    for start in [1, 129, 257, 385] {
        let end = (start + 128).min(480);
        expected.push((end - start - 1) as u8);
        expected.extend((start..end).map(|i| (i % 32) as u8));
    }
    assert_eq!(&bytes[76..], expected);
}

#[test]
fn compressed_capture_rejects_a_short_row() {
    // matrix: CMD-capture H4 [error]
    let mut fixture = Fixture::new(0, true);
    fixture.capture.dimensions = (H4.lcd_size.0, 1);
    fixture.capture.short_row = true;
    let (result, bytes) = run_command_with_fixture(&mut fixture, &H4, b"capture compressed");
    assert!(matches!(result, Err(WireError::Display)));
    assert_eq!(bytes.len(), 74); // The header and palette precede the first row.
}

fn report_transcript(
    target: &str,
    line: &[u8],
    expected: &[u8],
    actual: &[u8],
    result: Result<(), WireError>,
) -> bool {
    if result.is_ok() && actual == expected {
        return true;
    }
    let offset = actual
        .iter()
        .zip(expected)
        .position(|(a, b)| a != b)
        .unwrap_or(actual.len().min(expected.len()));
    let start = offset.saturating_sub(16);
    let end = offset + 112;
    eprintln!(
        "{target} {:?}: Rust returned success={}; first difference at {offset}, C {} bytes, Rust {} bytes\nC: {:?}\nRust: {:?}",
        String::from_utf8_lossy(line),
        result.is_ok(),
        expected.len(),
        actual.len(),
        &expected[start..expected.len().min(end)],
        &actual[start..actual.len().min(end)],
    );
    false
}

#[test]
fn command_replies_match_c() {
    // matrix: CMD-scan H,H4 [usage,query,error]
    // matrix: CMD-scan_bin H,H4 [query]
    // matrix: CMD-data H,H4 [query,error]
    // matrix: CMD-frequencies H,H4 [query]
    // matrix: CMD-freq H,H4 [usage]
    // matrix: CMD-sweep H,H4 [usage,query]
    // matrix: CMD-offset H,H4 [usage,query]
    // matrix: CMD-bandwidth H,H4 [query]
    // matrix: CMD-time H,H4 [usage,query,admission]
    // matrix: CMD-sd_read H,H4 [usage]
    // matrix: CMD-sd_delete H,H4 [usage]
    // matrix: CMD-clearconfig H,H4 [usage,error]
    // matrix: CMD-pause H,H4 [admission]
    // matrix: CMD-msg H,H4 [usage]
    // matrix: CMD-cal H,H4 [usage,query]
    // matrix: CMD-trace H,H4 [usage]
    // matrix: CMD-marker H,H4 [usage]
    // matrix: CMD-capture H,H4 [query,admission]
    // matrix: CMD-measure H,H4 [usage]
    // matrix: CMD-touch H,H4 [admission]
    // matrix: CMD-release H,H4 [admission]
    // matrix: CMD-vbat H,H4 [query]
    // matrix: CMD-tcxo H,H4 [usage,query]
    // matrix: CMD-smooth H,H4 [usage,query]
    // matrix: CMD-config H,H4 [usage,admission]
    // matrix: CMD-usart_cfg H,H4 [query]
    // matrix: CMD-vbat_offset H,H4 [query]
    // matrix: CMD-transform H,H4 [usage]
    // matrix: CMD-threshold H,H4 [usage,query]
    // matrix: CMD-help H,H4 [query,admission]
    // matrix: CMD-version H,H4 [query]
    // matrix: CMD-color H,H4 [usage,query]
    let cases: &[(u8, &[u8])] = &[
        (0, b"help"),
        (0, b"dac"),
        (0, b"version"),
        (0, b"vbat"),
        (0, b"vbat_offset"),
        (0, b""),
        (0, b"whoami"),
        (0, b"freq a b c d e"),
        (0, b"freq"),
        (0, b"offset"),
        (0, b"cal bad"),
        (0, b"cal"),
        (0, b"config"),
        (0, b"transform"),
        (0, b"measure"),
        (0, b"msg"),
        (0, b"time"),
        (0, b"bandwidth"),
        (0, b"sweep"),
        (0, b"sweep q 1"),
        (0, b"trace 4"),
        (0, b"marker 9"),
        (0, b"clearconfig b"),
        (0, b"clearconfig"),
        (0, b"sd_read"),
        (0, b"sd_delete"),
        (0, b"usart_cfg"),
        (0, b"tcxo"),
        (0, b"threshold"),
        (0, b"smooth"),
        (0, b"color"),
        (0, b"data 9"),
        (0, b"frequencies"),
        (0, b"data 0"),
        (0, b"capture"),
        (0, b"capture compressed"),
        (0, b"@region"),
        (0, b"scan"),
        (0, b"scan 2000000 1000000"),
        (0, b"scan 1000000 2000000 102"),
        (0, b"scan 1000000 2000000 2 7"),
        (0, b"scan_bin 1000000 2000000 2 7"),
        (0, b"scan_bin 1000000 2000000 2"),
        (0, b"scan 1000000 1000000 1 129"),
        (1, b"capture"),
        (1, b"config"),
        (1, b"pause"),
        (1, b"touch 1 2"),
        (2, b"time"),
        (2, b"help"),
        (2, b"release"),
        (3, b"config"),
        (3, b"release"),
    ];
    let mut failures = 0;
    for (target, board) in [("F072", &H), ("F303", &H4)] {
        let oracle = c_oracle(target);
        let mut compared = 0;
        for &(mode, line) in cases {
            let output = oracle.run(&[(mode, line)]);
            if !output.status.success() {
                failures += 1;
                report_oracle_failure(target, line, &output);
                continue;
            }
            let mut unread = output.stdout.as_slice();
            let expected = take_transcript(&mut unread);
            assert!(unread.is_empty());
            let mut fixture = Fixture::new(mode, line == b"capture compressed");
            fixture.capture.dimensions = board.lcd_size;
            let (result, actual) = run_command_with_fixture(&mut fixture, board, line);
            compared += 1;
            if line == b"sd_read" {
                assert_eq!(expected, b"usage: sd_read {filename}\r\n", "{target} cb6427c");
                assert!(result.is_ok());
                assert_eq!(actual, b"usage: sd_read {filename} [checked]\r\n", "{target} 7f646b9");
                continue;
            }
            if !report_transcript(target, line, expected, &actual, result) {
                failures += 1;
            }
        }
        println!(
            "{target}: {} existing cases run, {compared} compared",
            cases.len()
        );
    }
    assert_eq!(
        failures, 0,
        "existing C console oracle failures or mismatches"
    );
}

fn take_transcript<'a>(unread: &mut &'a [u8]) -> &'a [u8] {
    let (length, rest) = unread.split_first_chunk::<4>().unwrap();
    let (expected, rest) = rest.split_at(u32::from_le_bytes(*length) as usize);
    *unread = rest;
    expected
}

fn report_oracle_failure(target: &str, line: &[u8], output: &std::process::Output) {
    eprintln!(
        "{target} {:?}: host C oracle exited {} after {} output bytes\n{}",
        String::from_utf8_lossy(line),
        output.status,
        output.stdout.len(),
        String::from_utf8_lossy(&output.stderr),
    );
}

fn extended_fixture(board: &vna_hal::board::Capabilities) -> Fixture<'static> {
    let mut fixture = Fixture::new(0, false);
    fixture.capture.dimensions = board.lcd_size;
    fixture.trace_enabled = true;
    let (width, height) = board.lcd_size;
    let adc_khz = if width == 320 { 192 } else { 384 };
    // The host baseline defines BOARD_NAME and the three platform strings
    // in its stub hal.h. Its compiler uses a fixed SOURCE_DATE_EPOCH above.
    fixture.oracle_info = Some(format!(
        concat!(
            "Board: NanoVNA-H\r\n2019-2026 Copyright NanoVNA.com\r\n",
            "based on  @DiSlord @edy555 ... source\r\nLicensed under GPL.\r\n",
            "Version: 1.2.50 [p:{}, IF:12k, ADC:{}k, Lcd:{}x{}]\r\n",
            "Build Time: Jan  1 1970 - 00:00:00\r\n",
            "Architecture: HOST Core Variant: HOST\r\nPlatform: HOST\r\n",
        ),
        board.max_points, adc_khz, width, height,
    ));
    fixture
}

// An @ line reports a host-boundary effect as a separate transcript frame.
// Neither side sends the observation through firmware's command parser.
fn observe_effect(fixture: &Fixture<'_>, line: &[u8]) -> Option<Vec<u8>> {
    if let Some(effect) = fixture
        .effects
        .as_ref()
        .and_then(|e| e.observe(line, fixture.saved_slots[1].is_some()))
    {
        return Some(effect);
    }
    Some(match line {
        b"@resume" => vec![u8::from(fixture.sweeping)],
        b"@refresh" => vec![u8::from(fixture.refresh_enabled)],
        b"@reset" => fixture
            .reset_requested
            .map_or_else(|| vec![0], |dfu| vec![1, u8::from(dfu)]),
        b"@touchtest" => vec![u8::from(fixture.touch_test_requested)],
        b"@flash" => vec![u8::from(fixture.flash_written)],
        b"@slot1" => vec![u8::from(fixture.saved_slots[1].is_some())],
        b"@serial" => fixture.uart_sent.clone(),
        b"@serial-timeouts" => {
            // Rust's one-byte fixture I/O uses more calls than C's bulk I/O.
            // Compare the timeout used by every call, separately by direction.
            let mut observation = Vec::new();
            for (direction, calls) in [
                ("read", &fixture.uart_read_timeouts),
                ("write", &fixture.uart_write_timeouts),
            ] {
                let first = calls
                    .first()
                    .unwrap_or_else(|| panic!("no UART {direction}"));
                assert!(
                    calls.iter().all(|timeout| timeout == first),
                    "inconsistent UART {direction} timeouts: {calls:?}"
                );
                observation.extend_from_slice(&first.0.to_le_bytes());
            }
            observation
        }
        _ => return None,
    })
}

fn report_saturated_trace(
    target: &str,
    expected: &[u8],
    actual: &[u8],
    result: Result<(), WireError>,
) -> bool {
    const PREFIX: &[u8] = b"0 LOGMAG S11 ";
    const SCALE_INTEGER: &[u8] = b"4294967040";
    const SUFFIX: &[u8] = b".000000000 0.000000000\r\n";

    let Some(c_scale_integer) = expected
        .strip_prefix(PREFIX)
        .and_then(|fields| fields.strip_suffix(SUFFIX))
        .filter(|field| !field.is_empty() && field.iter().all(u8::is_ascii_digit))
    else {
        eprintln!("{target} trace: unexpected C readback layout: {expected:?}");
        return false;
    };
    if c_scale_integer == SCALE_INTEGER {
        eprintln!(
            "{target} trace: C now prints the saturated scale. Recheck the COMPAT.md decision."
        );
        return false;
    }

    let expected_rust = [PREFIX, SCALE_INTEGER, SUFFIX].concat();
    report_transcript(target, b"trace", &expected_rust, actual, result)
}

#[test]
fn saturated_trace_comparison_allows_a_different_integer_width() {
    let saturated = b"0 LOGMAG S11 4294967040.000000000 0.000000000\r\n";
    let short_c = b"0 LOGMAG S11 0.000000000 0.000000000\r\n";
    assert!(report_saturated_trace(
        "fixture",
        short_c,
        saturated,
        Ok(())
    ));
    let empty_integer = b"0 LOGMAG S11 .000000000 0.000000000\r\n";
    let changed_fraction = b"0 LOGMAG S11 0.000000001 0.000000000\r\n";
    let changed_position = b"0 LOGMAG S11 0.000000000 1.000000000\r\n";
    for malformed in [empty_integer.as_slice(), changed_fraction, changed_position] {
        assert!(!report_saturated_trace(
            "fixture",
            malformed,
            saturated,
            Ok(())
        ));
    }
    assert!(!report_saturated_trace("fixture", short_c, short_c, Ok(())));
}

#[test]
fn extended_command_replies_match_c() {
    // matrix: CMD-power H,H4 [query,set,effect]
    // matrix: CMD-sd_list H,H4 [query]
    // matrix: CMD-saveconfig H,H4 [set,effect]
    // matrix: CMD-touchcal H,H4 [query]
    // matrix: CMD-touchtest H,H4 [effect]
    // matrix: CMD-resume H,H4 [effect]
    // matrix: CMD-save H,H4 [effect]
    // matrix: CMD-recall H,H4 [effect]
    // matrix: CMD-edelay H,H4 [query,set,effect]
    // matrix: CMD-s21offset H,H4 [query,set,effect]
    // matrix: CMD-refresh H,H4 [set,effect]
    // matrix: UI-REMOTE H,H4 [set,effect]
    // matrix: CMD-reset H,H4 [set,effect]
    // matrix: CMD-usart H,H4 [query,effect]
    // matrix: CMD-info H,H4 [query]
    // COMPAT.md, "Float formatting exceeds the 32-bit integer range":
    // C's conversion in chprintf.c:175-188 is undefined for this scale.
    let trace_saturation: &[&[u8]] = &[b"trace 0 scale 1e10", b"trace"];
    // All these commands are present on both pinned targets. Each row runs
    // on a fresh device, with state retained for commands within that row.
    let cases: &[&[&[u8]]] = &[
        &[b"power 2", b"power"],
        &[b"sd_list *.s1p"],
        &[b"saveconfig", b"@flash"],
        &[b"touchcal"],
        &[b"touchtest", b"@touchtest"],
        &[b"resume", b"@resume"],
        &[b"save 1", b"@slot1"],
        &[b"power 2", b"save 1", b"power 3", b"recall 1", b"power"],
        &[b"edelay 1500", b"edelay"],
        &[b"s21offset 1.5", b"s21offset"],
        &[
            b"refresh on",
            b"@refresh",
            b"refresh invalid",
            b"@refresh",
            b"refresh off",
            b"@refresh",
            b"refresh invalid",
            b"@refresh",
        ],
        &[b"reset", b"@reset"],
        &[b"reset dfu", b"@reset"],
        &[b"usart ping 5", b"@serial", b"@serial-timeouts"],
        &[b"info"],
        trace_saturation,
    ];
    let mut failures = 0;
    for (target, board) in [("F072", &H), ("F303", &H4)] {
        let oracle = c_oracle(target);
        let mut compared = 0;
        for &steps in cases {
            let input: Vec<_> = steps
                .iter()
                .enumerate()
                .map(|(i, &line)| (if i == 0 { EXTENDED_MODE } else { CONTINUE_MODE }, line))
                .collect();
            let output = oracle.run(&input);
            if !output.status.success() {
                failures += 1;
                report_oracle_failure(target, steps[0], &output);
                continue;
            }
            let mut fixture = extended_fixture(board);
            let mut unread = output.stdout.as_slice();
            let mut matching = true;
            for &line in steps {
                let expected = take_transcript(&mut unread);
                let (result, actual) = match observe_effect(&fixture, line) {
                    Some(effect) => (Ok(()), effect),
                    None => run_command_with_fixture(&mut fixture, board, line),
                };
                matching &= if steps == trace_saturation && line == b"trace" {
                    report_saturated_trace(target, expected, &actual, result)
                } else {
                    report_transcript(target, line, expected, &actual, result)
                };
            }
            assert!(unread.is_empty());
            compared += 1;
            if !matching {
                failures += 1;
            }
        }
        println!(
            "{target}: {} added cases run, {compared} compared",
            cases.len()
        );
    }
    assert_eq!(failures, 0, "added C console oracle failures or mismatches");
}

#[test]
fn command_effects_match_c() {
    let cases: &[(&str, &[&str])] = &[
        // matrix: CMD-bandwidth H,H4 [set,effect]
        (
            "bandwidth",
            &["bandwidth 3", "@bandwidth", "bandwidth 0 hz", "@bandwidth"],
        ),
        // matrix: CMD-cal H,H4 [usage,set,effect]
        ("cal", &["cal load", "@cal", "cal bad", "@cal"]),
        // matrix: CMD-clearconfig H,H4 [error,set,effect]
        (
            "clearconfig",
            &[
                "saveconfig",
                "save 1",
                "@clear",
                "clearconfig 1233",
                "@clear",
                "clearconfig 1234",
                "@clear",
            ],
        ),
        // matrix: CMD-color H,H4 [set,effect]
        (
            "color",
            &["color 31 0x12abef", "@color", "color 32 0xffffff", "@color"],
        ),
        // matrix: CMD-config H,H4 [set,effect]
        (
            "config",
            &["config dot 1", "@config", "config dot 2", "@config"],
        ),
        // matrix: CMD-freq H,H4 [set,effect]
        (
            "freq",
            &[
                "resume",
                "freq 12500000",
                "@freq",
                "resume",
                "freq 0",
                "@freq",
            ],
        ),
        // matrix: CMD-marker H,H4 [set,effect]
        (
            "marker",
            &["marker 1 5", "@marker", "marker 1 21", "@marker"],
        ),
        // matrix: CMD-measure H,H4 [usage,set,effect]
        (
            "measure",
            &["measure lc", "@measure", "measure unknown", "@measure"],
        ),
        // matrix: CMD-msg H,H4 [set,effect]
        (
            "msg",
            &[
                "msg 2 \"ready now\" Header",
                "@message",
                "msg 0",
                "@message",
            ],
        ),
        // matrix: CMD-offset H,H4 [set,effect]
        (
            "offset",
            &["offset -3000", "@offset", "offset 0", "@offset"],
        ),
        // matrix: CMD-pause H,H4 [effect]
        (
            "pause",
            &[
                "resume",
                "pause",
                "@pause",
                "resume",
                "pause extra",
                "@pause",
            ],
        ),
        // matrix: CMD-release H,H4 [set,effect]
        // matrix: UI-REMOTE H,H4 [set,effect]
        ("release", &["release 15 22", "@touch", "release", "@touch"]),
        // matrix: CMD-sd_delete H,H4 [error,set,effect]
        (
            "sd_delete",
            &[
                "sd_delete sample.bin",
                "@file",
                "sd_delete sample.bin",
                "@file",
            ],
        ),
        // matrix: CMD-sd_read H,H4 [query,error]
        (
            "sd_read",
            &[
                "sd_read sample.bin",
                "@file",
                "sd_read missing.bin",
                "@file",
            ],
        ),
        // matrix: CMD-smooth H,H4 [set,effect]
        ("smooth", &["smooth 3", "@smooth", "smooth 9", "@smooth"]),
        // matrix: CMD-sweep H,H4 [set,effect]
        (
            "sweep",
            &[
                "sweep 2000000 22000000 41",
                "@sweep",
                "sweep 100000 22000000 1",
                "@sweep",
            ],
        ),
        ("sweep start", &["sweep start 3000000", "@sweep"]),
        ("sweep stop", &["sweep stop 27000000", "@sweep"]),
        ("sweep center", &["sweep center 15000000", "@sweep"]),
        ("sweep step", &["sweep step 500000", "@sweep"]),
        ("sweep var", &["sweep var 125000", "@sweep"]),
        // matrix: CMD-tcxo H,H4 [set,effect]
        ("tcxo", &["tcxo 26000200", "@tcxo", "tcxo 0", "@tcxo"]),
        // matrix: CMD-threshold H,H4 [set,effect]
        (
            "threshold",
            &[
                "threshold 280000000",
                "@threshold",
                "threshold 259999999",
                "@threshold",
                "threshold 300000111",
                "@threshold",
            ],
        ),
        // matrix: CMD-time H,H4 [usage,set,effect]
        (
            "time",
            &[
                "time b 0x261208 0x123456",
                "@time",
                "time sec 100",
                "@time",
                "time y 37",
                "@time",
                "time m 11",
                "@time",
                "time d 29",
                "@time",
                "time h 17",
                "@time",
                "time min 42",
                "@time",
                "time sec 53",
                "@time",
                "time ppm -12.5",
                "@time",
            ],
        ),
        // matrix: CMD-touch H,H4 [set,effect]
        // matrix: UI-REMOTE H,H4 [set,effect]
        (
            "touch",
            &[
                "touch 12 34",
                "@touch",
                "touch 32767 -32768",
                "@touch",
                "touch 12",
                "@touch",
            ],
        ),
        // matrix: CMD-trace H,H4 [usage,set,effect]
        (
            "trace",
            &["trace 0 phase 1", "@trace", "trace 0 phase 2", "@trace"],
        ),
        // matrix: CMD-transform H,H4 [usage,set,effect]
        (
            "transform",
            &[
                "transform on step maximum",
                "@transform",
                "transform off unknown",
                "@transform",
            ],
        ),
    ];
    let mut failed_cases = Vec::new();
    for (target, board) in [("F072", &H), ("F303", &H4)] {
        let oracle = c_oracle(target);
        for &(command, steps) in cases {
            let input: Vec<_> = steps
                .iter()
                .enumerate()
                .map(|(i, step)| {
                    let mode = if i == 0 { EFFECTS_MODE } else { CONTINUE_MODE };
                    (mode, step.as_bytes())
                })
                .collect();
            let output = oracle.run(&input);
            if !output.status.success() {
                report_oracle_failure(target, command.as_bytes(), &output);
                failed_cases.push((target, command));
                continue;
            }
            let mut fixture = extended_fixture(board);
            fixture.effects = Some(CommandEffects::new(board));
            let mut unread = output.stdout.as_slice();
            let mut preceding_command = "";
            let mut matching = true;
            for &step in steps {
                let expected = take_transcript(&mut unread);
                let bytes = step.as_bytes();
                let (result, actual) = if let Some(effect) = observe_effect(&fixture, bytes) {
                    (Ok(()), effect)
                } else {
                    preceding_command = step;
                    run_command_with_fixture(&mut fixture, board, bytes)
                };
                if !report_transcript(target, bytes, expected, &actual, result) {
                    eprintln!(
                        "{target} {command}: mismatch after {preceding_command:?} at {step:?}"
                    );
                    matching = false;
                }
            }
            assert!(unread.is_empty());
            if !matching {
                failed_cases.push((target, command));
            }
        }
        println!("{target}: {} console effect cases run", cases.len());
    }
    assert!(
        failed_cases.is_empty(),
        "C/Rust effect cases failed: {failed_cases:?}"
    );
}

#[test]
fn sweep_span_and_cw_follow_named_contract() {
    // matrix: CMD-sweep H,H4 [set,effect]
    // COMPAT.md (compat-sweep-keywords): pinned C's command table swaps
    // these two modes. Verify the C defect and the named Rust contract
    // independently on the same initial grid (1–21 MHz, 21 points).
    let cases = [
        (
            b"sweep span 4000000".as_slice(),
            [4_000_000, 4_000_000],
            [9_000_000, 13_000_000],
        ),
        (
            b"sweep cw 7000000".as_slice(),
            [7_500_000, 14_500_000],
            [7_000_000, 7_000_000],
        ),
    ];
    let sweep_frame = |[start, stop]: [u32; 2]| {
        [start, stop, 21, 0]
            .into_iter()
            .flat_map(u32::to_le_bytes)
            .collect::<Vec<_>>()
    };
    for (target, board) in [("F072", &H), ("F303", &H4)] {
        let oracle = c_oracle(target);
        for (line, c_endpoints, rust_endpoints) in cases {
            let output = oracle.run(&[(EFFECTS_MODE, line), (CONTINUE_MODE, b"@sweep")]);
            assert!(
                output.status.success(),
                "{target}: C oracle failed for {line:?}: {}",
                String::from_utf8_lossy(&output.stderr),
            );
            let mut unread = output.stdout.as_slice();
            let c_reply = take_transcript(&mut unread);
            let c_effect = take_transcript(&mut unread);
            assert!(unread.is_empty());
            let mut fixture = extended_fixture(board);
            fixture.effects = Some(CommandEffects::new(board));
            let (result, rust_reply) = run_command_with_fixture(&mut fixture, board, line);
            assert!(report_transcript(
                target,
                line,
                c_reply,
                &rust_reply,
                result
            ));
            let rust_effect = observe_effect(&fixture, b"@sweep").unwrap();
            let command = String::from_utf8_lossy(line);
            assert_eq!(
                c_effect,
                sweep_frame(c_endpoints),
                "{target}: pinned C endpoints for {command}"
            );
            assert_eq!(
                rust_effect,
                sweep_frame(rust_endpoints),
                "{target}: named Rust endpoints for {command}"
            );
        }
    }
}

#[test]
fn stored_command_is_visible_until_the_sweep_point_or_cancellation() {
    for cancel in [false, true] {
        let mut fixture = Fixture::new(0, false);
        let output = RefCell::new(Vec::new());
        let mut usb = CdcPort {
            input: b"offset\r".iter().copied().collect(),
            output: &output,
            cap: 16,
            scan_input: None,
        };
        let mut uart = SerialPort::default();
        let clock = TestClock::default();
        let mut wire = Wire::new(&mut usb, &mut uart, &clock, Connection::Usb);
        let console = console::Console::default();
        assert!(!console.has_pending());
        assert!(console.poll(&mut fixture, &mut wire, &H).is_ok());
        assert!(console.has_pending());
        if cancel {
            assert!(console.cancel_pending(&fixture, &mut wire).is_ok());
            assert!(output.borrow().ends_with(b"err: busy\r\nch> "));
        } else {
            assert!(console.dispatch(&mut fixture, &mut wire, &H).is_ok());
        }
        assert!(!console.has_pending());
    }
}

#[test]
fn scan_waits_for_the_sweep_point_and_writes_short_chunks_once() {
    // matrix: CMD-scan_bin H [admission,effect]
    let mut fixture = Fixture::new(0, false);
    let output = RefCell::new(Vec::new());
    let mut usb = CdcPort {
        input: b"scan_bin 1 2 2 7\r".iter().copied().collect(),
        output: &output,
        cap: 2,
        scan_input: Some(b"vbat\r"),
    };
    let mut uart = SerialPort::default();
    let clock = TestClock::default();
    let mut wire = Wire::new(&mut usb, &mut uart, &clock, Connection::Usb);
    let console = console::Console::default();
    assert!(console.poll(&mut fixture, &mut wire, &H).is_ok());
    assert_eq!(fixture.breaks, 1);
    assert_eq!(fixture.mutations.get(), 0);
    assert_eq!(
        *output.borrow(),
        b"\r\nNanoVNA Shell\r\nch> scan_bin 1 2 2 7\r\n"
    );
    output.borrow_mut().clear();
    assert!(console.dispatch(&mut fixture, &mut wire, &H).is_ok());
    assert!(console.dispatch(&mut fixture, &mut wire, &H).is_ok());
    assert_eq!(fixture.mutations.get(), 1);
    let mut packet = vec![0x87, 0, 2, 0];
    for hz in [1u32, 2] {
        packet.extend(hz.to_le_bytes());
        for value in [0.25f32, -0.5, 0.125, 0.375] {
            packet.extend(value.to_le_bytes());
        }
    }
    packet.extend(b"ch> vbat\r\n4000 mV\r\nch> ");
    assert_eq!(*output.borrow(), packet);
}

#[test]
fn pending_config_waits_in_an_ordinary_modal_and_replies_busy_in_a_remote_modal() {
    // matrix: CMD-config H [admission]
    let mut fixture = Fixture::new(0, false);
    fixture.activity.set(Activity::UI, true);
    let output = RefCell::new(Vec::new());
    let mut usb = CdcPort {
        input: b"config flip 1\r".iter().copied().collect(),
        output: &output,
        cap: 1,
        scan_input: None,
    };
    let mut uart = SerialPort::default();
    let clock = TestClock::default();
    let mut wire = Wire::new(&mut usb, &mut uart, &clock, Connection::Usb);
    let console = console::Console::default();
    assert!(console.poll(&mut fixture, &mut wire, &H).is_ok());
    output.borrow_mut().clear();
    assert!(console.dispatch(&mut fixture, &mut wire, &H).is_ok());
    assert!(output.borrow().is_empty());
    fixture.activity.set(Activity::REMOTE_MODAL, true);
    assert!(console.poll(&mut fixture, &mut wire, &H).is_ok());
    assert_eq!(*output.borrow(), b"err: busy\r\nch> ");
    fixture.activity = Activity::default();
    assert!(console.dispatch(&mut fixture, &mut wire, &H).is_ok());
    assert_eq!(fixture.mutations.get(), 0);
}

#[test]
fn ui_claim_cancels_even_a_command_allowed_to_run_during_the_modal() {
    // matrix: CMD-touch H [admission]
    let mut fixture = Fixture::new(0, false);
    let output = RefCell::new(Vec::new());
    let mut usb = CdcPort {
        input: b"touch 1 2\rvbat\r".iter().copied().collect(),
        output: &output,
        cap: 16,
        scan_input: None,
    };
    let mut uart = SerialPort::default();
    let clock = TestClock::default();
    let mut wire = Wire::new(&mut usb, &mut uart, &clock, Connection::Usb);
    let console = console::Console::default();
    assert!(console.poll(&mut fixture, &mut wire, &H).is_ok());
    output.borrow_mut().clear();
    assert!(console.poll(&mut fixture, &mut wire, &H).is_ok());
    assert!(output.borrow().is_empty());

    fixture.activity.set(Activity::UI, true);
    fixture.activity.set(Activity::WORKSPACE_BUSY, true);
    assert!(console.cancel_pending(&fixture, &mut wire).is_ok());
    fixture.activity = Activity::default();
    assert!(console.dispatch(&mut fixture, &mut wire, &H).is_ok());
    assert!(console.poll(&mut fixture, &mut wire, &H).is_ok());
    assert_eq!(
        *output.borrow(),
        b"err: busy\r\nch> vbat\r\n4000 mV\r\nch> "
    );
    assert_eq!(fixture.mutations.get(), 0);
}

#[test]
fn a_wait_during_an_interactive_command_has_no_service_point() {
    // matrix: CMD-msg H [admission]
    let mut fixture = Fixture::new(0, false);
    let output = RefCell::new(Vec::new());
    let mut usb = CdcPort {
        input: b"msg 0 hello\r".iter().copied().collect(),
        output: &output,
        cap: 16,
        scan_input: None,
    };
    let mut uart = SerialPort::default();
    let clock = TestClock::default();
    let mut wire = Wire::new(&mut usb, &mut uart, &clock, Connection::Usb);
    let console = console::Console::default();
    fixture.set_console_command_active(true);
    assert!(console.poll(&mut fixture, &mut wire, &H).is_ok());
    assert!(output.borrow().is_empty());
    fixture.set_console_command_active(false);
    assert!(console.poll(&mut fixture, &mut wire, &H).is_ok());
    assert!(console.dispatch(&mut fixture, &mut wire, &H).is_ok());
    assert_eq!(fixture.message_active, Some(true));
    assert!(
        !fixture
            .activity
            .intersects(Activity::CONSOLE_COMMAND_ACTIVE)
    );
}

#[test]
fn script_message_polls_touch_release_and_rejects_config() {
    // matrix: CMD-msg H [effect]
    // matrix: CMD-touch H [admission,effect]
    // matrix: CMD-release H [admission,effect]
    // matrix: CMD-config H [admission]
    let output = RefCell::new(Vec::new());
    let mut usb = CdcPort {
        input: b"touch 10 20\rconfig flip 1\rrelease\r"
            .iter()
            .copied()
            .collect(),
        output: &output,
        cap: 16,
        scan_input: None,
    };
    let mut uart = SerialPort::default();
    let clock = TestClock::default();
    let wire = Wire::new(&mut usb, &mut uart, &clock, Connection::Usb);
    let mut fixture = Fixture::new(1, false);
    fixture.script_console = Some((console::Console::default(), wire));
    assert!(console::execute_script(&mut fixture, &H, b"msg 0 hello").is_ok());
    assert_eq!(fixture.message_active, Some(false));
    assert_eq!(fixture.remote_events, [true, false]);
    assert_eq!(fixture.mutations.get(), 3);
    assert_eq!(
        *output.borrow(),
        b"\r\nNanoVNA Shell\r\nch> touch 10 20\r\nch> config flip 1\r\nerr: busy\r\nch> release\r\nch> "
    );
}

#[test]
fn line_echo_limits_and_connection_transport() {
    let output = RefCell::new(Vec::new());
    let mut usb = CdcPort {
        input: b"vba\x7fat\r\n".iter().copied().collect(),
        output: &output,
        cap: 1,
        scan_input: None,
    };
    let mut uart = SerialPort::default();
    let clock = TestClock::default();
    let mut wire = Wire::new(&mut usb, &mut uart, &clock, Connection::Usb);
    let mut fixture = Fixture::new(0, false);
    assert!(
        console::Console::default()
            .poll(&mut fixture, &mut wire, &H)
            .is_ok()
    );
    assert_eq!(
        *output.borrow(),
        b"\r\nNanoVNA Shell\r\nch> vba\x08 \x08\0at\r\n4000 mV\r\nch> "
    );

    let mut line = Line::default();
    for _ in 0..63 {
        assert!(matches!(line.push(b'a'), Echo::Byte(b'a')));
    }
    assert!(matches!(line.push(b'b'), Echo::None));
    assert!(matches!(line.push(b'\r'), Echo::Complete));
    assert_eq!(line.bytes(), &[b'a'; 63]);
    assert!(matches!(line.push(0x08), Echo::Erase));
    assert_eq!(line.bytes().len(), 62);

    let mut words = Tokens::default();
    assert!(matches!(
        words.parse(b"msg 0 \"hello world\" \"\""),
        Ok(true)
    ));
    assert_eq!(words.args(), &[&b"0"[..], &b"hello world"[..], &b""[..]]);

    output.borrow_mut().clear();
    let clock = TestClock::default();
    uart.input.extend(b"version\r");
    fixture.connection = Connection::Serial;
    let wire = Wire::new(&mut usb, &mut uart, &clock, Connection::Serial);
    assert!(poll_and_dispatch(&console::Console::default(), &mut fixture, &wire, &H).is_ok());
    assert_eq!(uart.output, b"\r\nNanoVNA Shell\r\nch> version\r\n1.2.50\r\nch> ");
    assert!(output.borrow().is_empty());
}

#[test]
fn rfdbg_is_h4_only_and_stays_out_of_help() {
    let mut fixture = Fixture::new(0, false);
    let (_, reply) = run_command_with_fixture(&mut fixture, &H, b"rfdbg");
    assert_eq!(reply, b"rfdbg n/a\r\n");
    let mut fixture = Fixture::new(0, false);
    let (_, reply) = run_command_with_fixture(&mut fixture, &H4, b"rfdbg");
    assert_eq!(reply, b"rfdbg stub\r\n");
    let mut fixture = Fixture::new(0, false);
    let (_, reply) = run_command_with_fixture(&mut fixture, &H4, b"help");
    assert!(!reply.windows(5).any(|word| word == b"rfdbg"), "{reply:?}");
}

#[test]
fn dispatch_and_script_flags_are_applied() {
    // 47 C commands plus the temporary `rfdbg` diagnostic.
    assert_eq!(COMMANDS.len(), 48);
    for cmd in COMMANDS {
        assert!(cmd.admission(Activity::MEASUREMENT_IO) == Admission::Busy);
    }
    let capture = lookup(b"capture").unwrap();
    assert!(capture.admission(Activity::UI) == Admission::SweepUi { break_sweep: true });
    assert!(capture.admission(Activity::UI | Activity::HANDLING_INPUT) == Admission::Busy);
    let config = lookup(b"config").unwrap();
    assert!(matches!(
        config.admission(Activity::UI),
        Admission::SweepUi { .. }
    ));
    assert!(
        config.admission(Activity::UI | Activity::HANDLING_INPUT)
            == Admission::SweepUi { break_sweep: true }
    );
    let touch = lookup(b"touch").unwrap();
    assert!(matches!(
        touch.admission(Activity::UI | Activity::WORKSPACE_BUSY),
        Admission::Direct { .. }
    ));
    assert!(console::script_command(b"pause", &mut Tokens::default()).is_some());
    assert!(console::script_command(b"capture", &mut Tokens::default()).is_none());
}

#[test]
fn invalid_flash_slot_has_a_defined_usage_reply() {
    // matrix: CMD-save H,H4 [usage]
    // matrix: CMD-recall H,H4 [usage]
    // main.c at cb6427c passes these two format arguments in reverse order, so
    // the pinned C branch cannot serve as a byte oracle for the usage reply;
    // later C (8933d67 / 7d784e0) adds whole-token shell_slot validation on
    // both H (0..4) and H4 (0..6).
    for (board, target) in [(&H, "H"), (&H4, "H4")] {
        let last = board.storage.slots - 1;
        let past_last = format!("{}", board.storage.slots);
        let save_usage = format!("usage: save 0..{last}\r\n");
        let recall_usage = format!("usage: recall 0..{last}\r\n");

        let mut fixture = Fixture::new(0, false);
        fixture.capture.dimensions = board.lcd_size;
        fixture.power = 2;
        for (line, expected_slot) in [
            (b"save +0b010".as_slice(), 2usize),
            (b"save 0o003".as_slice(), 3usize),
            (b"save 0x04".as_slice(), 4usize),
        ] {
            assert_eq!(
                command_bytes_with_fixture(&mut fixture, board, line),
                b"",
                "{target}: {line:?}"
            );
            assert_eq!(fixture.saved_slots[expected_slot], Some(2));
        }
        fixture.power = 1;
        let save_last = format!("save {last}");
        assert_eq!(
            command_bytes_with_fixture(&mut fixture, board, save_last.as_bytes()),
            b"",
            "{target}: last slot {last} saves"
        );
        fixture.power = 3;
        let saved_snapshot = fixture.saved_slots;

        let bad_tokens: &[&[u8]] = &[
            past_last.as_bytes(),
            b"bad",
            b"2junk",
            b"4294967296",
            b"0x",
            b"+0x",
            b"0b",
            b"0o",
            b"+",
            b"-1",
            b"0b2",
            b"0o8",
            b"0xa",
            b"0X1",
            b"0b111",
            b"0o10",
            b"0x10",
        ];
        for token in bad_tokens {
            for (verb, expected) in [(b"save".as_slice(), &save_usage), (b"recall", &recall_usage)]
            {
                let mut cmd = verb.to_vec();
                cmd.push(b' ');
                cmd.extend_from_slice(token);
                assert_eq!(
                    command_bytes_with_fixture(&mut fixture, board, &cmd),
                    expected.as_bytes(),
                    "{target}: {cmd:?}"
                );
                assert_eq!(fixture.saved_slots, saved_snapshot);
                assert_eq!(fixture.power, 3);
            }
        }
        for (bare, extra, expected) in [
            (&b"save"[..], &b"save 1 2"[..], &save_usage),
            (&b"recall"[..], &b"recall 1 2"[..], &recall_usage),
        ] {
            assert_eq!(
                command_bytes_with_fixture(&mut fixture, board, bare),
                expected.as_bytes(),
                "{target}: {bare:?}"
            );
            assert_eq!(
                command_bytes_with_fixture(&mut fixture, board, extra),
                expected.as_bytes(),
                "{target}: {extra:?}"
            );
            assert_eq!(fixture.saved_slots, saved_snapshot);
            assert_eq!(fixture.power, 3);
        }

        for (line, expected_power) in [
            (b"recall +0b010".as_slice(), 2),
            (b"recall 0o003".as_slice(), 2),
        ] {
            fixture.power = 3;
            assert_eq!(
                command_bytes_with_fixture(&mut fixture, board, line),
                b"",
                "{target}: {line:?}"
            );
            assert_eq!(fixture.power, expected_power);
        }
        let recall_last = format!("recall {last}");
        for line in [recall_last.as_bytes(), b"recall 0x04".as_slice()] {
            fixture.power = 3;
            assert_eq!(
                command_bytes_with_fixture(&mut fixture, board, line),
                b"",
                "{target}: {line:?}"
            );
            assert_eq!(
                fixture.power,
                if line == b"recall 0x04" && last > 4 { 2 } else { 1 }
            );
        }
    }

    // H4-only boundary slot 6 accepts +0x06 / 6 on H4 and rejects them on H.
    let mut h4_fixture = Fixture::new(0, false);
    h4_fixture.power = 2;
    assert_eq!(
        command_bytes_with_fixture(&mut h4_fixture, &H4, b"save +0x06"),
        b""
    );
    h4_fixture.power = 0;
    assert_eq!(
        command_bytes_with_fixture(&mut h4_fixture, &H4, b"recall +0x06"),
        b""
    );
    assert_eq!(h4_fixture.power, 2);
    assert_eq!(
        command_bytes(0, b"save +0x06"),
        b"usage: save 0..4\r\n"
    );
    assert_eq!(
        command_bytes(0, b"recall +0x06"),
        b"usage: recall 0..4\r\n"
    );

    // Unrelated commands continue using permissive fmt::parse::unsigned.
    let mut fx = Fixture::new(0, false);
    assert_eq!(command_bytes_with_fixture(&mut fx, &H4, b"power 2junk"), b"");
    assert_eq!(fx.power, 2);
}

#[test]
fn sweep_keywords_use_the_named_stimulus_modes() {
    // matrix: CMD-sweep H [set,effect]
    let mut fixture = Fixture::new(0, false);
    command_bytes_with_fixture(&mut fixture, &H, b"sweep span 16000");
    assert_eq!(fixture.last_frequency_change, Some((4, 16000)));
    command_bytes_with_fixture(&mut fixture, &H, b"sweep cw 19000");
    assert_eq!(fixture.last_frequency_change, Some((3, 19000)));
}

#[test]
fn sd_read_closes_the_file_if_the_host_stops_reading() {
    // matrix: CMD-sd_read H [error]
    let mut fixture = Fixture::new(0, false);
    let output = RefCell::new(Vec::new());
    let mut usb = CdcPort {
        input: VecDeque::from(*b"sd_read file\r"),
        output: &output,
        cap: 0,
        scan_input: None,
    };
    let mut uart = SerialPort::default();
    let clock = TestClock::default();
    let wire = Wire::new(&mut usb, &mut uart, &clock, Connection::Usb);
    assert!(poll_and_dispatch(&console::Console::default(), &mut fixture, &wire, &H).is_ok());
    assert!(output.borrow().is_empty());
    assert_eq!(fixture.file_offset, 0);
    assert_eq!(fixture.mutations.get(), 1, "file close was recorded");
}

#[test]
fn sd_chunks_and_serial_bridge_do_not_drop_short_writes() {
    // matrix: CMD-sd_read H [query]
    // matrix: CMD-usart H [query,effect]
    let mut fixture = Fixture::new(0, false);
    let output = RefCell::new(Vec::new());
    let mut usb = CdcPort {
        input: VecDeque::from(*b"sd_read file\r"),
        output: &output,
        cap: 1,
        scan_input: None,
    };
    let mut uart = SerialPort::default();
    let clock = TestClock::default();
    let wire = Wire::new(&mut usb, &mut uart, &clock, Connection::Usb);
    assert!(poll_and_dispatch(&console::Console::default(), &mut fixture, &wire, &H).is_ok());
    assert_eq!(
        *output.borrow(),
        b"\r\nNanoVNA Shell\r\nch> sd_read file\r\n\x06\0\0\0abc123ch> "
    );
    assert_eq!(fixture.mutations.get(), 1, "file close was recorded");

    output.borrow_mut().clear();
    usb.input.extend(b"usart \"cmd line\" 17\r");
    uart.input = b"uart\0".iter().copied().collect();
    let clock = TestClock::default();
    let wire = Wire::new(&mut usb, &mut uart, &clock, Connection::Usb);
    assert!(poll_and_dispatch(&console::Console::default(), &mut fixture, &wire, &H).is_ok());
    assert_eq!(uart.output, b"cmd line\r\n");
    assert_eq!(
        *output.borrow(),
        b"\r\nNanoVNA Shell\r\nch> usart \"cmd line\" 17\r\nuart\0ch> "
    );
}

#[test]
fn script_uses_the_ui_reservation_and_suppresses_shell_text() {
    let output = RefCell::new(Vec::new());
    let mut usb = CdcPort {
        input: VecDeque::from(*b"config flip 1\r"),
        output: &output,
        cap: 1,
        scan_input: None,
    };
    let mut uart = SerialPort::default();
    let clock = TestClock::default();
    let wire = Wire::new(&mut usb, &mut uart, &clock, Connection::Usb);
    let mut fixture = Fixture::new(1, false);
    fixture.script_console = Some((console::Console::default(), wire));
    assert!(console::execute_script(&mut fixture, &H, b"config flip 1").is_ok());
    assert!(console::execute_script(&mut fixture, &H, b"bandwidth").is_ok());
    assert!(console::execute_script(&mut fixture, &H, b"scan 1 20").is_ok());
    assert_eq!(fixture.mutations.get(), 1);
    assert!(output.borrow().is_empty());
    let (console, wire) = fixture.script_console.take().unwrap();
    assert!(poll_and_dispatch(&console, &mut fixture, &wire, &H).is_ok());
    assert_eq!(
        *output.borrow(),
        b"\r\nNanoVNA Shell\r\nch> config flip 1\r\nerr: busy\r\nch> "
    );
    assert_eq!(fixture.mutations.get(), 1);
}

struct UsbHost {
    input: RefCell<VecDeque<u8>>,
    output: RefCell<Vec<u8>>,
    ready_at: Cell<Option<Ticks>>,
    room: Cell<usize>,
    generation: Cell<u32>,
    reconfigure_on_read: Cell<bool>,
    reconfigure_on_write: Cell<bool>,
    connected: Cell<bool>,
    timeouts: Cell<usize>,
}

impl UsbHost {
    fn new() -> Self {
        Self {
            input: RefCell::default(),
            output: RefCell::default(),
            ready_at: Cell::new(None),
            room: Cell::new(usize::MAX),
            generation: Cell::new(0),
            reconfigure_on_read: Cell::new(false),
            reconfigure_on_write: Cell::new(false),
            connected: Cell::new(true),
            timeouts: Cell::new(0),
        }
    }
}

struct TimedCdc<'a>(&'a UsbHost, &'a TestClock);

impl Cdc for TimedCdc<'_> {
    fn reset(&mut self, enabled: bool) {
        self.0.connected.set(enabled);
        self.0.input.borrow_mut().clear();
    }

    fn connected(&self) -> bool {
        self.0.connected.get()
    }

    fn generation(&self) -> u32 {
        self.0.generation.get()
    }

    fn read(&mut self, dst: &mut [u8]) -> usize {
        let Some(byte) = self.0.input.borrow_mut().pop_front() else {
            return 0;
        };
        dst[0] = byte;
        if self.0.reconfigure_on_read.replace(false) {
            self.0.generation.set(self.0.generation.get() + 1);
        }
        1
    }

    fn write(&mut self, src: &[u8], timeout: Ticks) -> usize {
        if self.0.reconfigure_on_write.replace(false) {
            self.0.generation.set(self.0.generation.get() + 1);
            return 0;
        }
        let now = self.1.now();
        let wait = self.0.ready_at.get().map(|ready| {
            if now.reached(ready) {
                Ticks::ZERO
            } else {
                ready.elapsed_since(now)
            }
        });
        let room = self.0.room.get();
        let mut count = room.min(src.len());
        self.0.room.set(room - count);
        if count < src.len() {
            if let Some(wait) = wait.filter(|wait| wait.0 <= timeout.0) {
                self.1.delay(wait);
                count = src.len();
                self.0.room.set(usize::MAX);
            } else {
                self.1.delay(timeout);
                if timeout != Ticks::ZERO {
                    self.0.timeouts.set(self.0.timeouts.get() + 1);
                }
            }
        }
        self.0.output.borrow_mut().extend_from_slice(&src[..count]);
        count
    }
}

#[test]
fn recoverable_capture_error_keeps_the_prompt() {
    // matrix: CMD-capture H [error]
    let clock = TestClock::default();
    let host = UsbHost::new();
    host.input.borrow_mut().extend(b"capture\r");
    let mut usb = TimedCdc(&host, &clock);
    let mut uart = SerialPort::default();
    let mut wire = Wire::new(&mut usb, &mut uart, &clock, Connection::Usb);
    let mut fixture = Fixture::new(0, false);
    fixture.fail_capture = true;
    let console = console::Console::default();
    assert!(console.poll(&mut fixture, &mut wire, &H).is_ok());
    assert!(matches!(
        console.dispatch(&mut fixture, &mut wire, &H),
        Err(WireError::Display)
    ));
    assert_eq!(
        *host.output.borrow(),
        b"\r\nNanoVNA Shell\r\nch> capture\r\nch> "
    );
}

#[test]
fn reconfiguration_during_greeting_preserves_the_new_session_input() {
    let clock = TestClock::default();
    let host = UsbHost::new();
    host.input.borrow_mut().extend(b"version\r");
    host.reconfigure_on_write.set(true);
    let mut usb = TimedCdc(&host, &clock);
    let mut uart = SerialPort::default();
    let mut wire = Wire::new(&mut usb, &mut uart, &clock, Connection::Usb);
    let mut fixture = Fixture::new(0, false);
    let console = console::Console::default();
    assert!(console.poll(&mut fixture, &mut wire, &H).is_ok());
    assert!(host.output.borrow().is_empty());
    assert_eq!(host.input.borrow().front().copied(), Some(b'v'));
    assert!(console.poll(&mut fixture, &mut wire, &H).is_ok());
    assert_eq!(
        *host.output.borrow(),
        b"\r\nNanoVNA Shell\r\nch> version\r\n1.2.50\r\nch> "
    );
}

#[test]
fn remote_region_waits_for_the_usb_greeting() {
    let clock = TestClock::default();
    let host = UsbHost::new();
    let mut usb = TimedCdc(&host, &clock);
    let mut uart = SerialPort::default();
    let mut wire = Wire::new(&mut usb, &mut uart, &clock, Connection::Usb);
    let mut fixture = Fixture::new(0, false);
    let console = console::Console::default();
    let region = || Region {
        x: 1,
        y: 2,
        width: 1,
        height: 1,
        fill: true,
        pixels: &[0x12, 0x34],
    };
    assert!(console.send_region(&mut wire, region()).is_ok());
    assert!(host.output.borrow().is_empty());
    assert!(console.poll(&mut fixture, &mut wire, &H).is_ok());
    host.output.borrow_mut().clear();
    host.generation.set(1);
    assert!(console.send_region(&mut wire, region()).is_ok());
    assert!(host.output.borrow().is_empty());
    assert!(console.poll(&mut fixture, &mut wire, &H).is_ok());
    assert!(console.send_region(&mut wire, region()).is_ok());
    assert_eq!(
        *host.output.borrow(),
        b"\r\nNanoVNA Shell\r\nch> fill\r\n\x01\0\x02\0\x01\0\x01\0\x12\x34ch> \r\n"
    );
}

#[test]
fn remote_region_uses_the_selected_uart_while_the_usb_bus_is_active() {
    let clock = TestClock::default();
    let host = UsbHost::new();
    let mut usb = TimedCdc(&host, &clock);
    let mut uart = SerialPort::default();
    let console = console::Console::default();
    let mut fixture = Fixture::new(0, false);
    fixture.connection = Connection::Serial;
    let region = || Region {
        x: 3, y: 4, width: 2, height: 1, fill: false,
        pixels: &[0x80, 0x01, 0xfe, 0xdc],
    };
    {
        let wire = Wire::new(&mut usb, &mut uart, &clock, Connection::Serial);
        assert!(console.send_region(&wire, region()).is_ok());
        assert!(console.poll(&mut fixture, &wire, &H).is_ok());
        host.connected.set(false);
        assert!(console.send_region(&wire, region()).is_ok());
        host.connected.set(true);
        assert!(console.send_region(&wire, region()).is_ok());
    }
    assert!(host.output.borrow().is_empty());
    assert_eq!(
        uart.output,
        b"\r\nNanoVNA Shell\r\nch> bulk\r\n\x03\0\x04\0\x02\0\x01\0\x80\x01\xfe\xdcch> \r\n"
    );
}

#[test]
fn usb_timeout_drops_the_current_suffix_and_prompt_and_probes_before_waiting_again() {
    let clock = TestClock(Cell::new(Ticks(u32::MAX - 50)));
    let host = UsbHost::new();
    let mut usb = TimedCdc(&host, &clock);
    let mut uart = SerialPort::default();
    let mut wire = Wire::new(&mut usb, &mut uart, &clock, Connection::Usb);
    let mut fixture = Fixture::new(0, false);
    let console = console::Console::default();
    assert!(console.poll(&mut fixture, &mut wire, &H).is_ok());
    host.output.borrow_mut().clear();
    let started = clock.now();
    host.input.borrow_mut().extend(b"vbat\r");
    host.room.set(8); // Echo and the first two bytes of the formatted reply.
    host.ready_at
        .set(Some(started.wrapping_add(Ticks::from_ms(101))));
    assert!(console.poll(&mut fixture, &mut wire, &H).is_ok());
    assert_eq!(clock.now().elapsed_since(started), Ticks::from_ms(100));
    assert_eq!(host.timeouts.get(), 1);
    assert_eq!(*host.output.borrow(), b"vbat\r\n40");
    host.input.borrow_mut().extend(b"version\r");
    assert!(console.poll(&mut fixture, &wire, &H).is_ok());
    assert_eq!(clock.now().elapsed_since(started), Ticks::from_ms(100));
    assert_eq!(*host.output.borrow(), b"vbat\r\n40");

    clock.delay(Ticks::from_ms(1));
    host.input.borrow_mut().extend(b"version\r");
    assert!(console.poll(&mut fixture, &wire, &H).is_ok());
    assert_eq!(clock.now().elapsed_since(started), Ticks::from_ms(101));
    assert_eq!(host.timeouts.get(), 1);
    assert_eq!(*host.output.borrow(), b"vbat\r\n40version\r\n1.2.50\r\nch> ");
}

#[test]
fn usb_accepts_a_slow_reader_and_resets_stall_on_reconfigure() {
    let clock = TestClock::default();
    let host = UsbHost::new();
    let mut usb = TimedCdc(&host, &clock);
    let mut uart = SerialPort::default();
    let mut wire = Wire::new(&mut usb, &mut uart, &clock, Connection::Usb);
    let mut fixture = Fixture::new(0, false);
    let console = console::Console::default();
    host.room.set(0);
    host.ready_at.set(Some(Ticks::from_ms(99)));
    assert!(console.poll(&mut fixture, &mut wire, &H).is_ok());
    assert_eq!(clock.now(), Ticks::from_ms(99));
    assert_eq!(*host.output.borrow(), b"\r\nNanoVNA Shell\r\nch> ");

    host.output.borrow_mut().clear();
    host.room.set(0);
    host.ready_at.set(None);
    host.input.borrow_mut().extend(b"version\r");
    assert!(console.poll(&mut fixture, &wire, &H).is_ok());
    host.input.borrow_mut().extend(b"version\r");
    assert!(console.poll(&mut fixture, &wire, &H).is_ok());
    assert_eq!(clock.now(), Ticks::from_ms(199));
    assert_eq!(host.timeouts.get(), 1);
    assert!(host.output.borrow().is_empty());

    host.generation.set(1);
    host.ready_at.set(Some(Ticks::from_ms(298)));
    assert!(console.poll(&mut fixture, &mut wire, &H).is_ok());
    assert_eq!(clock.now(), Ticks::from_ms(298));
    assert_eq!(host.timeouts.get(), 1);
    assert_eq!(*host.output.borrow(), b"\r\nNanoVNA Shell\r\nch> ");
}

#[test]
fn usb_reconfiguration_during_a_read_discards_the_old_line() {
    let clock = TestClock::default();
    let host = UsbHost::new();
    let mut usb = TimedCdc(&host, &clock);
    let mut uart = SerialPort::default();
    let mut wire = Wire::new(&mut usb, &mut uart, &clock, Connection::Usb);
    let mut fixture = Fixture::new(0, false);
    let console = console::Console::default();
    assert!(console.poll(&mut fixture, &mut wire, &H).is_ok());
    host.output.borrow_mut().clear();

    host.input.borrow_mut().extend(b"v");
    host.reconfigure_on_read.set(true);
    assert!(console.poll(&mut fixture, &mut wire, &H).is_ok());
    assert!(host.output.borrow().is_empty());

    host.input.borrow_mut().extend(b"version\r");
    assert!(console.poll(&mut fixture, &mut wire, &H).is_ok());
    assert_eq!(
        *host.output.borrow(),
        b"\r\nNanoVNA Shell\r\nch> version\r\n1.2.50\r\nch> "
    );
}

#[test]
fn nested_service_admits_only_input_for_every_command_and_activity() {
    use vna_core::console::dispatch::Command;
    for caps in [&H, &H4] {
        for state in [
            Activity::default(),
            Activity::UI,
            Activity::UI | Activity::INPUT_WAIT,
            Activity::UI | Activity::HANDLING_INPUT | Activity::INPUT_WAIT,
            Activity::UI | Activity::WORKSPACE_BUSY,
            Activity::UI | Activity::REMOTE_MODAL,
            Activity::MEASUREMENT_IO,
        ] {
            for spec in COMMANDS {
                let mut fixture = Fixture::new(0, false);
                fixture.activity = state;
                let clock = TestClock::default();
                let host = UsbHost::new();
                let mut usb = TimedCdc(&host, &clock);
                let mut serial = SerialPort::default();
                let wire = Wire::new(&mut usb, &mut serial, &clock, Connection::Usb);
                let console = console::Console::default();
                console
                    .poll(&mut fixture, &wire, caps)
                    .ok()
                    .expect("console transfer");
                host.output.borrow_mut().clear();
                let mut line = spec.name().to_vec();
                if spec.command == Command::Touch {
                    line.extend_from_slice(b" 12 14");
                }
                host.input.borrow_mut().extend(&line);
                host.input.borrow_mut().push_back(b'\r');
                console
                    .poll_nested(&mut fixture, &wire, caps)
                    .ok()
                    .expect("console transfer");
                let mut expected = line;
                expected.extend_from_slice(b"\r\n");
                let denied = state.intersects(Activity::MEASUREMENT_IO)
                    || spec.admission(state) == Admission::Busy;
                let input = matches!(spec.command, Command::Touch | Command::Release) && !denied;
                let h4_power = caps.max_points == H4.max_points && spec.command == Command::Power;
                let busy = !input
                    && (denied
                        || state.intersects(Activity::WORKSPACE_BUSY | Activity::REMOTE_MODAL)
                        || (state.intersects(Activity::INPUT_WAIT)
                            && !h4_power
                            && matches!(spec.admission(state), Admission::Direct { .. })));
                if busy {
                    expected.extend_from_slice(b"err: busy\r\n");
                }
                if busy || input {
                    expected.extend_from_slice(b"ch> ");
                }
                assert_eq!(
                    console.has_pending(),
                    !busy && !input,
                    "{}",
                    String::from_utf8_lossy(spec.name())
                );
                assert_eq!(&*host.output.borrow(), &expected);
                assert_eq!(fixture.mutations.get(), u32::from(input));
                if input {
                    assert_eq!(fixture.remote_events, [spec.command == Command::Touch]);
                }
            }
        }
    }
}

#[test]
fn nested_service_preserves_split_input_and_cancels_a_waiter_on_reconnect() {
    for caps in [&H, &H4] {
        let mut fixture = Fixture::new(0, false);
        let clock = TestClock::default();
        let host = UsbHost::new();
        let mut usb = TimedCdc(&host, &clock);
        let mut serial = SerialPort::default();
        let wire = Wire::new(&mut usb, &mut serial, &clock, Connection::Usb);
        let console = console::Console::default();
        console
            .poll(&mut fixture, &wire, caps)
            .ok()
            .expect("console transfer");
        host.output.borrow_mut().clear();
        host.input.borrow_mut().extend(b"ver");
        console
            .poll(&mut fixture, &wire, caps)
            .ok()
            .expect("console transfer");
        fixture.activity = Activity::UI;
        host.input.borrow_mut().extend(b"sion\r");
        console
            .poll_nested(&mut fixture, &wire, caps)
            .ok()
            .expect("console transfer");
        assert_eq!(&*host.output.borrow(), b"version\r\n");
        assert!(console.has_pending());
        fixture.activity = Activity::default();
        console
            .dispatch(&mut fixture, &wire, caps)
            .ok()
            .expect("console transfer");
        assert!(host.output.borrow().ends_with(b"1.2.50\r\nch> "));

        host.output.borrow_mut().clear();
        fixture.activity = Activity::UI;
        host.input.borrow_mut().extend(b"pow");
        console
            .poll_nested(&mut fixture, &wire, caps)
            .ok()
            .expect("console transfer");
        fixture.activity = Activity::default();
        host.input.borrow_mut().extend(b"er 2\r");
        console
            .poll(&mut fixture, &wire, caps)
            .ok()
            .expect("console transfer");
        if caps.max_points == H4.max_points {
            assert_eq!(fixture.mutations.get(), 0);
            assert!(console.break_pending());
            assert_eq!(&*host.output.borrow(), b"power 2\r\n");
            console
                .dispatch(&mut fixture, &wire, caps)
                .ok()
                .expect("console transfer");
        } else {
            assert!(!console.has_pending());
        }
        assert_eq!(fixture.mutations.get(), 1);
        assert_eq!(&*host.output.borrow(), b"power 2\r\nch> ");

        fixture.activity = Activity::UI;
        host.output.borrow_mut().clear();
        host.input.borrow_mut().extend(b"power 3\r");
        console
            .poll_nested(&mut fixture, &wire, caps)
            .ok()
            .expect("console transfer");
        assert!(console.has_pending());
        assert_eq!(&*host.output.borrow(), b"power 3\r\n");
        host.generation.set(1);
        console
            .poll_nested(&mut fixture, &wire, caps)
            .ok()
            .expect("console transfer");
        fixture.activity = Activity::default();
        console
            .dispatch(&mut fixture, &wire, caps)
            .ok()
            .expect("console transfer");
        assert_eq!(fixture.mutations.get(), 1);
        assert!(!console.has_pending());
        assert_eq!(
            &*host.output.borrow(),
            b"power 3\r\n\r\nNanoVNA Shell\r\nch> "
        );

        fixture.activity = Activity::UI | Activity::WORKSPACE_BUSY;
        host.input
            .borrow_mut()
            .extend(b"trace\rtouch 3 4\rrelease\rtouch 7 8\rrelease\r");
        host.output.borrow_mut().clear();
        for _ in 0..5 {
            console
                .poll_nested(&mut fixture, &wire, caps)
                .ok()
                .expect("console transfer");
        }
        assert_eq!(fixture.remote_events, [true, false, true, false]);
        assert_eq!(&*host.output.borrow(), b"trace\r\nerr: busy\r\nch> touch 3 4\r\nch> release\r\nch> touch 7 8\r\nch> release\r\nch> ");
    }
}

#[test]
fn stored_wait_command_survives_input_wait_while_immediate_query_is_refused() {
    // matrix: CMD-config H,H4 [admission]
    for caps in [&H, &H4] {
        let mut fixture = Fixture::new(0, false);
        let clock = TestClock::default();
        let host = UsbHost::new();
        let mut usb = TimedCdc(&host, &clock);
        let mut serial = SerialPort::default();
        let wire = Wire::new(&mut usb, &mut serial, &clock, Connection::Usb);
        let console = console::Console::default();
        console
            .poll(&mut fixture, &wire, caps)
            .ok()
            .expect("console transfer");

        // A stored wait-flag command (`config`) survives entering Activity::INPUT_WAIT
        // and runs once the UI clears.
        fixture.activity = Activity::UI;
        host.output.borrow_mut().clear();
        host.input.borrow_mut().extend(b"config flip 1\r");
        console
            .poll_nested(&mut fixture, &wire, caps)
            .ok()
            .expect("console transfer");
        assert!(console.has_pending());
        assert_eq!(&*host.output.borrow(), b"config flip 1\r\n");

        fixture.activity = Activity::UI | Activity::INPUT_WAIT;
        console
            .poll_nested(&mut fixture, &wire, caps)
            .ok()
            .expect("console transfer");
        console
            .dispatch(&mut fixture, &wire, caps)
            .ok()
            .expect("console transfer");
        assert!(console.has_pending());
        assert_eq!(fixture.mutations.get(), 0);
        assert_eq!(&*host.output.borrow(), b"config flip 1\r\n");

        fixture.activity = Activity::default();
        console
            .dispatch(&mut fixture, &wire, caps)
            .ok()
            .expect("console transfer");
        assert!(!console.has_pending());
        assert_eq!(fixture.mutations.get(), 1);
        assert_eq!(&*host.output.borrow(), b"config flip 1\r\nch> ");

        // An immediate query stored under timed UI is refused on entry into INPUT_WAIT.
        fixture.activity = Activity::UI;
        host.output.borrow_mut().clear();
        host.input.borrow_mut().extend(b"version\r");
        console
            .poll_nested(&mut fixture, &wire, caps)
            .ok()
            .expect("console transfer");
        assert!(console.has_pending());
        fixture.activity = Activity::UI | Activity::INPUT_WAIT;
        console
            .poll_nested(&mut fixture, &wire, caps)
            .ok()
            .expect("console transfer");
        assert!(!console.has_pending());
        assert_eq!(&*host.output.borrow(), b"version\r\nerr: busy\r\nch> ");
    }
}

#[test]
fn dispatch_repolls_after_direct_unknown_and_empty_lines_until_empty_rx() {
    struct CountingCdc<'a> {
        inner: CdcPort<'a>,
        empty_reads: Cell<u32>,
    }

    impl Cdc for CountingCdc<'_> {
        fn reset(&mut self, enabled: bool) {
            self.inner.reset(enabled);
        }
        fn connected(&self) -> bool {
            self.inner.connected()
        }
        fn generation(&self) -> u32 {
            self.inner.generation()
        }
        fn read(&mut self, dst: &mut [u8]) -> usize {
            let n = self.inner.read(dst);
            if n == 0 {
                self.empty_reads.set(self.empty_reads.get() + 1);
            }
            n
        }
        fn write(&mut self, src: &[u8], timeout: Ticks) -> usize {
            self.inner.write(src, timeout)
        }
    }

    // 1. Pipelined WAIT -> Direct -> Direct -> unknown -> empty -> WAIT -> Direct:
    // matches C main.c:298-305,3708-3714 draining every complete line before returning.
    let output = RefCell::new(Vec::new());
    let mut usb = CountingCdc {
        inner: CdcPort {
            input: VecDeque::from(
                b"sweep 2000000 20000000 21\rsave 1\rversion\rbogus\r\rsweep 50000 900000000 101\rsave 0\r"
                    .to_vec(),
            ),
            output: &output,
            cap: usize::MAX,
            scan_input: None,
        },
        empty_reads: Cell::new(0),
    };
    let mut uart = SerialPort::default();
    let clock = TestClock::default();
    let wire = Wire::new(&mut usb, &mut uart, &clock, Connection::Usb);
    let mut fixture = Fixture::new(0, false);
    let console = console::Console::default();

    assert!(console.poll_nested(&mut fixture, &wire, &H).is_ok());
    assert!(console.has_pending());
    assert!(console.dispatch(&mut fixture, &wire, &H).is_ok());
    assert!(!console.has_pending());
    assert_eq!(fixture.last_frequency_change, Some((1, 900_000_000)));
    assert_eq!(
        *output.borrow(),
        b"\r\nNanoVNA Shell\r\nch> sweep 2000000 20000000 21\r\nch> save 1\r\nch> version\r\n1.2.50\r\nch> bogus\r\nbogus?\r\nch> \r\nch> sweep 50000 900000000 101\r\nch> save 0\r\nch> "
    );
    assert_eq!(usb.empty_reads.get(), 1);

    // 2. Trailing WAIT -> Direct must still perform a final empty read after the
    // Direct command's prompt, matching C's main() returning to VNAShell_readLine().
    let output2 = RefCell::new(Vec::new());
    let mut usb2 = CountingCdc {
        inner: CdcPort {
            input: VecDeque::from(b"sweep\rsave 1\r".to_vec()),
            output: &output2,
            cap: usize::MAX,
            scan_input: None,
        },
        empty_reads: Cell::new(0),
    };
    let mut uart2 = SerialPort::default();
    let clock2 = TestClock::default();
    let wire2 = Wire::new(&mut usb2, &mut uart2, &clock2, Connection::Usb);
    let mut fixture2 = Fixture::new(0, false);
    let console2 = console::Console::default();

    assert!(console2.poll_nested(&mut fixture2, &wire2, &H).is_ok());
    assert!(console2.dispatch(&mut fixture2, &wire2, &H).is_ok());
    assert!(!console2.has_pending());
    assert_eq!(usb2.empty_reads.get(), 1);

    // 3. A partial trailing line after a Direct command echoes and exits cleanly.
    let output3 = RefCell::new(Vec::new());
    let mut usb3 = CountingCdc {
        inner: CdcPort {
            input: VecDeque::from(b"version\rvbat\rpar".to_vec()),
            output: &output3,
            cap: usize::MAX,
            scan_input: None,
        },
        empty_reads: Cell::new(0),
    };
    let mut uart3 = SerialPort::default();
    let clock3 = TestClock::default();
    let wire3 = Wire::new(&mut usb3, &mut uart3, &clock3, Connection::Usb);
    let mut fixture3 = Fixture::new(0, false);
    let console3 = console::Console::default();

    assert!(console3.poll_nested(&mut fixture3, &wire3, &H).is_ok());
    assert!(console3.dispatch(&mut fixture3, &wire3, &H).is_ok());
    assert!(!console3.has_pending());
    assert_eq!(usb3.empty_reads.get(), 1);
    assert_eq!(
        *output3.borrow(),
        b"\r\nNanoVNA Shell\r\nch> version\r\n1.2.50\r\nch> vbat\r\n4000 mV\r\nch> par"
    );
}
