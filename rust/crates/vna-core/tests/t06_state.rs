//! Author differential check of the application state against the C setters of
//! main.c, compiled for the host (`src/app/oracle.c`) from the pinned copy of
//! the C baseline that `rust/checks/c-baseline` prints. Expected values come
//! from the C program. The script is pseudo-random with a fixed seed.

use std::fmt::Write as _;
use std::io::Write as _;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

use vna_core::app::{
    AppState, H_DEFAULT_CONFIG, H_TOUCH_CALIBRATION, H4_DEFAULT_CONFIG, H4_TOUCH_CALIBRATION,
    PlotHooks, Stimulus, default_config,
};
use vna_core::cal::Grid;
use vna_core::storage::Config;
use vna_core::storage::{H_POINTS, H4_POINTS, Trace};

/// `trace_info_list[..].refpos` and `.scale_unit`, plot.c:770–801 (NGRIDY is 8).
const TRACE_DEFAULTS: [(f32, f32); 30] = [
    (7.0, 10.0),
    (4.0, 90.0),
    (4.0, 1e-9),
    (0.0, 1.0),
    (0.0, 1.0),
    (0.0, 0.125),
    (0.0, 0.25),
    (4.0, 0.25),
    (4.0, 0.25),
    (0.0, 100.0),
    (4.0, 100.0),
    (0.0, 50.0),
    (4.0, 90.0),
    (0.0, 0.01),
    (4.0, 0.01),
    (0.0, 0.02),
    (0.0, 100.0),
    (4.0, 100.0),
    (4.0, 1e-8),
    (4.0, 1e-8),
    (4.0, 1e-8),
    (4.0, 1e-8),
    (0.0, 10.0),
    (4.0, 100.0),
    (4.0, 100.0),
    (4.0, 100.0),
    (4.0, 100.0),
    (4.0, 100.0),
    (4.0, 100.0),
    (0.0, 10.0),
];

#[derive(Clone, Copy, PartialEq)]
enum Fault {
    None,
    /// The centre setter receives a frequency 1 Hz too high.
    Center,
    /// The plot reports a wrong default scale for the phase trace.
    TraceDefault,
    /// The erase request of a moved marker is dropped.
    MarkerErase,
}

struct Plot {
    fault: Fault,
    grid_calls: u32,
    grid: (u32, u32),
    erased: Vec<u16>,
}

impl PlotHooks for Plot {
    fn update_grid(&mut self, start: u32, stop: u32) {
        self.grid_calls += 1;
        self.grid = (start, stop);
    }

    fn request_to_draw_marker(&mut self, _traces: &[Trace; 4], index: u16) {
        if self.fault != Fault::MarkerErase {
            self.erased.push(index);
        }
    }

    fn trace_defaults(&self, kind: u8) -> (f32, f32) {
        let (refpos, scale) = TRACE_DEFAULTS[usize::from(kind)];
        if self.fault == Fault::TraceDefault && kind == 1 {
            (refpos, scale + 1.0)
        } else {
            (refpos, scale)
        }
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

    fn frequency(&mut self) -> u32 {
        const EDGES: [u32; 14] = [
            0,
            1,
            599,
            600,
            601,
            50_000,
            1_000_000,
            299_999_999,
            900_000_000,
            1_999_999_999,
            2_000_000_000,
            2_000_000_001,
            3_000_000_000,
            u32::MAX,
        ];
        match self.below(4) {
            0 => self.pick(&EDGES),
            1 => self.below(100_000),
            _ => self.below(2_100_000_000),
        }
    }

    fn real(&mut self) -> u32 {
        self.pick(&[
            0.0_f32, -0.0, 1.0, 10.0, 90.0, 7.0, 4.0, 1e-9, 2.5e-10, -3.5, 0.125,
        ])
        .to_bits()
    }
}

fn script(points: u32, seed: u64, length: usize) -> Vec<Op> {
    let mut rng = Rng(seed);
    let grids = [
        (50_000, 900_000_000, 101),
        (1_000_000, 30_000_000, 51),
        (600, 2_000_000_000, points),
        (100_000_000, 100_000_000, 21),
    ];
    let mut ops: Vec<Op> = vec![("boot", 0, 0, 0)];
    while ops.len() < length {
        let op: Op = match rng.below(40) {
            0..=9 => ("freq", rng.below(7), rng.frequency(), 0),
            10..=11 => (
                "points",
                rng.pick(&[0, 1, 20, 21, 22, 51, 101, 201, 401, 402, 65_535]),
                0,
                0,
            ),
            12 => ("points", rng.below(points + 40), 0, 0),
            13 => ("reset", 0, 0, 0),
            14 => ("bw", rng.below(2_000), 0, 0),
            15 => ("power", rng.pick(&[0, 1, 2, 3, 4, 5, 200, 255]), 0, 0),
            16..=17 => ("ttype", rng.below(4), rng.below(30), rng.below(4)),
            18 => ("tch", rng.below(4), rng.below(4), 0),
            19 => ("tscale", rng.below(4), rng.real(), 0),
            20 => ("tref", rng.below(4), rng.real(), 0),
            21 => ("ten", rng.below(4), rng.below(2), 0),
            22 => ("tact", rng.pick(&[255, 0, 1, 2, 3]), 0, 0),
            23..=25 => {
                let marker = rng.pick(&[255, 0, 1, 2, 3, 4, 5, 6, 7]);
                let index = match rng.below(8) {
                    0 => u32::MAX,
                    1 => rng.below(70_000),
                    _ => rng.below(points + 3),
                };
                ("marker", marker, index, 0)
            }
            26..=27 => ("mfreq", rng.below(8), rng.frequency(), 0),
            28 => ("edelay", rng.below(2), rng.real(), 0),
            29 => ("s21", rng.real(), 0, 0),
            30 => ("smooth", rng.below(12), 0, 0),
            31 => (rng.pick(&["pause", "resume", "toggle", "restore"]), 0, 0, 0),
            32..=33 => {
                let stop = 1 + rng.below(2_000_000_000);
                let start = 1 + rng.below(stop);
                ("scan", start, stop, 1 + rng.below(points))
            }
            34 => (rng.pick(&["import", "invalidate", "update"]), 0, 0, 0),
            35 => {
                let (start, stop, count) = rng.pick(&grids);
                ("calgrid", start, stop, count)
            }
            36 => {
                let (start, stop, count) = rng.pick(&grids);
                ("need", start, stop, count)
            }
            37 => (rng.pick(&["mio", "direct"]), rng.below(2), 0, 0),
            38 => ("vfreq", rng.below(1_000), 0, 0),
            _ => ("mfget", rng.pick(&[u32::MAX, 0, 3, 7, 8, 9]), 0, 0),
        };
        ops.push(op);
    }
    ops
}

struct Instrument<const POINTS: usize> {
    app: Box<AppState<POINTS>>,
    plot: Plot,
    power_calls: u32,
    power_value: u8,
}

impl<const POINTS: usize> Instrument<POINTS> {
    fn new(config: &Config, fault: Fault) -> Self {
        let mut app = Box::new(AppState::zeroed());
        app.init(config);
        Self {
            app,
            plot: Plot {
                fault,
                grid_calls: 0,
                grid: (0, 0),
                erased: Vec::new(),
            },
            power_calls: 0,
            power_value: 0,
        }
    }

    fn apply(&mut self, (name, a, b, c): Op) -> i64 {
        let Self { app, plot, .. } = self;
        let _ = app.take_redraw_requests();
        plot.erased.clear();
        let mut result = 0;
        match name {
            "boot" => {
                app.load_default_properties();
                app.update_frequencies(plot);
            }
            "defaults" => app.load_default_properties(),
            "update" => app.update_frequencies(plot),
            "freq" => {
                let kind = Stimulus::from_index(a as u16).unwrap();
                let fault = plot.fault == Fault::Center && kind == Stimulus::Center;
                app.set_sweep_frequency(plot, kind, b.wrapping_add(u32::from(fault)));
            }
            "reset" => app.reset_sweep_frequency(plot),
            "points" => app.set_sweep_points(plot, a as u16),
            "bw" => {
                app.set_bandwidth(a as u16);
                result = i64::from(AppState::<POINTS>::bandwidth_frequency(
                    app.config.bandwidth,
                ));
            }
            "power" => {
                if let Some(value) = app.set_power(a as u8) {
                    self.power_calls += 1;
                    self.power_value = value;
                }
            }
            "ttype" => app.set_trace_type(plot, a as usize, b as u8, c as u8),
            "tch" => app.set_trace_channel(a as usize, b as u8),
            "tscale" => app.set_trace_scale(a as usize, f32::from_bits(b)),
            "tref" => app.set_trace_refpos(a as usize, f32::from_bits(b)),
            "ten" => app.set_trace_enable(a as usize, b != 0),
            "tact" => app.set_active_trace(a as u8 as i8),
            "marker" => app.set_marker_index(plot, a as u8 as i8, b as i32),
            "mfreq" => {
                app.props.markers[a as usize].frequency = b;
                result = i64::from(app.marker_frequency(a as i32));
            }
            "edelay" => app.set_electrical_delay(a as usize, f32::from_bits(b)),
            "s21" => app.set_s21_offset(f32::from_bits(a)),
            "smooth" => {
                app.set_smooth_factor(a as u8);
                result = i64::from(app.smooth_factor());
            }
            "pause" => app.pause_sweep(),
            "resume" => app.resume_sweep(plot),
            "toggle" => app.toggle_sweep(plot),
            "restore" => result = i64::from(app.restore_sweep_grid(plot)),
            // cmd_scan with an output mask of zero, main.c:1634–1643.
            "scan" => {
                app.enter_scan_grid(a, b, c as u16);
                app.freeze_sweep_capture();
                app.pause_sweep();
            }
            "import" => app.mark_imported_sweep(),
            "invalidate" => app.invalidate_sweep_capture(),
            "calgrid" => app.props.set_calibration_grid(Grid {
                start: a,
                stop: b,
                points: c as u16,
            }),
            "need" => result = i64::from(app.need_interpolate(a, b, c as u16)),
            "mio" => {
                if a != 0 {
                    result = i64::from(app.try_begin_measurement_io());
                } else {
                    app.end_measurement_io();
                }
            }
            "direct" => app.set_direct_command_active(a != 0),
            "vfreq" => result = i64::from(app.frequency(a as u16)),
            "mfget" => result = i64::from(app.marker_frequency(a as i32)),
            other => panic!("unknown operation {other}"),
        }
        result
    }

    fn digest(&self, result: i64) -> String {
        let app = &self.app;
        let props = &app.props;
        let mut line = format!(
            "{} {} {} {} {} {} {} {} {} {} {} {} {} {} {} {} {} {} {}",
            props.sweep_start,
            props.sweep_stop,
            props.sweep_points,
            props.mode,
            props.frequency_step,
            props.calibration_status,
            props.current_trace,
            props.active_marker,
            props.previous_marker,
            app.sweep_mode(),
            app.capture_flags(),
            app.sweep_point(),
            app.configured_sweep_points(),
            app.redraw_requests(),
            app.config.bandwidth,
            props.power,
            app.smooth_factor(),
            u8::from(app.measurement_io_active()),
            u8::from(app.direct_command_active()),
        );
        for trace in &props.traces {
            write!(
                line,
                " T{},{},{},{},{:08x},{:08x}",
                trace.enabled,
                trace.kind,
                trace.channel,
                trace.smith_format,
                trace.scale.to_bits(),
                trace.reference_position.to_bits()
            )
            .unwrap();
        }
        for marker in &props.markers {
            write!(
                line,
                " M{},{},{}",
                marker.enabled, marker.index, marker.frequency
            )
            .unwrap();
        }
        write!(
            line,
            " D{:08x},{:08x},{:08x},{:08x}",
            props.electrical_delay[0].to_bits(),
            props.electrical_delay[1].to_bits(),
            props.transmission_offset.to_bits(),
            app.electrical_delay().to_bits()
        )
        .unwrap();
        let erased: Vec<String> = self.plot.erased.iter().map(u16::to_string).collect();
        write!(
            line,
            " G{},{},{} E{}",
            self.plot.grid_calls,
            self.plot.grid.0,
            self.plot.grid.1,
            erased.join(",")
        )
        .unwrap();
        let points = props.sweep_points;
        write!(
            line,
            " F{},{},{},{}",
            app.frequency(0),
            app.frequency(points / 2),
            app.frequency(points.wrapping_sub(1)),
            app.frequency_step()
        )
        .unwrap();
        write!(
            line,
            " C{},{},{},{} P{},{} X{:08x} R{}",
            app.sweep_frequency(Stimulus::Center),
            app.sweep_frequency(Stimulus::Span),
            props.calibration_power,
            u8::from(app.sweep_capture_is_frozen()),
            self.power_calls,
            self.power_value,
            props.magic,
            result
        )
        .unwrap();
        line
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
        .join(format!("t06-state-oracle-{target}-{}", std::process::id()));
    let mut compiler = Command::new(std::env::var_os("CC").unwrap_or_else(|| "cc".into()));
    compiler
        .current_dir(&baseline)
        .args([
            "-std=c11",
            "-O2",
            // The float options of the firmware build (Makefile:22), without
            // contraction: the marker index then has the operation order of the
            // F072 image (H.elf update_frequencies, 0x0800760c).
            "-ffast-math",
            "-fsingle-precision-constant",
            "-ffp-contract=off",
            // The ABI of the firmware compiler: 1-byte enums and unsigned plain char.
            "-fshort-enums",
            "-funsigned-char",
            "-ffunction-sections",
            "-Wl,--gc-sections",
            "-Wno-int-to-pointer-cast",
            "-Itests/host/stubs",
            "-I.",
        ])
        .arg(format!("-INANOVNA_STM32_{target}"))
        .arg(crate_dir.join("src/app/oracle.c"))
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

/// Compare every field of every operation. C marks a marker with `?` when its
/// position on a new grid is within 0.001 of a rounding boundary. There the
/// result depends on the order of the float operations, which a host compiler
/// is free to choose under `-ffast-math`. If such a marker differs, its C
/// values are adopted, the difference is counted and the run continues. Every
/// other field of that operation is still compared.
fn compare<const POINTS: usize>(
    config: &Config,
    fault: Fault,
    ops: &[Op],
    expected: &[String],
) -> Result<(usize, usize), String> {
    let mut instrument = Instrument::<POINTS>::new(config, fault);
    let (mut boundary, mut differing) = (0, 0);
    for (step, (op, expected)) in ops.iter().zip(expected).enumerate() {
        let result = instrument.apply(*op);
        let mut actual = instrument.digest(result);
        if expected.contains('?') {
            boundary += 1;
            let fields = expected
                .split(' ')
                .filter_map(|field| field.strip_prefix('M'));
            let mut adopted = false;
            for (marker, field) in instrument.app.props.markers.iter_mut().zip(fields) {
                let Some(field) = field.strip_suffix('?') else {
                    continue;
                };
                let mut values = field.split(',').skip(1);
                let index = values.next().unwrap().parse().unwrap();
                let frequency = values.next().unwrap().parse().unwrap();
                adopted |= (marker.index, marker.frequency) != (index, frequency);
                marker.index = index;
                marker.frequency = frequency;
            }
            if adopted {
                differing += 1;
                actual = instrument.digest(result);
            }
        }
        if actual != expected.replace('?', "") {
            return Err(format!(
                "step {step} {op:?}\n  C:    {expected}\n  Rust: {actual}"
            ));
        }
    }
    Ok((boundary, differing))
}

fn check_board<const POINTS: usize>(target: &str, config: &Config, seed: u64) {
    let ops = script(POINTS as u32, seed, 6_000);
    let expected = run_oracle(target, &ops);
    let (boundary, differing) = match compare::<POINTS>(config, Fault::None, &ops, &expected) {
        Ok(counts) => counts,
        Err(difference) => panic!("{target}: {difference}"),
    };
    println!(
        "{target}: {} operations compared; {boundary} have a marker at a rounding boundary, {differing} of them with another index than the host C",
        ops.len()
    );
    assert!(
        differing * 1000 < ops.len(),
        "{target}: {differing} marker differences at rounding boundaries"
    );

    // Negative controls: each seeded fault must be reported as a difference.
    for fault in [Fault::Center, Fault::TraceDefault, Fault::MarkerErase] {
        assert!(
            compare::<POINTS>(config, fault, &ops, &expected).is_err(),
            "{target}: a seeded fault passed the comparison"
        );
    }
}

#[test]
fn h_state_setters_match_c() {
    // matrix: ACQ-RANGE H [query,set,effect]
    // matrix: ACQ-SWEEP H [query,set,effect]
    // matrix: UI-BW H [query,set,effect]
    // matrix: UI-STIMULUS H [query,set,effect]
    check_board::<H_POINTS>("F072", &H_DEFAULT_CONFIG, 0x06c0_ffee_1234_5678);
}

#[test]
fn h4_state_setters_match_c() {
    // matrix: ACQ-RANGE H4 [query,set,effect]
    // matrix: ACQ-SWEEP H4 [query,set,effect]
    // matrix: UI-BW H4 [query,set,effect]
    // matrix: UI-STIMULUS H4 [query,set,effect]
    check_board::<H4_POINTS>("F303", &H4_DEFAULT_CONFIG, 0x0f30_3f30_3abc_def1);
}

/// The C initializer of `config` (main.c:976–999). The expected values were read
/// from the `config` object in `.data` of the baseline images H.elf and H4.elf
/// (`arm-none-eabi-objcopy -O binary --only-section=.data`, symbol at 0x20000388).
/// The two images differ only in the touch calibration.
#[test]
fn default_configuration_matches_the_c_initializer() {
    assert_eq!(
        default_config(H_TOUCH_CALIBRATION).touch_calibration,
        H_TOUCH_CALIBRATION
    );
    assert_eq!(
        default_config(H4_TOUCH_CALIBRATION).touch_calibration,
        H4_TOUCH_CALIBRATION
    );
    for (config, expected_touch) in [
        (&H_DEFAULT_CONFIG, [530, 795, 3460, 3350]),
        (&H4_DEFAULT_CONFIG, [380, 665, 3600, 3450]),
    ] {
        assert_eq!(config.magic, 0x434f_4e56);
        assert_eq!(config.checksum, 0);
        assert_eq!(config.harmonic_threshold, 300_000_110);
        assert_eq!(config.if_frequency, 12_000);
        assert_eq!(config.touch_calibration, expected_touch);
        assert_eq!(config.mode, 0x10);
        assert_eq!(config.dac, 1922);
        assert_eq!(config.battery_offset, 450);
        assert_eq!(config.bandwidth, 3);
        assert_eq!(config.lever_mode, 0);
        assert_eq!(config.brightness, 70);
        assert_eq!(config.serial_speed, 38_400);
        assert_eq!(config.crystal_frequency, 26_000_000);
        assert_eq!(config.measurement_resistance, 50.0);
        assert_eq!(config.band_mode, 2);
        assert_eq!(
            config.palette,
            [
                0x0000, 0xffff, 0x1084, 0x3ce7, 0x0000, 0x9ad6, 0xe0ff, 0xff07, 0xe007, 0x1ff8,
                0x00f8, 0x1f00, 0x001f, 0x00f8, 0xf087, 0xffff, 0x1084, 0x1f00, 0x38c6, 0x0000,
                0xffff, 0xffff, 0x0c63, 0x001f, 0x00f8, 0x1800, 0x0000, 0, 0, 0, 0, 0
            ]
        );
    }
}

/// That `zeroed()` has no nonzero byte is checked on the target objects:
/// `tests/t06_size/measure` requires a zeroed static state to be in `.bss`.
#[test]
fn the_state_is_not_larger_than_the_c_objects() {
    let h = core::mem::size_of::<AppState<H_POINTS>>();
    let h4 = core::mem::size_of::<AppState<H4_POINTS>>();
    println!("AppState bytes: H {h}, H4 {h4}");
    // C: config 116 + current_props 4252 (16252) + measured 1616 (6416) + 30 of flags and grid.
    assert!(h <= 116 + 4252 + 1616 + 32, "{h}");
    assert!(h4 <= 116 + 16252 + 6416 + 32, "{h4}");
}
