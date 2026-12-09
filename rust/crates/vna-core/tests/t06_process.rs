//! The electrical delay, the S21 offset, the smoothing and the time-domain
//! transform, bit for bit against `t06_process_vectors.txt`.
//! `t06_process_oracle/run vectors` takes those from the firmware images by
//! running their own `sweep`, sweep thread and `transform_domain`; no expected
//! value comes from Rust. The cases run through the public [`sweep::sweep`],
//! [`sweep::loop_step`] and [`sweep::transform_domain`].
//!
//! The H's transform cases come from the F072 image with the bit-reversal table
//! of its `fft` corrected (docs/rust-port/COMPAT.md, "F072 time-domain FFT");
//! the H4's delay and transform cases match the F303 image without fused
//! multiply-add bit for bit (and delay matches the shipped F303 image within
//! the derived FMA bound), while H4 offset-only and smoothing cases match the
//! shipped F303 image bit for bit. `fft` itself is checked against a DFT in
//! `math_golden.rs`. The firmware keeps the scale of the window between calls;
//! some cases repeat a setting and so use the kept value. Some are -0.0
//! throughout, which gives -0.0 at step index 0 on the H4 from 257 points.

use vna_core::app::{
    AppState, H_DEFAULT_CONFIG, H4_DEFAULT_CONFIG, props_mode, sweep_mode, vna_mode,
};
use vna_core::cal::Sample;
use vna_core::storage::{Config, H_POINTS, H4_POINTS};
use vna_core::sweep::{self, Accumulator, Acquisition, Frontend, Instrument};

const VECTORS: &str = include_str!("t06_process_vectors.txt");
const MIN_H4_DELAY_CASES: usize = 32;
const MIN_H4_OFFSET_CASES: usize = 20;
const MIN_H4_SMOOTH_CASES: usize = 40;
const APPLY_S21_OFFSET_BIT: u16 = 16;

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

impl<const POINTS: usize> Instrument<POINTS> for Port {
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
    fn draw_progress(&mut self, _: &mut AppState<POINTS>, _: u16, _: u16) {}
    fn erase_progress(&mut self, _: &mut AppState<POINTS>, _: u16) {}
    fn poll_console(&mut self, _: &mut AppState<POINTS>) -> bool {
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

impl<const POINTS: usize> Frontend<POINTS> for Port {
    fn run_console_commands(&mut self, _: &mut AppState<POINTS>) {}
    fn ui_process(&mut self, _: &mut AppState<POINTS>) {}
    fn request_battery_redraw(&mut self, _: &mut AppState<POINTS>) {}
    fn draw_all(&mut self, _: &mut AppState<POINTS>) {}
    fn transform_domain(&mut self, _: &mut AppState<POINTS>, _: u16) {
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
    /// Present for `sweep-h4-delay`: the words from the shipped F303 image.
    shipped_results: Option<Vec<u32>>,
}

fn cases_from<'a, 'b>(
    vectors: &'a str,
    kind: &'b str,
) -> impl Iterator<Item = Case<'a>> + use<'a, 'b> {
    vectors
        .lines()
        .filter(move |line| line.split(' ').next() == Some(kind))
        .map(|line| {
            let mut parts = line.split(" | ");
            let input = parts.next().unwrap();
            let results = parts.next().unwrap();
            let shipped = parts.next().map(|s| s.split(' ').map(hex).collect());
            assert!(
                parts.next().is_none(),
                "unexpected extra | section in {line}"
            );
            let mut words: Vec<&str> = input.split(' ').collect();
            let kind = words.remove(0);
            let points: usize = words[0].parse().unwrap();
            let samples = words.split_off(words.len() - 4 * points);
            Case {
                kind,
                head: words,
                samples: samples.into_iter().map(hex).collect(),
                results: results.split(' ').map(hex).collect(),
                shipped_results: shipped,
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
fn replay<const POINTS: usize>(config: &Config, case: &Case, fault: Fault) -> Vec<u32> {
    let mut app = Box::new(AppState::<POINTS>::zeroed());
    app.init(config);
    let number = |index: usize| case.head[index].parse::<u32>().unwrap();
    let points = number(0) as u16;
    let mask = match case.kind {
        "sweep" | "sweep-h4-delay" => number(6) as u16,
        "sweep-h4-offset" => number(4) as u16,
        _ => 3,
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
    match case.kind {
        "sweep" | "sweep-h4-delay" => {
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
        }
        "sweep-h4-offset" => {
            app.set_frequencies(number(1), number(2), points);
            let float = |index: usize| f32::from_bits(hex(case.head[index]));
            app.props.electrical_delay = [0.0, 0.0];
            app.props.transmission_offset = float(3);
            if fault == Fault::Offset {
                app.props.transmission_offset = -app.props.transmission_offset;
            }
            assert!(sweep::sweep(&mut *app, &mut port, false, mask));
        }
        _ => {
            app.set_smooth_factor(number(1) as u8);
            let arithmetic = (number(2) != 0) != (fault == Fault::Mean);
            let bit = 1 << vna_mode::SMOOTH;
            app.config.mode = app.config.mode & !bit | if arithmetic { bit } else { 0 };
            app.set_frequencies(1_000_000, 2_000_000, points);
            app.set_sweep_mode(sweep_mode::ENABLE);
            assert_eq!(app.sweep_mask(), mask);
            sweep::loop_step(&mut *app, &mut port);
        }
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

fn differences_in<const POINTS: usize>(
    vectors: &str,
    config: &Config,
    kind: &str,
    fault: Fault,
) -> (usize, usize) {
    let mut count = 0;
    let mut wrong = 0;
    for (line, case) in cases_from(vectors, kind).enumerate() {
        let got = replay::<POINTS>(config, &case, fault);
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

fn differences(kind: &str, fault: Fault) -> (usize, usize) {
    differences_in::<H_POINTS>(VECTORS, &H_DEFAULT_CONFIG, kind, fault)
}

/// Derived bound between Rust's unfused `applyEDelay` and the shipped F303 image
/// (`main.c:1270-1272`, `vna_math.c:284-285`, `main.c:1275-1278,1297`):
///
/// Let `u = 2^-24` be the binary32 unit roundoff (`0.5 * f32::EPSILON`) and
/// `subnormal_step = 2^-149` (`f32::MIN_POSITIVE * f32::EPSILON`, so each
/// subnormal rounding contributes at most `0.5 * subnormal_step = 2^-150`).
/// 1. `vna_sincosf` (`vna_math.c:284-285`) interpolates `a + frac * d` (`|a| <= 1`,
///    `0 <= frac < 1`, `|d| <= 1`, `|a + frac * d| <= 1`). Shipped F303 contracts
///    the expression with `vfma.f32`, eliminating the inner product roundoff `u * |frac * d|`
///    while retaining one final rounding `u`:
///    `|s_shipped - s_unfused| <= |frac * d| * u * (1 + u) + |a + frac * d| * 2u < 3.01 * u`,
///    and likewise for `c`.
/// 2. `applyEDelay` (`main.c:1271-1272`) computes `re * c - im * s` and
///    `im * c + re * s`. Shipped F303 evaluates `t = fl(-im * s_shipped)` then
///    `vfma.f32(re, c_shipped, t)` (and symmetrically for `im * c + re * s`).
///    With `M = |re| + |im|` and `|c|, |s| <= 1`:
///    - propagated `sincosf` difference: `<= 3.01 * u * M`
///    - inner product roundoffs (`re * c` unfused vs fused, `im * s` roundings): `<= 2.00 * u * M`
///    - outer add/fma roundings: `<= 2.01 * u * M`
///    - 5 pre-offset subnormal roundings (`re * c_u`, `im * s_u`, `im * s_s`, unfused
///      outer, FMA outer): `<= 2.51 * subnormal_step`
///    So before `applyOffset`, `|r_s - r_u| <= 7.02 * u * M + 2.51 * subnormal_step`
///    and `|r_u|, |r_s| <= (1 + 2.01 * u) * M + 1.5 * subnormal_step`.
/// 3. When `APPLY_S21_OFFSET` is active on channel 1 (`has_offset == true`), `applyOffset`
///    (`main.c:1275-1278,1297`, `vna_math.c:744`) multiplies both `r_u` and `r_s` by
///    `off = vna_expf(s21_offset * ln(10)/20)` (no FMA in `vna_expf` or `applyOffset`;
///    quartic spline error `< 1e-4`), scaling `offset_scale = exp(s21_offset * ln(10)/20) * (1 + 1e-4)`.
///    Because `applyEDelay` runs before `applyOffset` (`main.c:1354-1355`), both the
///    pre-offset normal error and pre-offset subnormal error are scaled by `offset_scale`;
///    the two `applyOffset` multiplications `fl(r_u * off)` and `fl(r_s * off)` add
///    `(|r_u| + |r_s|) * offset_scale * u <= 2.01 * u * M * offset_scale + 3 * u * offset_scale * subnormal_step`
///    plus 2 post-offset subnormal roundings (`1.0 * subnormal_step`).
///    Summing normal (`<= 9.04 * u * M * offset_scale`) and subnormal terms gives:
///    - with `applyOffset`: `9.5 * u * M * offset_scale + (2.6 * offset_scale + 1.0) * subnormal_step`
///    - without `applyOffset`: `7.5 * u * M + 2.6 * subnormal_step`.
fn delay_fma_bound(real: f32, imag: f32, offset_scale: f64, has_offset: bool) -> f64 {
    let u = f64::from(f32::EPSILON) * 0.5;
    let m = (f64::from(real).abs() + f64::from(imag).abs()) * offset_scale;
    let subnormal_step = f64::from(f32::MIN_POSITIVE * f32::EPSILON);
    if has_offset {
        9.5 * u * m + (2.6 * offset_scale + 1.0) * subnormal_step
    } else {
        7.5 * u * m + 2.6 * subnormal_step
    }
}

fn check_h4_delay_shipped_word(
    got_bits: u32,
    shipped_bits: u32,
    real: f32,
    imag: f32,
    offset_scale: f64,
    has_offset: bool,
) -> Result<(f64, f64), String> {
    if same(got_bits, shipped_bits) {
        return Ok((0.0, delay_fma_bound(real, imag, offset_scale, has_offset)));
    }
    let got = f32::from_bits(got_bits);
    let shipped = f32::from_bits(shipped_bits);
    if !got.is_finite() || !shipped.is_finite() {
        return Err(format!(
            "non-finite shipped mismatch: got={got_bits:#010x} shipped={shipped_bits:#010x}"
        ));
    }
    if !real.is_finite() || !imag.is_finite() || !offset_scale.is_finite() {
        return Err(format!(
            "non-finite operands with differing finite outputs: got={got_bits:#010x} shipped={shipped_bits:#010x}"
        ));
    }
    let err = (f64::from(got) - f64::from(shipped)).abs();
    let bound = delay_fma_bound(real, imag, offset_scale, has_offset);
    if err <= bound {
        Ok((err, bound))
    } else {
        Err(format!(
            "got={got_bits:#010x} shipped={shipped_bits:#010x} |diff|={err:.6e} > derived bound={bound:.6e}"
        ))
    }
}

fn check_h4_delay(vectors: &str) -> Result<usize, String> {
    let mut count = 0;
    for (line, case) in cases_from(vectors, "sweep-h4-delay").enumerate() {
        let got = replay::<H4_POINTS>(&H4_DEFAULT_CONFIG, &case, Fault::None);
        assert_eq!(got.len(), case.results.len());
        let shipped = case
            .shipped_results
            .as_ref()
            .ok_or_else(|| format!("sweep-h4-delay case {line} missing shipped F303 column"))?;
        assert_eq!(got.len(), shipped.len());
        let mask = case.head[6].parse::<u16>().unwrap();
        let offset_db = f32::from_bits(hex(case.head[5]));
        let offset_enabled = mask & APPLY_S21_OFFSET_BIT != 0;
        let s21_scale = if offset_enabled {
            (f64::from(offset_db) * core::f64::consts::LN_10 / 20.0).exp() * 1.0001
        } else {
            1.0
        };
        for word in 0..got.len() {
            if !same(got[word], case.results[word]) {
                return Err(format!(
                    "sweep-h4-delay case {line} word {word}: Rust {:08x} != F303-unfused {:08x}",
                    got[word], case.results[word]
                ));
            }
            let point = word / 4;
            let channel = (word / 2) % 2;
            let has_offset = channel == 1 && offset_enabled;
            let re = f32::from_bits(case.samples[4 * point + 2 * channel]);
            let im = f32::from_bits(case.samples[4 * point + 2 * channel + 1]);
            let scale = if has_offset { s21_scale } else { 1.0 };
            check_h4_delay_shipped_word(got[word], shipped[word], re, im, scale, has_offset)
                .map_err(|e| format!("sweep-h4-delay case {line} word {word}: {e}"))?;
        }
        count += 1;
    }
    if count < MIN_H4_DELAY_CASES {
        return Err(format!(
            "sweep-h4-delay has {count} cases, floor requires {MIN_H4_DELAY_CASES}"
        ));
    }
    Ok(count)
}

fn check_h4_offset(vectors: &str) -> Result<usize, String> {
    let (count, wrong) =
        differences_in::<H4_POINTS>(vectors, &H4_DEFAULT_CONFIG, "sweep-h4-offset", Fault::None);
    assert_eq!(wrong, 0);
    if count < MIN_H4_OFFSET_CASES {
        return Err(format!(
            "sweep-h4-offset has {count} cases, floor requires {MIN_H4_OFFSET_CASES}"
        ));
    }
    Ok(count)
}

fn check_h4_smooth(vectors: &str) -> Result<usize, String> {
    let (count, wrong) =
        differences_in::<H4_POINTS>(vectors, &H4_DEFAULT_CONFIG, "smooth-h4", Fault::None);
    assert_eq!(wrong, 0);
    if count < MIN_H4_SMOOTH_CASES {
        return Err(format!(
            "smooth-h4 has {count} cases, floor requires {MIN_H4_SMOOTH_CASES}"
        ));
    }
    Ok(count)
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

#[test]
fn h4_delay_matches_the_firmware() {
    // matrix: ACQ-SWEEP H4 [effect]
    let count = check_h4_delay(VECTORS).unwrap_or_else(|e| panic!("{e}"));
    assert!(count >= MIN_H4_DELAY_CASES);
    let (fault_count, wrong) =
        differences_in::<H4_POINTS>(VECTORS, &H4_DEFAULT_CONFIG, "sweep-h4-delay", Fault::Delays);
    assert_eq!(fault_count, count);
    assert!(
        wrong > fault_count / 2,
        "only {wrong} of {fault_count} H4 delay cases notice"
    );
}

#[test]
fn h4_s21_offset_matches_the_firmware() {
    // matrix: ACQ-SWEEP H4 [effect]
    let count = check_h4_offset(VECTORS).unwrap_or_else(|e| panic!("{e}"));
    assert!(count >= MIN_H4_OFFSET_CASES);
    let (fault_count, wrong) = differences_in::<H4_POINTS>(
        VECTORS,
        &H4_DEFAULT_CONFIG,
        "sweep-h4-offset",
        Fault::Offset,
    );
    assert_eq!(fault_count, count);
    assert!(
        wrong > fault_count / 2,
        "only {wrong} of {fault_count} H4 offset cases notice"
    );
}

#[test]
fn h4_smoothing_matches_the_firmware() {
    // matrix: UI-BW H4 [effect]
    let count = check_h4_smooth(VECTORS).unwrap_or_else(|e| panic!("{e}"));
    assert!(count >= MIN_H4_SMOOTH_CASES);
    let (fault_count, wrong) =
        differences_in::<H4_POINTS>(VECTORS, &H4_DEFAULT_CONFIG, "smooth-h4", Fault::Mean);
    assert_eq!(fault_count, count);
    assert!(
        wrong > fault_count / 2,
        "only {wrong} of {fault_count} H4 smoothing cases notice"
    );
}

#[test]
fn h4_case_floors_reject_missing_cases() {
    let truncate_kind = |kind: &str, keep: usize| -> String {
        let mut kept = 0usize;
        VECTORS
            .lines()
            .filter(|line| {
                if line.split(' ').next() == Some(kind) {
                    kept += 1;
                    kept <= keep
                } else {
                    false
                }
            })
            .collect::<Vec<_>>()
            .join("\n")
    };
    assert!(
        check_h4_delay(&truncate_kind("sweep-h4-delay", MIN_H4_DELAY_CASES - 1))
            .unwrap_err()
            .contains("floor")
    );
    assert!(
        check_h4_offset(&truncate_kind("sweep-h4-offset", MIN_H4_OFFSET_CASES - 1))
            .unwrap_err()
            .contains("floor")
    );
    assert!(
        check_h4_smooth(&truncate_kind("smooth-h4", MIN_H4_SMOOTH_CASES - 1))
            .unwrap_err()
            .contains("floor")
    );
}

#[test]
fn h4_delay_bound_rejects_out_of_bound_shipped_word() {
    let mut lines: Vec<String> = VECTORS
        .lines()
        .filter(|line| line.starts_with("sweep-h4-delay "))
        .map(str::to_owned)
        .collect();
    let case = cases_from(&lines[0], "sweep-h4-delay").next().unwrap();
    let (prefix, shipped) = lines[0].rsplit_once(" | ").unwrap();
    let mut shipped_words: Vec<String> = shipped.split(' ').map(str::to_owned).collect();
    let u = f64::from(f32::EPSILON) * 0.5;
    // Perturb by a fixed ~1.33x of the channel-0 bound (7.5*u*m) without calling
    // delay_fma_bound, so any >=2x loosening of delay_fma_bound fails this control.
    let (pos, bad_bits) = (0..case.results.len())
        .find_map(|word| {
            let point = word / 4;
            let channel = (word / 2) % 2;
            if channel != 0 {
                return None;
            }
            let got = f32::from_bits(case.results[word]);
            let re = f32::from_bits(case.samples[4 * point]);
            let im = f32::from_bits(case.samples[4 * point + 1]);
            let m = f64::from(re).abs() + f64::from(im).abs();
            let bad = (f64::from(got) + 10.0 * u * m) as f32;
            let delta = (f64::from(bad) - f64::from(got)).abs();
            (got.is_finite() && got != 0.0 && delta > 7.5 * u * m && delta < 14.0 * u * m)
                .then_some((word, bad.to_bits()))
        })
        .expect("a channel-0 word with fixed perturbation inside (1.0x, 1.9x) bound");
    shipped_words[pos] = format!("{bad_bits:08x}");
    lines[0] = format!("{prefix} | {}", shipped_words.join(" "));
    let err = check_h4_delay(&lines.join("\n")).unwrap_err();
    assert!(err.contains("derived bound"), "{err}");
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
