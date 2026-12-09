//! Author differential check of the sweep against main.c, compiled for the host
//! (`src/sweep/oracle.c`) from the pinned copy of the C baseline that
//! `rust/checks/c-baseline` prints. Expected values come from the C program. Both sides run the same script under the same model of time,
//! audio blocks and driver calls; the model is described in the oracle.
//!
//! Electrical delay, the S21 offset, smoothing and the time-domain transform
//! are not in the Rust sweep yet, so the script leaves them off.

use std::fmt::Write as _;
use std::io::Write as _;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

use vna_core::app::{AppState, H_DEFAULT_CONFIG, H4_DEFAULT_CONFIG, PlotHooks, Stimulus};
use vna_core::app::{props_mode, sweep_mode};
use vna_core::cal::{Grid, Sample, Standard};
use vna_core::storage::{Config, H_POINTS, H4_POINTS, Trace};
use vna_core::sweep::{self, Accumulator, Acquisition, Frontend, Instrument};
use vna_hal::AudioBlock;

/// `LCD_GRID_COLOR` and `LCD_SWEEP_LINE_COLOR`, nanovna.h:1232 and 1247.
const GRID_COLOR: u16 = 2;
const SWEEP_LINE_COLOR: u16 = 17;
/// An audio half buffer completes every 250 us (48 frames at 192 kHz).
const BLOCK_TICKS: u32 = 25;

#[derive(Clone, Copy, PartialEq)]
enum Fault {
    None,
    /// The first acquisition of a sweep starts one tick late.
    StartDelay,
    /// One audio block in 4,000 does not reach the gate.
    LostBlock,
    /// An operation request becomes visible one wait later.
    LateRequest,
    /// The progress line is one pixel too wide for the plot.
    PlotWidth,
    /// The synthesizer reports band 0 for every frequency.
    Harmonic,
}

/// The DSP of the oracle: sums over the accumulated blocks.
#[derive(Clone, Copy)]
struct Sums {
    measured: i32,
    reference: i32,
}

impl Accumulator for Sums {
    fn reset(&mut self) {
        *self = Sums {
            measured: 0,
            reference: 0,
        };
    }

    fn process(&mut self, block: &AudioBlock) {
        for [reference, measured] in block {
            self.reference += i32::from(*reference);
            self.measured += i32::from(*measured);
        }
    }

    fn gamma(&self) -> Sample {
        [
            self.measured as f32 * (1.0 / 65536.0),
            self.reference as f32 * (1.0 / 65536.0),
        ]
    }
}

/// The drivers, the board and the console of the model. `START` is
/// `DELAY_SWEEP_START` in ticks, `WIDTH` the plot width, `ORIGIN` the x of the
/// plot area (`OFFSETX + CELLOFFSETX`).
struct Port<const POINTS: usize, const START: u32, const WIDTH: u16, const ORIGIN: u16> {
    fault: Fault,
    acquisition: Acquisition<Sums>,
    /// The accumulators of the audio interrupt.
    sums: Sums,
    now: u32,
    set_frequency_ticks: u32,
    spurious: u32,
    frequency: u32,
    channel: u32,
    block_serial: u32,
    wakes: u32,
    wakes_total: u32,
    polls: u32,
    operation: u8,
    late_operation: u8,
    queued: bool,
    injected: Vec<(u32, u32, u32)>,
    power_calls: u32,
    power_value: u8,
    trace: String,
}

impl<const POINTS: usize, const START: u32, const WIDTH: u16, const ORIGIN: u16>
    Port<POINTS, START, WIDTH, ORIGIN>
{
    fn new(fault: Fault) -> Self {
        Self {
            fault,
            acquisition: Acquisition::new(Sums {
                measured: 0,
                reference: 0,
            }),
            sums: Sums {
                measured: 0,
                reference: 0,
            },
            now: 0xffff_f000,
            set_frequency_ticks: 30,
            spurious: 0,
            frequency: 0,
            channel: 0,
            block_serial: 0,
            wakes: 0,
            wakes_total: 0,
            polls: 0,
            operation: 0,
            late_operation: 0,
            queued: false,
            injected: Vec::new(),
            power_calls: 0,
            power_value: 0,
            trace: String::new(),
        }
    }

    fn set_power(&mut self, app: &mut AppState<POINTS>, value: u8) {
        if let Some(value) = app.set_power(value) {
            self.power_calls += 1;
            self.power_value = value;
        }
    }

    fn request(&mut self, operation: u8) {
        if self.fault == Fault::LateRequest {
            self.late_operation |= operation;
        } else {
            self.operation |= operation;
        }
    }

    /// What can happen in C while the sweep thread sleeps: an input interrupt
    /// requests an operation, or the console thread runs a command that does
    /// not need the sweep thread (`bandwidth`, `pause`, `power`; main.c:3168–3230)
    /// or queues one that does.
    fn run_injected(&mut self, app: &mut AppState<POINTS>, code: u32, argument: u32) {
        match code {
            0 => self.request(argument as u8),
            2 => app.set_bandwidth(argument as u16),
            // `pause` has CMD_BREAK_SWEEP: OP_CONSOLE is requested first (main.c:3492).
            3 => {
                self.request(4);
                app.pause_sweep();
            }
            5 => self.set_power(app, argument as u8),
            6 => {
                self.request(4);
                self.queued = true;
            }
            other => panic!("unknown injected action {other}"),
        }
    }
}

impl<const POINTS: usize, const START: u32, const WIDTH: u16, const ORIGIN: u16> PlotHooks
    for Port<POINTS, START, WIDTH, ORIGIN>
{
    fn update_grid(&mut self, _start: u32, _stop: u32) {}
    fn request_to_draw_marker(&mut self, _traces: &[Trace; 4], _index: u16) {}
    fn trace_defaults(&self, _kind: u8) -> (f32, f32) {
        (0.0, 1.0)
    }
}

impl<const POINTS: usize, const START: u32, const WIDTH: u16, const ORIGIN: u16> Instrument<POINTS>
    for Port<POINTS, START, WIDTH, ORIGIN>
{
    type Accumulator = Sums;
    const SWEEP_START_DELAY: u32 = START;
    const CHANNEL_CHANGE_DELAY: u32 = 20;
    const PLOT_WIDTH: u16 = WIDTH;

    fn acquisition(&self) -> &Acquisition<Sums> {
        &self.acquisition
    }

    fn now(&self) -> u32 {
        self.now
    }

    fn operation_requested(&mut self) -> bool {
        self.operation != 0
    }

    fn set_frequency(&mut self, hz: u32, power: u8) -> u32 {
        write!(self.trace, " f{hz},{power}").unwrap();
        self.now = self.now.wrapping_add(self.set_frequency_ticks + hz % 7);
        let delay = if hz == self.frequency {
            20
        } else {
            10 + (hz >> 7) % 400
        };
        self.frequency = hz;
        delay
    }

    fn harmonic_level(&self, hz: u32) -> u32 {
        if self.fault == Fault::Harmonic {
            0
        } else {
            hz / 250_000_000
        }
    }

    fn select_channel(&mut self, channel: u8) {
        write!(self.trace, " c{channel}").unwrap();
        self.now = self.now.wrapping_add(3);
        self.channel = u32::from(channel);
    }

    fn scanning(&mut self, active: bool) {
        if active {
            write!(self.trace, " l0 b{SWEEP_LINE_COLOR}").unwrap();
        } else {
            self.trace.push_str(" l1");
        }
    }

    fn draw_progress(&mut self, from: u16, width: u16) {
        write!(self.trace, " r{},0,{width},1", ORIGIN + from).unwrap();
    }

    fn erase_progress(&mut self, width: u16) {
        write!(self.trace, " b{GRID_COLOR} r{ORIGIN},0,{width},1").unwrap();
    }

    fn poll_console(&mut self, app: &mut AppState<POINTS>) {
        self.polls += 1;
        self.operation |= core::mem::take(&mut self.late_operation);
        let wake = self.wakes + 1;
        for index in 0..self.injected.len() {
            let (at, code, argument) = self.injected[index];
            if at == wake {
                self.run_injected(app, code, argument);
            }
        }
    }

    fn wait_for_interrupt(&mut self) {
        self.wakes += 1;
        self.wakes_total += 1;
        if self.spurious != 0 && self.wakes_total.is_multiple_of(self.spurious) {
            self.now = self.now.wrapping_add(7);
            return;
        }
        self.now = (self.now / BLOCK_TICKS + 1).wrapping_mul(BLOCK_TICKS);
        let serial = self.block_serial;
        self.block_serial += 1;
        let mut block: AudioBlock = [[0; 2]; 48];
        for (i, frame) in block.iter_mut().enumerate() {
            let i = i as u32;
            let reference = 512 + ((serial.wrapping_mul(5) + i * 3) & 0x3ff);
            let measured = ((self.frequency >> 4)
                .wrapping_add(self.channel * 977)
                .wrapping_add(serial.wrapping_mul(13))
                .wrapping_add(i * 7))
                & 0x7ff;
            *frame = [reference as i16, (measured as i32 - 1024) as i16];
        }
        if self.fault == Fault::LostBlock && serial % 4_000 == 3_999 {
            return;
        }
        self.acquisition.block(&mut self.sums, self.now, &block);
    }
}

impl<const POINTS: usize, const START: u32, const WIDTH: u16, const ORIGIN: u16> Frontend<POINTS>
    for Port<POINTS, START, WIDTH, ORIGIN>
{
    fn run_console_commands(&mut self, app: &mut AppState<POINTS>) {
        if core::mem::take(&mut self.queued) {
            write!(self.trace, " K{}", app.sweep_mode()).unwrap();
        }
    }

    fn ui_process(&mut self, app: &mut AppState<POINTS>) {
        write!(self.trace, " U{}", app.sweep_mode()).unwrap();
        self.operation = 0;
    }

    fn request_battery_redraw(&mut self, _app: &mut AppState<POINTS>) {
        self.trace.push_str(" B");
    }

    fn draw_all(&mut self, app: &mut AppState<POINTS>) {
        let capture = app.capture_flags();
        write!(self.trace, " D{},{capture}", app.take_redraw_requests()).unwrap();
    }
}

type Op = (&'static str, u32, u32, u32);

struct Rng(u64);

impl Rng {
    fn next(&mut self) -> u32 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        (self.0 >> 16) as u32
    }

    fn below(&mut self, limit: u32) -> u32 {
        self.next() % limit
    }

    fn pick<T: Copy>(&mut self, values: &[T]) -> T {
        values[self.below(values.len() as u32) as usize]
    }
}

/// `CALSTAT_*`, nanovna.h: the five standards, then ES, ER, ET, APPLY,
/// INTERPOLATED and ENHANCED_RESPONSE.
const CALSTAT_APPLY: u32 = 1 << 8;
const CALSTAT_ENHANCED_RESPONSE: u32 = 1 << 10;

fn script(points: u32, seed: u64, rounds: usize) -> Vec<Op> {
    let mut rng = Rng(seed);
    let grids = [
        (50_000, 900_000_000, 101),
        (1_000_000, 30_000_000, 51),
        (100_000_000, 1_200_000_000, 21),
        (240_000_000, 260_000_000, points),
    ];
    let mut ops: Vec<Op> = vec![("boot", 0, 0, 0), ("points", 31, 0, 0)];
    for _ in 0..rounds {
        // Setup.
        for _ in 0..rng.below(3) {
            let op: Op = match rng.below(16) {
                0..=2 => (
                    "points",
                    rng.pick(&[21, 22, 31, 51, 101, points]).min(points),
                    0,
                    0,
                ),
                3 => (
                    "freq",
                    rng.below(5),
                    rng.pick(&[50_000, 1_000_000, 249_000_000, 251_000_000, 900_000_000, 0]),
                    0,
                ),
                4 => {
                    let (start, _, _) = rng.pick(&grids);
                    ("freq", 0, start, 0)
                }
                5 => {
                    let (_, stop, _) = rng.pick(&grids);
                    ("freq", 1, stop, 0)
                }
                6..=7 => (
                    "rawbw",
                    rng.pick(&[0, 0, 1, 2, 3, 5, 11, 39, 40, 131]),
                    0,
                    0,
                ),
                8 => ("model", rng.below(120), rng.pick(&[0, 0, 2, 3, 7, 50]), 0),
                9..=10 => {
                    let status = rng.pick(&[
                        0,
                        CALSTAT_APPLY,
                        CALSTAT_APPLY,
                        CALSTAT_APPLY | CALSTAT_ENHANCED_RESPONSE,
                        CALSTAT_ENHANCED_RESPONSE,
                    ]);
                    ("calfill", rng.next(), status, 0)
                }
                11 => {
                    let (start, stop, count) = rng.pick(&grids);
                    ("calgrid", start, stop, count.min(points))
                }
                12 => ("update", 0, 0, 0),
                13 => (rng.pick(&["pause", "resume", "once", "once"]), 0, 0, 0),
                14 => ("power", rng.pick(&[0, 1, 3, 255]), 0, 0),
                _ => (rng.pick(&["invalidate", "import", "restore"]), 0, 0, 0),
            };
            ops.push(op);
        }
        // Console activity during the next measurement.
        for _ in 0..rng.pick(&[0, 0, 1, 1, 2]) {
            let at = match rng.below(4) {
                0 => 1 + rng.below(4),
                1 => 1 + rng.below(40),
                _ => 1 + rng.below(1_500),
            };
            let (code, argument) = match rng.below(12) {
                0..=5 => (0, rng.pick(&[1, 2, 4])),
                6..=7 => (2, rng.pick(&[0, 3, 39, 60])),
                8 => (3, 0),
                9 => (5, rng.pick(&[0, 2, 255])),
                _ => (6, 0),
            };
            ops.push(("inject", at, code, argument));
        }
        // Measurement. Half of the loop steps start from a running sweep.
        let choice = rng.below(20);
        if choice < 8 && rng.below(2) == 0 {
            ops.push(("resume", 0, 0, 0));
        }
        let op: Op = match choice {
            0..=7 => ("loop", 0, 0, 0),
            8..=9 => (
                "sweep",
                rng.below(2),
                rng.pick(&[0, 1, 2, 3, 3, 0x21, 0x22, 0x23, 0x63, 0x61, 0x62]),
                0,
            ),
            10 => ("reacq", 0, 0, 0),
            11..=12 => ("touch", rng.pick(&[1, 2, 3]), 0, 0),
            13 => {
                ops.push(("domain", 1, 0, 0));
                ops.push(("touch", rng.pick(&[1, 2, 3]), 0, 0));
                ("domain", 0, 0, 0)
            }
            14..=16 => {
                let (start, stop, count) = if rng.below(3) == 0 {
                    rng.pick(&grids)
                } else {
                    let stop = 1 + rng.below(2_000_000_000);
                    (1 + rng.below(stop), stop, rng.pick(&[1, 2, 21, 40, points]))
                };
                let count = count.min(points);
                if rng.below(3) == 0 {
                    ("scan3", start, stop, count)
                } else {
                    ("scan4", start, stop, count | rng.below(64) << 16)
                }
            }
            17..=18 => ("calc", rng.below(5), 0, 0),
            _ => {
                // The mask with an electrical delay or an S21 offset. They are
                // cleared again because the Rust sweep does not apply them yet.
                let values = [0.0_f32, 0.0, 2.5e-10, -1.0];
                ops.push(("edelay", 0, rng.pick(&values).to_bits(), 0));
                ops.push(("edelay", 1, rng.pick(&values).to_bits(), 0));
                ops.push(("s21", rng.pick(&values).to_bits(), 0, 0));
                ops.push(("mask", 0, 0, 0));
                ops.push(("edelay", 0, 0, 0));
                ops.push(("edelay", 1, 0, 0));
                ("s21", 0, 0, 0)
            }
        };
        ops.push(op);
    }
    ops
}

/// The calibration terms that the `calfill` operation of the oracle writes.
fn term_value(seed: u32, term: u32, index: u32, part: u32) -> f32 {
    let mut h = seed
        .wrapping_mul(2_654_435_761)
        .wrapping_add(term.wrapping_mul(40_503))
        .wrapping_add(index.wrapping_mul(9_973))
        .wrapping_add(part * 127);
    h ^= h >> 13;
    h = h.wrapping_mul(2_246_822_519);
    h ^= h >> 15;
    // ETERM_ES is 1, ETERM_ER 2 and ETERM_ET 3, nanovna.h:306–310.
    if (term == 2 || term == 3) && part == 0 {
        (h % 1_000) as f32 * (1.0 / 1024.0) + 2.0
    } else if term == 1 {
        ((h % 4_001) as i32 - 2_000) as f32 * (1.0 / 1_048_576.0)
    } else {
        ((h % 4_001) as i32 - 2_000) as f32 * (1.0 / 1024.0)
    }
}

struct Bench<const POINTS: usize, const START: u32, const WIDTH: u16, const ORIGIN: u16> {
    app: Box<AppState<POINTS>>,
    port: Port<POINTS, START, WIDTH, ORIGIN>,
}

impl<const POINTS: usize, const START: u32, const WIDTH: u16, const ORIGIN: u16>
    Bench<POINTS, START, WIDTH, ORIGIN>
{
    fn new(config: &Config, fault: Fault) -> Self {
        let mut app = Box::new(AppState::zeroed());
        app.init(config);
        Self {
            app,
            port: Port::new(fault),
        }
    }

    fn apply(&mut self, (name, a, b, c): Op) -> i64 {
        let Self { app, port } = self;
        port.trace.clear();
        port.wakes = 0;
        port.polls = 0;
        let mut result = 0;
        let mut measurement = true;
        match name {
            "sweep" => result = i64::from(sweep::sweep(&mut **app, port, a != 0, b as u16)),
            "loop" => sweep::loop_step(&mut **app, port),
            "reacq" => sweep::reacquire_sweep(&mut **app, port),
            "touch" => {
                result = sweep::prepare_touchstone_export(&mut **app, port, a as u8) as i64;
            }
            // cmd_scan, main.c:1606–1643: three arguments measure both channels.
            "scan3" | "scan4" => {
                let outmask = if name == "scan4" { (c >> 16) as u16 } else { 0 };
                let channels = if name == "scan4" {
                    (outmask >> 1) & 3
                } else {
                    3
                };
                let grid = Grid {
                    start: a,
                    stop: b,
                    points: c as u16,
                };
                sweep::scan(&mut **app, port, grid, channels, outmask);
            }
            "calc" => {
                let standard = [
                    Standard::Load,
                    Standard::Open,
                    Standard::Short,
                    Standard::Thru,
                    Standard::Isolation,
                ][a as usize];
                sweep::cal_collect(&mut **app, port, standard);
            }
            _ => measurement = false,
        }
        if measurement {
            port.injected.clear();
            // Every sleep of the sweep goes through the one wait function.
            assert_eq!(
                port.polls, port.wakes,
                "{name}: a sleep bypassed the console"
            );
            return result;
        }
        match name {
            "model" => {
                port.set_frequency_ticks = a;
                port.spurious = b;
            }
            "inject" => port.injected.push((a, b, c)),
            "calfill" => {
                for (term, row) in app.props.calibration_data.iter_mut().enumerate() {
                    for (index, sample) in row.iter_mut().enumerate() {
                        *sample = [
                            term_value(a, term as u32, index as u32, 0),
                            term_value(a, term as u32, index as u32, 1),
                        ];
                    }
                }
                app.props.calibration_status = b as u16;
            }
            "rawbw" => app.config.bandwidth = a as u16,
            "once" => app.set_sweep_mode(sweep_mode::ONCE),
            "domain" => {
                let domain = if a != 0 {
                    props_mode::DOMAIN_TIME
                } else {
                    props_mode::DOMAIN_FREQ
                };
                app.props.mode = (app.props.mode & !props_mode::DOMAIN_MODE) | domain;
            }
            "mask" => result = i64::from(app.sweep_mask()),
            "boot" => {
                app.load_default_properties();
                app.update_frequencies(port);
            }
            "update" => app.update_frequencies(port),
            "freq" => {
                let kind = Stimulus::from_index(a as u16).unwrap();
                app.set_sweep_frequency(port, kind, b);
            }
            "points" => app.set_sweep_points(port, a as u16),
            "edelay" => app.set_electrical_delay(a as usize, f32::from_bits(b)),
            "s21" => app.set_s21_offset(f32::from_bits(a)),
            "power" => port.set_power(app, a as u8),
            "pause" => app.pause_sweep(),
            "resume" => app.resume_sweep(port),
            "restore" => result = i64::from(app.restore_sweep_grid(port)),
            "import" => app.mark_imported_sweep(),
            "invalidate" => app.invalidate_sweep_capture(),
            "calgrid" => app.props.set_calibration_grid(Grid {
                start: a,
                stop: b,
                points: c as u16,
            }),
            other => panic!("unknown operation {other}"),
        }
        result
    }

    fn digest(&self, result: i64) -> String {
        let Self { app, port } = self;
        let props = &app.props;
        let calibration = props.calibration_grid();
        format!(
            "{} {} {} {} {} {} {} {} {} {} {} {} {} {} {},{},{},{} {},{} {} |{}|",
            app.sweep_mode(),
            app.capture_flags(),
            app.sweep_point(),
            props.sweep_points,
            props.sweep_start,
            props.sweep_stop,
            app.config.bandwidth,
            props.power,
            props.calibration_status,
            app.redraw_requests(),
            port.now,
            port.wakes,
            port.operation,
            port.acquisition.pending(),
            calibration.start,
            calibration.stop,
            calibration.points,
            props.calibration_power,
            port.power_calls,
            port.power_value,
            result,
            port.trace,
        )
    }
}

/// The directory of the C baseline. The helper verifies it on every call.
fn c_baseline() -> PathBuf {
    let helper = concat!(env!("CARGO_MANIFEST_DIR"), "/../../checks/c-baseline");
    let printed = Command::new(helper).output().unwrap();
    assert!(
        printed.status.success(),
        "{helper} failed: {}",
        String::from_utf8_lossy(&printed.stderr)
    );
    PathBuf::from(String::from_utf8(printed.stdout).unwrap().trim_end())
}

fn run_oracle(target: &str, ops: &[Op]) -> Vec<String> {
    let crate_dir = Path::new(env!("CARGO_MANIFEST_DIR"));
    let baseline = c_baseline();
    let test_binary = std::env::current_exe().unwrap();
    let executable = test_binary
        .parent()
        .unwrap()
        .join(format!("t06-sweep-oracle-{target}-{}", std::process::id()));
    let mut compiler = Command::new(std::env::var_os("CC").unwrap_or_else(|| "cc".into()));
    compiler
        .current_dir(&baseline)
        .args([
            "-std=c11",
            "-O2",
            "-ffp-contract=off",
            "-ffunction-sections",
            "-Wl,--gc-sections",
            "-Wno-int-to-pointer-cast",
            // The ABI of the firmware compiler: 1-byte enums and unsigned plain char.
            "-fshort-enums",
            "-funsigned-char",
            "-Itests/host/stubs",
            "-I.",
        ])
        .arg(format!("-INANOVNA_STM32_{target}"))
        .arg(crate_dir.join("src/sweep/oracle.c"))
        .args(["-lm", "-o"])
        .arg(&executable);
    if target == "F303" {
        compiler.arg("-DNANOVNA_F303");
    }
    let compiled = compiler.output().unwrap();
    assert!(
        compiled.status.success(),
        "C oracle did not compile: {}",
        String::from_utf8_lossy(&compiled.stderr)
    );
    let mut child = Command::new(&executable)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .unwrap();
    let mut input = String::new();
    for (name, a, b, c) in ops {
        writeln!(input, "{name} {a} {b} {c}").unwrap();
    }
    let mut stdin = child.stdin.take().unwrap();
    let writer = std::thread::spawn(move || stdin.write_all(input.as_bytes()).unwrap());
    let output = child.wait_with_output().unwrap();
    writer.join().unwrap();
    std::fs::remove_file(&executable).unwrap();
    assert!(output.status.success(), "C oracle failed");
    let lines: Vec<String> = String::from_utf8(output.stdout)
        .unwrap()
        .lines()
        .map(str::to_owned)
        .collect();
    assert_eq!(lines.len(), ops.len());
    lines
}

/// What a run exercised, counted from the C lines.
#[derive(Default)]
struct Coverage {
    interrupted: usize,
    completed: usize,
    progress: usize,
    wakes: u64,
    /// Values that had to equal C bit for bit, and values compared with the tolerance.
    exact: u64,
    near: u64,
    /// The largest difference found, relative to the size of the sample.
    worst: f32,
}

/// The calibration arithmetic belongs to `vna_core::cal`, which follows the
/// operation order of the F072 image. The host C program follows the source
/// order, so a corrected sample can differ in its last bits. Such a sample must
/// agree within this fraction of its size (or of 1 when it is smaller). The
/// terms of the script are well conditioned (a small source match), so the
/// difference stays near the rounding of single operations.
const TOLERANCE: f32 = 2e-6;

/// The C values of one array and, per value, whether Rust must equal it bit for bit.
struct Shadow {
    c: Vec<u32>,
    exact: Vec<bool>,
    rust_before: Vec<u32>,
}

impl Shadow {
    fn new(len: usize) -> Self {
        Self {
            c: vec![0; len],
            exact: vec![true; len],
            rust_before: vec![0; len],
        }
    }

    /// Take the array of a C line: `TAG=` when unchanged, else `TAG:` and hex words.
    fn update(&mut self, field: &str) {
        let Some((_, words)) = field.split_once(':') else {
            assert!(field.ends_with('='), "{field}");
            return;
        };
        assert_eq!(words.len(), self.c.len() * 8);
        for (value, word) in self.c.iter_mut().zip(words.as_bytes().chunks(8)) {
            *value = u32::from_str_radix(core::str::from_utf8(word).unwrap(), 16).unwrap();
        }
    }

    /// Classify the values that this operation changed, then compare all.
    fn check(
        &mut self,
        name: &str,
        rust: &[Sample],
        changed_exact: bool,
        coverage: &mut Coverage,
    ) -> Result<(), String> {
        let rust = rust.as_flattened();
        for (index, value) in rust.iter().enumerate() {
            if value.to_bits() != self.rust_before[index] {
                self.exact[index] = changed_exact;
                self.rust_before[index] = value.to_bits();
            }
        }
        for (index, pair) in rust.chunks(2).enumerate() {
            let c = [
                f32::from_bits(self.c[2 * index]),
                f32::from_bits(self.c[2 * index + 1]),
            ];
            let same = pair[0].to_bits() == c[0].to_bits() && pair[1].to_bits() == c[1].to_bits();
            if self.exact[2 * index] && self.exact[2 * index + 1] {
                coverage.exact += 2;
                if !same {
                    return Err(format!(
                        "{name}[{index}]: C {c:?}, Rust {pair:?}, must be equal"
                    ));
                }
                continue;
            }
            coverage.near += 2;
            if same {
                continue;
            }
            let size = c[0].abs().max(c[1].abs()).max(1.0);
            let difference = (pair[0] - c[0]).abs().max((pair[1] - c[1]).abs()) / size;
            if difference > TOLERANCE || difference.is_nan() {
                return Err(format!("{name}[{index}]: C {c:?}, Rust {pair:?}"));
            }
            coverage.worst = coverage.worst.max(difference);
        }
        Ok(())
    }
}

fn compare<const POINTS: usize, const START: u32, const WIDTH: u16, const ORIGIN: u16>(
    config: &Config,
    fault: Fault,
    ops: &[Op],
    expected: &[String],
) -> Result<Coverage, String> {
    let mut bench = Bench::<POINTS, START, WIDTH, ORIGIN>::new(config, fault);
    let mut coverage = Coverage::default();
    let mut s11 = Shadow::new(2 * POINTS);
    let mut s21 = Shadow::new(2 * POINTS);
    let mut terms = Shadow::new(10 * POINTS);
    for (step, (op, expected)) in ops.iter().zip(expected).enumerate() {
        // Whether this operation can write a corrected sample.
        let apply = bench.app.props.calibration_status & CALSTAT_APPLY as u16 != 0;
        let corrected = match op.0 {
            "sweep" => op.2 & 0x20 != 0,
            "calc" => false,
            _ => apply,
        };
        let result = bench.apply(*op);
        let actual = bench.digest(result);
        let (state, arrays) = expected.split_at(expected.rfind('|').unwrap() + 1);
        let context = |difference: String| format!("step {step} {op:?}\n  {difference}");
        if actual != state {
            let common = state
                .bytes()
                .zip(actual.bytes())
                .take_while(|(c, rust)| c == rust)
                .count();
            let shorten = |line: &str| {
                let from = line[..common.min(line.len())]
                    .rfind(' ')
                    .unwrap_or(0)
                    .saturating_sub(120);
                let to = (common + 200).min(line.len());
                format!("[{from}..] {}", &line[from..to])
            };
            return Err(context(format!(
                "C:    {}\n  Rust: {}",
                shorten(state),
                shorten(&actual)
            )));
        }
        let mut fields = arrays.split(' ').skip(1);
        s11.update(fields.next().unwrap());
        s21.update(fields.next().unwrap());
        terms.update(fields.next().unwrap());
        let app = &bench.app;
        s11.check("S11", &app.measured[0], !corrected, &mut coverage)
            .map_err(context)?;
        s21.check("S21", &app.measured[1], !corrected, &mut coverage)
            .map_err(context)?;
        // A collected standard is a copy of a measured array, with its classes.
        let copied_exact = match op.0 {
            "calc" => {
                let source = if op.1 < 3 { &s11 } else { &s21 };
                let row = op.1 as usize * 2 * POINTS;
                terms.exact[row..row + 2 * POINTS].copy_from_slice(&source.exact);
                let rust = app.props.calibration_data.as_flattened().as_flattened();
                for (before, value) in terms.rust_before.iter_mut().zip(rust) {
                    *before = value.to_bits();
                }
                true
            }
            _ => true,
        };
        terms
            .check(
                "CAL",
                app.props.calibration_data.as_flattened(),
                copied_exact,
                &mut coverage,
            )
            .map_err(context)?;

        if op.0 == "loop" || op.0 == "sweep" {
            // capture_flags hold a channel only after a complete sweep.
            if state.contains(" l0 ") {
                let capture: u8 = state.split(' ').nth(1).unwrap().parse().unwrap();
                if capture & 3 != 0 {
                    coverage.completed += 1;
                } else {
                    coverage.interrupted += 1;
                }
            }
        }
        coverage.progress += usize::from(state.contains(&format!(" b{GRID_COLOR} r")));
        coverage.wakes += u64::from(bench.port.wakes);
    }
    Ok(coverage)
}

/// `LATE` and `WIDE` are the start delay and the plot width of two seeded faults.
fn check_board<
    const POINTS: usize,
    const START: u32,
    const LATE: u32,
    const WIDTH: u16,
    const WIDE: u16,
    const ORIGIN: u16,
>(
    target: &str,
    config: &Config,
    seed: u64,
) {
    let ops = script(POINTS as u32, seed, 700);
    let expected = run_oracle(target, &ops);
    let coverage =
        match compare::<POINTS, START, WIDTH, ORIGIN>(config, Fault::None, &ops, &expected) {
            Ok(coverage) => coverage,
            Err(difference) => panic!("{target}: {difference}"),
        };
    println!(
        "{target}: {} operations equal to C; {} sweeps completed, {} interrupted, {} with a progress line, {} waits; {} values bit-identical, {} corrected values within {TOLERANCE:e} (largest difference {:e})",
        ops.len(),
        coverage.completed,
        coverage.interrupted,
        coverage.progress,
        coverage.wakes,
        coverage.exact,
        coverage.near,
        coverage.worst
    );
    assert!(coverage.completed > 100 && coverage.interrupted > 100 && coverage.progress > 100);
    assert!(coverage.near > 100_000 && coverage.exact > 1_000_000);

    // Negative controls: each seeded fault must be reported as a difference.
    for fault in [
        Fault::StartDelay,
        Fault::LostBlock,
        Fault::LateRequest,
        Fault::Harmonic,
    ] {
        let seeded = if fault == Fault::StartDelay {
            compare::<POINTS, LATE, WIDTH, ORIGIN>(config, fault, &ops, &expected)
        } else {
            compare::<POINTS, START, WIDTH, ORIGIN>(config, fault, &ops, &expected)
        };
        assert!(
            seeded.is_err(),
            "{target}: a seeded fault passed the comparison"
        );
    }
    assert!(
        compare::<POINTS, START, WIDE, ORIGIN>(config, Fault::PlotWidth, &ops, &expected).is_err(),
        "{target}: a wrong plot width passed the comparison"
    );
}

/// NanoVNA-H: `DELAY_SWEEP_START` is 500 us (nanovna.h:450), `WIDTH` 300 and
/// `OFFSETX + CELLOFFSETX` 15 (nanovna.h:550–567).
#[test]
fn h_sweep_matches_c() {
    check_board::<H_POINTS, 50, 51, 300, 301, 15>("F072", &H_DEFAULT_CONFIG, 0x5eed_0720_1357_9bdf);
}

/// NanoVNA-H4: `DELAY_SWEEP_START` is 2000 us (nanovna.h:440), `WIDTH` 455 and
/// `OFFSETX + CELLOFFSETX` 20 (nanovna.h:605–622).
#[test]
fn h4_sweep_matches_c() {
    check_board::<H4_POINTS, 200, 201, 455, 456, 20>(
        "F303",
        &H4_DEFAULT_CONFIG,
        0x5eed_3030_2468_ace1,
    );
}
