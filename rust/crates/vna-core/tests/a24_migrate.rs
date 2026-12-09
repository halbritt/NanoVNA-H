//! Offline check of the move of calibration data from the C firmware to
//! storage layout A24 and back, for the four-slot trial on the F072 board
//! (owner decision of 2026-12-09, Cairn record 57469c32). No device is used.
//!
//! The path is the one a user has: the calibration file of the SD card.
//!
//! 1. The C firmware (`a24_migrate_oracle.c`: main.c, data_storage.c and the
//!    file functions of ui.c from the pinned C source) makes five calibrations
//!    and saves them in its five slots. This is the C-format fixture.
//! 2. C recalls each slot and writes it to the card (`save_cal`).
//! 3. The Rust firmware starts on the flash that C left. It reads each file
//!    (`files::calibration::load`) and saves four of them in the four A24
//!    slots (`Storage::save_slot`). The fifth stays on the card.
//! 4. After a restart it recalls each slot. The record must be the one that C
//!    itself holds after it loaded the same file, and raw samples corrected
//!    with it must agree with those that C corrects with its own record.
//! 5. Rust writes each slot to the card again, C loads the files and saves
//!    them in its slots: the C flash records must be those of step 1.
//!
//! The other tests: what the C firmware reads from the flash after the
//! return, a power failure at each flash event of the restore, files that are
//! damaged or cut, and controls that show a changed coefficient is seen.
//!
//! The test needs the split layout in `Storage`:
//!
//! ```text
//! cargo test -p vna-core --features a24-storage --test a24_migrate -- --nocapture
//! ```
//!
//! Without the feature the file holds no test. What it does not cover: a
//! device, FatFs and an SD card, and the application crate around these
//! functions (vna-app browser.rs, `impl calibration::Record`), which [`Live`]
//! follows.
#![cfg(feature = "a24-storage")]

use std::collections::BTreeMap;
use std::io::{BufRead, BufReader, Write};
use std::path::{Path, PathBuf};
use std::process::{Child, ChildStdin, ChildStdout, Command, Stdio};
use std::sync::{Mutex, MutexGuard};

use vna_core::app::{AppState, PlotHooks, SettingsHooks};
use vna_core::cal::{self, ErrorTerms, TERM_COUNT};
use vna_core::files::calibration::{self, Loaded};
use vna_core::files::{self, ClosedFile, Entry, FileSize, FileSystem, FsError, Open, OpenFile};
use vna_core::storage::{self, Config, Error, Flash, Layout, NO_SAVE_SLOT, Storage, Trace, a24};

const POINTS: usize = storage::H_POINTS;
/// `sizeof(properties_t)` of the F072 board.
const RECORD: usize = 4252;
const PAGE: usize = 2048;
const SLOTS: usize = a24::SLOTS as usize;
/// The A24 pages: two for each slot and two metadata pages.
const REGION: usize = (SLOTS * 2 + 2) * PAGE;
/// The C storage area: 32 KiB from 0x08018000.
const C_AREA: usize = 0x8000;
const C_SLOTS: usize = 5;
const C_SLOT_BYTES: usize = 0x1800;
const C_CONFIG_AT: usize = 0x7800;
/// As tests/t06_sweep.rs: the calibration arithmetic of Rust follows the
/// operation order of the F072 image, the host C program that of the source.
const TOLERANCE: f32 = 2e-6;
/// `MEASURE_END`, nanovna.h:1014, in the default builds.
const MEASURE_END: u8 = 8;
/// More lines than a test exchanges with the oracle.
const LINE_LIMIT: usize = 2000;

// ---------------------------------------------------------------- C side

fn c_baseline() -> PathBuf {
    let helper = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../checks/c-baseline");
    let printed = Command::new(&helper).output().unwrap();
    assert!(
        printed.status.success(),
        "{} failed: {}",
        helper.display(),
        String::from_utf8_lossy(&printed.stderr)
    );
    PathBuf::from(String::from_utf8(printed.stdout).unwrap().trim_end())
}

/// One oracle at a time: the tests of this file do not add to the load of
/// the host.
static ONE_ORACLE: Mutex<()> = Mutex::new(());

/// The C firmware for the host, as a process that answers one line for each
/// line.
struct Oracle {
    child: Child,
    stdin: ChildStdin,
    stdout: BufReader<ChildStdout>,
    lines: usize,
    directory: PathBuf,
    _one: MutexGuard<'static, ()>,
}

/// The answer to one operation: its number, its bytes and its text.
struct Answer {
    number: i64,
    bytes: Vec<u8>,
    text: String,
}

impl Oracle {
    fn start(tag: &str) -> Self {
        let one = ONE_ORACLE
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        let crate_dir = Path::new(env!("CARGO_MANIFEST_DIR"));
        let baseline = c_baseline();
        let directory = std::env::current_exe()
            .unwrap()
            .parent()
            .unwrap()
            .join(format!("a24-migrate-{tag}-{}", std::process::id()));
        std::fs::create_dir_all(&directory).unwrap();
        // save_cal, sanitize_loaded_props and load_cal: one block of ui.c.
        let ui = std::fs::read_to_string(baseline.join("ui.c")).unwrap();
        let (first, last) = (
            "static FILE_SAVE_CALLBACK(save_cal) {",
            "// Dump firmware to SD card as bin file image",
        );
        assert!(ui.matches(first).count() == 1 && ui.matches(last).count() == 1);
        let block = &ui[ui.find(first).unwrap()..ui.find(last).unwrap()];
        // The block ends with the comment line above the next title.
        let block = &block[..block.rfind("//=====").unwrap()];
        for name in [
            "sanitize_loaded_props(void)",
            "FILE_LOAD_CALLBACK(load_cal)",
        ] {
            assert!(block.contains(name), "{name} is not in the block of ui.c");
        }
        std::fs::write(directory.join("a24-migrate-functions.inc"), block).unwrap();
        let executable = directory.join("oracle");
        let compiled = Command::new(std::env::var_os("CC").unwrap_or_else(|| "cc".into()))
            .current_dir(&baseline)
            .args([
                "-std=c11",
                "-O2",
                "-ffp-contract=off",
                "-fshort-enums",
                "-funsigned-char",
                "-ffunction-sections",
                "-Wl,--gc-sections",
                "-Wno-int-to-pointer-cast",
                "-Itests/host/stubs",
                "-I.",
                "-INANOVNA_STM32_F072",
            ])
            .arg("-I")
            .arg(&directory)
            .arg(crate_dir.join("tests/a24_migrate_oracle.c"))
            .args(["-lm", "-o"])
            .arg(&executable)
            .output()
            .unwrap();
        assert!(
            compiled.status.success(),
            "C oracle did not compile: {}",
            String::from_utf8_lossy(&compiled.stderr)
        );
        let mut child = Command::new(&executable)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .spawn()
            .unwrap();
        let stdin = child.stdin.take().unwrap();
        let stdout = BufReader::new(child.stdout.take().unwrap());
        Self {
            child,
            stdin,
            stdout,
            lines: 0,
            directory,
            _one: one,
        }
    }

    fn call(&mut self, line: &str) -> Answer {
        self.lines += 1;
        assert!(
            self.lines <= LINE_LIMIT,
            "more than {LINE_LIMIT} oracle lines"
        );
        writeln!(self.stdin, "{line}").unwrap();
        self.stdin.flush().unwrap();
        let mut answer = String::new();
        self.stdout.read_line(&mut answer).unwrap();
        let short = &line[..line.len().min(40)];
        let mut fields = answer.trim_end().splitn(3, ' ');
        let number = fields
            .next()
            .filter(|number| !number.is_empty())
            .unwrap_or_else(|| panic!("the C oracle gave no answer to `{short}`"))
            .parse()
            .unwrap();
        Answer {
            number,
            bytes: fields.next().map(unhex).unwrap_or_default(),
            text: fields.next().unwrap_or_default().to_string(),
        }
    }

    fn op(&mut self, name: &str, a: u32, b: u32, c: u32) -> Answer {
        self.call(&format!("{name} {a} {b} {c}"))
    }

    /// An operation that gives bytes and must give the number 0.
    fn bytes(&mut self, name: &str, a: u32) -> Vec<u8> {
        let answer = self.op(name, a, 0, 0);
        assert_eq!(answer.number, 0, "{name} {a}");
        answer.bytes
    }

    /// `load_cal` of ui.c on a file. The number is 0 for a load, 1 for a load
    /// with the checksum warning and 2 for a refusal; the bytes are the
    /// properties of C after it, the text is the message of C.
    fn import(&mut self, file: &[u8]) -> Answer {
        self.call(&format!("import 0 0 0 {}", hex(file)))
    }

    /// A start of the C firmware on the 32 KiB of flash from 0x08018000:
    /// the properties that each slot gives, and the configuration.
    fn starts_on(&mut self, area: &[u8]) -> (Vec<Option<Vec<u8>>>, Option<Vec<u8>>) {
        assert_eq!(area.len(), C_AREA);
        for (index, chunk) in area.chunks(PAGE).enumerate() {
            self.call(&format!("poke {} 0 0 {}", index * PAGE, hex(chunk)));
        }
        self.op("cstart", 0, 0, 0);
        let slots = (0..C_SLOTS as u32)
            .map(|slot| {
                let answer = self.op("crecall", slot, 0, 0);
                (answer.number == 0).then_some(answer.bytes)
            })
            .collect();
        let answer = self.op("cfgrecall", 0, 0, 0);
        (slots, (answer.number == 0).then_some(answer.bytes))
    }
}

impl Drop for Oracle {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
        let _ = std::fs::remove_dir_all(&self.directory);
    }
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|byte| format!("{byte:02x}")).collect()
}

fn unhex(text: &str) -> Vec<u8> {
    assert!(
        text.len().is_multiple_of(2) && text.is_ascii(),
        "{text:.40}"
    );
    (0..text.len() / 2)
        .map(|index| u8::from_str_radix(&text[2 * index..2 * index + 2], 16).unwrap())
        .collect()
}

fn bits(value: f32) -> u32 {
    value.to_bits()
}

/// `stimulus_type`, nanovna.h:345, and the calibration steps, nanovna.h:301.
const ST_START: u32 = 0;
const ST_STOP: u32 = 1;
const LOAD: u32 = 0;
const OPEN: u32 = 1;
const SHORT: u32 = 2;
const THRU: u32 = 3;
const ISOLATION: u32 = 4;

/// What a fixture slot holds, as operations of the C firmware.
struct Fixture {
    name: &'static str,
    start: u32,
    stop: u32,
    points: u32,
    standards: &'static [u32],
    /// More operations after the calibration is done.
    after: &'static [(&'static str, u32, u32, u32)],
}

const FIXTURES: [Fixture; C_SLOTS] = [
    Fixture {
        name: "full two-port calibration, 101 points",
        start: 50_000,
        stop: 900_000_000,
        points: 101,
        standards: &[LOAD, OPEN, SHORT, THRU, ISOLATION],
        after: &[("marker", 0, 30, 0), ("marker", 1, 77, 0)],
    },
    Fixture {
        name: "no isolation, 51 points, then another sweep range (interpolated)",
        start: 1_000_000,
        stop: 30_000_000,
        points: 51,
        standards: &[LOAD, OPEN, SHORT, THRU],
        after: &[("freq", ST_STOP, 60_000_000, 0), ("power", 2, 0, 0)],
    },
    Fixture {
        name: "response calibration: open and thru only",
        start: 100_000_000,
        stop: 500_000_000,
        points: 101,
        standards: &[OPEN, THRU],
        after: &[("tscale", 0, 0x4120_0000, 0)],
    },
    Fixture {
        name: "one-port calibration, 21 points",
        start: 300_000_000,
        stop: 1_200_000_000,
        points: 21,
        standards: &[LOAD, OPEN, SHORT],
        after: &[("marker", 0, 20, 0), ("ten", 3, 0, 0)],
    },
    Fixture {
        name: "full two-port calibration with delay and offset",
        start: 10_000_000,
        stop: 200_000_000,
        points: 101,
        standards: &[LOAD, OPEN, SHORT, THRU, ISOLATION],
        after: &[],
    },
];

/// Byte offsets in `properties_t`, from the C compiler.
struct Offsets {
    sweep_points: usize,
    calibration_points: usize,
    status: usize,
    data: usize,
    checksum: usize,
}

/// The C firmware with five saved calibrations, and the card after C wrote
/// each of them to it.
struct Bench {
    c: Oracle,
    offsets: Offsets,
    /// The five C slots as the C storage code wrote them.
    records: Vec<Vec<u8>>,
    /// The C configuration record.
    config: Vec<u8>,
    /// The file that C wrote for each of its slots.
    files: Vec<Vec<u8>>,
    /// The raw samples of `apply` after C corrected them with each slot.
    corrected: Vec<Vec<[f32; 4]>>,
}

impl Bench {
    fn new(tag: &str) -> Self {
        let mut c = Oracle::start(tag);
        let sizes: Vec<usize> = c
            .bytes("sizes", 0)
            .chunks_exact(4)
            .map(|word| u32::from_le_bytes(word.try_into().unwrap()) as usize)
            .collect();
        // sizeof(properties_t), sizeof(config_t), the bytes of a C slot, the C
        // slot count, the point count of the board and the bytes that
        // clearconfig erases.
        assert_eq!(
            sizes[..6],
            [
                RECORD,
                storage::CONFIG_SIZE,
                C_SLOT_BYTES,
                C_SLOTS,
                POINTS,
                C_AREA
            ]
        );
        let offsets = Offsets {
            sweep_points: sizes[6],
            calibration_points: sizes[7],
            status: sizes[8],
            data: sizes[9],
            checksum: sizes[10],
        };
        assert_eq!(offsets.checksum, RECORD - 4);
        assert_eq!(offsets.data + 5 * POINTS * 8, offsets.checksum);

        // Step 1: the five C slots.
        let mut records = Vec::new();
        for (slot, fixture) in FIXTURES.iter().enumerate() {
            let slot = slot as u32;
            c.op("boot", 0, 0, 0);
            c.op("freq", ST_START, fixture.start, 0);
            c.op("freq", ST_STOP, fixture.stop, 0);
            c.op("points", fixture.points, 0, 0);
            for &standard in fixture.standards {
                c.op("standard", standard, 100 + slot, 0);
            }
            let status = c.op("caldone", 0, 0, 0).number as u16;
            assert!(status & cal::APPLY != 0, "{}: {status:#x}", fixture.name);
            if slot == 4 {
                c.op("edelay", 0, bits(1.25e-10), 0);
                c.op("edelay", 1, bits(-3.5e-10), 0);
                c.op("s21", bits(-6.0), 0, 0);
            }
            for &(name, a, b, c_) in fixture.after {
                c.op(name, a, b, c_);
            }
            let record = c.bytes("csave", slot);
            assert_eq!(record.len(), RECORD, "{}", fixture.name);
            records.push(record);
        }
        c.op("boot", 0, 0, 0);
        c.op("bw", 3, 0, 0);
        let config = c.bytes("cfgsave", 0);
        assert_eq!(config.len(), storage::CONFIG_SIZE);

        // Step 2: C recalls each slot and writes it to the card.
        c.op("cstart", 0, 0, 0);
        let (mut files, mut corrected) = (Vec::new(), Vec::new());
        for (slot, record) in records.iter().enumerate() {
            // A recall is a copy of the flash record.
            assert_eq!(&c.bytes("crecall", slot as u32), record, "C slot {slot}");
            let answer = c.op("apply", 40 + slot as u32, 0, 0);
            assert_eq!(answer.bytes.len(), answer.number as usize * 16);
            corrected.push(floats(&answer.bytes));
            let file = c.bytes("export", 0);
            // The file is the flash record: the export changes nothing in it.
            assert_eq!(
                file,
                *record,
                "C slot {slot}: {}",
                differences(&file, record)
            );
            files.push(file);
        }
        Self {
            c,
            offsets,
            records,
            config,
            files,
            corrected,
        }
    }

    /// The 32 KiB of flash from 0x08018000 as the C firmware left them.
    fn c_flash(&self) -> Vec<u8> {
        let mut area = vec![0xff; C_AREA];
        for (slot, record) in self.records.iter().enumerate() {
            area[slot * C_SLOT_BYTES..][..RECORD].copy_from_slice(record);
        }
        area[C_CONFIG_AT..][..self.config.len()].copy_from_slice(&self.config);
        area
    }

    /// The A24 pages of that flash.
    fn region(&self) -> Region {
        Region::new(&self.c_flash()[C_AREA - REGION..])
    }
}

// ---------------------------------------------------------------- Rust side

/// The A24 pages of the flash. A halfword can be programmed when it is
/// erased, and zero can be programmed over any value, as on the F072. With a
/// budget, power fails at that erase or halfword. An access outside these
/// pages fails the test.
#[derive(Clone)]
struct Region {
    data: Vec<u8>,
    budget: u64,
    events: u64,
    off: bool,
    /// What the erase or the halfword at which power fails leaves.
    last: Last,
    noise: u32,
    /// The events that are page erases.
    erases: Vec<u64>,
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum Last {
    /// Each bit either way.
    HalfDone,
    /// The complete erase or halfword: power fails directly after it.
    Done,
}

#[derive(Debug, PartialEq)]
struct PowerOff;

impl Region {
    fn new(data: &[u8]) -> Self {
        assert_eq!(data.len(), REGION);
        Self {
            data: data.to_vec(),
            budget: u64::MAX,
            events: 0,
            off: false,
            last: Last::HalfDone,
            noise: 0x1234_5678,
            erases: Vec::new(),
        }
    }

    fn offset(&self, address: u32, length: usize) -> usize {
        let offset = address.wrapping_sub(a24::START) as usize;
        assert!(
            address >= a24::START && offset + length <= REGION,
            "access outside the A24 pages: {address:#010x}, {length} B"
        );
        offset
    }

    fn event(&mut self) -> bool {
        self.events += 1;
        if self.budget == 0 {
            self.off = true;
            return false;
        }
        self.budget -= 1;
        true
    }

    /// Bits that an unfinished erase or program left either way.
    fn undecided(&mut self) -> u32 {
        self.noise = self
            .noise
            .wrapping_mul(1_664_525)
            .wrapping_add(1_013_904_223);
        self.noise >> 8
    }

    fn restart(&mut self) {
        self.off = false;
        self.budget = u64::MAX;
        self.events = 0;
        self.erases.clear();
    }
}

impl Flash for Region {
    type Error = PowerOff;

    fn view(&self, address: u32, length: usize) -> Result<&[u8], PowerOff> {
        let offset = self.offset(address, length);
        Ok(&self.data[offset..offset + length])
    }

    fn erase_page(&mut self, address: u32) -> Result<(), PowerOff> {
        let offset = self.offset(address, PAGE);
        assert!(offset.is_multiple_of(PAGE), "erase at {address:#010x}");
        if self.off {
            return Err(PowerOff);
        }
        self.erases.push(self.events);
        let on = self.event();
        if on || self.last == Last::Done {
            self.data[offset..offset + PAGE].fill(0xff);
        } else {
            for index in offset..offset + PAGE {
                self.data[index] |= self.undecided() as u8;
            }
        }
        if on { Ok(()) } else { Err(PowerOff) }
    }

    fn program(&mut self, address: u32, halfwords: &[u16]) -> Result<(), PowerOff> {
        let offset = self.offset(address, 2 * halfwords.len());
        assert!(offset.is_multiple_of(2), "program at {address:#010x}");
        if self.off {
            return Err(PowerOff);
        }
        for (index, &new) in halfwords.iter().enumerate() {
            let at = offset + 2 * index;
            let old = u16::from_le_bytes([self.data[at], self.data[at + 1]]);
            assert!(
                old == 0xffff || new == 0,
                "program of {new:#06x} over {old:#06x} at {at:#x}"
            );
            let on = self.event();
            let value = if on || self.last == Last::Done {
                new
            } else {
                new | (old & self.undecided() as u16)
            };
            self.data[at..at + 2].copy_from_slice(&value.to_le_bytes());
            if !on {
                return Err(PowerOff);
            }
        }
        Ok(())
    }
}

/// The SD card: files by name. Only what the calibration file needs.
#[derive(Default)]
struct Card {
    files: BTreeMap<Vec<u8>, Vec<u8>>,
}

struct Handle {
    data: Vec<u8>,
    position: usize,
}

impl OpenFile for Handle {
    fn read(&mut self, destination: &mut [u8]) -> Result<usize, FsError> {
        let left = &self.data[self.position.min(self.data.len())..];
        let count = left.len().min(destination.len());
        destination[..count].copy_from_slice(&left[..count]);
        self.position += count;
        Ok(count)
    }

    fn write(&mut self, source: &[u8]) -> Result<usize, FsError> {
        assert_eq!(self.position, self.data.len(), "the writer does not seek");
        self.data.extend_from_slice(source);
        self.position = self.data.len();
        Ok(source.len())
    }

    fn seek(&mut self, offset: u32) -> Result<(), FsError> {
        self.position = offset as usize;
        Ok(())
    }

    fn sync(&mut self) -> Result<(), FsError> {
        Ok(())
    }
}

impl FileSystem for Card {
    fn mount(&mut self) -> Result<(), FsError> {
        Ok(())
    }

    fn with_file(
        &mut self,
        name: &[u8],
        mode: Open,
        operation: &mut dyn FnMut(&mut dyn OpenFile, FileSize) -> Result<(), files::Error>,
    ) -> Result<ClosedFile, FsError> {
        let data = match mode {
            Open::Read => self.files.get(name).ok_or(FsError::NoFile)?.clone(),
            Open::Replace => Vec::new(),
        };
        let size = data.len() as FileSize;
        let mut handle = Handle { data, position: 0 };
        let io = operation(&mut handle, size);
        if mode == Open::Replace {
            self.files.insert(name.to_vec(), handle.data);
        }
        Ok(ClosedFile { io, close: Ok(()) })
    }

    fn walk_dir(
        &mut self,
        _pattern: Option<&[u8]>,
        _visit: &mut dyn FnMut(&Entry) -> bool,
    ) -> Result<(), FsError> {
        unreachable!("the calibration file functions list no directory")
    }

    fn unlink(&mut self, _name: &[u8]) -> Result<(), FsError> {
        unreachable!("the calibration file functions delete no file")
    }
}

/// The plot part of the application: nothing of it is stored.
struct Hooks;

impl PlotHooks for Hooks {
    fn update_grid(&mut self, _start: u32, _stop: u32) {}
    fn request_to_draw_marker(&mut self, _traces: &[Trace; 4], _index: u16) {}
    fn trace_defaults(&self, _kind: u8) -> (f32, f32) {
        unreachable!("no operation of this test sets a trace type")
    }
}

impl SettingsHooks<POINTS> for Hooks {
    /// plot.c:1158.
    fn set_measure_mode(&mut self, state: &mut AppState<POINTS>, mode: u8) {
        if mode < MEASURE_END {
            state.props.measurement = mode;
        }
    }
}

/// The Rust firmware after a start: the state, the slot bookkeeping and the
/// hooks. The flash and the card are outside, as they outlive a restart.
struct Device {
    app: Box<AppState<POINTS>>,
    storage: Storage<POINTS>,
    hooks: Hooks,
}

/// The live record of the calibration file functions. It follows the one of
/// the application crate (vna-app browser.rs, `impl calibration::Record`):
/// the export restores the configured sweep and seals the record; the
/// install leaves the slots and applies the properties, here with
/// `load_properties(NO_SAVE_SLOT)` as in `load_cal` of ui.c.
struct Live<'a> {
    device: &'a mut Device,
    flash: &'a Region,
}

impl calibration::Record for Live<'_> {
    fn max_points(&self) -> u16 {
        POINTS as u16
    }

    fn export(&mut self) -> &[u8] {
        let device = &mut *self.device;
        device.app.restore_sweep_grid(&mut device.hooks);
        device.app.props.encode()
    }

    fn image_mut(&mut self) -> &mut [u8] {
        self.device.app.props.file_image_mut()
    }

    fn install(&mut self) {
        let device = &mut *self.device;
        let loaded = device.app.load_properties(
            &mut device.storage,
            self.flash,
            NO_SAVE_SLOT,
            &mut device.hooks,
        );
        assert!(loaded);
    }
}

impl Device {
    fn start() -> Self {
        assert!(Layout::<POINTS>::SPLIT);
        let mut app = Box::new(AppState::zeroed());
        app.init(&Config::default());
        Self {
            app,
            storage: Storage::new(storage::H),
            hooks: Hooks,
        }
    }

    /// SD CARD, LOAD: a calibration file becomes the live properties.
    fn load_file(&mut self, flash: &Region, file: &[u8]) -> Result<Loaded, files::Error> {
        let mut handle = Handle {
            data: file.to_vec(),
            position: 0,
        };
        let mut scratch = [0; files::SCRATCH_BYTES];
        let mut live = Live {
            device: self,
            flash,
        };
        calibration::load(&mut handle, file.len() as FileSize, &mut scratch, &mut live)
    }

    /// SD CARD, SAVE CAL: the live properties as a file.
    fn save_file(&mut self, flash: &Region, card: &mut Card, name: &[u8]) -> Vec<u8> {
        let mut live = Live {
            device: self,
            flash,
        };
        calibration::save(card, name, &mut live).unwrap();
        card.files[name].clone()
    }

    /// CAL, SAVE: the live properties into a slot.
    fn save_slot(&mut self, flash: &mut Region, slot: u16) -> Result<(), Error<PowerOff>> {
        self.storage.save_slot(flash, slot, &mut self.app.props)
    }

    /// RECALL: a slot becomes the live properties.
    fn recall_slot(&mut self, flash: &Region, slot: u16) -> bool {
        self.app
            .load_properties(&mut self.storage, flash, slot, &mut self.hooks)
    }

    /// The live properties as they are in RAM.
    fn live(&mut self) -> Vec<u8> {
        self.app.props.file_image_mut().to_vec()
    }

    /// The live properties as the bytes of the C record, with the magic and
    /// the checksum of a save.
    fn record(&mut self) -> Vec<u8> {
        self.app.props.encode().to_vec()
    }

    /// The raw samples of `apply` of the oracle through the calibration of
    /// the live properties, as `sweep` applies it at each point.
    fn corrected(&self, seed: u32) -> Vec<[f32; 4]> {
        let props = &self.app.props;
        let mut state = seed.wrapping_mul(2_246_822_519).wrapping_add(1);
        let mut noise = |size: f32| {
            state = state.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
            ((state >> 8 & 0xffff) as i32 - 0x8000) as f32 * (size / 32768.0)
        };
        let mut output = Vec::new();
        for point in (0..props.sweep_points).step_by(7) {
            let raw = [noise(0.9), noise(0.9), noise(0.9), noise(0.9)];
            let status = props.calibration_status;
            if status & cal::APPLY == 0 {
                output.push(raw);
                continue;
            }
            let mut terms: ErrorTerms = [[0.0; 2]; TERM_COUNT];
            if status & cal::INTERPOLATED != 0 {
                props
                    .interpolate(self.app.frequency(point), &|_| 0, &mut terms)
                    .unwrap();
            } else {
                for (term, row) in terms.iter_mut().zip(&props.calibration_data) {
                    *term = row[usize::from(point)];
                }
            }
            let s11 = cal::correct_reflection([raw[0], raw[1]], &terms);
            let enhanced = status & cal::ENHANCED_RESPONSE != 0;
            let s21 = cal::correct_transmission([raw[2], raw[3]], &terms, enhanced.then_some(s11));
            output.push([s11[0], s11[1], s21[0], s21[1]]);
        }
        output
    }
}

fn floats(bytes: &[u8]) -> Vec<[f32; 4]> {
    bytes
        .chunks_exact(16)
        .map(|sample| {
            core::array::from_fn(|index| {
                f32::from_le_bytes(sample[4 * index..4 * index + 4].try_into().unwrap())
            })
        })
        .collect()
}

/// The byte ranges in which two records differ, as text.
fn differences(a: &[u8], b: &[u8]) -> String {
    if a.len() != b.len() {
        return format!("{} B and {} B", a.len(), b.len());
    }
    let mut ranges: Vec<(usize, usize)> = Vec::new();
    for index in (0..a.len()).filter(|&index| a[index] != b[index]) {
        match ranges.last_mut() {
            Some((_, end)) if *end + 4 >= index => *end = index,
            _ => ranges.push((index, index)),
        }
    }
    ranges
        .iter()
        .map(|(start, end)| format!("{start}..={end}"))
        .collect::<Vec<_>>()
        .join(", ")
}

/// Corrected samples of Rust against those of C: how many complex values are
/// equal bit for bit, how many are within [`TOLERANCE`], and the largest
/// difference of these. A value outside the tolerance is an error.
fn compare_corrected(rust: &[[f32; 4]], c: &[[f32; 4]]) -> Result<(usize, usize, f32), String> {
    if rust.len() != c.len() || rust.len() < 3 {
        return Err(format!("{} and {} samples", rust.len(), c.len()));
    }
    let (mut exact, mut near, mut worst) = (0, 0, 0f32);
    for (index, (rust, c)) in rust.iter().zip(c).enumerate() {
        for part in [0, 2] {
            let (rust, c) = (&rust[part..part + 2], &c[part..part + 2]);
            if rust[0].to_bits() == c[0].to_bits() && rust[1].to_bits() == c[1].to_bits() {
                exact += 1;
                continue;
            }
            let size = c[0].abs().max(c[1].abs()).max(1.0);
            let difference = (rust[0] - c[0]).abs().max((rust[1] - c[1]).abs()) / size;
            // A NaN is not within the tolerance.
            if !matches!(
                difference.partial_cmp(&TOLERANCE),
                Some(core::cmp::Ordering::Less | core::cmp::Ordering::Equal)
            ) {
                return Err(format!(
                    "sample {index}, channel {}: C {c:?}, Rust {rust:?}",
                    part / 2
                ));
            }
            near += 1;
            worst = worst.max(difference);
        }
    }
    Ok((exact, near, worst))
}

/// SD CARD, LOAD of a file and CAL, SAVE into a slot, as a user does it.
fn restore(device: &mut Device, flash: &mut Region, file: &[u8], slot: u16) {
    assert_eq!(device.load_file(flash, file), Ok(Loaded::Clean));
    device.save_slot(flash, slot).unwrap();
}

#[test]
fn calibration_data_moves_from_c_to_four_a24_slots_and_back() {
    let mut bench = Bench::new("move");

    // Each file as C itself holds it after a load, and the record that C then
    // saves: the reference for what Rust must hold and store.
    let (mut c_loaded, mut c_saved) = (Vec::new(), Vec::new());
    bench.c.op("erase", 0, 0, 0);
    for (slot, file) in bench.files.iter().enumerate() {
        let answer = bench.c.import(file);
        assert_eq!(answer.number, 0, "C refuses its own file of slot {slot}");
        c_loaded.push(answer.bytes);
        c_saved.push(bench.c.bytes("csave", slot as u32));
    }

    // The first start of the Rust firmware on the flash that C left: no slot
    // and no configuration.
    {
        let flash = bench.region();
        let mut device = Device::start();
        for slot in 0..a24::SLOTS {
            assert!(!device.recall_slot(&flash, slot), "slot {slot}");
            assert_eq!(device.storage.slot_label(&flash, slot), None);
        }
        let mut settings = Config::default();
        assert!(device.storage.recall_config(&flash, &mut settings).is_err());
    }

    let (mut exact, mut near, mut worst) = (0, 0, 0f32);
    // Each choice of the four slots that move. The other stays on the card.
    for left_on_card in 0..C_SLOTS {
        let choice: Vec<usize> = (0..C_SLOTS).filter(|&slot| slot != left_on_card).collect();
        assert_eq!(choice.len(), SLOTS);

        // Step 3.
        let mut flash = bench.region();
        let mut device = Device::start();
        for (slot, &from) in choice.iter().enumerate() {
            assert_eq!(
                device.load_file(&flash, &bench.files[from]),
                Ok(Loaded::Clean),
                "file of C slot {from}"
            );
            // The live properties are those of C after the same load.
            let live = device.live();
            assert_eq!(
                live,
                c_loaded[from],
                "file of C slot {from}: {}",
                differences(&live, &c_loaded[from])
            );
            assert_eq!(device.storage.last_slot(), None);
            device.save_slot(&mut flash, slot as u16).unwrap();
            assert_eq!(device.storage.last_slot(), Some(slot as u16));
        }

        // The fifth C slot: its file loads, but there is no fifth slot to
        // save it in. The refused save changes nothing.
        assert_eq!(
            device.load_file(&flash, &bench.files[left_on_card]),
            Ok(Loaded::Clean)
        );
        assert_eq!(device.live(), c_loaded[left_on_card]);
        let before = (flash.data.clone(), device.live());
        assert_eq!(
            device.save_slot(&mut flash, a24::SLOTS),
            Err(Error::InvalidSlot)
        );
        assert!(before == (flash.data.clone(), device.live()));

        // Step 4. A restart, then each slot.
        let mut device = Device::start();
        for (slot, &from) in choice.iter().enumerate() {
            assert!(device.recall_slot(&flash, slot as u16), "slot {slot}");
            let record = device.record();
            // The record that C saves after it loaded the same file.
            assert_eq!(
                record,
                c_saved[from],
                "slot {slot}: {}",
                differences(&record, &c_saved[from])
            );
            // And the record of the C fixture, byte for byte.
            assert_eq!(
                record,
                bench.records[from],
                "slot {slot}: {}",
                differences(&record, &bench.records[from])
            );
            let props = &device.app.props;
            assert_eq!(
                device.storage.slot_label(&flash, slot as u16),
                Some([props.sweep_start, props.sweep_stop])
            );
            assert_eq!(props.calibration_points as u32, FIXTURES[from].points);
            // The calibration in use: raw samples corrected by Rust with the
            // migrated record against C with its own record.
            let rust = device.corrected(40 + from as u32);
            let (equal, close, largest) = compare_corrected(&rust, &bench.corrected[from])
                .unwrap_or_else(|error| panic!("slot {slot} from C slot {from}: {error}"));
            exact += equal;
            near += close;
            worst = worst.max(largest);
        }

        // Step 5. Back to the C firmware: Rust writes each slot to the card,
        // C loads the file and saves it in the slot it came from.
        let mut card = Card::default();
        bench.c.op("erase", 0, 0, 0);
        for (slot, &from) in choice.iter().enumerate() {
            assert!(device.recall_slot(&flash, slot as u16));
            let name = format!("BACK{from}.CAL").into_bytes();
            let file = device.save_file(&flash, &mut card, &name);
            // The file is the one that C wrote before the move.
            assert_eq!(
                file,
                bench.files[from],
                "slot {slot}: {}",
                differences(&file, &bench.files[from])
            );
            let answer = bench.c.import(&file);
            assert_eq!(answer.number, 0, "C refuses the file of slot {slot}");
            assert_eq!(bench.c.bytes("csave", from as u32), bench.records[from]);
        }
        // The fifth comes back from the file that C wrote before the move.
        assert_eq!(bench.c.import(&bench.files[left_on_card]).number, 0);
        assert_eq!(
            bench.c.bytes("csave", left_on_card as u32),
            bench.records[left_on_card]
        );
        // After a start, C reads all five from its flash.
        bench.c.op("cstart", 0, 0, 0);
        for (slot, record) in bench.records.iter().enumerate() {
            assert_eq!(&bench.c.bytes("crecall", slot as u32), record);
        }
    }
    println!(
        "corrected values: {exact} equal to C bit for bit, {near} within {TOLERANCE:e} \
         (largest difference {worst:e})"
    );
    assert!(exact + near >= 4 * 80);
}

/// The values that the test sets in the configuration.
fn settings() -> Config {
    Config {
        touch_calibration: [361, 588, 3711, 3438],
        dac: 1922,
        battery_offset: 420,
        brightness: 70,
        ..Config::default()
    }
}

fn settings_of(config: &Config) -> ([i16; 4], u16, u16, u8) {
    (
        config.touch_calibration,
        config.dac,
        config.battery_offset,
        config.brightness,
    )
}

/// The C firmware starts on the flash below the first slot and the A24
/// pages: which C slots it takes as valid, and whether it takes the
/// configuration. A C record must be valid for C where no byte of it
/// changed, and only there: C takes no A24 data for a record.
fn c_view(bench: &mut Bench, below: &[u8], flash: &Region, name: &str) -> (Vec<bool>, bool) {
    let now = [below, &flash.data[..]].concat();
    let (slots, config) = bench.c.starts_on(&now);
    for (slot, found) in slots.iter().enumerate() {
        let record = &bench.records[slot];
        let unchanged = now[slot * C_SLOT_BYTES..][..RECORD] == record[..];
        assert_eq!(found.is_some(), unchanged, "{name}: C slot {slot}");
        if let Some(found) = found {
            assert_eq!(found, record, "{name}: C slot {slot}");
        }
    }
    let unchanged = now[C_CONFIG_AT..][..bench.config.len()] == bench.config[..];
    assert_eq!(config.is_some(), unchanged, "{name}: configuration");
    if let Some(config) = &config {
        assert_eq!(config, &bench.config, "{name}");
    }
    let valid: Vec<bool> = slots.iter().map(Option::is_some).collect();
    println!(
        "{name}: C slots valid {valid:?}, C configuration valid {}",
        config.is_some()
    );
    (valid, config.is_some())
}

/// What the C firmware finds in the flash when it is programmed again after
/// the Rust firmware used layout A24.
#[test]
fn the_c_firmware_reads_only_its_unchanged_records_after_the_return() {
    let mut bench = Bench::new("return");
    let area = bench.c_flash();
    let first_slot = C_AREA - REGION;
    // The Rust image is programmed below the first slot. Its end in the 12 KiB
    // from 0x08018000: bytes of the image take the place of the C records.
    let image_to = |end: usize| {
        let mut below = area[..first_slot].to_vec();
        let mut state = 0x9e37_79b9u32;
        for byte in &mut below[..end] {
            state = state.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
            *byte = (state >> 24) as u8;
        }
        below
    };
    let untouched = image_to(0);

    let mut flash = bench.region();
    let mut device = Device::start();
    // Before the first save all is as C left it.
    assert_eq!(
        c_view(
            &mut bench,
            &untouched,
            &flash,
            "Rust started, nothing saved"
        ),
        (vec![true; 5], true)
    );
    // The first save erases the two pages of its slot and the first metadata
    // page, which holds the end of C slot 4.
    restore(&mut device, &mut flash, &bench.files[0], 0);
    assert_eq!(
        c_view(&mut bench, &untouched, &flash, "one slot saved"),
        (vec![true, true, false, true, false], true)
    );
    for (slot, from) in [(1, 1), (2, 2), (3, 4)] {
        restore(&mut device, &mut flash, &bench.files[from], slot);
    }
    device
        .storage
        .save_config(&mut flash, &mut settings())
        .unwrap();
    // C slots 0 and 1 end below the first slot: no storage operation of
    // layout A24 changes them. They stay as they were before the move.
    let name = "four slots and the configuration saved";
    assert_eq!(
        c_view(&mut bench, &untouched, &flash, name),
        (vec![true, true, false, false, false], false)
    );
    let name = "the same, the image ends at 0x08019000";
    assert_eq!(
        c_view(&mut bench, &image_to(0x1000), &flash, name),
        (vec![false, true, false, false, false], false)
    );
    let name = "the same, the image ends at 0x0801B000";
    assert_eq!(
        c_view(&mut bench, &image_to(first_slot), &flash, name),
        (vec![false; 5], false)
    );
    // clearconfig in the Rust firmware does not reach below the first slot.
    device.storage.clear(&mut flash).unwrap();
    let name = "after clearconfig in the Rust firmware";
    assert_eq!(
        c_view(&mut bench, &untouched, &flash, name),
        (vec![true, true, false, false, false], false)
    );
    // clearconfig in the C firmware after the return erases all of it.
    assert_eq!(bench.c.op("cclear", 0, 0, 0).number, 0);
    bench.c.op("cstart", 0, 0, 0);
    for slot in 0..C_SLOTS as u32 {
        assert_ne!(bench.c.op("crecall", slot, 0, 0).number, 0);
    }
    assert_ne!(bench.c.op("cfgrecall", 0, 0, 0).number, 0);
}

/// One step of the restore.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Step {
    /// A file of a C slot into an A24 slot.
    Slot { slot: u16, file: usize },
    /// The configuration, which the user set again by hand.
    Settings,
}

/// The restore of the test, with the configuration between the slots, and at
/// the end a slot that takes another file.
const STEPS: [Step; 6] = [
    Step::Slot { slot: 0, file: 0 },
    Step::Slot { slot: 1, file: 1 },
    Step::Settings,
    Step::Slot { slot: 2, file: 2 },
    Step::Slot { slot: 3, file: 4 },
    Step::Slot { slot: 1, file: 3 },
];

/// What the flash holds: the file of each slot, and whether the
/// configuration was saved.
#[derive(Clone, Copy, Default)]
struct Held {
    slots: [Option<usize>; SLOTS],
    settings: bool,
}

impl Held {
    fn after(mut self, step: Step) -> Self {
        match step {
            Step::Slot { slot, file } => self.slots[usize::from(slot)] = Some(file),
            Step::Settings => self.settings = true,
        }
        self
    }
}

/// What a step that was cut left in its own slot or configuration.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Target {
    Absent,
    Old,
    New,
}

fn perform(
    device: &mut Device,
    flash: &mut Region,
    files: &[Vec<u8>],
    step: Step,
) -> Result<(), Error<PowerOff>> {
    match step {
        Step::Slot { slot, file } => {
            assert_eq!(device.load_file(flash, &files[file]), Ok(Loaded::Clean));
            device.save_slot(flash, slot)
        }
        Step::Settings => device.storage.save_config(flash, &mut settings()),
    }
}

/// After a start: every slot and the configuration against what was there
/// before the step. Only the target of the step may differ: it is absent,
/// the old content or the new one. Anything else is an error.
fn inspect(
    flash: &Region,
    records: &[Vec<u8>],
    before: &Held,
    step: Step,
) -> Result<Target, String> {
    let mut device = Device::start();
    let mut target = None;
    for slot in 0..a24::SLOTS {
        let found = device.recall_slot(flash, slot).then(|| device.record());
        let old = before.slots[usize::from(slot)].map(|file| &records[file]);
        match step {
            Step::Slot { slot: to, file } if to == slot => {
                target = Some(match &found {
                    None => Target::Absent,
                    Some(record) if record == &records[file] => Target::New,
                    Some(record) if Some(record) == old => Target::Old,
                    Some(_) => return Err(format!("slot {slot} holds a record nobody saved")),
                });
            }
            _ if found.as_ref() != old => {
                let state = if found.is_some() { "changed" } else { "lost" };
                return Err(format!("slot {slot} is {state}"));
            }
            _ => {}
        }
    }
    let mut config = Config::default();
    let found = device
        .storage
        .recall_config(flash, &mut config)
        .is_ok()
        .then(|| settings_of(&config));
    let new = settings_of(&settings());
    if step == Step::Settings {
        target = Some(match found {
            None => Target::Absent,
            Some(found) if found == new => Target::New,
            Some(_) => return Err("the configuration holds values nobody saved".into()),
        });
    } else if found != before.settings.then_some(new) {
        return Err("the configuration is lost or changed".into());
    }
    Ok(target.unwrap())
}

/// The flash events of a step at which power fails. With `A24_CUTS=all` in
/// the environment: each of them. Without: the first and the last 24, each
/// page erase with the event before and after it, and every 29th.
fn cut_points(events: u64, erases: &[u64]) -> Vec<u64> {
    let all = std::env::var("A24_CUTS").is_ok_and(|depth| depth == "all");
    (0..events)
        .filter(|&cut| {
            all || cut < 24
                || cut + 24 >= events
                || cut % 29 == 0
                || erases.iter().any(|&erase| cut.abs_diff(erase) <= 1)
        })
        .collect()
}

/// Power fails at flash events of each step of the restore ([`cut_points`]),
/// once with that erase or halfword half done and once directly after it.
/// After the start that follows, the other slots and the configuration are
/// as before, the slot of the step is absent or complete, and the step can be
/// done again from the file on the card.
#[test]
fn a_power_failure_in_the_restore_loses_no_other_slot() {
    let bench = Bench::new("cut");
    let (files, records) = (&bench.files, &bench.records);
    let mut done = bench.region();
    let mut held = Held::default();
    let mut total = 0;
    for step in STEPS {
        let mut complete = done.clone();
        perform(&mut Device::start(), &mut complete, files, step).unwrap();
        let events = complete.events;
        assert!((40..20_000).contains(&events), "{step:?}: {events} events");
        assert_eq!(inspect(&complete, records, &held, step), Ok(Target::New));
        let cuts = cut_points(events, &complete.erases);
        assert!(!complete.erases.is_empty() && cuts.len() >= 48);
        let mut outcomes = [0; 3];
        for (cut, last) in cuts
            .iter()
            .flat_map(|&cut| [(cut, Last::HalfDone), (cut, Last::Done)])
        {
            let mut flash = done.clone();
            (flash.budget, flash.last) = (cut, last);
            let result = perform(&mut Device::start(), &mut flash, files, step);
            assert!(
                result == Err(Error::Flash(PowerOff)) && flash.off,
                "{step:?} cut at event {cut} of {events}: {result:?}"
            );
            flash.restart();
            let target = inspect(&flash, records, &held, step).unwrap_or_else(|error| {
                panic!("{step:?} cut at event {cut} of {events}, {last:?}: {error}")
            });
            outcomes[target as usize] += 1;
            // The step is complete with its last halfword, and not before.
            let complete = cut + 1 == events && last == Last::Done;
            assert_eq!(
                target == Target::New,
                complete,
                "{step:?} cut at event {cut} of {events}, {last:?}"
            );
            // The file is still on the card: the same step again.
            perform(&mut Device::start(), &mut flash, files, step)
                .unwrap_or_else(|error| panic!("{step:?} again after event {cut}: {error:?}"));
            assert_eq!(
                inspect(&flash, records, &held, step),
                Ok(Target::New),
                "{step:?} again after a cut at event {cut} of {events}"
            );
        }
        println!(
            "{step:?}: {events} flash events with {} page erases, 2 power failures at each of {}: \
             target absent {}, old {}, new {}",
            complete.erases.len(),
            cuts.len(),
            outcomes[0],
            outcomes[1],
            outcomes[2]
        );
        total += 2 * cuts.len();
        done = complete;
        done.restart();
        held = held.after(step);
    }
    println!("{total} power failures in {} steps", STEPS.len());
}

/// The check of the test above fails when a power failure changes a byte of
/// another slot or of the metadata page in use.
#[test]
fn control_damage_to_another_slot_or_the_metadata_is_seen() {
    let bench = Bench::new("control-cut");
    let (files, records) = (&bench.files, &bench.records);
    let mut done = bench.region();
    let mut held = Held::default();
    for step in &STEPS[..3] {
        perform(&mut Device::start(), &mut done, files, *step).unwrap();
        held = held.after(*step);
    }
    done.restart();
    let step = STEPS[3];
    let mut flash = done.clone();
    flash.budget = 300;
    assert!(perform(&mut Device::start(), &mut flash, files, step).is_err());
    flash.restart();
    assert_eq!(inspect(&flash, records, &held, step), Ok(Target::Absent));

    // One bit in the coefficients of slot 0.
    let mut damaged = flash.clone();
    damaged.data[1000] ^= 0x10;
    assert_eq!(
        inspect(&damaged, records, &held, step),
        Err("slot 0 is lost".into())
    );
    // One bit in each metadata page: in the page in use, all is lost.
    let seen = (REGION - 2 * PAGE..REGION)
        .step_by(PAGE)
        .filter(|&page| {
            let mut damaged = flash.clone();
            damaged.data[page + 40] ^= 0x10;
            inspect(&damaged, records, &held, step).is_err()
        })
        .count();
    assert!(seen >= 1, "a changed metadata page was not seen");
}

struct Rng(u64);

impl Rng {
    fn next(&mut self) -> u64 {
        self.0 ^= self.0 >> 12;
        self.0 ^= self.0 << 25;
        self.0 ^= self.0 >> 27;
        self.0.wrapping_mul(0x2545_f491_4f6c_dd1d)
    }

    fn below(&mut self, limit: usize) -> usize {
        (self.next() % limit as u64) as usize
    }
}

/// Files that are damaged, or cut when power failed while they were
/// written: Rust takes or refuses each as C does, with the same properties
/// after it, and a file that both take gives the same record in a slot.
#[test]
fn damaged_and_cut_files_load_as_in_c() {
    let mut bench = Bench::new("files");
    let base = bench.files[0].clone();
    let with = |at: usize, bytes: &[u8]| {
        let mut file = base.clone();
        file[at..at + bytes.len()].copy_from_slice(bytes);
        file
    };
    let flipped = |at: usize, mask: u8| with(at, &[base[at] ^ mask]);
    let offsets = &bench.offsets;
    // The name, the file and the answer of C that the case is made for.
    let mut cases: Vec<(String, Vec<u8>, i64)> = [
        ("the file as C wrote it", base.clone(), 0),
        (
            "one bit of a coefficient",
            flipped(offsets.data + 1001, 0x04),
            1,
        ),
        (
            "one bit of the checksum",
            flipped(offsets.checksum, 0x01),
            1,
        ),
        ("one bit of the magic", flipped(0, 0x01), 2),
        ("20 sweep points", with(offsets.sweep_points, &[20, 0]), 2),
        ("102 sweep points", with(offsets.sweep_points, &[102, 0]), 2),
        (
            "20 calibration points",
            with(offsets.calibration_points, &[20, 0]),
            2,
        ),
        (
            "102 calibration points",
            with(offsets.calibration_points, &[102, 0]),
            2,
        ),
        (
            "apply without error terms",
            with(offsets.status, &[0x00, 0x01]),
            1,
        ),
        (
            "apply with two error terms",
            with(offsets.status, &[0x03, 0x01]),
            1,
        ),
        ("one byte more", [&base[..], &[0]].concat(), 2),
    ]
    .into_iter()
    .map(|(name, file, answer)| (name.to_string(), file, answer))
    .collect();
    for length in [0, 1, 63, 64, 2048, RECORD - 1] {
        cases.push((format!("cut after {length} B"), base[..length].to_vec(), 2));
    }
    // Changed bytes in front of the coefficients: the sweep, the traces, the
    // markers and the other settings of the record.
    let mut rng = Rng(0x00a2_4f11_e5c3);
    for case in 0..48 {
        let mut file = bench.files[case % C_SLOTS].clone();
        for _ in 0..1 + rng.below(3) {
            file[4 + rng.below(offsets.data - 4)] = rng.next() as u8;
        }
        cases.push((format!("changed bytes, case {case}"), file, -1));
    }

    let c_base = bench.c.import(&base);
    assert_eq!(c_base.number, 0);
    let mut counts = [0; 3];
    for (name, file, expected) in &cases {
        // C: the good file, then the case.
        assert_eq!(bench.c.import(&base).bytes, c_base.bytes);
        let c = bench.c.import(file);
        if *expected >= 0 {
            assert_eq!(c.number, *expected, "{name}: C says `{}`", c.text);
        }
        counts[c.number as usize] += 1;

        // Rust: the same.
        let mut flash = bench.region();
        let mut device = Device::start();
        assert_eq!(device.load_file(&flash, &base), Ok(Loaded::Clean));
        let before = device.live();
        assert_eq!(before, c_base.bytes);
        let (number, text) = match device.load_file(&flash, file) {
            Ok(Loaded::Clean) => (0, ""),
            Ok(Loaded::StaleChecksum) => (1, "Bad CRC! Loaded"),
            Err(files::Error::Format) => (2, "Format err"),
            Err(files::Error::Read) => (2, "Read err"),
            Err(files::Error::PartialImport) => (2, "Partial SD import"),
            Err(other) => panic!("{name}: {other:?}"),
        };
        assert_eq!((number, text), (c.number, c.text.as_str()), "{name}");
        let live = device.live();
        assert_eq!(live, c.bytes, "{name}: {}", differences(&live, &c.bytes));
        if number == 2 {
            // A refused file changes nothing, in C and in Rust.
            assert_eq!(live, before, "{name}");
            continue;
        }
        // A file that was taken: the record in a slot is the one C saves.
        let c_record = bench.c.bytes("csave", 0);
        device.save_slot(&mut flash, 0).unwrap();
        let mut device = Device::start();
        assert!(device.recall_slot(&flash, 0), "{name}");
        let record = device.record();
        assert_eq!(
            record,
            c_record,
            "{name}: {}",
            differences(&record, &c_record)
        );
    }
    println!(
        "{} files: {} loaded, {} loaded with the checksum warning, {} refused",
        cases.len(),
        counts[0],
        counts[1],
        counts[2]
    );
}

/// The comparisons of the first test fail for one changed coefficient: the
/// bytes for one bit, the corrected samples for a change of 0.4 %.
#[test]
fn control_a_changed_coefficient_is_seen() {
    let mut bench = Bench::new("control");
    // Point 7 of the first error term, the directivity: its real part.
    let at = bench.offsets.data + 7 * 8;
    for (name, byte, mask) in [("the last bit", at, 0x01), ("0.4 %", at + 1, 0x80)] {
        // C makes the file: it loads the good one, one byte changes, and it
        // writes the file with a new checksum.
        assert_eq!(bench.c.import(&bench.files[0]).number, 0);
        bench.c.op("damage", byte as u32, mask, 0);
        let file = bench.c.bytes("export", 0);
        assert_eq!(
            differences(&file, &bench.files[0]),
            format!("{byte}..={byte}, {}..={}", RECORD - 4, RECORD - 1),
            "{name}"
        );

        let mut flash = bench.region();
        let mut device = Device::start();
        restore(&mut device, &mut flash, &file, 0);
        let mut device = Device::start();
        assert!(device.recall_slot(&flash, 0));
        let record = device.record();
        // The slot holds the changed file: the byte comparison with the C
        // fixture sees it.
        assert_eq!(record, file, "{name}");
        assert_ne!(record, bench.records[0], "{name}");
        let compared = compare_corrected(&device.corrected(40), &bench.corrected[0]);
        if mask == 0x80 {
            // Point 7 is sample 1, and the directivity is in channel 0.
            let error = compared.unwrap_err();
            assert!(error.starts_with("sample 1, channel 0"), "{error}");
        }
    }
    // Without the change the same comparison passes.
    let mut flash = bench.region();
    let mut device = Device::start();
    restore(&mut device, &mut flash, &bench.files[0], 0);
    assert!(compare_corrected(&device.corrected(40), &bench.corrected[0]).is_ok());
    // And samples of another seed do not.
    assert!(compare_corrected(&device.corrected(41), &bench.corrected[0]).is_err());
}
