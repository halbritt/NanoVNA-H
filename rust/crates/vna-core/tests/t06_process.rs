//! The electrical delay, the S21 offset, the smoothing and the time-domain
//! transform, bit for bit against `t06_process_vectors.txt`.
//! `t06_process_oracle/run vectors` takes those from the firmware images by
//! running their own `sweep`, sweep thread and `transform_domain`; no expected
//! value comes from Rust. The cases run through the public [`sweep::sweep`],
//! [`sweep::loop_step`] and [`sweep::transform_domain`].
//!
//! The H's transform cases come from the F072 image with the bit-reversal table
//! of its `fft` corrected (docs/rust-port/COMPAT.md, "F072 time-domain FFT");
//! the H4's from the F303 image without fused multiply-add. `fft` itself is
//! checked against a DFT in `math_golden.rs`. The firmware keeps the scale of
//! the window between calls; some cases repeat a setting and so use the kept
//! value. Some are -0.0 throughout, which gives -0.0 at step index 0 on the H4
//! from 257 points.

use vna_core::app::{AppState, H_DEFAULT_CONFIG, props_mode, sweep_mode, vna_mode};
use vna_core::cal::Sample;
use vna_core::storage::{H_POINTS, H4_POINTS};
use vna_core::sweep::{self, Accumulator, Acquisition, Frontend, Instrument};

const VECTORS: &str = include_str!("t06_process_vectors.txt");

/// An acquisition whose result is the sample of the case.
#[derive(Clone, Copy)]
struct Fixed(Sample);

impl Accumulator for Fixed {
    fn reset(&mut self) {}
    fn process(&mut self, _: &vna_hal::AudioBlock) {}
    fn gamma(&self) -> Sample {
        self.0
    }
}

struct Port {
    acquisition: Acquisition<Fixed>,
    accumulator: Fixed,
    /// The samples in the order of the acquisitions.
    feed: std::vec::IntoIter<Sample>,
    now: u32,
    waits: u32,
}

impl Instrument<H_POINTS> for Port {
    type Accumulator = Fixed;
    const SWEEP_START_DELAY: u32 = 0;
    const CHANNEL_CHANGE_DELAY: u32 = 0;
    const PLOT_WIDTH: u16 = 300;
    fn acquisition(&self) -> &Acquisition<Fixed> {
        &self.acquisition
    }
    fn now(&self) -> u32 {
        self.now
    }
    fn operation_requested(&mut self) -> bool {
        false
    }
    fn set_frequency(&mut self, _: u32, _: u8) -> u32 {
        0
    }
    fn harmonic_level(&self, _: u32) -> u32 {
        1
    }
    fn select_channel(&mut self, _: u8) {
        self.accumulator = Fixed(self.feed.next().expect("more acquisitions than samples"));
    }
    fn scanning(&mut self, _: bool) {}
    fn draw_progress(&mut self, _: u16, _: u16) {}
    fn erase_progress(&mut self, _: u16) {}
    fn poll_console(&mut self, _: &mut AppState<H_POINTS>) -> bool {
        false
    }
    fn wait_for_interrupt(&mut self) {
        self.waits += 1;
        assert!(self.waits < 1_000_000, "the sweep does not end");
        self.now += 100;
        let block = [[0; 2]; vna_hal::AUDIO_FRAMES];
        self.acquisition
            .block(&mut self.accumulator, self.now, &block);
    }
    fn idle(&mut self) {
        panic!("a running loop step does not idle");
    }
}

impl Frontend<H_POINTS> for Port {
    fn run_console_commands(&mut self, _: &mut AppState<H_POINTS>) {}
    fn ui_process(&mut self, _: &mut AppState<H_POINTS>) {}
    fn request_battery_redraw(&mut self, _: &mut AppState<H_POINTS>) {}
    fn draw_all(&mut self, _: &mut AppState<H_POINTS>) {}
    fn transform_domain(&mut self, _: &mut AppState<H_POINTS>, _: u16) {
        panic!("these cases are in the frequency domain");
    }
}

fn hex(word: &str) -> u32 {
    u32::from_str_radix(word, 16).unwrap()
}

/// One line of the vector file.
struct Case<'a> {
    kind: &'a str,
    head: Vec<&'a str>,
    /// Four words a point: S11 and S21, real and imaginary.
    samples: Vec<u32>,
    results: Vec<u32>,
}

fn cases(kind: &str) -> impl Iterator<Item = Case<'static>> {
    VECTORS
        .lines()
        .filter(move |line| line.split(' ').next() == Some(kind))
        .map(|line| {
            let (input, results) = line.split_once(" | ").unwrap();
            let mut words: Vec<&str> = input.split(' ').collect();
            let kind = words.remove(0);
            let points: usize = words[0].parse().unwrap();
            let samples = words.split_off(words.len() - 4 * points);
            Case {
                kind,
                head: words,
                samples: samples.into_iter().map(hex).collect(),
                results: results.split(' ').map(hex).collect(),
            }
        })
}

/// What a replay changes, to see that the comparison notices.
#[derive(Clone, Copy, PartialEq)]
enum Fault {
    None,
    /// The delays of S11 and S21 change places.
    Delays,
    /// The S21 offset is negated.
    Offset,
    /// The other mean.
    Mean,
}

/// Run one case in Rust and return the result words, like those of the file.
fn replay(case: &Case, fault: Fault) -> Vec<u32> {
    let mut app = Box::new(AppState::<H_POINTS>::zeroed());
    app.init(&H_DEFAULT_CONFIG);
    let number = |index: usize| case.head[index].parse::<u32>().unwrap();
    let points = number(0) as u16;
    let mask = if case.kind == "sweep" {
        number(6) as u16
    } else {
        3
    };
    let mut feed = Vec::new();
    for point in case.samples.chunks(4) {
        for channel in 0..2 {
            if mask & (1 << channel) != 0 {
                let part = |i: usize| f32::from_bits(point[2 * channel + i]);
                feed.push([part(0), part(1)]);
            }
        }
    }
    let mut port = Port {
        acquisition: Acquisition::new(Fixed([0.0; 2])),
        accumulator: Fixed([0.0; 2]),
        feed: feed.into_iter(),
        now: 0,
        waits: 0,
    };
    app.props.sweep_points = points;
    if case.kind == "sweep" {
        app.set_frequencies(number(1), number(2), points);
        let float = |index: usize| f32::from_bits(hex(case.head[index]));
        app.props.electrical_delay = [float(3), float(4)];
        app.props.transmission_offset = float(5);
        if fault == Fault::Delays {
            app.props.electrical_delay.swap(0, 1);
        }
        if fault == Fault::Offset {
            app.props.transmission_offset = -app.props.transmission_offset;
        }
        assert!(sweep::sweep(&mut *app, &mut port, false, mask));
    } else {
        app.set_smooth_factor(number(1) as u8);
        let arithmetic = (number(2) != 0) != (fault == Fault::Mean);
        let bit = 1 << vna_mode::SMOOTH;
        app.config.mode = app.config.mode & !bit | if arithmetic { bit } else { 0 };
        app.set_frequencies(1_000_000, 2_000_000, points);
        app.set_sweep_mode(sweep_mode::ENABLE);
        assert_eq!(app.sweep_mask(), mask);
        sweep::loop_step(&mut *app, &mut port);
    }
    assert!(port.feed.next().is_none(), "samples left over");
    (0..usize::from(points))
        .flat_map(|i| [app.measured[0][i], app.measured[1][i]])
        .flat_map(|sample| sample.map(f32::to_bits))
        .collect()
}

/// Equal bits, or both not a number.
fn same(a: u32, b: u32) -> bool {
    a == b || f32::from_bits(a).is_nan() && f32::from_bits(b).is_nan()
}

fn differences(kind: &str, fault: Fault) -> (usize, usize) {
    let mut count = 0;
    let mut wrong = 0;
    for (line, case) in cases(kind).enumerate() {
        let got = replay(&case, fault);
        assert_eq!(got.len(), case.results.len());
        count += 1;
        let first = got
            .iter()
            .zip(&case.results)
            .position(|(a, b)| !same(*a, *b));
        if let Some(word) = first {
            wrong += 1;
            if fault == Fault::None {
                panic!(
                    "{kind} case {line} {:?}: word {word} is {:08x}, the firmware gives {:08x}",
                    case.head, got[word], case.results[word]
                );
            }
        }
    }
    (count, wrong)
}

#[test]
fn delay_and_offset_match_the_firmware() {
    // matrix: ACQ-SWEEP H [effect]
    assert_eq!(differences("sweep", Fault::None), (60, 0));
    // The cases tell a wrong delay or offset apart.
    for fault in [Fault::Delays, Fault::Offset] {
        let (count, wrong) = differences("sweep", fault);
        assert!(wrong > count / 3, "only {wrong} of {count} cases notice");
    }
}

#[test]
fn smoothing_matches_the_firmware() {
    // matrix: UI-BW H [effect]
    assert_eq!(differences("smooth", Fault::None), (94, 0));
    let (count, wrong) = differences("smooth", Fault::Mean);
    assert!(wrong > count / 2, "only {wrong} of {count} cases notice");
}

/// The input of a transform case, as `generated` of the vector script: all
/// entries of both arrays, each part a multiple of 2^-23 in [-1, 1). The seed
/// `z` stands for -0.0 in every part.
fn generate<const POINTS: usize>(seed: &str, measured: &mut [[Sample; POINTS]; 2]) {
    let parts = measured.as_flattened_mut().as_flattened_mut();
    if seed == "z" {
        parts.fill(-0.0);
        return;
    }
    let mut state: u64 = seed.parse().unwrap();
    for part in parts {
        state = state
            .wrapping_mul(6364136223846793005)
            .wrapping_add(1442695040888963407);
        *part = ((state >> 40) as i32 - (1 << 23)) as f32 / (1 << 23) as f32;
    }
}

/// FNV-1a over the bytes of an array.
fn fnv(samples: &[Sample]) -> u64 {
    samples
        .as_flattened()
        .iter()
        .flat_map(|part| part.to_bits().to_le_bytes())
        .fold(0xCBF2_9CE4_8422_2325, |value, byte| {
            (value ^ u64::from(byte)).wrapping_mul(0x100_0000_01B3)
        })
}

/// Run one transform case and hash the two arrays.
fn transform<const POINTS: usize, const FFT: usize>(
    points: u16,
    mode: u16,
    mask: u16,
    seed: &str,
) -> [u64; 2] {
    let mut app = Box::new(AppState::<POINTS>::zeroed());
    app.init(&H_DEFAULT_CONFIG);
    app.props.sweep_points = points;
    app.props.mode = mode;
    generate(seed, &mut app.measured);
    // The scratch is lent with whatever the display left in it.
    sweep::transform_domain(&mut *app, mask, &mut [[f32::NAN; 2]; FFT]);
    [fnv(&app.measured[0]), fnv(&app.measured[1])]
}

/// The transform cases that differ from the file, of all, when `mode` is changed
/// by `fault`.
fn transform_differences(fault: u16) -> (usize, usize) {
    let mut count = 0;
    let mut wrong = 0;
    for line in VECTORS.lines().filter(|l| l.starts_with("transform ")) {
        let (input, results) = line.split_once(" | ").unwrap();
        let words: Vec<&str> = input.split(' ').collect();
        let number = |index: usize| words[index].parse::<u32>().unwrap();
        let (points, mode, mask, seed) = (
            number(2) as u16,
            number(3) as u16,
            number(4) as u16,
            words[5],
        );
        let got = match words[1] {
            "H" => transform::<H_POINTS, 256>(points, mode ^ fault, mask, seed),
            "H4" => transform::<H4_POINTS, 512>(points, mode ^ fault, mask, seed),
            board => panic!("no board {board}"),
        };
        let want: Vec<u64> = results
            .split(' ')
            .map(|word| u64::from_str_radix(word, 16).unwrap())
            .collect();
        count += 1;
        if got[..] != want[..] {
            wrong += 1;
            assert!(
                fault != 0,
                "{line}: Rust gives {:016x} {:016x}",
                got[0],
                got[1]
            );
        }
    }
    (count, wrong)
}

#[test]
fn transform_matches_the_firmware() {
    // matrix: UI-TIME H,H4 [effect]
    assert_eq!(transform_differences(0), (126, 0));
    // The cases tell another window apart, except the 8 of -0.0 throughout:
    // their output is zeros whatever the window.
    assert_eq!(
        transform_differences(props_mode::TD_WINDOW_MINIMUM),
        (126, 118)
    );
}
