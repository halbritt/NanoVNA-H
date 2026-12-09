//! `vna_core::measure` against the C firmware.
//!
//! The expected lines in `t08d_vectors.txt` come from the unchanged firmware
//! images run under emulation (`t08d_oracle/run vectors`), never from the Rust.
//! Cases with NaN or infinite samples are not among them: host and target make
//! different NaN bits, which the firmware's sqrt and log read.
//!
//! `t08d_oracle/run check` is the wider comparison: those cases and thousands of
//! random ones, with the Rust built for the thumb targets.

#[path = "t08d_oracle/world.rs"]
mod world;

use std::collections::HashMap;
use std::fmt::Write;

use vna_core::fmt::Arg;
use vna_core::measure::{Mode, linear_interpolation, linear_regression};
use world::{Bench, Log, Op, Setup, Word};

const VECTORS: &str = include_str!("t08d_vectors.txt");

fn float(x: f32) -> String {
    if x.is_nan() {
        "nan".to_string()
    } else {
        format!("{:08x}", x.to_bits())
    }
}

fn quoted(bytes: &[u8]) -> String {
    let mut out = String::from('"');
    for &b in bytes {
        if (0x20..0x7f).contains(&b) && b != b'"' && b != b'\\' {
            out.push(char::from(b));
        } else {
            write!(out, "\\x{b:02x}").unwrap();
        }
    }
    out.push('"');
    out
}

#[derive(Default)]
struct Lines(Vec<String>);

impl Lines {
    fn push(&mut self, line: String) {
        // One operation prints a few dozen lines: more means a loop ran away.
        assert!(self.0.len() < 1000, "events without end, last: {line}");
        self.0.push(line);
    }
}

impl Log for Lines {
    fn accepted(&mut self, accepted: bool) {
        self.push(format!("accepted {}", u8::from(accepted)));
    }
    fn moved(&mut self, marker: i8, index: u16) {
        self.push(format!("move {marker} {index}"));
    }
    fn rect(&mut self, [x0, y0, x1, y1]: [i32; 4]) {
        self.push(format!("rect {x0} {y0} {x1} {y1}"));
    }
    fn markmap(&mut self) {
        self.push("markmap".to_string());
    }
    fn memory(&mut self, mode: u8, header: Option<&[u8]>, words: &[Word]) {
        let mut line = format!("memory {mode}");
        if let Some(header) = header {
            write!(line, " {}", quoted(header)).unwrap();
        }
        for word in words {
            match *word {
                Word::Int(v) => write!(line, " {v:08x}").unwrap(),
                Word::Float(v) => write!(line, " f{}", float(v)).unwrap(),
            }
        }
        self.push(line);
    }
    fn print(&mut self, x: i32, y: i32, pattern: &[u8], args: &[Arg<'_>]) {
        let mut line = format!("print {x} {y} {}", quoted(pattern));
        for arg in args {
            match *arg {
                Arg::Float(v) => write!(line, " f{}", float(v)).unwrap(),
                Arg::Signed(v) => write!(line, " d{:08x}", v as u32).unwrap(),
                Arg::Unsigned(v) => write!(line, " u{v:08x}").unwrap(),
                Arg::Char(v) => write!(line, " c{v:02x}").unwrap(),
                Arg::Str(_) | Arg::NullStr => panic!("the modules pass no string argument"),
            }
        }
        self.push(line);
    }
}

type Samples = Vec<[u32; 2]>;
type DataSets = HashMap<String, [Samples; 2]>;

fn hex(s: &str) -> u32 {
    u32::from_str_radix(s, 16).unwrap()
}

fn data_sets(text: &str) -> DataSets {
    let mut sets = DataSets::new();
    for line in text.lines().filter(|l| l.starts_with("data ")) {
        let mut words = line.split(' ').skip(1);
        let name = words.next().unwrap().to_string();
        let points: usize = words.next().unwrap().parse().unwrap();
        let values: Vec<u32> = words.map(hex).collect();
        assert_eq!(values.len(), 4 * points, "{name}");
        let channel = |c: usize| {
            values[2 * points * c..2 * points * (c + 1)]
                .chunks(2)
                .map(|p| [p[0], p[1]])
                .collect()
        };
        sets.insert(name, [channel(0), channel(1)]);
    }
    sets
}

fn setup(fields: &HashMap<&str, &str>, points: u16) -> Setup {
    let number = |key: &str| fields[key].parse::<i64>().unwrap();
    let mut markers = [(0, 0); 8];
    for (slot, marker) in markers.iter_mut().zip(fields["markers"].split(',')) {
        let (index, frequency) = marker.split_once(':').unwrap();
        *slot = (index.parse().unwrap(), hex(frequency));
    }
    Setup {
        h4: number("h4") != 0,
        points,
        f0: number("f0") as u32,
        f1: number("f1") as u32,
        time: number("time") != 0,
        active: number("active") as i8,
        vf: number("vf") as u8,
        r: f32::from_bits(hex(fields["r"])),
        length: f32::from_bits(hex(fields["length"])),
        markers,
    }
}

fn operation<'a>(words: &[&str], sets: &'a DataSets) -> Op<'a> {
    let number = |i: usize| words[i].parse::<i64>().unwrap();
    match words[0] {
        "mode" => Op::Mode(number(1) as u8),
        "flag" => Op::Flag(number(1) as u8),
        "prepare" => Op::Prepare,
        "draw" => Op::Draw(number(1) as i32, number(2) as i32),
        "marker" => Op::Marker(number(1) as u16, number(2) as u32),
        "data" => {
            let [s11, s21] = &sets[words[1]];
            Op::Data([s11, s21])
        }
        "time" => Op::Time(number(1) != 0),
        other => panic!("unknown operation {other}"),
    }
}

/// What one operation of one case produced, against what C produced.
struct Step {
    at: String,
    expected: Vec<String>,
    actual: Vec<String>,
}

/// Replay every case of a vector file against the given data sets.
fn replay(text: &str, sets: &DataSets) -> Vec<Step> {
    let mut steps = Vec::new();
    let mut lines = text.lines().peekable();
    while let Some(line) = lines.next() {
        let Some(case) = line.strip_prefix("case ") else {
            continue;
        };
        let mut words = case.split(' ');
        let (name, data) = (words.next().unwrap(), words.next().unwrap());
        let fields: HashMap<_, _> = words.map(|w| w.split_once('=').unwrap()).collect();
        let [s11, s21] = &sets[data];
        let mut bench = Bench::new(setup(&fields, s11.len() as u16), [s11, s21]);
        let mut count = 0;
        while let Some(line) = lines.next() {
            if line == "end" {
                break;
            }
            let op = line.strip_prefix("op ").unwrap_or_else(|| panic!("{line}"));
            let mut log = Lines::default();
            bench.step(
                operation(&op.split(' ').collect::<Vec<_>>(), sets),
                &mut log,
            );
            let mut expected = Vec::new();
            while let Some(event) = lines.peek().and_then(|l| l.strip_prefix("  ")) {
                expected.push(event.to_string());
                lines.next();
            }
            count += 1;
            steps.push(Step {
                at: format!("case {name}, operation {count} ({op})"),
                expected,
                actual: log.0,
            });
        }
    }
    steps
}

fn check_h4_coverage(text: &str) -> Result<(), String> {
    let mut data_points: HashMap<&str, usize> = HashMap::new();
    for line in text.lines() {
        if let Some(rest) = line.strip_prefix("data ") {
            let mut words = rest.split(' ');
            if let (Some(name), Some(pts)) = (words.next(), words.next())
                && let Ok(n) = pts.parse::<usize>()
            {
                data_points.insert(name, n);
            }
        }
    }
    let mut counts = [0usize; 8];
    let mut lines = text.lines();
    while let Some(case) = lines.next() {
        let Some(rest) = case.strip_prefix("case ") else {
            continue;
        };
        let mut header = rest.split(' ');
        let _name = header.next();
        let dataset = header.next().unwrap_or("");
        let is_h4_401 = header.any(|tok| tok == "h4=1")
            && data_points.get(dataset).copied() == Some(401);
        let mut active_mode: Option<u8> = None;
        let mut prepared_mode: Option<u8> = None;
        let mut seen = [false; 8];
        for l in &mut lines {
            if l == "end" {
                break;
            }
            if let Some(m) = l.strip_prefix("op mode ").and_then(|s| s.parse::<u8>().ok()) {
                active_mode = Some(m);
                prepared_mode = None;
            } else if l == "op prepare" {
                prepared_mode = active_mode;
            } else if let Some(m) = prepared_mode
                && (1..=7).contains(&m)
                && l.starts_with(&format!("  memory {m} "))
            {
                seen[usize::from(m)] = true;
            }
        }
        if is_h4_401 {
            for mode in 1..=7usize {
                if seen[mode] {
                    counts[mode] += 1;
                }
            }
        }
    }
    // Modes 1..=7 require >= 3 H4 cases (normal, branch/clamp, degenerate).
    for mode in 1..=7usize {
        if counts[mode] < 3 {
            return Err(format!("mode {mode}: only {} H4 cases", counts[mode]));
        }
    }
    Ok(())
}

#[test]
fn matches_the_c_firmware() {
    // matrix: UI-MEASURE H,H4 [query,set,effect]
    // matrix: MEAS-LC H,H4 [effect]
    // matrix: MEAS-CABLE H,H4 [effect]
    // matrix: MEAS-RESONANCE H,H4 [effect]
    // matrix: MEAS-SHUNT H,H4 [effect]
    // matrix: MEAS-SERIES H,H4 [effect]
    // matrix: MEAS-XTAL H,H4 [effect]
    // matrix: MEAS-FILTER H,H4 [effect]
    let steps = replay(VECTORS, &data_sets(VECTORS));
    let events: usize = steps.iter().map(|s| s.expected.len()).sum();
    assert!(events > 800, "only {events} events in the vector file");
    check_h4_coverage(VECTORS).unwrap_or_else(|e| panic!("{e}"));
    let wrong: Vec<_> = steps.iter().filter(|s| s.actual != s.expected).collect();
    for step in wrong.iter().skip(1) {
        eprintln!("also differs: {}", step.at);
    }
    if let Some(step) = wrong.first() {
        assert_eq!(step.actual, step.expected, "{}", step.at);
    }
}

#[test]
fn h4_coverage_guard_rejects_dummy_and_short_cases() {
    let valid_block = |name: &str, ds: &str, mode: u8| {
        format!(
            "case {name} {ds} h4=1 f0=1 f1=2 time=0 active=0 vf=70 r=42480000 length=0 markers=0:1\n\
             op mode {mode}\nop prepare\n  accepted 1\n  memory {mode} 00000000\nend\n"
        )
    };
    let build_for_mode = |target_mode: u8, target_blocks: &str| {
        let mut text = String::from("data d401 401\ndata d101 101\n");
        for mode in 1..=7u8 {
            if mode == target_mode {
                text.push_str(target_blocks);
            } else {
                for i in 0..3 {
                    text.push_str(&valid_block(&format!("m{mode}_{i}"), "d401", mode));
                }
            }
        }
        text
    };

    // Valid baseline for every mode 1..=7 (3 blocks per mode at the guard floor) must pass.
    let valid_m1: String = (0..3)
        .map(|i| valid_block(&format!("m1_{i}"), "d401", 1))
        .collect();
    check_h4_coverage(&build_for_mode(1, &valid_m1))
        .unwrap_or_else(|e| panic!("valid baseline all modes failed: {e}"));

    // L1: every mode N in 1..=7 requires 3 blocks (two valid blocks for N must fail "mode N:").
    for mode in 1..=7u8 {
        let two_blocks: String = (0..2)
            .map(|i| valid_block(&format!("two_{mode}_{i}"), "d401", mode))
            .collect();
        let text = build_for_mode(mode, &two_blocks);
        let err =
            check_h4_coverage(&text).expect_err(&format!("mode {mode}: two blocks must fail"));
        let prefix = format!("mode {mode}:");
        assert!(
            err.starts_with(&prefix),
            "mode {mode}: expected {prefix:?}, got {err}"
        );
    }

    // One defect at a time in mode 1 only while modes 2..=7 stay valid; error must start "mode 1:".
    let no_prep_no_mem: String = (0..3)
        .map(|i| {
            format!(
                "case d{i} d401 h4=1 f0=1 f1=2 time=0 active=0 vf=70 r=42480000 length=0 markers=0:1\n\
                 op mode 1\n  accepted 1\nend\n"
            )
        })
        .collect();
    let short_101: String = (0..3)
        .map(|i| valid_block(&format!("s{i}"), "d101", 1))
        .collect();
    let prep_no_mem: String = (0..3)
        .map(|i| {
            format!(
                "case n{i} d401 h4=1 f0=1 f1=2 time=0 active=0 vf=70 r=42480000 length=0 markers=0:1\n\
                 op mode 1\nop prepare\n  accepted 1\nend\n"
            )
        })
        .collect();
    let wrong_mode_mem: String = (0..3)
        .map(|i| {
            format!(
                "case w{i} d401 h4=1 f0=1 f1=2 time=0 active=0 vf=70 r=42480000 length=0 markers=0:1\n\
                 op mode 1\nop prepare\n  accepted 1\n  memory 2 00000000\nend\n"
            )
        })
        .collect();
    let mem_before_prep: String = (0..3)
        .map(|i| {
            format!(
                "case b{i} d401 h4=1 f0=1 f1=2 time=0 active=0 vf=70 r=42480000 length=0 markers=0:1\n\
                 op mode 1\n  memory 1 00000000\nop prepare\n  accepted 1\nend\n"
            )
        })
        .collect();

    // L2: two valid blocks for mode 1 plus one defective third block for remaining guard lines.
    let two_valid_m1: String = (0..2)
        .map(|i| valid_block(&format!("v1_{i}"), "d401", 1))
        .collect();
    let h4_zero_third = format!(
        "{two_valid_m1}\
         case z0 d401 h4=0 f0=1 f1=2 time=0 active=0 vf=70 r=42480000 length=0 markers=0:1\n\
         op mode 1\nop prepare\n  accepted 1\n  memory 1 00000000\nend\n"
    );
    let missing_dataset_third = format!("{two_valid_m1}{}", valid_block("miss0", "missing", 1));
    let mode_clears_prepare_third = format!(
        "{two_valid_m1}\
         case c0 d401 h4=1 f0=1 f1=2 time=0 active=0 vf=70 r=42480000 length=0 markers=0:1\n\
         op mode 1\nop prepare\nop mode 2\n  memory 1 00000000\nend\n"
    );

    for (label, blocks) in [
        ("no prepare, no memory", no_prep_no_mem),
        ("101-point data", short_101),
        ("prepare, no memory", prep_no_mem),
        ("wrong mode memory", wrong_mode_mem),
        ("memory before prepare", mem_before_prep),
        ("h4=0 header", h4_zero_third),
        ("data set without a data line", missing_dataset_third),
        ("memory after a later op mode", mode_clears_prepare_third),
    ] {
        let text = build_for_mode(1, &blocks);
        let err = check_h4_coverage(&text)
            .expect_err(&format!("{label}: expected check_h4_coverage to fail"));
        assert!(
            err.starts_with("mode 1:"),
            "{label}: expected mode 1 error, got {err}"
        );
    }
}

/// Negative control: data one ulp away must not match, in every module.
#[test]
fn one_ulp_of_data_changes_the_results_of_every_module() {
    let mut sets = data_sets(VECTORS);
    for channels in sets.values_mut() {
        for sample in channels.iter_mut().flatten() {
            *sample = sample.map(|word| word ^ 1);
        }
    }
    let steps = replay(VECTORS, &sets);
    for mode in 1..=7 {
        let prefix = format!("memory {mode} ");
        let differs = steps.iter().any(|step| {
            let results = |lines: &[String]| {
                lines
                    .iter()
                    .filter(|l| l.starts_with(&prefix))
                    .cloned()
                    .collect::<Vec<_>>()
            };
            results(&step.actual) != results(&step.expected)
        });
        assert!(differs, "mode {mode}: no result changed");
    }
}

/// `linear_regression` and `linear_interpolation`, which the firmware link
/// removes; the expected values come from plot.o.
#[test]
fn unused_helpers_match_c() {
    let (mut fits, mut interpolations) = (0, 0);
    for line in VECTORS.lines() {
        let words: Vec<_> = line.split(' ').collect();
        match words[0] {
            "linear_regression" => {
                let list = |s: &str| s.split(',').map(|w| f32::from_bits(hex(w))).collect();
                let (x, y): (Vec<f32>, Vec<f32>) = (list(words[1]), list(words[2]));
                let [a, b] =
                    linear_regression(x.len() as u16, |i| x[usize::from(i)], |i| y[usize::from(i)]);
                assert_eq!([float(a), float(b)], [words[3], words[4]], "{line}");
                fits += 1;
            }
            "linear_interpolation" => {
                let v: Vec<f32> = words[1..4].iter().map(|w| f32::from_bits(hex(w))).collect();
                assert_eq!(
                    float(linear_interpolation(v[0], v[1], v[2])),
                    words[4],
                    "{line}"
                );
                interpolations += 1;
            }
            _ => {}
        }
    }
    assert!(fits >= 8 && interpolations >= 8);
}

/// `plot_get_measure_channels` for each mode: the `option` column of the C
/// table, read from the firmware images.
#[test]
fn channels_of_each_mode_match_c() {
    // matrix: MEAS-LC H,H4 [query]
    // matrix: MEAS-CABLE H,H4 [query]
    // matrix: MEAS-RESONANCE H,H4 [query]
    // matrix: MEAS-SHUNT H,H4 [query]
    // matrix: MEAS-SERIES H,H4 [query]
    // matrix: MEAS-XTAL H,H4 [query]
    // matrix: MEAS-FILTER H,H4 [query]
    let c = VECTORS.lines().find_map(|l| l.strip_prefix("channels "));
    let rust: Vec<_> = (0..=u8::MAX)
        .map_while(Mode::from_u8)
        .map(|mode| mode.channels().to_string())
        .collect();
    assert_eq!(c, Some(rust.join(" ").as_str()));
}

/// Saved marker state can hold an index past the sweep (C then reads old samples
/// or extrapolates) and a marker number past the eight. The module uses the last
/// point, or no marker: the World's accessors assert both, so an adapter that
/// indexes arrays cannot be made to panic.
#[test]
fn stored_marker_state_out_of_range() {
    // Mismatched everywhere but at the last point.
    let mut s11 = vec![[0.9f32.to_bits(), 0]; 101];
    s11[100] = [0, 0];
    let s21 = vec![[0, 0]; 101];
    let setup = Setup {
        h4: false,
        points: 101,
        f0: 1_000_000,
        f1: 2_000_000,
        time: false,
        active: 0,
        vf: 70,
        r: 50.0,
        length: 0.0,
        markers: [(60_000, 1_000_000); 8],
    };
    // "at %.4FHz" of the cable loss line: the last point, or no marker.
    for (active, loss_at) in [(0, 2_000_000.0), (8, 0.0), (100, 0.0), (-2, 0.0)] {
        let mut bench = Bench::new(Setup { active, ..setup }, [&s11, &s21]);
        let mut log = Lines::default();
        for op in [Op::Mode(1), Op::Prepare, Op::Draw(0, 64)] {
            bench.step(op, &mut log);
        }
        let none_needed = r#"print 10 28 "No need for LC match""#;
        assert!(log.0.iter().any(|l| l == none_needed), "{:?}", log.0);
        let mut log = Lines::default();
        for op in [Op::Mode(6), Op::Prepare, Op::Draw(0, 64)] {
            bench.step(op, &mut log);
        }
        let loss = log.0.iter().find(|l| l.contains("\"Loss = ")).unwrap();
        assert!(loss.ends_with(&format!(" f{}", float(loss_at))), "{loss}");
    }
}

/// Before a module has computed, C prints its lines from the bytes at hand. The
/// port prints nothing (COMPAT).
#[test]
fn no_annotation_before_the_module_has_computed() {
    let empty = vec![[0, 0]; 101];
    let setup = Setup {
        h4: false,
        points: 101,
        f0: 1_000_000,
        f1: 2_000_000,
        time: false,
        active: 0,
        vf: 70,
        r: 50.0,
        length: 0.0,
        markers: [(0, 1_000_000); 8],
    };
    let mut bench = Bench::new(setup, [&empty, &empty]);
    let mut log = Lines::default();
    // Shunt: nothing computed yet. Filter: the shunt result is still stored.
    for mode in [2, 5] {
        bench.step(Op::Mode(mode), &mut log);
        log.0.clear();
        bench.step(Op::Draw(0, 64), &mut log);
        assert!(log.0.is_empty(), "mode {mode}: {:?}", log.0);
        bench.step(Op::Prepare, &mut log);
        log.0.clear();
        bench.step(Op::Draw(0, 64), &mut log);
        assert!(!log.0.is_empty(), "mode {mode}");
    }
}
