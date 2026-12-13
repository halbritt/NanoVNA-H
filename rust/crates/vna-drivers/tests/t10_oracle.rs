//! Differential I2C trace and return-value oracle against C si5351.c and tlv320aic3204.c.

use core::cell::Cell;
use std::cell::RefCell;
use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::rc::Rc;

use vna_drivers::si5351::{
    BandMode, DelayClass, DriveStrength, FREQUENCY_MAX, FREQUENCY_MIN, HARMONIC_THRESHOLD_MAX,
    HARMONIC_THRESHOLD_MIN, Si5351, Target, XTAL_FREQ_DEFAULT, clamp_harmonic_threshold,
    sweep_start_delay, sweep_start_delay_us,
};
use vna_drivers::tlv320aic3204::{Channel, Tlv320Aic3204};
use vna_hal::{Address7, I2c, I2cError, Monotonic, Ticks};

#[derive(Clone, Debug)]
enum Op {
    SiInit(u16),
    SiSetFreq(u32, u8),
    SiSetPower(u8),
    SiSetBandMode(u16),
    SiSetTcxo(u32),
    SiSetIfOffset(i32),
    SiSetHarmonicThreshold(u32),
    SiDisableOutput,
    SiEnableOutput,
    SiHarmonicLvl(u32),
    SiGetFreq,
    SiBandTable(u16),
    CodecInit,
    CodecSelect(u8),
    CodecSetGain(u8, u8),
    CodecWriteReg(u8, u8, u8),
}

impl Op {
    fn encode_into(&self, out: &mut Vec<u8>) {
        match *self {
            Self::SiInit(mode) => {
                out.push(0x01);
                out.extend_from_slice(&mode.to_le_bytes());
            }
            Self::SiSetFreq(freq, ds) => {
                out.push(0x02);
                out.extend_from_slice(&freq.to_le_bytes());
                out.push(ds);
            }
            Self::SiSetPower(ds) => {
                out.push(0x03);
                out.push(ds);
            }
            Self::SiSetBandMode(mode) => {
                out.push(0x04);
                out.extend_from_slice(&mode.to_le_bytes());
            }
            Self::SiSetTcxo(xtal) => {
                out.push(0x05);
                out.extend_from_slice(&xtal.to_le_bytes());
            }
            Self::SiSetIfOffset(offset) => {
                out.push(0x06);
                out.extend_from_slice(&offset.to_le_bytes());
            }
            Self::SiSetHarmonicThreshold(threshold) => {
                out.push(0x07);
                out.extend_from_slice(&threshold.to_le_bytes());
            }
            Self::SiDisableOutput => out.push(0x08),
            Self::SiEnableOutput => out.push(0x09),
            Self::SiHarmonicLvl(freq) => {
                out.push(0x0A);
                out.extend_from_slice(&freq.to_le_bytes());
            }
            Self::SiGetFreq => out.push(0x0B),
            Self::SiBandTable(mode) => {
                out.push(0x0C);
                out.extend_from_slice(&mode.to_le_bytes());
            }
            Self::CodecInit => out.push(0x10),
            Self::CodecSelect(ch) => {
                out.push(0x11);
                out.push(ch);
            }
            Self::CodecSetGain(l, r) => {
                out.push(0x12);
                out.push(l);
                out.push(r);
            }
            Self::CodecWriteReg(page, reg, data) => {
                out.push(0x13);
                out.push(page);
                out.push(reg);
                out.push(data);
            }
        }
    }
}

struct RecordingBus {
    trace: Rc<RefCell<Vec<u8>>>,
    write_count: usize,
    fail_on_write: Option<(usize, I2cError)>,
    fail_on_reg: Option<(u8, I2cError)>,
    latched: Option<I2cError>,
}

impl RecordingBus {
    fn new(trace: Rc<RefCell<Vec<u8>>>) -> Self {
        Self {
            trace,
            write_count: 0,
            fail_on_write: None,
            fail_on_reg: None,
            latched: None,
        }
    }
}

impl I2c for RecordingBus {
    fn write(&mut self, address: Address7, bytes: &[u8]) {
        if self.latched.is_some() {
            return;
        }
        let idx = self.write_count;
        self.write_count += 1;
        if let Some((fail_idx, err)) = self.fail_on_write
            && idx == fail_idx
        {
            self.latched = Some(err);
            return;
        }
        if let Some((reg, err)) = self.fail_on_reg
            && bytes.first() == Some(&reg)
        {
            self.latched = Some(err);
            return;
        }
        let mut t = self.trace.borrow_mut();
        t.push(0x01);
        t.push(address.get());
        t.push(bytes.len() as u8);
        t.extend_from_slice(bytes);
    }

    fn write_read(&mut self, _address: Address7, _write: &[u8], _read: &mut [u8]) {
        unreachable!("neither driver performs I2C reads in baseline configuration")
    }

    fn take_error(&mut self) -> Option<I2cError> {
        self.latched.take()
    }
}

struct RecordingClock {
    ticks: Cell<u32>,
    trace: Rc<RefCell<Vec<u8>>>,
}

impl RecordingClock {
    fn new(trace: Rc<RefCell<Vec<u8>>>) -> Self {
        Self {
            ticks: Cell::new(0),
            trace,
        }
    }
}

impl Monotonic for RecordingClock {
    fn now(&self) -> Ticks {
        Ticks(self.ticks.get())
    }

    fn delay(&self, duration: Ticks) {
        let mut t = self.trace.borrow_mut();
        t.push(0x02);
        let us = duration.0.saturating_mul(10);
        t.extend_from_slice(&us.to_le_bytes());
        self.ticks.set(self.ticks.get().wrapping_add(duration.0));
    }
}

struct Scratch(PathBuf);

impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

static ORACLE_SEQ: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
static BASELINE_DIR: std::sync::OnceLock<PathBuf> = std::sync::OnceLock::new();

fn c_baseline_dir() -> &'static Path {
    BASELINE_DIR
        .get_or_init(|| {
            let crate_dir = Path::new(env!("CARGO_MANIFEST_DIR"));
            let out = Command::new(crate_dir.join("../../checks/c-baseline"))
                .output()
                .expect("run checks/c-baseline");
            assert!(
                out.status.success(),
                "checks/c-baseline failed: {}",
                String::from_utf8_lossy(&out.stderr)
            );
            PathBuf::from(String::from_utf8(out.stdout).unwrap().trim())
        })
        .as_path()
}

fn run_c_oracle(target: &str, commands: &[u8]) -> Vec<u8> {
    let crate_dir = Path::new(env!("CARGO_MANIFEST_DIR"));
    let baseline = c_baseline_dir();
    let test_binary = std::env::current_exe().unwrap();
    let output_dir = test_binary.parent().unwrap();
    let scratch = output_dir.join(format!(
        "t10-{target}-{}-{}",
        std::process::id(),
        ORACLE_SEQ.fetch_add(1, std::sync::atomic::Ordering::Relaxed)
    ));
    let _ = fs::remove_dir_all(&scratch);
    fs::create_dir(&scratch).unwrap();
    let scratch = Scratch(scratch);
    let executable = scratch.0.join("oracle");

    let mut compiler = Command::new(std::env::var_os("CC").unwrap_or_else(|| "cc".into()));
    compiler
        .current_dir(baseline)
        .args([
            "-std=c11",
            "-O2",
            "-ffunction-sections",
            "-Wl,--gc-sections",
            "-Itests/host/stubs",
            "-I.",
        ])
        .arg(format!("-INANOVNA_STM32_{target}"))
        .arg(crate_dir.join("tests/t10_oracle.c"))
        .arg("-o")
        .arg(&executable);
    if target == "F303" {
        compiler.arg("-DNANOVNA_F303");
    }
    let compiled = compiler.output().unwrap();
    assert!(
        compiled.status.success(),
        "C oracle ({target}) failed to compile: {}",
        String::from_utf8_lossy(&compiled.stderr)
    );

    let mut child = Command::new(&executable)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .unwrap();
    let mut stdin = child.stdin.take().unwrap();
    let out = std::thread::scope(|scope| {
        let writer = scope.spawn(move || stdin.write_all(commands).unwrap());
        let out = child.wait_with_output().unwrap();
        writer.join().unwrap();
        out
    });
    assert!(
        out.status.success(),
        "C oracle ({target}) failed: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    out.stdout
}

fn run_rust_corpus(target: Target, ops: &[Op]) -> Vec<u8> {
    let trace = Rc::new(RefCell::new(Vec::new()));
    let mut bus = RecordingBus::new(trace.clone());
    let clock = RecordingClock::new(trace.clone());
    let mut si = Si5351::default();

    for op in ops {
        match *op {
            Op::SiInit(mode) => {
                si.init(&mut bus, &clock, BandMode::from_raw(mode)).unwrap();
            }
            Op::SiSetFreq(freq, ds) => {
                let delay: DelayClass = si
                    .set_frequency(&mut bus, &clock, freq, DriveStrength::from_raw(ds))
                    .unwrap();
                let ticks = delay.ticks(target).0;
                let mut t = trace.borrow_mut();
                t.push(0x03);
                t.extend_from_slice(&ticks.to_le_bytes());
            }
            Op::SiSetPower(ds) => {
                si.set_power(&mut bus, &clock, DriveStrength::from_raw(ds))
                    .unwrap();
            }
            Op::SiSetBandMode(mode) => {
                si.set_band_mode(BandMode::from_raw(mode));
            }
            Op::SiSetTcxo(xtal) => {
                si.set_tcxo(xtal);
            }
            Op::SiSetIfOffset(offset) => {
                si.set_frequency_offset(offset);
            }
            Op::SiSetHarmonicThreshold(threshold) => {
                si.set_harmonic_threshold(threshold);
            }
            Op::SiDisableOutput => {
                si.disable_output(&mut bus).unwrap();
            }
            Op::SiEnableOutput => {
                si.enable_output(&mut bus).unwrap();
            }
            Op::SiHarmonicLvl(freq) => {
                let lvl = u32::from(si.harmonic_level(freq));
                let mut t = trace.borrow_mut();
                t.push(0x03);
                t.extend_from_slice(&lvl.to_le_bytes());
            }
            Op::SiGetFreq => {
                let f = si.frequency();
                let mut t = trace.borrow_mut();
                t.push(0x03);
                t.extend_from_slice(&f.to_le_bytes());
            }
            Op::SiBandTable(mode) => {
                let bm = BandMode::from_raw(mode);
                let count = Si5351::band_table_len(bm);
                let mut t = trace.borrow_mut();
                t.push(0x04);
                t.push(count as u8);
                for idx in 0..count {
                    let s = Si5351::band_spec_at(bm, idx).unwrap();
                    t.extend_from_slice(&s.freq.to_le_bytes());
                    t.push(s.mode);
                    t.push(s.div_or_pll_n);
                    t.push(s.mul);
                    t.push(s.omul);
                    t.push(s.pow);
                    t.push(s.opow);
                    t.push(s.l_gain);
                    t.push(s.r_gain);
                }
            }
            Op::CodecInit => {
                Tlv320Aic3204::init(&mut bus).unwrap();
            }
            Op::CodecSelect(ch) => {
                Tlv320Aic3204::select(&mut bus, Channel::from_raw(ch)).unwrap();
            }
            Op::CodecSetGain(l, r) => {
                Tlv320Aic3204::set_gain(&mut bus, l, r).unwrap();
            }
            Op::CodecWriteReg(page, reg, data) => {
                Tlv320Aic3204::write_reg(&mut bus, page, reg, data).unwrap();
            }
        }
        assert_eq!(bus.take_error(), None);
    }
    trace.borrow().clone()
}

fn boundary_frequencies(threshold: u32) -> Vec<u32> {
    let mut freqs = vec![
        0,
        1,
        599,
        FREQUENCY_MIN,
        601,
        791,
        792,
        793,
        1_583,
        1_584,
        1_585,
        1_599,
        1_600,
        1_601,
        24_000,
        26_000,
        32_000,
        1_000_000,
        100_000_000,
        120_000_000,
        130_000_000,
        180_000_000,
        400_000_000,
        460_000_000,
        588_000_000,
        600_000_000,
        1_200_000_000,
        1_800_000_000,
        FREQUENCY_MAX,
        2_400_000_000,
    ];
    for mult in [1u32, 3, 5, 7, 9, 11] {
        freqs.push(mult * threshold);
    }
    let mut out = Vec::new();
    for f in freqs {
        if f > 0 {
            out.push(f - 1);
        }
        out.push(f);
        if f < u32::MAX {
            out.push(f + 1);
        }
    }
    out.sort_unstable();
    out.dedup();
    out
}

fn build_corpus() -> Vec<Op> {
    let mut ops = Vec::new();

    // 1. Codec init, repeated channel selections, write_reg, and ALL (0..=95) x (0..=95) gains.
    ops.push(Op::CodecInit);
    for ch in [0u8, 0, 1, 1, 0, 2, 255] {
        ops.push(Op::CodecSelect(ch));
    }
    ops.push(Op::CodecWriteReg(0, 0x1b, 0x4c));
    ops.push(Op::CodecWriteReg(1, 0x34, 0x10));
    ops.push(Op::CodecWriteReg(255, 0x01, 0xaa));
    for l in 0u8..=95 {
        for r in 0u8..=95 {
            ops.push(Op::CodecSetGain(l, r));
        }
    }

    // 2. Si5351 init + all band modes + boundaries + harmonic thresholds + cache + drive strengths.
    for mode in [0u16, 1, 2, 99] {
        ops.push(Op::SiInit(mode));
        ops.push(Op::SiGetFreq);
        for threshold in [HARMONIC_THRESHOLD_MIN, 290_000_110, HARMONIC_THRESHOLD_MAX] {
            ops.push(Op::SiSetHarmonicThreshold(threshold));
            let bounds = boundary_frequencies(threshold);

            // Harmonic level check at every boundary + u32::MAX.
            for &f in &bounds {
                ops.push(Op::SiHarmonicLvl(f));
            }
            ops.push(Op::SiHarmonicLvl(u32::MAX));

            // Forward sweep across all boundaries (AUTO drive strength), with repeated hit each step.
            for &f in &bounds {
                if f <= FREQUENCY_MAX {
                    ops.push(Op::SiSetFreq(f, 0xFF));
                    ops.push(Op::SiSetFreq(f, 0xFF));
                    ops.push(Op::SiGetFreq);
                }
            }

            // Decreasing sweep back down across all boundaries (exercises reverse band/gain/ms transitions).
            for &f in bounds.iter().rev() {
                if f <= FREQUENCY_MAX {
                    ops.push(Op::SiSetFreq(f, 0xFF));
                }
            }
        }
    }

    // 3. Drive strengths & set_power & cache reset behavior.
    ops.push(Op::SiInit(0));
    for ds in [0u8, 1, 2, 3, 0xFF, 0] {
        ops.push(Op::SiSetFreq(10_000_000, ds));
        ops.push(Op::SiSetFreq(10_000_000, ds));
        ops.push(Op::SiSetPower(ds));
    }
    for ds in [1u8, 2, 3, 0xFF, 0] {
        ops.push(Op::SiSetPower(ds));
    }
    // Below band[1].freq overrides drive_strength to 2mA (0) even if AUTO/8mA passed.
    ops.push(Op::SiSetFreq(10_000, 3));
    ops.push(Op::SiSetFreq(10_000, 0xFF));
    ops.push(Op::SiSetFreq(10_000, 0));

    // Equal div & pow across FIXED_PLL -> FIXED_MULT transition (mode 2: band 1 div=6 -> band 4 div=6).
    ops.push(Op::SiInit(2));
    ops.push(Op::SiSetFreq(20_000, 0));
    ops.push(Op::SiSetFreq(500_000_000, 0));

    // Mode 0: bands 9 -> 10 have identical div, pow, opow, l_gain, r_gain, only PLLs & band_changed.
    ops.push(Op::SiInit(0));
    ops.push(Op::SiSetHarmonicThreshold(HARMONIC_THRESHOLD_MAX));
    ops.push(Op::SiSetFreq(1_100_000_000, 0xFF));
    ops.push(Op::SiSetFreq(1_400_000_000, 0xFF));

    // 4. TCXO correction (in-range + out-of-range fallback) and set_power when freq == 0.
    for xtal in [
        24_000_000u32,
        25_999_500,
        28_000_000,
        23_999_999,
        28_000_001,
        XTAL_FREQ_DEFAULT,
    ] {
        ops.push(Op::SiSetTcxo(xtal));
        ops.push(Op::SiGetFreq);
        ops.push(Op::SiSetPower(1));
        ops.push(Op::SiSetFreq(100_000_000, 0xFF));
        ops.push(Op::SiSetFreq(450_000_000, 0xFF));
    }

    // 5. Variable IF offset (positive, zero, negative including wrap below |offset|).
    for offset in [12_000i32, 0, -12_000, 24_000, 12_000] {
        ops.push(Op::SiSetIfOffset(offset));
        ops.push(Op::SiSetFreq(600, 0xFF));
        ops.push(Op::SiSetFreq(145_000_000, 0xFF));
    }

    // 6. Disable / enable output and cache invalidation.
    ops.push(Op::SiSetFreq(50_000_000, 2));
    ops.push(Op::SiDisableOutput);
    ops.push(Op::SiGetFreq);
    ops.push(Op::SiEnableOutput);
    ops.push(Op::SiSetFreq(50_000_000, 2));

    // 7. Out-of-range band mode fallback after init.
    ops.push(Op::SiSetBandMode(42));
    ops.push(Op::SiSetFreq(150_000_000, 0xFF));

    ops
}

fn assert_matches_c(target_name: &str, target: Target, ops: &[Op]) -> (Vec<u8>, Vec<u8>) {
    let mut cmd_bytes = Vec::with_capacity(ops.len() * 6);
    for op in ops {
        op.encode_into(&mut cmd_bytes);
    }

    let c_trace = run_c_oracle(target_name, &cmd_bytes);
    let rust_trace = run_rust_corpus(target, ops);

    assert!(!c_trace.is_empty());
    assert_eq!(
        rust_trace.len(),
        c_trace.len(),
        "{target_name}: trace length mismatch (rust {}, c {})",
        rust_trace.len(),
        c_trace.len()
    );
    if rust_trace != c_trace {
        let idx = rust_trace
            .iter()
            .zip(c_trace.iter())
            .position(|(a, b)| a != b)
            .unwrap();
        panic!(
            "{target_name}: trace byte mismatch at offset {idx} (rust=0x{:02x}, c=0x{:02x})",
            rust_trace[idx], c_trace[idx]
        );
    }
    (rust_trace, c_trace)
}

#[test]
fn h_f072_exact_i2c_trace_and_delays_match_c() {
    // matrix: ACQ-SWEEP H [set,effect]
    let ops = build_corpus();
    let _ = assert_matches_c("F072", Target::H, &ops);
}

#[test]
fn h4_f303_exact_i2c_trace_and_delays_match_c() {
    // matrix: ACQ-SWEEP H4 [set,effect]
    let ops = build_corpus();
    let _ = assert_matches_c("F303", Target::H4, &ops);
}

#[test]
fn band_table_and_harmonic_levels_match_c() {
    // matrix: ACQ-RANGE H,H4 [query,effect]
    let mut ops = Vec::new();
    for mode in [0u16, 1, 2, 3, 99] {
        ops.push(Op::SiBandTable(mode));
    }
    for (target_name, target) in [("F072", Target::H), ("F303", Target::H4)] {
        let (rust_trace, mut c_trace) = assert_matches_c(target_name, target, &ops);
        // Negative control 1: flipping a band-table byte detects mismatch.
        c_trace[8] ^= 0x01;
        assert_ne!(rust_trace, c_trace);
    }
    // Negative control 2: wrong band mode produces different table bytes.
    let wrong_rust = run_rust_corpus(Target::H, &[Op::SiBandTable(1)]);
    let mut c_cmd = Vec::new();
    Op::SiBandTable(2).encode_into(&mut c_cmd);
    let c_mode2 = run_c_oracle("F072", &c_cmd);
    assert_ne!(wrong_rust, c_mode2);
}

#[test]
fn drive_power_and_cw_sweep_paths_match_c() {
    // Power steps + cache reset behavior + below-f1 override
    let power_ops = [
        Op::SiInit(0),
        Op::SiSetFreq(10_000_000, 0),
        Op::SiSetPower(0), // no-op cached power
        Op::SiSetPower(1),
        Op::SiSetPower(2),
        Op::SiSetPower(3),
        Op::SiSetPower(0xFF),
        Op::SiSetFreq(10_000, 3), // below band[1].freq overrides to 2mA
    ];
    let (p_rust, mut p_c) = assert_matches_c("F072", Target::H, &power_ops);
    // Negative control: altering power/register payload breaks match.
    *p_c.last_mut().unwrap() ^= 0x03;
    assert_ne!(p_rust, p_c);

    // CW path: set frequency -> repeated cache hit -> freq=0 no-op -> disable/enable -> retune
    let cw_ops = [
        Op::SiInit(2),
        Op::SiSetIfOffset(12_000),
        Op::SiSetFreq(145_000_000, 0xFF),
        Op::SiSetFreq(145_000_000, 0xFF),
        Op::SiSetFreq(0, 0xFF),
        Op::SiDisableOutput,
        Op::SiGetFreq,
        Op::SiEnableOutput,
        Op::SiSetFreq(145_000_000, 0xFF),
    ];
    let (cw_rust, _) = assert_matches_c("F072", Target::H, &cw_ops);
    assert_matches_c("F303", Target::H4, &cw_ops);
    // Negative control: omitting disable_output changes subsequent cache-miss retune trace.
    let cw_no_disable = [
        Op::SiInit(2),
        Op::SiSetIfOffset(12_000),
        Op::SiSetFreq(145_000_000, 0xFF),
        Op::SiSetFreq(145_000_000, 0xFF),
        Op::SiSetFreq(0, 0xFF),
        Op::SiSetFreq(145_000_000, 0xFF),
    ];
    let cw_short = run_rust_corpus(Target::H, &cw_no_disable);
    assert_ne!(cw_rust, cw_short);

    // Sweep path: multi-band monotonic sweep across every major band boundary on F072 and F303
    let sweep_ops = [
        Op::SiInit(2),
        Op::SiSetHarmonicThreshold(HARMONIC_THRESHOLD_MAX),
        Op::SiSetFreq(50_000, 0xFF),
        Op::SiSetFreq(999_999, 0xFF),
        Op::SiSetFreq(1_000_001, 0xFF),
        Op::SiSetFreq(130_000_001, 0xFF),
        Op::SiSetFreq(300_000_111, 0xFF),
        Op::SiSetFreq(900_000_331, 0xFF),
        Op::SiSetFreq(1_500_000_551, 0xFF),
        Op::SiSetFreq(1_500_000_551, 0xFF), // repeated point
    ];
    let (sw_h, _) = assert_matches_c("F072", Target::H, &sweep_ops);
    let (sw_h4, _) = assert_matches_c("F303", Target::H4, &sweep_ops);
    // Negative control: F072 and F303 sweep traces diverge due to Target::H vs Target::H4 delays.
    assert_ne!(sw_h, sw_h4);
    assert_ne!(sweep_start_delay(Target::H), sweep_start_delay(Target::H4));
}

#[test]
fn codec_init_select_write_reg_and_gain_steps_match_c() {
    let mut ops = vec![
        Op::CodecInit,
        Op::CodecSelect(0),
        Op::CodecSelect(1),
        Op::CodecSelect(255),
        Op::CodecWriteReg(0, 0x1b, 0x4c),
        Op::CodecWriteReg(1, 0x34, 0x10),
    ];
    for l in 0u8..=95 {
        for r in 0u8..=95 {
            ops.push(Op::CodecSetGain(l, r));
        }
    }
    let (c_rust, _) = assert_matches_c("F072", Target::H, &ops);
    let (_, mut c_f303) = assert_matches_c("F303", Target::H4, &ops);
    // Negative controls: flipping an init byte and swapping reflection vs transmission diverge.
    c_f303[10] ^= 0x01;
    assert_ne!(c_rust, c_f303);
    let sel_refl = run_rust_corpus(Target::H, &[Op::CodecSelect(0)]);
    let mut cmd_tx = Vec::new();
    Op::CodecSelect(1).encode_into(&mut cmd_tx);
    assert_ne!(sel_refl, run_c_oracle("F072", &cmd_tx));
    // Negative control: swapping (L, R) gain values diverges from C.
    let gain_lr = run_rust_corpus(Target::H, &[Op::CodecSetGain(12, 34)]);
    let mut cmd_rl = Vec::new();
    Op::CodecSetGain(34, 12).encode_into(&mut cmd_rl);
    assert_ne!(gain_lr, run_c_oracle("F072", &cmd_rl));
}

#[test]
fn codec_init_h4_powers_down_clock_paths_before_the_c_reset() {
    // Deliberate warm-init deviation (COMPAT.md): init_h4 prepends the
    // Page 0 power-down forms of registers INIT_PAIRS already writes,
    // then emits exactly the init() byte sequence. init() itself (the
    // F072 path and the C oracle above) is unchanged.
    fn payloads(trace: &[u8]) -> Vec<u8> {
        let mut out = Vec::new();
        let mut i = 0;
        while i < trace.len() {
            match trace[i] {
                0x01 => {
                    let len = trace[i + 2] as usize;
                    out.extend_from_slice(&trace[i + 3..i + 3 + len]);
                    i += 3 + len;
                }
                0x02 => i += 5, // recorded delay, not a bus write
                tag => panic!("unexpected trace tag {tag}"),
            }
        }
        out
    }
    let plain_trace = Rc::new(RefCell::new(Vec::new()));
    let mut plain_bus = RecordingBus::new(plain_trace.clone());
    Tlv320Aic3204::init(&mut plain_bus).unwrap();

    let h4_trace = Rc::new(RefCell::new(Vec::new()));
    let mut h4_bus = RecordingBus::new(h4_trace.clone());
    let clock = RecordingClock::new(h4_trace.clone());
    Tlv320Aic3204::init_h4(&mut h4_bus, &clock).unwrap();

    let prefix: &[u8] = &[
        0x00, 0x00, 0x51, 0x02, 0x0b, 0x02, 0x0c, 0x04, 0x12, 0x02, 0x13, 0x04, 0x05, 0x00,
    ];
    let h4 = payloads(&h4_trace.borrow());
    assert_eq!(&h4[..prefix.len()], prefix);
    assert_eq!(h4[prefix.len()..], payloads(&plain_trace.borrow())[..]);

    // A NACK on the first prefix write aborts before the reset, as a
    // first-write NACK did before this change.
    let fail_trace = Rc::new(RefCell::new(Vec::new()));
    let mut fail_bus = RecordingBus::new(fail_trace.clone());
    fail_bus.fail_on_write = Some((0, I2cError::Nack));
    let clock = RecordingClock::new(fail_trace);
    assert_eq!(
        Tlv320Aic3204::init_h4(&mut fail_bus, &clock),
        Err(I2cError::Nack)
    );
    assert_eq!(fail_bus.write_count, 1);
}

#[test]
fn i2c_error_latch_bounded_wait_and_recovery() {
    // HAL 851471c + DECISION.md rev 5: latched I2c skips writes until take_error(),
    // driver checks take_error() after every transfer group, clears cache on failure,
    // skips the 4ms PLL settle sleep when pre-reset transfers fail, and never retries forever.
    for err in [I2cError::Nack, I2cError::Timeout, I2cError::Bus] {
        let trace = Rc::new(RefCell::new(Vec::new()));
        let mut bus = RecordingBus::new(trace.clone());
        let clock = RecordingClock::new(trace.clone());
        let mut si = Si5351::default();

        // 1. Fail on the 3rd write during init: init aborts immediately (single pass, no retry).
        bus.fail_on_write = Some((2, err));
        assert_eq!(si.init(&mut bus, &clock, BandMode::Zeetk), Err(err));
        assert_eq!(si.frequency(), 0);
        assert_eq!(bus.take_error(), None);
        assert_eq!(clock.now(), Ticks::ZERO);
        assert_eq!(bus.write_count, 3);

        // 2. Initialize cleanly, then fail before band-change PLL_RESET: skips 4ms wait & resets cache.
        bus.fail_on_write = None;
        si.init(&mut bus, &clock, BandMode::Zeetk).unwrap();
        assert_eq!(si.frequency(), XTAL_FREQ_DEFAULT);
        let ticks_before = clock.now();

        let before = bus.write_count;
        bus.fail_on_write = Some((before + 1, err));
        assert_eq!(
            si.set_frequency(&mut bus, &clock, 150_000_000, DriveStrength::Auto),
            Err(err)
        );
        assert_eq!(si.frequency(), 0);
        assert_eq!(bus.take_error(), None);
        assert_eq!(clock.now(), ticks_before);
        assert!(bus.write_count - before <= 2);

        // 3. Recovery: next tune reprograms cleanly without poison on shared I2C bus.
        bus.fail_on_write = None;
        assert_eq!(
            si.set_frequency(&mut bus, &clock, 150_000_000, DriveStrength::Auto),
            Ok(DelayClass::BandChange)
        );
        assert_eq!(si.frequency(), 150_000_000);

        // 4. Fail right on REG_177_PLL_RESET (after 4ms delay): cache must still invalidate.
        bus.fail_on_reg = Some((177, err));
        let ticks_before_reset = clock.now();
        assert_eq!(
            si.set_frequency(&mut bus, &clock, 500_000_000, DriveStrength::Auto),
            Err(err)
        );
        assert_eq!(clock.now(), Ticks(ticks_before_reset.0 + 400));
        assert_eq!(si.frequency(), 0);
        assert_eq!(bus.take_error(), None);
        bus.fail_on_reg = None;

        // 5. disable_output / enable_output clear latch and report I2C error cleanly.
        bus.fail_on_write = Some((bus.write_count, err));
        assert_eq!(si.disable_output(&mut bus), Err(err));
        assert_eq!(bus.take_error(), None);
        bus.fail_on_write = Some((bus.write_count, err));
        assert_eq!(si.enable_output(&mut bus), Err(err));
        assert_eq!(bus.take_error(), None);

        // 6. Codec methods clear latch and propagate every I2cError variant.
        bus.fail_on_write = Some((bus.write_count + 1, err));
        assert_eq!(Tlv320Aic3204::init(&mut bus), Err(err));
        assert_eq!(bus.take_error(), None);
        bus.fail_on_write = Some((bus.write_count, err));
        assert_eq!(
            Tlv320Aic3204::select(&mut bus, Channel::Transmission),
            Err(err)
        );
        assert_eq!(bus.take_error(), None);
        bus.fail_on_write = Some((bus.write_count, err));
        assert_eq!(Tlv320Aic3204::set_gain(&mut bus, 10, 20), Err(err));
        assert_eq!(bus.take_error(), None);
        bus.fail_on_write = Some((bus.write_count + 1, err));
        assert_eq!(Tlv320Aic3204::write_reg(&mut bus, 0, 1, 2), Err(err));
        assert_eq!(bus.take_error(), None);
    }
}

#[test]
fn target_delays_ticks_clamping_and_static_sizes() {
    assert_eq!(core::mem::size_of::<Si5351>(), 24);
    assert_eq!(core::mem::size_of::<Tlv320Aic3204>(), 0);

    assert_eq!(DelayClass::None.delay_us(Target::H), 0);
    assert_eq!(DelayClass::None.delay_us(Target::H4), 0);
    assert_eq!(DelayClass::Band12.delay_us(Target::H), 100);
    assert_eq!(DelayClass::Band34.delay_us(Target::H), 200);
    assert_eq!(DelayClass::ChannelChange.delay_us(Target::H), 200);
    assert_eq!(DelayClass::BandChange.delay_us(Target::H), 5_000);
    assert_eq!(DelayClass::BandChange.delay_us(Target::H4), 3_000);
    assert_eq!(DelayClass::BandChange.ticks(Target::H), Ticks(500));
    assert_eq!(DelayClass::BandChange.ticks(Target::H4), Ticks(300));
    assert_eq!(DelayClass::BandChange.systime_ticks(Target::H), 500);
    assert_eq!(DelayClass::BandChange.systime_ticks(Target::H4), 300);

    assert_eq!(sweep_start_delay_us(Target::H), 500);
    assert_eq!(sweep_start_delay_us(Target::H4), 2_000);
    assert_eq!(sweep_start_delay(Target::H), Ticks(50));
    assert_eq!(sweep_start_delay(Target::H4), Ticks(200));

    assert_eq!(clamp_harmonic_threshold(0), HARMONIC_THRESHOLD_MIN);
    assert_eq!(clamp_harmonic_threshold(280_000_000), 280_000_000);
    assert_eq!(clamp_harmonic_threshold(u32::MAX), HARMONIC_THRESHOLD_MAX);
}

#[test]
fn boundary_frequencies_offset_cache_reset_and_u64_base_pll_match_c() {
    // R2: continued-fraction boundaries (q2 >= 2^20 - 1 / denom >= 2^20 - 1) for pll_n=32 (mode 0)
    // and pll_n=40 (mode 2), plus an IF-offset change followed immediately by the same frequency.
    let mode0_ops = [
        Op::SiInit(BandMode::Si5351 as u16),
        Op::SiSetIfOffset(0),
        Op::SiSetFreq(1_048_574, 0xFF),
        Op::SiSetFreq(1_048_575, 0xFF),
        Op::SiSetFreq(1_048_576, 0xFF),
        Op::SiSetFreq(4_030_469, 0xFF),
        Op::SiSetFreq(9_992_118, 0xFF),
        Op::SiSetIfOffset(12_000),
        Op::SiSetFreq(4_030_469, 0xFF),
        Op::SiSetFreq(9_992_118, 0xFF),
        Op::SiSetIfOffset(15_000),
        Op::SiSetFreq(9_992_118, 0xFF), // offset change followed by the exact same frequency
    ];
    let mode2_ops = [
        Op::SiInit(BandMode::Zeetk as u16),
        Op::SiSetIfOffset(0),
        Op::SiSetFreq(1_048_574, 0xFF),
        Op::SiSetFreq(1_048_575, 0xFF),
        Op::SiSetFreq(1_048_576, 0xFF),
        Op::SiSetFreq(11_915_883, 0xFF),
        Op::SiSetFreq(33_715_322, 0xFF),
        Op::SiSetIfOffset(12_000),
        Op::SiSetFreq(11_915_883, 0xFF),
        Op::SiSetFreq(33_715_322, 0xFF),
        Op::SiSetIfOffset(-12_000),
        Op::SiSetFreq(33_715_322, 0xFF), // offset change followed by the exact same frequency
    ];
    for (target_name, target) in [("F072", Target::H), ("F303", Target::H4)] {
        let _ = assert_matches_c(target_name, target, &mode0_ops);
        let _ = assert_matches_c(target_name, target, &mode2_ops);
    }

    // R4: `omul * xtal * pll_n` must promote before multiplying so `xtal * pll_n >= 2^32`
    // does not wrap in `u32` (matches `(uint64_t)omul * xtal * pll_n` in si5351.c:608-609).
    for (mode, xtal, pll_n) in [
        (BandMode::Si5351, 134_217_728u32, 32u64), // u32 product wraps to 0
        (BandMode::Zeetk, 107_374_183u32, 40u64),  // u32 product wraps to 24
    ] {
        let trace = Rc::new(RefCell::new(Vec::new()));
        let mut bus = RecordingBus::new(trace.clone());
        let clock = RecordingClock::new(trace.clone());
        let mut si = Si5351::new(mode, xtal, 300_000_110, 12_000);
        si.set_frequency(&mut bus, &clock, 10_000_000, DriveStrength::Auto)
            .unwrap();

        let expected_int = (((xtal as u64) * pll_n) << 7) / 10_000_000;
        let expected_p1 = (expected_int as u32) - 512;
        let ms1_bytes = trace
            .borrow()
            .windows(12)
            .find(|w| w[0] == 0x01 && w[1] == 0x60 && w[2] == 9 && w[3] == 50)
            .expect("MS1 write present")
            .to_vec();
        let got_p1 = ((u32::from(ms1_bytes[6]) & 0x03) << 16)
            | (u32::from(ms1_bytes[7]) << 8)
            | u32::from(ms1_bytes[8]);
        assert_eq!(
            got_p1, expected_p1,
            "R4 u64 base_pll mismatch for xtal={xtal}"
        );
    }
}
