//! Author differential checks against code compiled directly from C sources.

use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

use vna_core::cal::{
    APPLY, Calibration, ENHANCED_RESPONSE, Grid, Sample, Standard, TERM_COUNT, can_apply,
    correct_reflection, correct_transmission,
};
use vna_core::storage::{
    CONFIG_SIZE, Config, Error, Flash, H, H_POINTS, H4, H4_POINTS, ImageError, Layout,
    NO_SAVE_SLOT, PAGE_SIZE, Properties, Recall, Storage, checksum_step,
};

fn compile_oracle(module: &str, target: &str, sources: impl FnOnce(&Path, &Path)) -> Vec<u8> {
    let crate_dir = Path::new(env!("CARGO_MANIFEST_DIR"));
    let repo = crate_dir.join("../../..");
    let test_binary = std::env::current_exe().unwrap();
    let output_dir = test_binary.parent().unwrap();
    let scratch = output_dir.join(format!("t05-{module}-{target}-{}", std::process::id()));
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
        .arg(crate_dir.join("src").join(module).join("oracle.c"))
        .arg("-o")
        .arg(&executable);
    if target == "F303" {
        compiler.arg("-DNANOVNA_F303");
    }
    let compiled = compiler.output().unwrap();
    assert!(
        compiled.status.success(),
        "C {module} oracle did not compile: {}",
        String::from_utf8_lossy(&compiled.stderr)
    );
    let run = Command::new(executable).output().unwrap();
    assert!(
        run.status.success(),
        "C {module} oracle failed: {}",
        String::from_utf8_lossy(&run.stderr)
    );
    run.stdout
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
    flash_images_match_c("F072", H);
}

#[test]
fn h4_flash_images_match_c() {
    flash_images_match_c("F303", H4);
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
    let config = Config::decode(config_bytes).unwrap();
    assert_eq!(config.harmonic_threshold, 310_000_000);
    assert_eq!(config.if_frequency, -5_000);
    assert_eq!(config.palette[31], 0x9a12);
    let mut props = Properties::<POINTS>::default();
    props.decode_into(slot_bytes).unwrap();
    assert_eq!(props.sweep.points, 21);
    assert_eq!(usize::from(props.calibration.grid.points), POINTS);
    assert_eq!(props.calibration.status, vna_core::cal::OPEN | APPLY);
    assert_eq!(props.traces[3].scale, -6.75);
    assert_eq!(props.markers[6].frequency, 300_000_000);
    assert_eq!(
        props.calibration.data[4][POINTS - 1][1].to_bits(),
        0x8000_0000
    );

    let mut reencoded = vec![0; Properties::<POINTS>::SIZE];
    props.encode(&mut reencoded).unwrap();
    assert_eq!(reencoded, slot_bytes);
    let mut reencoded_config = [0; CONFIG_SIZE];
    config.encode(&mut reencoded_config).unwrap();
    assert_eq!(reencoded_config, config_bytes);

    let mut flash = TestFlash::new(layout);
    let mut storage = Storage::new(layout);
    let slot = layout.slots() - 1;
    let address = layout.slot_address(slot).unwrap();
    storage.save_config(&mut flash, &config).unwrap();
    storage.save_slot(&mut flash, slot, &props).unwrap();
    assert_eq!(flash.read(address, slot_bytes.len()).unwrap(), slot_bytes);
    assert_eq!(
        flash.read(layout.config_address(), CONFIG_SIZE).unwrap(),
        config_bytes
    );
    assert_eq!(
        storage.recall_config(&flash).unwrap().harmonic_threshold,
        300_000_110
    );
    assert_eq!(
        storage.recall_slot(&flash, slot, &mut props),
        Ok(Recall::Loaded)
    );
    assert_eq!(props.calibration.status, vna_core::cal::OPEN);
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

    fn read(&self, address: u32, length: usize) -> Result<&[u8], Self::Error> {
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
    live.sweep.start = 9876;
    live.calibration.data[4][100] = [27.0, -1.0];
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
        stored.sweep.points = points;
        storage.save_slot(&mut flash, 0, &stored).unwrap();
        assert_eq!(
            storage.recall_slot(&flash, 0, &mut live),
            Err(Error::Image(ImageError::SweepPoints))
        );
    }
    stored.sweep.points = 21;
    storage.save_slot(&mut flash, 0, &stored).unwrap();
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
    assert_eq!(live.sweep.start, 9876);
    assert_eq!(live.calibration.data[4][100], [27.0, -1.0]);
    assert_eq!(storage.last_slot(), None);
}

#[test]
fn failures_invalidate_only_the_selected_slot_being_written() {
    let mut flash = TestFlash::new(H);
    let mut storage = Storage::new(H);
    let props = Properties::<H_POINTS>::default();
    assert_eq!(
        storage.save_slot(&mut flash, H.slots(), &props),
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
            storage.save_slot(&mut flash, 1, &props),
            Err(Error::Flash(failure))
        );
        assert_eq!(
            storage.save_config(&mut flash, &Config::default()),
            Err(Error::Flash(failure))
        );
        assert_eq!(storage.last_slot(), Some(0));
    }
    flash.fail = None;
    flash.corrupt_writes = true;
    assert_eq!(
        storage.save_config(&mut flash, &Config::default()),
        Err(Error::Verify)
    );
    assert_eq!(storage.save_slot(&mut flash, 0, &props), Err(Error::Verify));
    assert_eq!(storage.last_slot(), None);

    flash.corrupt_writes = false;
    storage.save_slot(&mut flash, 1, &props).unwrap();
    flash.fail = Some(FlashFailure::Erase);
    assert_eq!(
        storage.clear(&mut flash),
        Err(Error::Flash(FlashFailure::Erase))
    );
    assert_eq!(storage.last_slot(), None);
}

#[test]
fn solve_apply_and_interpolate_match_c() {
    let c = compile_oracle("cal", "F072", |repo, output_dir| {
        let main = fs::read_to_string(repo.join("main.c")).unwrap();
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
            "void\ncal_eterm_defaults(",
            "void\ncal_done(",
            "static void cal_interpolate(",
        ];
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
        fs::write(output_dir.join("cal-oracle-functions.inc"), source).unwrap();
    });
    let grid = Grid {
        start: 10_000,
        stop: 30_657,
        points: 21,
    };
    let frequencies = [0, 10_000, 11_033, 20_050, 20_201, 21_100, 30_657, 40_000];
    let mut c = c.as_slice();
    for scenario in 0..34 {
        let mut cal = Calibration::<H_POINTS> {
            grid,
            ..Calibration::default()
        };
        let mut input = core::array::from_fn::<_, TERM_COUNT, _>(|term| {
            core::array::from_fn::<_, H_POINTS, _>(|i| {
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
        cal.data = input;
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
                cal.collect(grid, standard, &input[term]).unwrap();
            }
        }
        if scenario % 2 != 0 {
            cal.status |= ENHANCED_RESPONSE;
        }
        cal.finish(grid).unwrap();
        assert_eq!(cal.status, u16::from_le_bytes(take(&mut c)));
        assert_eq!(can_apply(cal.status), cal.status & APPLY != 0);
        for samples in &cal.data {
            for &sample in samples {
                samples_match(sample, &mut c, scenario);
            }
        }
        for frequency in frequencies {
            let terms = cal
                .interpolate(frequency, |f| u32::from(f > 20_200))
                .unwrap();
            for term in terms {
                samples_match(term, &mut c, scenario);
            }
            let s11 = correct_reflection([0.25, -0.375], &terms);
            let enhanced = (cal.status & ENHANCED_RESPONSE != 0).then_some(s11);
            let s21 = correct_transmission([0.625, 0.125], &terms, enhanced);
            samples_match(s11, &mut c, scenario);
            samples_match(s21, &mut c, scenario);
        }
    }
    assert!(c.is_empty());
}

fn samples_match(actual: Sample, c: &mut &[u8], scenario: u16) {
    for value in actual {
        let expected = f32::from_bits(word(c));
        if expected.is_nan() {
            assert!(value.is_nan(), "scenario {scenario}: {value} is not NaN");
        } else {
            // Host C is compiled without the target compiler's reciprocal and
            // reassociation transforms. The F072 bit comparison belongs on target.
            assert!(
                (value - expected).abs() <= 2e-6 * expected.abs().max(1.0),
                "scenario {scenario}: {value} differs from C {expected}"
            );
        }
    }
}

#[test]
fn invalid_calibration_grid_cannot_index_samples() {
    let mut cal = Calibration::<H4_POINTS>::default();
    assert!(cal.terms_at(0).is_none());
    assert!(cal.interpolate(0, |_| 0).is_err());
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
        assert_eq!(cal.status, 0);
    }
}
