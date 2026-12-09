//! `vna_core::math` against records computed by the C firmware
//! (`math_dsp_oracle/vectors.py`, author tests) and the T02 `nanovna-fixture 1`
//! FFT oracle vectors (`rust/fixtures/math/fft-{F072,F303}.vec`).

#[path = "math_dsp_oracle/fft_f072.rs"]
mod f072_fft;
mod fixture_vec;
#[path = "math_dsp_oracle/support.rs"]
mod support;

use f072_fft::fft_f072;
use fixture_vec::{Fixture, check_value_rule, fixture_path, within_bound};
use std::collections::BTreeMap;
use support::{Stream, fnv, records, same};
use vna_core::math::*;

/// The FFT input of `vectors.py`: floats in [-0.5, 0.5).
fn signal<const N: usize>(seed: u32) -> [[f32; 2]; N] {
    let mut stream = Stream(seed);
    let mut value = || f32::from_bits(0x3f80_0000 | stream.next_word() >> 9) - 1.5;
    core::array::from_fn(|_| [value(), value()])
}

fn hash(data: &[[f32; 2]]) -> u64 {
    fnv(data
        .as_flattened()
        .iter()
        .flat_map(|v| v.to_bits().to_le_bytes()))
}

fn direction(inverse: u64) -> Direction {
    if inverse != 0 {
        Direction::Inverse
    } else {
        Direction::Forward
    }
}

#[test]
fn matches_the_c_firmware() {
    // matrix: ACQ-DSP H,H4 [effect]
    // matrix: UI-TIME H,H4 [effect]
    let mut seen = BTreeMap::new();
    for (name, v) in records(include_str!("math_vectors.txt")) {
        *seen.entry(name).or_insert(0) += 1;
        let word = |i: usize| v[i] as u32;
        let float = |i: usize| f32::from_bits(v[i] as u32);
        // (got, wanted) words; the transforms compare hashes below.
        let pairs: Vec<(u32, u32)> = match name {
            "sqrtf_f072" => vec![(sqrtf_f072(float(0)).to_bits(), word(1))],
            "sqrtf_f303" => vec![(sqrtf_f303(float(0)).to_bits(), word(1))],
            "cbrtf" => vec![(cbrtf(float(0)).to_bits(), word(1))],
            "logf" => vec![(logf(float(0)).to_bits(), word(1))],
            "log10f_x_10" => vec![(log10f_x_10(float(0)).to_bits(), word(1))],
            "expf" => vec![(expf(float(0)).to_bits(), word(1))],
            "bessel_i0_ext" => vec![(bessel_i0_ext(float(0)).to_bits(), word(1))],
            "atan2f" => vec![(atan2f(float(0), float(1)).to_bits(), word(2))],
            "atan2f_deg" => vec![(atan2f_deg(float(0), float(1)).to_bits(), word(2))],
            "f2iz" => {
                assert_eq!(f32_to_i32(float(0)) as u32, word(1), "{name} {v:x?}");
                continue;
            }
            "f2uiz" => {
                assert_eq!(f32_to_u32(float(0)), word(1), "{name} {v:x?}");
                continue;
            }
            "sincosf" => {
                let (s, c) = sincosf(float(0));
                vec![(s.to_bits(), word(1)), (c.to_bits(), word(2))]
            }
            "modff" => {
                let (fraction, integer) = modff(float(0));
                vec![(fraction.to_bits(), word(1)), (integer.to_bits(), word(2))]
            }
            "kaiser" => vec![(
                kaiser_window_ext(word(0), word(1), v[2] as u16).to_bits(),
                word(3),
            )],
            "window" => {
                let response = [
                    Response::Bandpass,
                    Response::LowpassImpulse,
                    Response::LowpassStep,
                ][v[0] as usize];
                let window = Window::new(response, v[1] as u16, v[2] as u16, v[3] as u16);
                vec![(window.scale().to_bits(), word(4))]
            }
            "fft_f072" => {
                let mut data = signal::<256>(word(1));
                fft_f072(&mut data, direction(v[0]));
                assert_eq!(hash(&data), v[2], "{name} {v:x?}");
                continue;
            }
            "fft_256" => {
                let mut data = signal::<256>(word(1));
                fft(&mut data, direction(v[0]));
                assert_eq!(hash(&data), v[2], "{name} {v:x?}");
                continue;
            }
            "fft_512" => {
                let mut data = signal::<512>(word(1));
                fft(&mut data, direction(v[0]));
                assert_eq!(hash(&data), v[2], "{name} {v:x?}");
                continue;
            }
            _ => panic!("unknown record {name}"),
        };
        for (got, want) in pairs {
            assert!(same(got, want), "{name} {v:x?}: got {got:#010x}");
        }
    }
    // Guards against a truncated or partly generated file.
    assert_eq!(seen, BTreeMap::from(RECORDS));
}

/// The records `vectors.py` writes, by kind.
const RECORDS: [(&str, usize); 18] = [
    ("atan2f", 346),
    ("atan2f_deg", 346),
    ("bessel_i0_ext", 61),
    ("cbrtf", 150),
    ("expf", 150),
    ("f2iz", 150),
    ("f2uiz", 150),
    ("fft_256", 8),
    ("fft_512", 8),
    ("fft_f072", 8),
    ("kaiser", 90),
    ("log10f_x_10", 150),
    ("logf", 150),
    ("modff", 150),
    ("sincosf", 280),
    ("sqrtf_f072", 150),
    ("sqrtf_f303", 150),
    ("window", 54),
];

/// The allowed distance from the exact transform of a unit impulse, whose values
/// have magnitude 1. Nine stages in single precision stay well inside it.
const DFT_BOUND: f64 = 1e-6;

/// How many of the N unit impulses `transform` does not turn into their DFT,
/// computed here in `f64`, in one direction or the other.
fn wrong_impulses<const N: usize>(transform: fn(&mut [[f32; 2]; N], Direction)) -> usize {
    let wrong = |at: usize, direction: Direction, sign: f64| {
        let mut data = [[0.0f32; 2]; N];
        data[at] = [1.0, 0.0];
        transform(&mut data, direction);
        data.iter().enumerate().any(|(k, &[re, im])| {
            let angle = sign * core::f64::consts::TAU * ((k * at) % N) as f64 / N as f64;
            let (sin, cos) = angle.sin_cos();
            let error = (f64::from(re) - cos).hypot(f64::from(im) - sin);
            error.is_nan() || error > DFT_BOUND
        })
    };
    (0..N)
        .filter(|&at| wrong(at, Direction::Forward, -1.0) || wrong(at, Direction::Inverse, 1.0))
        .count()
}

#[test]
fn fft_matches_the_dft() {
    assert_eq!(wrong_impulses::<256>(fft), 0);
    assert_eq!(wrong_impulses::<512>(fft), 0);
    // Negative control: the check rejects the F072 firmware's reordering, which
    // puts 87 of the 256 inputs in the wrong place.
    assert_eq!(wrong_impulses::<256>(fft_f072), 87);
}

#[test]
fn fft_inverts_itself_up_to_n() {
    let mut data = signal::<256>(99);
    let original = data;
    fft(&mut data, Direction::Forward);
    fft(&mut data, Direction::Inverse);
    for (got, want) in data.as_flattened().iter().zip(original.as_flattened()) {
        assert!((got / 256.0 - want).abs() < 1e-6, "{got} {want}");
    }
}

/// The F072 defect, independent of the C records: an impulse at index 10 comes
/// out of `fft_f072` as the transform of an impulse at index 12.
#[test]
fn f072_transform_misplaces_inputs() {
    let impulse = |at: usize| {
        let mut data = [[0.0f32; 2]; 256];
        data[at] = [1.0, 0.0];
        data
    };
    let (mut defective, mut at_ten, mut at_twelve) = (impulse(10), impulse(10), impulse(12));
    fft_f072(&mut defective, Direction::Forward);
    fft(&mut at_ten, Direction::Forward);
    fft(&mut at_twelve, Direction::Forward);
    assert_eq!(defective, at_twelve);
    assert_ne!(defective, at_ten);
}

/// Validates `math.fft` per-row rule invariants (`verify.py::fft_rule_problem`).
fn fft_rule_problem(
    target: &str,
    rules: &[&str],
    wants_bits: &[u32],
    exacts: &[f64],
    tols: &[f64],
) -> Result<(), String> {
    let allowed: &[&str] = match target {
        "F072" => &["exact", "nan_any"],
        "F303" => &["exact", "nan_any", "bound"],
        _ => return Err(format!("target {target} has no fft rules")),
    };
    for i in 0..wants_bits.len() {
        let (rule, want, exact, tol) =
            (rules[i], f32::from_bits(wants_bits[i]), exacts[i], tols[i]);
        if !allowed.contains(&rule) {
            return Err(format!(
                "out[{i}]: rule {rule:?} is not used for math.fft on {target}"
            ));
        }
        if !exact.is_finite() || !tol.is_finite() || tol < 0.0 {
            return Err(format!("out[{i}]: exact and tol must be finite, tol >= 0"));
        }
        if (rule == "nan_any") != want.is_nan() {
            return Err(format!(
                "out[{i}]: rule {rule:?} does not fit expected value {:#010x}",
                wants_bits[i]
            ));
        }
        if rule == "bound" {
            if tol <= 0.0 || !within_bound(want, exact, tol)? {
                return Err(format!("out[{i}]: expected value fails its own bound"));
            }
        } else if target == "F303" && (exact != 0.0 || tol != 0.0) {
            return Err(format!(
                "out[{i}]: rule {rule:?} on F303 must have exact=tol=0"
            ));
        }
    }
    if target == "F303" && rules.contains(&"bound") && rules.iter().any(|&r| r != "bound") {
        return Err("math.fft F303 cannot mix bound and non-bound rules in one row".to_owned());
    }
    Ok(())
}

/// Checks `vna_core::math::fft::<N>` against one `nanovna-fixture 1` `math.fft`
/// file (`VERIFICATION.md` §3.8) and returns the row count read from the file.
fn check_fft_oracle_fixture<const N: usize>(filename: &str, target: &str) -> usize {
    let path = fixture_path(&format!("math/{filename}"));
    let fx = Fixture::load(&path).unwrap_or_else(|e| panic!("{e}"));
    assert_eq!(fx.subject, "math.fft", "{}: wrong subject", path.display());
    assert_eq!(fx.target, target, "{}: wrong target", path.display());

    let width = 2 * N;
    let col_class = fx.column("class", "str").unwrap();
    let col_dir = fx.column("dir", "u32").unwrap();
    let col_in = fx.column("in", &format!("f32[{width}]")).unwrap();
    let col_rule = fx.column("rule", &format!("str[{width}]")).unwrap();
    let col_exact = fx.column("exact", &format!("f64[{width}]")).unwrap();
    let col_tol = fx.column("tol", &format!("f64[{width}]")).unwrap();
    let col_out = fx.column("out", &format!("f32[{width}]")).unwrap();

    for row in fx.rows() {
        let row_idx = row.index();
        let class = row.str(col_class).unwrap();
        let dir_raw = row.u32(col_dir).unwrap();
        let dir = match dir_raw {
            0 => Direction::Forward,
            1 => Direction::Inverse,
            other => panic!("{target} row {row_idx} ({class}): invalid dir {other}"),
        };
        let input_bits = row.f32_bits_vec(col_in).unwrap();
        let rules = row.strs(col_rule).unwrap();
        let exacts = row.f64_vec(col_exact).unwrap();
        let tols = row.f64_vec(col_tol).unwrap();
        let wants_bits = row.f32_bits_vec(col_out).unwrap();

        fft_rule_problem(target, &rules, &wants_bits, &exacts, &tols)
            .unwrap_or_else(|e| panic!("{target} ({filename}) row {row_idx} ({class}): {e}"));

        let mut data = [[0.0f32; 2]; N];
        for (slot, bits) in data.as_flattened_mut().iter_mut().zip(input_bits) {
            *slot = f32::from_bits(bits);
        }
        fft(&mut data, dir);

        for (i, &got) in data.as_flattened().iter().enumerate() {
            if let Err(msg) =
                check_value_rule(rules[i], wants_bits[i], got.to_bits(), exacts[i], tols[i])
            {
                let part = if i % 2 == 0 { "re" } else { "im" };
                panic!(
                    "{target} ({filename}) row {row_idx} class={class} dir={dir_raw} out[{i}] (bin {} {part}): {msg}",
                    i / 2
                );
            }
        }
    }
    fx.len()
}

#[test]
fn fft_f072_matches_oracle_fixture() {
    // matrix: ACQ-DSP H [effect]
    // matrix: UI-TIME H [effect]
    let rows = check_fft_oracle_fixture::<256>("fft-F072.vec", "F072");
    assert!(rows > 0);
}

#[test]
fn fft_f303_matches_oracle_fixture() {
    // matrix: ACQ-DSP H4 [effect]
    // matrix: UI-TIME H4 [effect]
    let rows = check_fft_oracle_fixture::<512>("fft-F303.vec", "F303");
    assert!(rows > 0);
}

#[test]
fn fft_oracle_rule_problem_refuses_mixed_f303_rules() {
    let one = 1.0f32.to_bits();
    let qnan = 0x7fc0_0001u32;
    assert!(fft_rule_problem(
        "F303",
        &["bound", "exact"],
        &[one, one],
        &[1.0, 0.0],
        &[1e-6, 0.0]
    )
    .is_err());
    assert!(fft_rule_problem(
        "F303",
        &["bound", "nan_any"],
        &[one, qnan],
        &[1.0, 0.0],
        &[1e-6, 0.0]
    )
    .is_err());
    assert!(fft_rule_problem(
        "F303",
        &["bound", "bound"],
        &[one, one],
        &[1.0, 1.0],
        &[1e-6, 1e-6]
    )
    .is_ok());
    assert!(fft_rule_problem(
        "F303",
        &["exact", "nan_any"],
        &[one, qnan],
        &[0.0, 0.0],
        &[0.0, 0.0]
    )
    .is_ok());
}
