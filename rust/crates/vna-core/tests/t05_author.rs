//! Author differential checks against code compiled directly from C sources.

use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::atomic::{AtomicUsize, Ordering};

use vna_core::cal::{
    APPLY, ENHANCED_RESPONSE, Grid, Sample, Standard, TERM_COUNT, can_apply, correct_reflection,
    correct_transmission,
};
use vna_core::storage::{
    CONFIG_SIZE, Config, Error, Flash, H, H_POINTS, H4, H4_POINTS, ImageError, Layout,
    NO_SAVE_SLOT, PAGE_SIZE, Properties, Recall, Storage, checksum_step,
};

/// The directory of the pinned C baseline. The helper verifies it on every call.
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

fn compile_oracle(module: &str, target: &str, sources: impl FnOnce(&Path, &Path)) -> Vec<u8> {
    let crate_dir = Path::new(env!("CARGO_MANIFEST_DIR"));
    compile_oracle_source(
        module,
        &crate_dir.join("src").join(module).join("oracle.c"),
        target,
        sources,
    )
}

fn compile_oracle_source(
    tag: &str,
    source_file: &Path,
    target: &str,
    sources: impl FnOnce(&Path, &Path),
) -> Vec<u8> {
    let repo = c_baseline();
    let test_binary = std::env::current_exe().unwrap();
    let output_dir = test_binary.parent().unwrap();
    static NEXT_ID: AtomicUsize = AtomicUsize::new(0);
    let seq = NEXT_ID.fetch_add(1, Ordering::Relaxed);
    let scratch = output_dir.join(format!("t05-{tag}-{target}-{}-{seq}", std::process::id()));
    fs::create_dir(&scratch).unwrap();
    let scratch = Scratch(scratch);
    sources(&repo, &scratch.0);
    let executable = scratch.0.join("oracle");
    let mut compiler = Command::new(std::env::var_os("CC").unwrap_or_else(|| "cc".into()));
    compiler
        .current_dir(&repo)
        .args([
            "-std=c11",
            "-O2",
            "-fshort-enums",
            "-funsigned-char",
            "-fno-fast-math",
            "-ffp-contract=off",
            "-ffunction-sections",
            "-Wl,--gc-sections",
            "-Wno-int-to-pointer-cast",
            "-Itests/host/stubs",
            "-I.",
        ])
        .arg(format!("-INANOVNA_STM32_{target}"))
        .arg("-I")
        .arg(&scratch.0)
        .arg(source_file)
        .arg("-o")
        .arg(&executable);
    if target == "F303" {
        compiler.arg("-DNANOVNA_F303");
    }
    let compiled = compiler.output().unwrap();
    assert!(
        compiled.status.success(),
        "C {tag} oracle did not compile: {}",
        String::from_utf8_lossy(&compiled.stderr)
    );
    let run = Command::new(executable).output().unwrap();
    assert!(
        run.status.success(),
        "C {tag} oracle failed: {}",
        String::from_utf8_lossy(&run.stderr)
    );
    run.stdout
}

fn extract_main_c_definitions(baseline: &Path, definitions: &[&str]) -> String {
    let main = fs::read_to_string(baseline.join("main.c")).unwrap();
    let mut source = String::new();
    for definition in definitions {
        let body = main
            .match_indices(definition)
            .map(|(offset, _)| &main[offset..])
            .find(|rest| {
                rest.split_once([';', '{'])
                    .is_some_and(|(head, _)| rest.as_bytes()[head.len()] == b'{')
            })
            .unwrap_or_else(|| panic!("missing C definition {definition}"));
        let start = body.find('{').unwrap();
        let mut depth = 0;
        let end = body[start..]
            .char_indices()
            .find_map(|(index, byte)| match byte {
                '{' => {
                    depth += 1;
                    None
                }
                '}' => {
                    depth -= 1;
                    (depth == 0).then_some(start + index + 1)
                }
                _ => None,
            })
            .unwrap();
        source.push_str(&body[..end]);
        source.push('\n');
    }
    source
}

struct Scratch(PathBuf);

impl Drop for Scratch {
    fn drop(&mut self) {
        fs::remove_dir_all(&self.0).unwrap();
    }
}

fn take<const N: usize>(bytes: &mut &[u8]) -> [u8; N] {
    let (value, rest) = bytes.split_at(N);
    *bytes = rest;
    value.try_into().unwrap()
}

fn word(bytes: &mut &[u8]) -> u32 {
    u32::from_le_bytes(take(bytes))
}

#[test]
fn h_flash_images_match_c() {
    // matrix: P-CONFIG H [query,set,error,effect]
    // matrix: P-PROPS H [query,set,effect]
    // matrix: P-SLOTS H [query,set,effect]
    // matrix: P-CHECKSUM H [query,set,error,effect]
    flash_images_match_c("F072", H);
}

#[test]
fn h4_flash_images_match_c() {
    // matrix: P-CONFIG H4 [query,set,error,effect]
    // matrix: P-PROPS H4 [query,set,effect]
    // matrix: P-SLOTS H4 [query,set,error,effect]
    // matrix: P-SLOTS-EXT H4 [query,set,error,effect]
    // matrix: P-CHECKSUM H4 [query,set,error,effect]
    flash_images_match_c("F303", H4);
}

#[test]
fn const_zeroed_records_have_zero_payloads() {
    const CONFIG: Config = Config::zeroed();
    const H_PROPERTIES: Properties<H_POINTS> = Properties::zeroed();
    const H4_PROPERTIES: Properties<H4_POINTS> = Properties::zeroed();
    let mut config = CONFIG;
    let mut h = H_PROPERTIES;
    let mut h4 = H4_PROPERTIES;
    for bytes in [config.encode(), h.encode(), h4.encode()] {
        assert!(bytes[4..bytes.len() - 4].iter().all(|&byte| byte == 0));
    }
}

fn flash_images_match_c<const POINTS: usize>(target: &str, layout: Layout<POINTS>) {
    let output = compile_oracle("storage", target, |_, _| {});
    let mut output = output.as_slice();
    assert_eq!(layout.config_address(), word(&mut output));
    assert_eq!(layout.storage_start(), word(&mut output));
    assert_eq!(u32::from(layout.slots()), word(&mut output));
    assert_eq!(layout.slot_size(), word(&mut output));
    assert_eq!(PAGE_SIZE, word(&mut output));
    assert_eq!(CONFIG_SIZE as u32, word(&mut output));
    assert_eq!(Properties::<POINTS>::SIZE as u32, word(&mut output));
    assert_eq!(
        checksum_step(0x9876_5432, &[0xfba5_6317, 0x4321_8765]),
        word(&mut output),
        "C receives a logical length of five and reads three padding bytes",
    );
    let (config_bytes, slot_bytes) = output.split_at(CONFIG_SIZE);
    let mut config = Config::default();
    config.decode(config_bytes).unwrap();
    assert_eq!(config.harmonic_threshold, 310_000_000);
    assert_eq!(config.if_frequency, -5_000);
    assert_eq!(config.palette[31], 0x9a12);
    let mut props = Properties::<POINTS>::default();
    props.decode_into(slot_bytes).unwrap();
    assert_eq!(props.sweep_points, 21);
    assert_eq!(usize::from(props.calibration_points), POINTS);
    assert_eq!(props.calibration_status, vna_core::cal::OPEN | APPLY);
    assert_eq!(props.traces[3].scale, -6.75);
    assert_eq!(props.markers[6].frequency, 300_000_000);
    assert_eq!(
        props.calibration_data[4][POINTS - 1][1].to_bits(),
        0x8000_0000
    );

    assert_eq!(props.encode(), slot_bytes);
    assert_eq!(config.encode(), config_bytes);

    #[repr(align(4))]
    struct UnalignedInput([u8; CONFIG_SIZE + 1]);
    let mut buffer = UnalignedInput([0; CONFIG_SIZE + 1]);
    let unaligned = &mut buffer.0[1..];
    unaligned.copy_from_slice(config_bytes);
    config.decode(unaligned).unwrap();
    unaligned[94] ^= 1;
    assert_eq!(config.decode(unaligned), Err(ImageError::Checksum));
    assert_eq!(config.encode(), config_bytes);

    let mut flash = TestFlash::new(layout);
    let mut storage = Storage::new(layout);
    let slot = layout.slots() - 1;
    let address = layout.slot_address(slot).unwrap();
    storage.save_config(&mut flash, &mut config).unwrap();
    storage.save_slot(&mut flash, slot, &mut props).unwrap();
    assert_eq!(flash.view(address, slot_bytes.len()).unwrap(), slot_bytes);
    assert_eq!(
        flash.view(layout.config_address(), CONFIG_SIZE).unwrap(),
        config_bytes
    );
    storage.recall_config(&flash, &mut config).unwrap();
    assert_eq!(config.harmonic_threshold, 300_000_110);
    assert_eq!(
        storage.recall_slot(&flash, slot, &mut props),
        Ok(Recall::Loaded)
    );
    assert_eq!(props.calibration_status, vna_core::cal::OPEN);
    assert_eq!(storage.last_slot(), Some(slot));
    assert_eq!(
        storage.recall_slot(&flash, NO_SAVE_SLOT, &mut props),
        Ok(Recall::Detached)
    );
    assert_eq!(storage.last_slot(), None);
    assert_eq!(storage.clear(&mut flash), Ok(()));
    assert!(flash.bytes.iter().all(|&byte| byte == 0xff));
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum FlashFailure {
    Erase,
    Program,
    Read,
}

struct TestFlash {
    start: u32,
    bytes: Vec<u8>,
    fail: Option<FlashFailure>,
    corrupt_writes: bool,
    short_reads: bool,
}

impl TestFlash {
    fn new<const POINTS: usize>(layout: Layout<POINTS>) -> Self {
        let start = layout.storage_start();
        let used = layout.config_address() + PAGE_SIZE - start;
        Self {
            start,
            bytes: vec![0xff; used as usize],
            fail: None,
            corrupt_writes: false,
            short_reads: false,
        }
    }

    fn offset(&self, address: u32) -> usize {
        (address - self.start) as usize
    }
}

impl Flash for TestFlash {
    type Error = FlashFailure;

    fn erase_page(&mut self, address: u32) -> Result<(), Self::Error> {
        assert_eq!(address % PAGE_SIZE, 0);
        if self.fail == Some(FlashFailure::Erase) {
            return Err(FlashFailure::Erase);
        }
        let offset = self.offset(address);
        self.bytes[offset..offset + PAGE_SIZE as usize].fill(0xff);
        Ok(())
    }

    fn program(&mut self, address: u32, halfwords: &[u16]) -> Result<(), Self::Error> {
        assert_eq!(address % 2, 0);
        if self.fail == Some(FlashFailure::Program) {
            return Err(FlashFailure::Program);
        }
        let offset = self.offset(address);
        let bytes = halfwords.iter().flat_map(|word| word.to_le_bytes());
        for (dst, src) in self.bytes[offset..offset + halfwords.len() * 2]
            .iter_mut()
            .zip(bytes)
        {
            assert_eq!(*dst & src, src);
            *dst = src;
        }
        if self.corrupt_writes {
            self.bytes[offset] ^= 1;
        }
        Ok(())
    }

    fn view(&self, address: u32, length: usize) -> Result<&[u8], Self::Error> {
        if self.fail == Some(FlashFailure::Read) {
            return Err(FlashFailure::Read);
        }
        let offset = self.offset(address);
        let length = length - usize::from(self.short_reads);
        Ok(&self.bytes[offset..offset + length])
    }
}

#[test]
fn recall_rejects_invalid_images_before_mutating_live_properties() {
    let mut flash = TestFlash::new(H);
    let mut storage = Storage::new(H);
    let mut stored = Properties::<H_POINTS>::default();
    let mut live = Properties::<H_POINTS>::default();
    live.sweep_start = 9876;
    live.calibration_data[4][100] = [27.0, -1.0];
    let address = H.slot_address(0).unwrap();

    assert_eq!(
        storage.recall_slot(&flash, 0, &mut live),
        Err(Error::Image(ImageError::Magic))
    );
    assert_eq!(
        storage.recall_slot(&flash, H.slots(), &mut live),
        Err(Error::InvalidSlot)
    );
    for points in [0, H_POINTS as u16 + 1] {
        stored.sweep_points = points;
        storage.save_slot(&mut flash, 0, &mut stored).unwrap();
        assert_eq!(
            storage.recall_slot(&flash, 0, &mut live),
            Err(Error::Image(ImageError::SweepPoints))
        );
    }
    stored.sweep_points = 21;
    for cal_points in [0, 1, H_POINTS as u16 + 1] {
        stored.calibration_points = cal_points;
        storage.save_slot(&mut flash, 0, &mut stored).unwrap();
        assert_eq!(
            storage.recall_slot(&flash, 0, &mut live),
            Err(Error::Image(ImageError::CalibrationPoints))
        );
    }
    stored.calibration_points = 21;
    storage.save_slot(&mut flash, 0, &mut stored).unwrap();
    let offset = flash.offset(address);
    flash.bytes[offset + Properties::<H_POINTS>::CHECKSUM_OFFSET - 1] ^= 1;
    assert_eq!(
        storage.recall_slot(&flash, 0, &mut live),
        Err(Error::Image(ImageError::Checksum))
    );
    flash.short_reads = true;
    assert_eq!(
        storage.recall_slot(&flash, 0, &mut live),
        Err(Error::Image(ImageError::Size))
    );
    flash.fail = Some(FlashFailure::Read);
    assert_eq!(
        storage.recall_slot(&flash, 0, &mut live),
        Err(Error::Flash(FlashFailure::Read))
    );
    assert_eq!(live.sweep_start, 9876);
    assert_eq!(live.calibration_data[4][100], [27.0, -1.0]);
    assert_eq!(storage.last_slot(), None);
}

#[test]
fn failures_invalidate_only_the_selected_slot_being_written() {
    let mut flash = TestFlash::new(H);
    let mut storage = Storage::new(H);
    let mut props = Properties::<H_POINTS>::default();
    assert_eq!(
        storage.save_slot(&mut flash, H.slots(), &mut props),
        Err(Error::InvalidSlot)
    );
    assert_eq!(storage.last_slot(), Some(0));

    for failure in [
        FlashFailure::Erase,
        FlashFailure::Program,
        FlashFailure::Read,
    ] {
        flash.fail = Some(failure);
        assert_eq!(
            storage.save_slot(&mut flash, 1, &mut props),
            Err(Error::Flash(failure))
        );
        assert_eq!(
            storage.save_config(&mut flash, &mut Config::default()),
            Err(Error::Flash(failure))
        );
        assert_eq!(storage.last_slot(), Some(0));
    }
    flash.fail = None;
    flash.corrupt_writes = true;
    assert_eq!(
        storage.save_config(&mut flash, &mut Config::default()),
        Err(Error::Verify)
    );
    assert_eq!(
        storage.save_slot(&mut flash, 0, &mut props),
        Err(Error::Verify)
    );
    assert_eq!(storage.last_slot(), None);

    flash.corrupt_writes = false;
    storage.save_slot(&mut flash, 1, &mut props).unwrap();
    flash.fail = Some(FlashFailure::Erase);
    assert_eq!(
        storage.clear(&mut flash),
        Err(Error::Flash(FlashFailure::Erase))
    );
    assert_eq!(storage.last_slot(), None);
}

#[test]
fn solve_apply_and_interpolate_match_c() {
    // matrix: ACQ-SWEEP H,H4 [query,set,error,effect]
    // matrix: UI-CAL H,H4 [query,set,error,effect]
    solve_apply_and_interpolate_for::<H_POINTS>("F072", 21);
    solve_apply_and_interpolate_for::<H4_POINTS>("F303", H4_POINTS as u16);
}

fn solve_apply_and_interpolate_for<const POINTS: usize>(target: &str, points: u16) {
    let c = compile_oracle("cal", target, |baseline, output_dir| {
        // Select definitions rather than the declarations or calls in main.c.
        let definitions = [
            "static bool needInterpolate(",
            "static void\neterm_set(",
            "static void\neterm_copy(",
            "static void\neterm_calc_es(",
            "static void\neterm_calc_er(",
            "static void\neterm_calc_et(",
            "static void apply_CH0_error_term(",
            "static void apply_CH1_error_term(",
            "void\ncal_collect(",
            "void\ncal_eterm_defaults(",
            "void\ncal_done(",
            "static void cal_interpolate(",
        ];
        let source = extract_main_c_definitions(baseline, &definitions);
        fs::write(output_dir.join("cal-oracle-functions.inc"), source).unwrap();
    });
    let grid = Grid {
        start: 10_000,
        stop: 30_657,
        points,
    };
    let frequencies = [0, 10_000, 11_033, 20_050, 20_201, 21_100, 30_657, 40_000];
    let mut c = c.as_slice();
    for scenario in 0..34 {
        let mut cal = Properties::<POINTS>::default();
        cal.set_calibration_grid(grid);
        cal.calibration_power = 0x55;
        let mut input = core::array::from_fn::<_, TERM_COUNT, _>(|term| {
            core::array::from_fn::<_, POINTS, _>(|i| {
                [
                    (term as i32 * 17 - 24 + i as i32 * 2) as f32 / 128.0,
                    (term as i32 * 9 + 19 - i as i32 * 3) as f32 / 256.0,
                ]
            })
        });
        if scenario == 32 {
            input[2][2] = input[1][2];
            input[3][2] = input[4][2];
        }
        if scenario == 33 {
            input[1][2][0] = f32::NAN;
            input[3][2][0] = f32::NAN;
        }
        cal.calibration_data = input;
        let mask = if scenario < 32 { scenario } else { 31 };
        let standards = [
            Standard::Load,
            Standard::Open,
            Standard::Short,
            Standard::Thru,
            Standard::Isolation,
        ];
        for (term, standard) in standards.into_iter().enumerate() {
            if mask & (1 << term) != 0 {
                cal.power = ((usize::from(scenario) + term) & 3) as u8;
                cal.collect(grid, standard, &input[term]).unwrap();
                assert_eq!(cal.calibration_power, take::<1>(&mut c)[0]);
            }
        }
        if scenario % 2 != 0 {
            cal.calibration_status |= ENHANCED_RESPONSE;
        }
        cal.finish(grid).unwrap();
        assert_eq!(cal.calibration_status, u16::from_le_bytes(take(&mut c)));
        assert_eq!(
            can_apply(cal.calibration_status),
            cal.calibration_status & APPLY != 0
        );
        for samples in &cal.calibration_data {
            for &sample in samples {
                samples_match(sample, &mut c, scenario);
            }
        }
        for frequency in frequencies {
            let mut terms = [[0.0; 2]; TERM_COUNT];
            cal.interpolate(frequency, &|f| u32::from(f > 20_200), &mut terms)
                .unwrap();
            for term in terms {
                samples_match(term, &mut c, scenario);
            }
            let s11 = correct_reflection([0.25, -0.375], &terms);
            let enhanced = (cal.calibration_status & ENHANCED_RESPONSE != 0).then_some(s11);
            let s21 = correct_transmission([0.625, 0.125], &terms, enhanced);
            if target == "F072" {
                if scenario == 31 && frequency == 20_201 {
                    let mut expected = c;
                    let expected = f32::from_bits(word(&mut expected));
                    assert!(!matches_host_c(s11[0] + 0.03125, expected));
                }
                samples_match(s11, &mut c, scenario);
                samples_match(s21, &mut c, scenario);
            } else {
                // F303 applied S11/S21 values are covered by the T02 exact-rational
                // bounds in `cal_golden.rs` (`cal_f303_matches_oracle_fixture`), per
                // COMPAT.md ("F303 reciprocal in calibration division").
                skip_samples(s11, &mut c, scenario);
                skip_samples(s21, &mut c, scenario);
            }
        }
    }
    assert!(c.is_empty());
}

fn skip_samples(actual: Sample, c: &mut &[u8], scenario: u16) {
    for value in actual {
        let expected = f32::from_bits(word(c));
        assert_eq!(
            value.is_nan(),
            expected.is_nan(),
            "scenario {scenario}: NaN mismatch ({value} vs {expected})"
        );
    }
}

fn samples_match(actual: Sample, c: &mut &[u8], scenario: u16) {
    for value in actual {
        let expected = f32::from_bits(word(c));
        assert!(
            matches_host_c(value, expected),
            "scenario {scenario}: {value} differs from host C {expected}"
        );
    }
}

fn matches_host_c(value: f32, expected: f32) -> bool {
    if expected.is_nan() {
        value.is_nan()
    } else {
        (value - expected).abs() <= 2e-6 * expected.abs().max(1.0)
    }
}

include!("t05_f072_vectors.inc");

const F072_GRID: Grid = Grid {
    start: 10_000,
    stop: 30_657,
    points: 21,
};

#[test]
fn f072_image_calibration_roundoff() {
    let mut props = Properties::<H_POINTS>::default();
    props.set_sweep(F072_GRID);
    for (standard, input) in [
        Standard::Load,
        Standard::Open,
        Standard::Short,
        Standard::Thru,
        Standard::Isolation,
    ]
    .into_iter()
    .zip(F072_STANDARDS)
    {
        props
            .collect(F072_GRID, standard, &[input.map(f32::from_bits); H_POINTS])
            .unwrap();
    }
    props.finish(F072_GRID).unwrap();
    let mut terms = [[0.0; 2]; TERM_COUNT];
    props.terms_at(0, &mut terms).unwrap();
    assert_eq!(terms.map(|term| term.map(f32::to_bits)), F072_TERMS);
    let [s11, s21] = F072_MEASURED.map(|sample| sample.map(f32::from_bits));
    let reflection = correct_reflection(s11, &terms);
    for (correction, expected) in [(Some(reflection), F072_ENHANCED), (None, F072_UNENHANCED)] {
        let transmission = correct_transmission(s21, &terms, correction);
        assert_eq!(
            [reflection, transmission].map(|sample| sample.map(f32::to_bits)),
            expected
        );
    }

    // The C-source ET formula divides both components. Linked F072 rounds
    // the reciprocal once and multiplies, which this vector distinguishes.
    let thru = F072_STANDARDS[Standard::Thru as usize].map(f32::from_bits);
    let isolation = F072_STANDARDS[Standard::Isolation as usize].map(f32::from_bits);
    let real = thru[0] - isolation[0];
    let imag = thru[1] - isolation[1];
    let denominator = real * real + imag * imag;
    let c_source = [real / denominator, -imag / denominator];
    assert_ne!(c_source.map(f32::to_bits), F072_TERMS[3]);
}

#[test]
fn f072_image_open_only_and_harmonic_crossing() {
    let mut props = Properties::<H_POINTS>::zeroed();
    props.set_sweep(F072_GRID);
    for (standard, words) in [Standard::Load, Standard::Open]
        .into_iter()
        .zip(F072_STANDARDS)
    {
        props
            .collect(F072_GRID, standard, &[words.map(f32::from_bits); H_POINTS])
            .unwrap();
    }
    props.finish(F072_GRID).unwrap();
    let mut terms = [[0.0; 2]; TERM_COUNT];
    props.terms_at(0, &mut terms).unwrap();
    assert_eq!(terms.map(|term| term.map(f32::to_bits)), F072_OPEN_ONLY);
    props.calibration_status = 0x1f1; // Solved terms with apply, as in the fixture.
    for (row, samples) in props.calibration_data.iter_mut().enumerate() {
        for (i, sample) in samples.iter_mut().enumerate() {
            let (row, squared) = (row as i32, (i * i) as i32);
            *sample = [
                (13 * row + squared - 11) as f32 / 1024.0,
                (7 * row - 3 * squared) as f32 / 2048.0,
            ];
        }
    }
    for (hz, expected) in [(20_050, F072_BELOW_HARMONIC), (20_201, F072_ABOVE_HARMONIC)] {
        props
            .interpolate(hz, &|hz| u32::from(hz > 20_200), &mut terms)
            .unwrap();
        assert_eq!(terms.map(|term| term.map(f32::to_bits)), expected);
    }
}

#[test]
fn invalid_calibration_grid_cannot_index_samples() {
    let mut cal = Properties::<H4_POINTS>::default();
    cal.power = 2;
    let mut output = [[0.0; 2]; TERM_COUNT];
    assert!(cal.terms_at(0, &mut output).is_err());
    assert!(cal.interpolate(0, &|_| 0, &mut output).is_err());
    assert!(cal.defaults().is_err());
    for grid in [
        Grid {
            start: 0,
            stop: 10,
            points: H4_POINTS as u16 + 1,
        },
        Grid {
            start: 10,
            stop: 0,
            points: 21,
        },
    ] {
        assert!(
            cal.collect(grid, Standard::Short, &[[0.0; 2]; H4_POINTS])
                .is_err()
        );
        assert_eq!(cal.calibration_status, 0);
        assert_eq!(cal.calibration_power, 0);
    }
}

fn cal_points_recall_bounds_match_c<const POINTS: usize>(target: &str, layout: Layout<POINTS>) {
    let crate_dir = Path::new(env!("CARGO_MANIFEST_DIR"));
    let oracle_out = compile_oracle_source(
        "cal-recall",
        &crate_dir.join("tests/t05_cal_recall_oracle.c"),
        target,
        |baseline, output_dir| {
            let source = extract_main_c_definitions(baseline, &["static void cal_interpolate("]);
            fs::write(output_dir.join("cal-interpolate.inc"), source).unwrap();
        },
    );
    let mut c = oracle_out.as_slice();
    let frequencies = [0, 10_000, 15_000, 20_050, 20_201, 25_000, 30_657, 40_000];
    let mut flash = TestFlash::new(layout);
    let mut storage = Storage::new(layout);
    let slot0_addr = layout.slot_address(0).unwrap();
    let slot0_off = flash.offset(slot0_addr);

    // Accepted boundary counts (2 and POINTS): load C-saved flash images and
    // compare recalled record and cal_interpolate outputs directly against C.
    for count in [2u16, POINTS as u16] {
        let (saved_image, rest) = c.split_at(Properties::<POINTS>::SIZE);
        let (recalled_c, rest) = rest.split_at(Properties::<POINTS>::SIZE);
        c = rest;
        flash.bytes[slot0_off..slot0_off + Properties::<POINTS>::SIZE].copy_from_slice(saved_image);
        let mut live = Properties::<POINTS>::default();
        assert_eq!(
            storage.recall_slot(&flash, 0, &mut live),
            Ok(Recall::Loaded),
            "{target} cal_points={count}"
        );
        assert_eq!(storage.last_slot(), Some(0));
        assert_eq!(live.calibration_points, count);
        assert_eq!(live.encode(), recalled_c, "{target} cal_points={count}");
        for frequency in frequencies {
            let mut terms = [[0.0; 2]; TERM_COUNT];
            live.interpolate(frequency, &|hz| u32::from(hz > 20_200), &mut terms)
                .unwrap();
            for term in terms {
                samples_match(term, &mut c, count);
            }
        }
    }
    assert!(c.is_empty());
}

fn cal_points_out_of_range_contract<const POINTS: usize>(layout: Layout<POINTS>) {
    let mut flash = TestFlash::new(layout);
    let mut storage = Storage::new(layout);

    // Contract (compat-cal-points-recall, VERIFICATION.md §3.7): counts 0, 1,
    // and POINTS + 1 with a valid checksum and sweep_points are rejected identically
    // to a bad checksum (slot detached, live properties unchanged).
    let mut live = Properties::<POINTS>::default();
    live.sweep_start = 123_456;
    live.sweep_points = 51;
    live.calibration_points = 21;
    live.calibration_data[4][POINTS - 1] = [13.5, -2.25];
    let sentinel = live.encode().to_vec();

    let mut stored = Properties::<POINTS>::default();
    stored.sweep_points = 21;
    for bad in [0u16, 1, POINTS as u16 + 1] {
        stored.calibration_points = bad;
        storage.save_slot(&mut flash, 0, &mut stored).unwrap();
        assert_eq!(storage.last_slot(), Some(0));
        assert_eq!(
            storage.recall_slot(&flash, 0, &mut live),
            Err(Error::Image(ImageError::CalibrationPoints)),
            "POINTS={POINTS} cal_points={bad}"
        );
        assert_eq!(storage.last_slot(), None);
        assert_eq!(live.encode(), sentinel.as_slice());
    }
}

#[test]
fn h_cal_points_recall_bounds_match_c() {
    // matrix: P-PROPS H [query,set,effect]
    // matrix: P-SLOTS H [query,set,effect]
    // matrix: P-CHECKSUM H [query,set,effect]
    // matrix: UI-CAL H [query,set,effect]
    cal_points_recall_bounds_match_c("F072", H);
}

#[test]
fn h_cal_points_out_of_range_contract() {
    // matrix: P-PROPS H [error]
    // matrix: P-SLOTS H [error]
    // matrix: P-CHECKSUM H [error]
    // matrix: UI-CAL H [error]
    cal_points_out_of_range_contract(H);
}

#[test]
fn h4_cal_points_recall_bounds_match_c() {
    // matrix: P-PROPS H4 [query,set,effect]
    // matrix: P-SLOTS H4 [query,set,effect]
    // matrix: P-CHECKSUM H4 [query,set,effect]
    // matrix: UI-CAL H4 [query,set,effect]
    cal_points_recall_bounds_match_c("F303", H4);
}

#[test]
fn h4_cal_points_out_of_range_contract() {
    // matrix: P-PROPS H4 [error]
    // matrix: P-SLOTS H4 [error]
    // matrix: P-CHECKSUM H4 [error]
    // matrix: UI-CAL H4 [error]
    cal_points_out_of_range_contract(H4);
}
