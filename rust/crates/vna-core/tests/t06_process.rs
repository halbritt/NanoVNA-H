//! The electrical delay, the S21 offset and the smoothing, bit for bit against
//! `t06_process_vectors.txt`. `t06_process_oracle/run vectors` takes those from
//! the unchanged firmware images by running their own `sweep` and sweep thread;
//! no expected value comes from Rust. The cases run through the public
//! [`sweep::sweep`] and [`sweep::loop_step`].

use vna_core::app::{AppState, H_DEFAULT_CONFIG, sweep_mode, vna_mode};
use vna_core::cal::Sample;
use vna_core::storage::H_POINTS;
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
        let first = got.iter().zip(&case.results).position(|(a, b)| !same(*a, *b));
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
    assert_eq!(differences("sweep", Fault::None), (60, 0));
    // The cases tell a wrong delay or offset apart.
    for fault in [Fault::Delays, Fault::Offset] {
        let (count, wrong) = differences("sweep", fault);
        assert!(wrong > count / 3, "only {wrong} of {count} cases notice");
    }
}

#[test]
fn smoothing_matches_the_firmware() {
    assert_eq!(differences("smooth", Fault::None), (94, 0));
    let (count, wrong) = differences("smooth", Fault::Mean);
    assert!(wrong > count / 2, "only {wrong} of {count} cases notice");
}
