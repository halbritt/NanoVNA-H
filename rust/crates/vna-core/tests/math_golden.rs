//! `vna_core::math` against records computed by the C firmware
//! (`math_dsp_oracle/vectors.py`, author tests) and the T02 `nanovna-fixture 1`
//! FFT oracle vectors (`rust/fixtures/math/fft-{F072,F303}.vec`).

#[path = "math_dsp_oracle/fft_f072.rs"]
mod f072_fft;
#[path = "math_dsp_oracle/support.rs"]
mod support;

use f072_fft::fft_f072;
use std::collections::BTreeMap;
use std::path::Path;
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

// --- T02 nanovna-fixture 1 FFT oracle (VERIFICATION.md §3.8, verify.py) ---

struct ColumnLayout {
    name: String,
    typ: String,
    offset: usize,
}

fn is_lower_hex(s: &str, len: usize) -> bool {
    s.len() == len + 2
        && s.starts_with("0x")
        && s.as_bytes()[2..]
            .iter()
            .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(b))
}

fn parse_f32_hex(tok: &str, ctx: &str) -> u32 {
    assert!(
        is_lower_hex(tok, 8),
        "{ctx}: expected 0x + 8 lowercase hex digits for f32, got {tok:?}"
    );
    u32::from_str_radix(&tok[2..], 16).unwrap()
}

fn parse_f64_hex(tok: &str, ctx: &str) -> f64 {
    assert!(
        is_lower_hex(tok, 16),
        "{ctx}: expected 0x + 16 lowercase hex digits for f64, got {tok:?}"
    );
    f64::from_bits(u64::from_str_radix(&tok[2..], 16).unwrap())
}

fn parse_strict_usize(tok: &str, ctx: &str) -> usize {
    let bytes = tok.as_bytes();
    let valid = !bytes.is_empty()
        && bytes.iter().all(u8::is_ascii_digit)
        && (bytes.len() == 1 || bytes[0] != b'0');
    assert!(valid, "{ctx}: invalid strict decimal count {tok:?}");
    tok.parse().unwrap()
}

fn parse_columns(spec: &str, path: &Path) -> (Vec<ColumnLayout>, usize) {
    let mut cols: Vec<ColumnLayout> = Vec::new();
    let mut offset = 0usize;
    for tok in spec.split(' ') {
        let (name, typ) = tok
            .split_once(':')
            .unwrap_or_else(|| panic!("{}: bad column spec {tok:?}", path.display()));
        assert!(
            !name.is_empty() && !cols.iter().any(|c| c.name == name),
            "{}: duplicate or empty column {name:?}",
            path.display()
        );
        let width = if let Some((_base, rest)) = typ.split_once('[') {
            let count = rest
                .strip_suffix(']')
                .unwrap_or_else(|| panic!("{}: bad array column {tok:?}", path.display()));
            parse_strict_usize(count, &format!("{}: column {name}", path.display()))
        } else {
            1
        };
        cols.push(ColumnLayout {
            name: name.to_owned(),
            typ: typ.to_owned(),
            offset,
        });
        offset += width;
    }
    (cols, offset)
}

fn find_col<'a>(
    cols: &'a [ColumnLayout],
    name: &str,
    expected_type: &str,
    path: &Path,
) -> &'a ColumnLayout {
    let col = cols
        .iter()
        .find(|c| c.name == name)
        .unwrap_or_else(|| panic!("{}: missing column {name:?}", path.display()));
    assert_eq!(
        col.typ,
        expected_type,
        "{}: column {name} has type {}, expected {expected_type}",
        path.display(),
        col.typ
    );
    col
}

/// Exact comparison of `|Fraction(got) - Fraction(exact)| <= Fraction(tol)`
/// for finite binary32 `got` and finite binary64 `exact`, `tol >= 0`, using
/// Knuth's error-free TwoSum (`a + b = s + e` exactly in IEEE-754 binary64).
fn within_bound(got: f32, exact: f64, tol: f64) -> bool {
    assert!(
        exact.is_finite() && tol.is_finite() && tol >= 0.0,
        "within_bound requires finite exact/tol with tol >= 0"
    );
    if !got.is_finite() {
        return false;
    }
    let a = f64::from(got);
    let b = -exact;
    let s = a + b;
    assert!(
        s.is_finite(),
        "bound comparison overflowed f64: got={got:e} exact={exact:e}"
    );
    let v = s - a;
    let e = (a - (s - v)) + (b - v);
    let (hi, lo) = if s < 0.0 || (s == 0.0 && e < 0.0) {
        (-s, -e)
    } else {
        (s, e)
    };
    if hi < tol {
        true
    } else if hi == tol {
        lo <= 0.0
    } else if lo >= 0.0 {
        false
    } else if tol >= hi * 0.5 {
        // Sterbenz's lemma: `hi - tol` is exact.
        (hi - tol) <= -lo
    } else {
        false
    }
}

/// Evaluates one output element against `verify.py::_judge_value_rule`.
fn check_value_rule(
    rule: &str,
    want_bits: u32,
    got_bits: u32,
    exact: f64,
    tol: f64,
) -> Result<(), String> {
    let want = f32::from_bits(want_bits);
    let got = f32::from_bits(got_bits);
    match rule {
        "exact" => {
            if got_bits == want_bits {
                Ok(())
            } else {
                let note = if tol > 0.0 {
                    if within_bound(got, exact, tol) {
                        " (inside the derived bound)"
                    } else {
                        " (outside the derived bound)"
                    }
                } else {
                    ""
                };
                Err(format!(
                    "rule exact: got {got_bits:#010x} ({got:e}) != want {want_bits:#010x} ({want:e}){note}"
                ))
            }
        }
        "nan_any" => {
            if got_bits == want_bits || (got.is_nan() && want.is_nan()) {
                Ok(())
            } else {
                Err(format!(
                    "rule nan_any: got {got_bits:#010x} ({got:e}) != want {want_bits:#010x}"
                ))
            }
        }
        "bound" => {
            if !got.is_finite() {
                Err(format!("rule bound: got {got_bits:#010x} is not finite"))
            } else if within_bound(got, exact, tol) {
                Ok(())
            } else {
                let err = (f64::from(got) - exact).abs();
                Err(format!(
                    "rule bound: got {got_bits:#010x} ({got:e}), exact {exact:e}, error {err:.4e} > tol {tol:.4e}"
                ))
            }
        }
        other => Err(format!("unknown rule {other:?}")),
    }
}

/// Parses one `nanovna-fixture 1` `math.fft` file and checks `vna_core::math::fft::<N>`
/// on every row by its column rules (`VERIFICATION.md` §3.8, `verify.py`).
/// Returns the number of rows checked (read from the file, never hard-coded).
fn check_fft_oracle_fixture<const N: usize>(filename: &str, target: &str) -> usize {
    let path = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../fixtures/math")
        .join(filename);
    let text = std::fs::read_to_string(&path)
        .unwrap_or_else(|e| panic!("cannot read {}: {e}", path.display()));
    assert!(
        !text.is_empty() && text.ends_with('\n') && !text.contains('\r'),
        "{}: must be non-empty LF-terminated UTF-8 text",
        path.display()
    );
    let lines: Vec<&str> = text[..text.len() - 1].split('\n').collect();
    assert_eq!(
        lines[0],
        "# nanovna-fixture 1",
        "{}: bad format header",
        path.display()
    );

    const KEYS: [&str; 6] = ["subject", "target", "oracle", "seed", "columns", "rows"];
    let mut header = BTreeMap::new();
    let mut idx = 1;
    for key in KEYS {
        let prefix = format!("# {key}: ");
        let line = lines
            .get(idx)
            .copied()
            .unwrap_or_else(|| panic!("{}: missing header {key}", path.display()));
        let value = line
            .strip_prefix(&prefix)
            .unwrap_or_else(|| panic!("{}: line {} expected {prefix:?}", path.display(), idx + 1));
        header.insert(key, value);
        idx += 1;
    }
    while idx < lines.len() && lines[idx].starts_with("# note: ") {
        idx += 1;
    }

    assert_eq!(
        header["subject"],
        "math.fft",
        "{}: wrong subject",
        path.display()
    );
    assert_eq!(header["target"], target, "{}: wrong target", path.display());
    assert!(!header["oracle"].is_empty() && !header["seed"].is_empty());

    let expected_rows =
        parse_strict_usize(header["rows"], &format!("{}: rows header", path.display()));
    assert!(expected_rows > 0, "{}: fixture has 0 rows", path.display());

    let (cols, total_tokens) = parse_columns(header["columns"], &path);
    let width = 2 * N;
    let col_class = find_col(&cols, "class", "str", &path);
    let col_dir = find_col(&cols, "dir", "u32", &path);
    let col_in = find_col(&cols, "in", &format!("f32[{width}]"), &path);
    let col_rule = find_col(&cols, "rule", &format!("str[{width}]"), &path);
    let col_exact = find_col(&cols, "exact", &format!("f64[{width}]"), &path);
    let col_tol = find_col(&cols, "tol", &format!("f64[{width}]"), &path);
    let col_out = find_col(&cols, "out", &format!("f32[{width}]"), &path);
    let allowed_rules: &[&str] = match target {
        "F072" => &["exact", "nan_any"],
        "F303" => &["exact", "nan_any", "bound"],
        _ => panic!("unsupported FFT target {target}"),
    };

    let data_lines = &lines[idx..];
    assert_eq!(
        data_lines.len(),
        expected_rows,
        "{}: # rows says {expected_rows}, found {} data lines",
        path.display(),
        data_lines.len()
    );

    for (row_idx, &line) in data_lines.iter().enumerate() {
        let line_no = idx + row_idx + 1;
        assert!(
            !line.trim().is_empty() && !line.starts_with('#'),
            "{}:{line_no}: blank or comment line among rows",
            path.display()
        );
        let tokens: Vec<&str> = line.split(' ').collect();
        assert!(
            tokens
                .iter()
                .all(|t| !t.is_empty() && !t.bytes().any(|b| b.is_ascii_whitespace())),
            "{}:{line_no}: tokens must be separated by single ASCII spaces",
            path.display()
        );
        assert_eq!(
            tokens.len(),
            total_tokens,
            "{}:{line_no}: got {} tokens, expected {total_tokens}",
            path.display(),
            tokens.len()
        );
        let class = tokens[col_class.offset];
        assert!(
            !class.is_empty() && class.bytes().all(|b| (0x21..=0x7e).contains(&b)),
            "{}:{line_no}: invalid class token {class:?}",
            path.display()
        );
        let dir_raw = parse_strict_usize(
            tokens[col_dir.offset],
            &format!("{target} row {row_idx} dir"),
        );
        let dir = match dir_raw {
            0 => Direction::Forward,
            1 => Direction::Inverse,
            other => panic!("{target} row {row_idx} ({class}): invalid dir {other}"),
        };

        let mut data = [[0.0f32; 2]; N];
        for (i, slot) in data.as_flattened_mut().iter_mut().enumerate() {
            let tok = tokens[col_in.offset + i];
            *slot = f32::from_bits(parse_f32_hex(
                tok,
                &format!("{target} row {row_idx} in[{i}]"),
            ));
        }
        fft(&mut data, dir);

        let got_flat = data.as_flattened();
        for i in 0..width {
            let rule = tokens[col_rule.offset + i];
            assert!(
                allowed_rules.contains(&rule),
                "{target} row {row_idx} ({class}) out[{i}]: rule {rule:?} not allowed for {target}"
            );
            let exact = parse_f64_hex(
                tokens[col_exact.offset + i],
                &format!("{target} row {row_idx} exact[{i}]"),
            );
            let tol = parse_f64_hex(
                tokens[col_tol.offset + i],
                &format!("{target} row {row_idx} tol[{i}]"),
            );
            let want_bits = parse_f32_hex(
                tokens[col_out.offset + i],
                &format!("{target} row {row_idx} out[{i}]"),
            );
            let want = f32::from_bits(want_bits);
            assert!(
                exact.is_finite() && tol.is_finite() && tol >= 0.0,
                "{target} row {row_idx} ({class}) out[{i}]: exact/tol must be finite with tol >= 0"
            );
            assert_eq!(
                rule == "nan_any",
                want.is_nan(),
                "{target} row {row_idx} ({class}) out[{i}]: rule {rule:?} disagrees with want {want_bits:#010x}"
            );
            if rule == "bound" {
                assert!(
                    tol > 0.0 && within_bound(want, exact, tol),
                    "{target} row {row_idx} ({class}) out[{i}]: fixture bound invariant failed"
                );
            } else if target == "F303" {
                assert!(
                    exact == 0.0 && tol == 0.0,
                    "{target} row {row_idx} ({class}) out[{i}]: non-bound F303 row must have exact=tol=0"
                );
            }

            let got_bits = got_flat[i].to_bits();
            if let Err(msg) = check_value_rule(rule, want_bits, got_bits, exact, tol) {
                let part = if i % 2 == 0 { "re" } else { "im" };
                panic!(
                    "{target} ({filename}) row {row_idx} class={class} dir={dir_raw} out[{i}] (bin {} {part}): {msg}",
                    i / 2
                );
            }
        }
    }
    expected_rows
}

#[test]
fn fft_f072_matches_oracle_fixture() {
    let rows = check_fft_oracle_fixture::<256>("fft-F072.vec", "F072");
    assert!(rows > 0);
}

#[test]
fn fft_f303_matches_oracle_fixture() {
    let rows = check_fft_oracle_fixture::<512>("fft-F303.vec", "F303");
    assert!(rows > 0);
}

#[test]
fn fft_oracle_rule_checker_controls() {
    let pos_zero = 0.0f32.to_bits();
    let neg_zero = (-0.0f32).to_bits();
    let one = 1.0f32.to_bits();
    let one_plus_ulp = one + 1;
    let qnan1 = 0x7fc0_0000u32;
    let qnan2 = 0xffc0_0123u32;
    let pos_inf = f32::INFINITY.to_bits();

    // exact: bit-for-bit, distinguishing -0.0 from +0.0 and rejecting 1 ULP.
    assert!(check_value_rule("exact", one, one, 1.0, 0.0).is_ok());
    assert!(check_value_rule("exact", one, one_plus_ulp, 1.0, 1e-4).is_err());
    assert!(check_value_rule("exact", pos_zero, neg_zero, 0.0, 0.0).is_err());
    assert!(check_value_rule("exact", pos_inf, pos_inf, 0.0, 0.0).is_ok());

    // nan_any: any NaN payload/sign matches NaN; finite and Inf fail.
    assert!(check_value_rule("nan_any", qnan1, qnan2, 0.0, 0.0).is_ok());
    assert!(check_value_rule("nan_any", qnan1, pos_zero, 0.0, 0.0).is_err());
    assert!(check_value_rule("nan_any", qnan1, pos_inf, 0.0, 0.0).is_err());

    // bound: exact rational |got - exact| <= tol; non-finite fails; exact power-of-2 TwoSum boundary.
    assert!(check_value_rule("bound", one, one, 1.0, 1e-7).is_ok());
    assert!(check_value_rule("bound", one, pos_inf, 1.0, 1e30).is_err());
    assert!(check_value_rule("bound", one, qnan1, 1.0, 1e30).is_err());
    // got = 1.0, exact = 2^-54 -> exact error is 1.0 - 2^-54.
    // prev(1.0) = 1.0 - 2^-53 < 1.0 - 2^-54 < 1.0: tol = prev(1.0) must reject, tol = 1.0 must accept.
    let exact_edge = f64::from_bits((1023 - 54) << 52);
    let prev_one = f64::from_bits(1.0f64.to_bits() - 1);
    assert!(!within_bound(1.0f32, exact_edge, prev_one));
    assert!(within_bound(1.0f32, exact_edge, 1.0));
    // got = 1.0, exact = 2^-53 -> exact error is 1.0 - 2^-53 == prev(1.0): tol = prev(1.0) must accept.
    let exact_tie = f64::from_bits((1023 - 53) << 52);
    assert!(within_bound(1.0f32, exact_tie, prev_one));
}
