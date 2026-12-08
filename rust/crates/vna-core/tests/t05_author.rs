//! Author differential checks against code compiled directly from C sources.

use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

use vna_core::cal::{
    APPLY, ENHANCED_RESPONSE, Grid, Sample, Standard, TERM_COUNT, can_apply, correct_reflection,
    correct_transmission,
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
        let mut cal = Properties::<H_POINTS>::default();
        cal.set_calibration_grid(grid);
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
                cal.collect(grid, standard, &input[term]).unwrap();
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
            // The host oracle follows the C source and checks for functional
            // regressions. The linked F072 image supplies exact roundoff expectations.
            assert!(
                (value - expected).abs() <= 2e-6 * expected.abs().max(1.0),
                "scenario {scenario}: {value} differs from host C {expected}"
            );
        }
    }
}

#[test]
fn f072_image_calibration_roundoff() {
    // Expected words came from cal_done and the two inlined correction paths
    // in the linked cb6427c9 F072 H.elf, with all five standards present.
    let standards = [
        [0x3c93_74bc, 0xbb44_9ba6],
        [0x3f61_cac1, 0x3db8_51ec],
        [0xbf55_c28f, 0xbe0c_49ba],
        [0x3f71_6873, 0x3de9_78d5],
        [0xbc8b_4396, 0x3bc4_9ba6],
    ];
    let grid = Grid {
        start: 10_000,
        stop: 30_657,
        points: 21,
    };
    let mut props = Properties::<H_POINTS>::default();
    props.set_sweep(grid);
    for (standard, input) in [
        Standard::Load,
        Standard::Open,
        Standard::Short,
        Standard::Thru,
        Standard::Isolation,
    ]
    .into_iter()
    .zip(standards)
    {
        props
            .collect(grid, standard, &[input.map(f32::from_bits); H_POINTS])
            .unwrap();
    }
    props.finish(grid).unwrap();
    let mut terms = [[0.0; 2]; TERM_COUNT];
    props.terms_at(0, &mut terms).unwrap();
    assert_eq!(
        terms.map(|term| term.map(f32::to_bits)),
        [
            [0x3c93_74bc, 0xbb44_9ba6],
            [0x3b51_4e93, 0xbcc7_1317],
            [0x3f5b_e626, 0x3de8_db15],
            [0x3f83_aabc, 0xbded_001f],
            [0xbc8b_4396, 0x3bc4_9ba6],
        ]
    );
    let reflection = correct_reflection([0x3e9e_b852, 0xbe74_bc6a].map(f32::from_bits), &terms);
    let transmission = correct_transmission(
        [0x3f22_d0e5, 0x3c93_74bc].map(f32::from_bits),
        &terms,
        Some(reflection),
    );
    assert_eq!(reflection.map(f32::to_bits), [0x3e9b_1d77, 0xbea0_ae89]);
    assert_eq!(transmission.map(f32::to_bits), [0x3f2d_9865, 0xbd6d_a037]);
}

#[test]
fn invalid_calibration_grid_cannot_index_samples() {
    let mut cal = Properties::<H4_POINTS>::default();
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
    }
}
