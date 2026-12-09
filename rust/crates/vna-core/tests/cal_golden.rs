//! T02 `nanovna-fixture 1` oracle verification for `vna_core::cal`
//! (`docs/rust-port/VERIFICATION.md` §3.7, `docs/rust-port/COMPAT.md`:
//! "F303 unfused arithmetic", "F303 reciprocal in calibration division").

mod fixture_vec;

use fixture_vec::{check_value_rule, fixture_path, within_bound, Column, Fixture, Row};
use vna_core::cal::{
    correct_reflection, correct_transmission, ErrorTerms, Grid, Sample, ENHANCED_RESPONSE,
    TERM_COUNT,
};
use vna_core::storage::{Properties, H4_POINTS, H_POINTS};
use vna_drivers::si5351::{BandMode, Si5351, XTAL_FREQ_DEFAULT};

const POISON_BITS: u32 = 0x7fc0_0001;

fn read_grid(row: Row<'_>, col: &Column) -> Grid {
    let vals = row.u32s(col).unwrap();
    assert_eq!(vals.len(), 3);
    let points = u16::try_from(vals[2])
        .unwrap_or_else(|_| panic!("row {}: grid points {} overflow u16", row.index(), vals[2]));
    Grid {
        start: vals[0],
        stop: vals[1],
        points,
    }
}

fn flatten_terms(terms: &ErrorTerms) -> [u32; TERM_COUNT * 2] {
    let mut out = [0u32; TERM_COUNT * 2];
    for (term_idx, sample) in terms.iter().enumerate() {
        out[term_idx * 2] = sample[0].to_bits();
        out[term_idx * 2 + 1] = sample[1].to_bits();
    }
    out
}

/// Validates `cal.{eterm,interpolate,apply}` per-row rule invariants
/// (`tests/reference-c/py/verify.py::cal_rule_problem`).
fn cal_rule_problem(
    subject: &str,
    target: &str,
    labels: &[&str],
    rules: &[&str],
    wants_bits: &[u32],
    exacts: &[f64],
    tols: &[f64],
) -> Result<(), String> {
    let allowed: &[&str] = match target {
        "F072" => &["exact", "nan_any"],
        "F303" => &["exact", "nan_any", "bound"],
        _ => return Err(format!("target {target} has no calibration rules")),
    };
    if rules.len() != wants_bits.len()
        || exacts.len() != wants_bits.len()
        || tols.len() != wants_bits.len()
        || labels.len() != wants_bits.len()
    {
        return Err(format!("{subject}: mismatched output vector lengths"));
    }
    for i in 0..wants_bits.len() {
        let (label, rule, want, exact, tol) = (
            labels[i],
            rules[i],
            f32::from_bits(wants_bits[i]),
            exacts[i],
            tols[i],
        );
        if !allowed.contains(&rule) {
            return Err(format!(
                "{label}: rule {rule:?} is not used for {subject} on {target}"
            ));
        }
        if !exact.is_finite() || !tol.is_finite() || tol < 0.0 {
            return Err(format!("{label}: exact and tol must be finite, tol >= 0"));
        }
        if (rule == "nan_any") != want.is_nan() {
            return Err(format!(
                "{label}: rule {rule:?} does not fit expected value {:#010x}",
                wants_bits[i]
            ));
        }
        if rule == "bound" {
            if tol <= 0.0 || !within_bound(want, exact, tol)? {
                return Err(format!("{label}: expected value fails its own bound"));
            }
        } else if target == "F303" && (exact != 0.0 || tol != 0.0) {
            return Err(format!(
                "{label}: rule {rule:?} on F303 must have exact=tol=0"
            ));
        }
    }
    Ok(())
}

fn check_cal_outputs(
    fx: &Fixture,
    filename: &str,
    row: Row<'_>,
    class: &str,
    labels: &[&str],
    col_rule: &Column,
    col_exact: &Column,
    col_tol: &Column,
    want_cols: &[&Column],
    got_bits: &[u32],
) {
    let rules = row.strs(col_rule).unwrap();
    let exacts = row.f64_vec(col_exact).unwrap();
    let tols = row.f64_vec(col_tol).unwrap();
    let mut wants_bits = Vec::with_capacity(got_bits.len());
    for &col in want_cols {
        wants_bits.extend(row.f32_bits_vec(col).unwrap());
    }

    cal_rule_problem(
        &fx.subject,
        &fx.target,
        labels,
        &rules,
        &wants_bits,
        &exacts,
        &tols,
    )
    .unwrap_or_else(|e| {
        panic!(
            "{} ({filename}) row {} ({class}): {e}",
            fx.target,
            row.index()
        )
    });

    for i in 0..got_bits.len() {
        if let Err(msg) = check_value_rule(rules[i], wants_bits[i], got_bits[i], exacts[i], tols[i])
        {
            panic!(
                "{} ({filename}) row {} class={class} {}: {msg}",
                fx.target,
                row.index(),
                labels[i]
            );
        }
    }
}

const ETERM_LABELS: [&str; 10] = [
    "ed.re", "ed.im", "es.re", "es.im", "er.re", "er.im", "et.re", "et.im", "ex.re", "ex.im",
];

const APPLY_LABELS: [&str; 4] = ["s11a.re", "s11a.im", "s21a.re", "s21a.im"];

fn check_eterm<const POINTS: usize>(filename: &str, target: &str) -> usize {
    let path = fixture_path(&format!("cal/{filename}"));
    let fx = Fixture::load(&path).unwrap_or_else(|e| panic!("{e}"));
    assert_eq!(fx.subject, "cal.eterm", "{}: wrong subject", path.display());
    assert_eq!(fx.target, target, "{}: wrong target", path.display());

    let col_class = fx.column("class", "str").unwrap();
    let col_status = fx.column("status", "u32").unwrap();
    let col_cal_grid = fx.column("cal_grid", "u32[3]").unwrap();
    let col_sweep_grid = fx.column("sweep_grid", "u32[3]").unwrap();
    let col_slots = [
        fx.column("slot0", "f32[2]").unwrap(),
        fx.column("slot1", "f32[2]").unwrap(),
        fx.column("slot2", "f32[2]").unwrap(),
        fx.column("slot3", "f32[2]").unwrap(),
        fx.column("slot4", "f32[2]").unwrap(),
    ];
    let col_rule = fx.column("rule", "str[10]").unwrap();
    let col_exact = fx.column("exact", "f64[10]").unwrap();
    let col_tol = fx.column("tol", "f64[10]").unwrap();
    let want_cols = [
        fx.column("ed", "f32[2]").unwrap(),
        fx.column("es", "f32[2]").unwrap(),
        fx.column("er", "f32[2]").unwrap(),
        fx.column("et", "f32[2]").unwrap(),
        fx.column("ex", "f32[2]").unwrap(),
    ];
    let col_status_out = fx.column("status_out", "u32").unwrap();

    let poison = [f32::from_bits(POISON_BITS); 2];
    for row in fx.rows() {
        let class = row.str(col_class).unwrap();
        let status_in = u16::try_from(row.u32(col_status).unwrap())
            .unwrap_or_else(|_| panic!("row {} ({class}): status overflows u16", row.index()));
        let cal_grid = read_grid(row, col_cal_grid);
        assert_eq!(
            cal_grid.points,
            1,
            "{target} row {} ({class}): cal.eterm expects 1-point cal_grid",
            row.index()
        );
        let sweep_grid = read_grid(row, col_sweep_grid);

        let mut props = Properties::<POINTS>::default();
        props.calibration_data = [[poison; POINTS]; TERM_COUNT];
        props.calibration_status = status_in;
        props.set_calibration_grid(cal_grid);
        for (term_idx, slot_col) in col_slots.iter().enumerate() {
            props.calibration_data[term_idx][0] = row.f32_pair(slot_col).unwrap();
        }

        props
            .finish(sweep_grid)
            .unwrap_or_else(|_| panic!("{target} row {} ({class}): finish() failed", row.index()));

        let status_out_want = row.u32(col_status_out).unwrap();
        assert_eq!(
            u32::from(props.calibration_status),
            status_out_want,
            "{target} ({filename}) row {} class={class}: status_out {} != {status_out_want}",
            row.index(),
            props.calibration_status
        );
        assert!(
            props
                .calibration_data
                .iter()
                .all(|series| series[1..].iter().all(|s| s.map(f32::to_bits) == [POISON_BITS; 2])),
            "{target} ({filename}) row {} class={class}: finish() modified points past cal_grid.points",
            row.index()
        );

        let mut terms = [[0.0f32; 2]; TERM_COUNT];
        props.terms_at(0, &mut terms).unwrap();
        let got_bits = flatten_terms(&terms);
        check_cal_outputs(
            &fx,
            filename,
            row,
            class,
            &ETERM_LABELS,
            col_rule,
            col_exact,
            col_tol,
            want_cols.as_slice(),
            &got_bits,
        );
    }
    fx.len()
}

fn check_interpolate<const POINTS: usize>(filename: &str, target: &str) -> usize {
    let path = fixture_path(&format!("cal/{filename}"));
    let fx = Fixture::load(&path).unwrap_or_else(|e| panic!("{e}"));
    assert_eq!(
        fx.subject,
        "cal.interpolate",
        "{}: wrong subject",
        path.display()
    );
    assert_eq!(fx.target, target, "{}: wrong target", path.display());

    let col_class = fx.column("class", "str").unwrap();
    let col_cal_grid = fx.column("cal_grid", "u32[3]").unwrap();
    let col_band_mode = fx.column("band_mode", "u32").unwrap();
    let col_threshold = fx.column("threshold", "u32").unwrap();
    let col_f = fx.column("f", "u32").unwrap();
    let col_w = fx.column("w", "u32").unwrap();
    let col_lo = fx.column("lo", "f32[10]").unwrap();
    let col_hi = fx.column("hi", "f32[10]").unwrap();
    let col_rule = fx.column("rule", "str[10]").unwrap();
    let col_exact = fx.column("exact", "f64[10]").unwrap();
    let col_tol = fx.column("tol", "f64[10]").unwrap();
    let want_cols = [
        fx.column("ed", "f32[2]").unwrap(),
        fx.column("es", "f32[2]").unwrap(),
        fx.column("er", "f32[2]").unwrap(),
        fx.column("et", "f32[2]").unwrap(),
        fx.column("ex", "f32[2]").unwrap(),
    ];

    let poison = [f32::from_bits(POISON_BITS); 2];
    for row in fx.rows() {
        let class = row.str(col_class).unwrap();
        let cal_grid = read_grid(row, col_cal_grid);
        let band_mode = u16::try_from(row.u32(col_band_mode).unwrap())
            .unwrap_or_else(|_| panic!("row {} ({class}): band_mode overflows u16", row.index()));
        let threshold = row.u32(col_threshold).unwrap();
        let f = row.u32(col_f).unwrap();
        let w = row.u32(col_w).unwrap() as usize;
        assert!(
            w < usize::from(cal_grid.points),
            "{target} row {} ({class}): w={w} >= points={}",
            row.index(),
            cal_grid.points
        );
        let lo_bits = row.f32_bits_vec(col_lo).unwrap();
        let hi_bits = row.f32_bits_vec(col_hi).unwrap();

        let mut props = Properties::<POINTS>::default();
        props.calibration_data = [[poison; POINTS]; TERM_COUNT];
        props.set_calibration_grid(cal_grid);
        for term_idx in 0..TERM_COUNT {
            props.calibration_data[term_idx][w] = [
                f32::from_bits(lo_bits[term_idx * 2]),
                f32::from_bits(lo_bits[term_idx * 2 + 1]),
            ];
            if w + 1 < POINTS {
                props.calibration_data[term_idx][w + 1] = [
                    f32::from_bits(hi_bits[term_idx * 2]),
                    f32::from_bits(hi_bits[term_idx * 2 + 1]),
                ];
            } else {
                assert_eq!(hi_bits[term_idx * 2], POISON_BITS);
                assert_eq!(hi_bits[term_idx * 2 + 1], POISON_BITS);
            }
        }

        let synth = Si5351::new(
            BandMode::from_raw(band_mode),
            XTAL_FREQ_DEFAULT,
            threshold,
            0,
        );
        let mut terms = [[0.0f32; 2]; TERM_COUNT];
        props
            .interpolate(f, &|hz| u32::from(synth.harmonic_level(hz)), &mut terms)
            .unwrap_or_else(|_| {
                panic!(
                    "{target} row {} ({class}): interpolate() failed",
                    row.index()
                )
            });

        let got_bits = flatten_terms(&terms);
        check_cal_outputs(
            &fx,
            filename,
            row,
            class,
            &ETERM_LABELS,
            col_rule,
            col_exact,
            col_tol,
            want_cols.as_slice(),
            &got_bits,
        );
    }
    fx.len()
}

fn apply_point(
    mask: u32,
    status: u32,
    s11m: Sample,
    s21m: Sample,
    terms: &ErrorTerms,
) -> Result<[u32; 4], String> {
    if mask & !3 != 0 {
        return Err(format!(
            "invalid cal.apply mask {mask:#x} (only bits 0..=1 defined)"
        ));
    }
    let s11a = if mask & 1 != 0 {
        correct_reflection(s11m, terms)
    } else {
        [0.0f32, 0.0f32]
    };
    let s21a = if mask & 2 != 0 {
        let enhanced = (status & u32::from(ENHANCED_RESPONSE) != 0).then_some(s11a);
        correct_transmission(s21m, terms, enhanced)
    } else {
        [0.0f32, 0.0f32]
    };
    Ok([
        s11a[0].to_bits(),
        s11a[1].to_bits(),
        s21a[0].to_bits(),
        s21a[1].to_bits(),
    ])
}

fn check_apply(filename: &str, target: &str) -> usize {
    let path = fixture_path(&format!("cal/{filename}"));
    let fx = Fixture::load(&path).unwrap_or_else(|e| panic!("{e}"));
    assert_eq!(fx.subject, "cal.apply", "{}: wrong subject", path.display());
    assert_eq!(fx.target, target, "{}: wrong target", path.display());

    let col_class = fx.column("class", "str").unwrap();
    let col_mask = fx.column("mask", "u32").unwrap();
    let col_status = fx.column("status", "u32").unwrap();
    let col_s11m = fx.column("s11m", "f32[2]").unwrap();
    let col_s21m = fx.column("s21m", "f32[2]").unwrap();
    let col_ed = fx.column("ed", "f32[2]").unwrap();
    let col_es = fx.column("es", "f32[2]").unwrap();
    let col_er = fx.column("er", "f32[2]").unwrap();
    let col_et = fx.column("et", "f32[2]").unwrap();
    let col_ex = fx.column("ex", "f32[2]").unwrap();
    let col_rule = fx.column("rule", "str[4]").unwrap();
    let col_exact = fx.column("exact", "f64[4]").unwrap();
    let col_tol = fx.column("tol", "f64[4]").unwrap();
    let want_cols = [
        fx.column("s11a", "f32[2]").unwrap(),
        fx.column("s21a", "f32[2]").unwrap(),
    ];

    for row in fx.rows() {
        let class = row.str(col_class).unwrap();
        let mask = row.u32(col_mask).unwrap();
        let status = row.u32(col_status).unwrap();
        let s11m: Sample = row.f32_pair(col_s11m).unwrap();
        let s21m: Sample = row.f32_pair(col_s21m).unwrap();
        let terms: ErrorTerms = [
            row.f32_pair(col_ed).unwrap(),
            row.f32_pair(col_es).unwrap(),
            row.f32_pair(col_er).unwrap(),
            row.f32_pair(col_et).unwrap(),
            row.f32_pair(col_ex).unwrap(),
        ];

        let got_bits = apply_point(mask, status, s11m, s21m, &terms)
            .unwrap_or_else(|e| panic!("{target} ({filename}) row {} ({class}): {e}", row.index()));
        check_cal_outputs(
            &fx,
            filename,
            row,
            class,
            &APPLY_LABELS,
            col_rule,
            col_exact,
            col_tol,
            want_cols.as_slice(),
            &got_bits,
        );
    }
    fx.len()
}

#[test]
fn cal_f072_matches_oracle_fixture() {
    // matrix: ACQ-SWEEP H [effect]
    // matrix: UI-CAL H [effect]
    assert!(check_eterm::<H_POINTS>("eterm-F072.vec", "F072") > 0);
    assert!(check_interpolate::<H_POINTS>("interpolate-F072.vec", "F072") > 0);
    assert!(check_apply("apply-F072.vec", "F072") > 0);
}

#[test]
fn cal_f303_matches_oracle_fixture() {
    // matrix: ACQ-SWEEP H4 [effect]
    // matrix: UI-CAL H4 [effect]
    assert!(check_eterm::<H4_POINTS>("eterm-F303.vec", "F303") > 0);
    assert!(check_interpolate::<H4_POINTS>("interpolate-F303.vec", "F303") > 0);
    assert!(check_apply("apply-F303.vec", "F303") > 0);
}

#[test]
fn cal_oracle_rule_invariants_reject_mismatches() {
    let one = 1.0f32.to_bits();
    let qnan = 0x7fc0_0001u32;
    assert!(cal_rule_problem(
        "cal.apply",
        "F072",
        &["v"],
        &["bound"],
        &[one],
        &[1.0],
        &[1e-6]
    )
    .is_err());
    assert!(cal_rule_problem(
        "cal.apply",
        "F303",
        &["v"],
        &["bound"],
        &[one],
        &[1.0],
        &[0.0]
    )
    .is_err());
    assert!(cal_rule_problem(
        "cal.apply",
        "F303",
        &["v"],
        &["exact"],
        &[one],
        &[1.0],
        &[0.0]
    )
    .is_err());
    assert!(cal_rule_problem(
        "cal.apply",
        "F072",
        &["v"],
        &["nan_any"],
        &[one],
        &[0.0],
        &[0.0]
    )
    .is_err());
    assert!(cal_rule_problem(
        "cal.apply",
        "F303",
        &["v"],
        &["nan_any"],
        &[qnan],
        &[0.0],
        &[0.0]
    )
    .is_ok());
}

#[test]
fn cal_apply_refuses_unknown_mask_bits() {
    let zero = [0.0f32, 0.0f32];
    let identity: ErrorTerms = [zero, zero, [1.0f32, 0.0f32], [1.0f32, 0.0f32], zero];
    for mask in 0..=3u32 {
        assert!(apply_point(mask, 0, zero, zero, &identity).is_ok());
    }
    for mask in [4u32, 8, 0x8000_0000, u32::MAX] {
        let err = apply_point(mask, 0, zero, zero, &identity).unwrap_err();
        assert!(err.contains("mask"), "{err}");
    }
}
