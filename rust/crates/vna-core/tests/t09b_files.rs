use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::atomic::{AtomicUsize, Ordering};

use vna_core::files::{
    self, ClosedFile, Entry, Error, FileSize, FileSystem, FsError, Kind, Open, OpenFile, Scratch,
    browser, calibration,
    image::{self, Panel, Screen},
    script, shell, touchstone,
};
use vna_fatfs::DiskBackend;
use vna_hal::workspace::HWorkspace;
use vna_sd::sd::DiskResult;

mod sd_read {
    include!("t09b_files/sd_read.rs");

    #[test]
    fn sd_read_frames_and_handle_lifetime_match_both_later_c_pins() {
        // matrix: CMD-sd_read H,H4 [query,error]
        // matrix: SD-RECOVERY H,H4 [error,effect]
        compare_frames_and_handle_lifetime();
    }
}

struct Fat12Disk {
    bytes: Vec<u8>,
    fail_sync: bool,
}

impl Fat12Disk {
    fn new() -> Self {
        // The same 1.44 MiB FAT12 geometry as the board stack fixture.
        let mut bytes = vec![0; 2880 * 512];
        bytes[..11].copy_from_slice(b"\xeb\x3c\x90MSDOS5.0");
        bytes[11..24].copy_from_slice(&[0, 2, 1, 1, 0, 2, 224, 0, 64, 11, 0xf0, 9, 0]);
        bytes[510..512].copy_from_slice(&[0x55, 0xaa]);
        for sector in [1, 10] {
            bytes[sector * 512..sector * 512 + 3].copy_from_slice(&[0xf0, 0xff, 0xff]);
        }
        Self {
            bytes,
            fail_sync: false,
        }
    }
}

impl DiskBackend for Fat12Disk {
    fn initialize(&mut self) -> u8 {
        0
    }

    fn status(&self) -> u8 {
        0
    }

    fn read(&mut self, sector: u32, destination: &mut [u8]) -> DiskResult {
        let start = sector as usize * 512;
        destination.copy_from_slice(&self.bytes[start..start + destination.len()]);
        DiskResult::Ok
    }

    fn write(&mut self, sector: u32, source: &[u8]) -> DiskResult {
        let start = sector as usize * 512;
        self.bytes[start..start + source.len()].copy_from_slice(source);
        DiskResult::Ok
    }

    fn sync(&mut self) -> DiskResult {
        if self.fail_sync {
            DiskResult::Error
        } else {
            DiskResult::Ok
        }
    }
}

#[test]
fn fatfs_adapter_preserves_scoped_close_and_workspace_reuse() {
    let mut disk = Fat12Disk::new();
    let mut workspace = HWorkspace::new();
    files::with_fatfs(&mut workspace.storage(), &mut disk, |fs, scratch| {
        let aborted = fs
            .mount()
            .and_then(|()| fs.with_file(b"ABORT.BIN", Open::Replace, &mut |_, _| Err(Error::Write)))
            .unwrap();
        assert_eq!(aborted.io, Err(Error::Write));
        assert_eq!(aborted.close, Ok(()));

        files::create(fs, b"FILE.BIN", &mut |file| {
            files::dump_firmware(file, b"abc")
        })
        .unwrap();
        let mut listed = Vec::new();
        shell::list(fs, b"F*.BIN", &mut |entry| {
            listed.push(entry.name().to_vec());
            assert_eq!(entry.size, 3);
            Ok(())
        })
        .unwrap();
        assert_eq!(listed, [b"FILE.BIN"]);
        let mut stream = Vec::new();
        shell::read(fs, b"FILE.BIN", shell::ReadMode::Legacy, scratch, &mut |bytes| {
            stream.extend_from_slice(bytes);
            Ok(())
        })
        .unwrap();
        assert_eq!(stream, b"\x03\0\0\0abc");
        browser::delete(fs, Kind::Bin, 1).unwrap();
        assert_eq!(shell::delete(fs, b"FILE.BIN"), Err(FsError::NoFile));
    });

    disk.fail_sync = true;
    files::with_fatfs(&mut workspace.storage(), &mut disk, |fs, _| {
        fs.mount().unwrap();
        let result = fs
            .with_file(b"FILE.BIN", Open::Replace, &mut |file, _| {
                files::dump_firmware(file, b"abc")
            })
            .unwrap();
        assert_eq!(result.io, Ok(()));
        assert_eq!(result.close, Err(FsError::Io));
        assert_eq!(fs.mount(), Err(FsError::Io));
    });
    disk.fail_sync = false;
    files::with_fatfs(&mut workspace.storage(), &mut disk, |fs, _| fs.mount()).unwrap();
}

fn event(log: &mut Vec<u8>, tag: u8, len: u32) {
    log.push(tag);
    log.extend_from_slice(&len.to_le_bytes());
}

#[derive(Default)]
struct Mock {
    file: Vec<u8>,
    advertised_size: Option<FileSize>,
    short_read_at: Option<usize>,
    log: Vec<u8>,
    entries: Vec<Entry>,
    pos: usize,
    mount_error: Option<FsError>,
    close_error: Option<FsError>,
    write_error: Option<FsError>,
    short_write: bool,
    second_limit: Option<usize>,
    change_on_rewind: Option<(usize, u8)>,
    rewound: bool,
    open_error: Option<FsError>,
    read_error_after: Option<usize>,
}

impl OpenFile for Mock {
    fn read(&mut self, buf: &mut [u8]) -> Result<usize, FsError> {
        event(&mut self.log, b'R', buf.len() as u32);
        if self.read_error_after.is_some_and(|after| self.pos >= after) {
            return Err(FsError::Io);
        }
        let mut end = self.file.len();
        if self.rewound
            && let Some(limit) = self.second_limit
        {
            end = end.min(limit);
        }
        let count = buf.len().min(end.saturating_sub(self.pos));
        let count = count.saturating_sub(usize::from(self.short_read_at == Some(self.pos)));
        buf[..count].copy_from_slice(&self.file[self.pos..self.pos + count]);
        self.pos += count;
        Ok(count)
    }

    fn write(&mut self, buf: &[u8]) -> Result<usize, FsError> {
        event(&mut self.log, b'W', buf.len() as u32);
        if let Some(error) = self.write_error {
            return Err(error);
        }
        let count = buf.len() - usize::from(self.short_write && !buf.is_empty());
        self.log.extend_from_slice(&buf[..count]);
        self.file.extend_from_slice(&buf[..count]);
        Ok(count)
    }

    fn seek(&mut self, offset: u32) -> Result<(), FsError> {
        event(&mut self.log, b'S', offset);
        self.pos = offset as usize;
        self.rewound = true;
        if let Some((i, xor)) = self.change_on_rewind {
            self.file[i] ^= xor;
        }
        Ok(())
    }

    fn sync(&mut self) -> Result<(), FsError> {
        event(&mut self.log, b'Y', 0);
        Ok(())
    }
}

impl FileSystem for Mock {
    fn mount(&mut self) -> Result<(), FsError> {
        event(&mut self.log, b'M', 1);
        self.mount_error.map_or(Ok(()), Err)
    }

    fn with_file(
        &mut self,
        _: &[u8],
        mode: Open,
        operation: &mut dyn FnMut(&mut dyn OpenFile, FileSize) -> Result<(), Error>,
    ) -> Result<ClosedFile, FsError> {
        event(&mut self.log, b'O', if mode == Open::Read { 1 } else { 11 });
        if let Some(error) = self.open_error {
            return Err(error);
        }
        if mode == Open::Replace {
            self.file.clear();
        }
        self.pos = 0;
        self.rewound = false;
        let len = self.advertised_size.unwrap_or(self.file.len() as FileSize);
        let io = operation(self, len);
        event(&mut self.log, b'C', 0);
        let close = self.close_error.map_or(Ok(()), Err);
        if close.is_err() {
            event(&mut self.log, b'M', 0);
        }
        Ok(ClosedFile { io, close })
    }

    fn walk_dir(
        &mut self,
        pattern: Option<&[u8]>,
        visit: &mut dyn FnMut(&Entry) -> bool,
    ) -> Result<(), FsError> {
        event(&mut self.log, b'L', 0);
        let mut entries = self.entries.iter();
        loop {
            event(
                &mut self.log,
                if pattern.is_some() { b'N' } else { b'J' },
                0,
            );
            let entry = entries.find(|entry| match pattern {
                None | Some(b"*.*") => true,
                Some(b"*.s1p") => entry
                    .name()
                    .get(entry.name().len().saturating_sub(4)..)
                    .is_some_and(|suffix| suffix.eq_ignore_ascii_case(b".s1p")),
                _ => panic!("unconfigured wildcard"),
            });
            if !entry.is_some_and(&mut *visit) {
                break;
            }
        }
        event(&mut self.log, b'X', 0);
        Ok(())
    }

    fn unlink(&mut self, name: &[u8]) -> Result<(), FsError> {
        event(&mut self.log, b'U', name.len() as u32);
        self.log.extend_from_slice(name);
        Ok(())
    }
}

#[derive(Default)]
struct Pixels(Vec<u8>);

impl Screen for Pixels {
    fn read_row(&mut self, y: u16, row: &mut [u8]) -> Result<(), Error> {
        for (x, pair) in row.chunks_exact_mut(2).enumerate() {
            let value = ((x / 7 * 1237) ^ (usize::from(y) * 4111)) as u16;
            pair.copy_from_slice(&value.to_be_bytes());
        }
        Ok(())
    }

    fn draw_row(&mut self, y: u16, row: &[u8]) -> Result<(), Error> {
        event(&mut self.0, b'D', u32::from(y));
        self.0.extend_from_slice(row);
        Ok(())
    }
}

fn between<'a>(source: &'a str, first: &str, next: &str) -> &'a str {
    let start = source
        .find(first)
        .unwrap_or_else(|| panic!("missing {first:?}"));
    let tail = &source[start..];
    &tail[..tail
        .find(next)
        .unwrap_or_else(|| panic!("missing {next:?} after {first:?}"))]
}

struct Oracle(PathBuf);

impl Oracle {
    fn new(chip: &str) -> Self {
        let crate_dir = Path::new(env!("CARGO_MANIFEST_DIR"));
        let baseline = Command::new(crate_dir.join("../../checks/c-baseline"))
            .output()
            .expect("run pinned C baseline helper");
        assert!(
            baseline.status.success(),
            "{}",
            String::from_utf8_lossy(&baseline.stderr)
        );
        let repo = PathBuf::from(std::str::from_utf8(&baseline.stdout).unwrap().trim());
        let exe = std::env::current_exe().unwrap();
        static RUN: AtomicUsize = AtomicUsize::new(0);
        let dir = exe.parent().unwrap().join(format!(
            "t09b-{}-{chip}-{}",
            std::process::id(),
            RUN.fetch_add(1, Ordering::Relaxed)
        ));
        fs::create_dir(&dir).unwrap();
        let oracle = Self(dir);
        let ui = fs::read_to_string(repo.join("ui.c")).unwrap();
        let common = fs::read_to_string(repo.join("common.c")).unwrap();
        let storage = fs::read_to_string(repo.join("data_storage.c")).unwrap();
        let main = fs::read_to_string(repo.join("main.c")).unwrap();
        let browser = fs::read_to_string(repo.join("vna_modules/vna_browser.c")).unwrap();
        let functions = [
            between(
                &ui,
                "static const char s1_file_header",
                "// Bitmap file header",
            ),
            between(&common, "static inline char* _strpbrk", "/*\n * Swap byte"),
            between(
                &common,
                "#define _isdigit",
                "//\n// Function used for search",
            ),
            between(&common, "void swap_bytes(", "void _delay_8t("),
            between(&ui, "#define BMP_UINT32", "// Calibration save / load"),
            between(
                &storage,
                "uint32_t properties_checksum_step",
                "static bool verify_flash_block",
            ),
            between(&main, "void\ncal_eterm_defaults", "void\ncal_done"),
            between(
                &ui,
                "static FILE_SAVE_CALLBACK(save_cal)",
                "#ifdef __SD_FILE_BROWSER__",
            ),
            between(
                &ui,
                "static FRESULT ui_create_file(",
                "static bool save_retry_notice",
            ),
            between(
                &main,
                "bool sd_card_load_config",
                "#endif\n\n#ifdef VNA_SHELL_THREAD",
            ),
            between(&main, "static FRESULT cmd_sd_card_mount", "#endif"),
            between(
                &browser,
                "static bool compare_ext",
                "static void browser_open_file",
            ),
        ];
        fs::write(oracle.0.join("t09b-functions.inc"), functions.join("\n")).unwrap();
        let mut cc = Command::new(std::env::var_os("CC").unwrap_or_else(|| "cc".into()));
        cc.current_dir(&repo)
            .args([
                "-std=c11",
                "-O2",
                "-ffast-math",
                "-fno-associative-math",
                "-ffp-contract=off",
                "-Itests/host/stubs",
                "-I.",
            ])
            .arg("-I")
            .arg(&oracle.0)
            .arg(format!("-INANOVNA_STM32_{chip}"));
        if chip == "F303" {
            cc.arg("-DNANOVNA_F303");
        }
        let result = cc
            .arg(crate_dir.join("tests/t09b_oracle.c"))
            .arg("-o")
            .arg(oracle.0.join("oracle"))
            .output()
            .unwrap();
        assert!(
            result.status.success(),
            "{}",
            String::from_utf8_lossy(&result.stderr)
        );
        oracle
    }

    fn run(&self, format: &str, read: Option<&[u8]>) -> Vec<u8> {
        self.run_with(format, read, None, None)
    }

    fn run_with(
        &self,
        format: &str,
        read: Option<&[u8]>,
        limit: Option<usize>,
        mutation: Option<(usize, u8)>,
    ) -> Vec<u8> {
        let mut command = Command::new(self.0.join("oracle"));
        command.args([format, if read.is_some() { "read" } else { "write" }]);
        if let Some(bytes) = read {
            let (offset, xor) = mutation.unwrap_or((0, 0));
            command.args([
                bytes.len().to_string(),
                limit.unwrap_or(bytes.len()).to_string(),
                offset.to_string(),
                xor.to_string(),
            ]);
            let data = self.0.join("input");
            fs::write(&data, bytes).unwrap();
            command.stdin(fs::File::open(data).unwrap());
        }
        let result = command.output().unwrap();
        assert!(
            result.status.success(),
            "{}",
            String::from_utf8_lossy(&result.stderr)
        );
        result.stdout
    }
}

impl Drop for Oracle {
    fn drop(&mut self) {
        fs::remove_dir_all(&self.0).unwrap();
    }
}

fn payload(mut trace: &[u8]) -> Vec<u8> {
    let mut bytes = Vec::new();
    while let Some((&op, rest)) = trace.split_first() {
        let (param, rest) = rest.split_at(4);
        let count = u32::from_le_bytes(param.try_into().unwrap()) as usize;
        trace = rest;
        if op == b'W' {
            let (data, rest) = trace.split_at(count);
            bytes.extend_from_slice(data);
            trace = rest;
        }
    }
    bytes
}

#[derive(Default)]
struct Trace {
    fatfs: Vec<u8>,
    output: Vec<(u8, Vec<u8>)>,
}

impl Trace {
    fn with_data(mut raw: &[u8]) -> Self {
        let mut trace = Self::default();
        while let Some((&op, rest)) = raw.split_first() {
            let (parameter, after) = rest.split_at(4);
            let n = u32::from_le_bytes(parameter.try_into().unwrap());
            raw = after;
            match op {
                b'M' | b'O' | b'R' | b'S' | b'C' | b'L' | b'X' | b'J' | b'N' => {
                    event(&mut trace.fatfs, op, n)
                }
                b'F' | b'I' | b'E' => trace.output.push((op, parameter.to_vec())),
                b'U' | b'P' | b'G' | b'A' | b'Q' | b'T' | b'H' => {
                    let (data, after) = raw.split_at(n as usize);
                    if op == b'U' {
                        event(&mut trace.fatfs, op, n);
                        trace.fatfs.extend_from_slice(data);
                    } else {
                        trace.output.push((op, data.to_vec()));
                    }
                    raw = after;
                }
                _ => panic!("unrecognized trace tag {op}"),
            }
        }
        trace
    }

    fn values(&self, op: u8) -> impl Iterator<Item = &[u8]> {
        self.output
            .iter()
            .filter(move |(tag, _)| *tag == op)
            .map(|(_, data)| data.as_slice())
    }

    fn one(&self, op: u8) -> &[u8] {
        let mut values = self.values(op);
        let value = values.next().expect("missing trace entry");
        assert!(values.next().is_none());
        value
    }
}

fn read_result(
    fs: &mut Mock,
    read: &mut dyn FnMut(&mut dyn OpenFile, u64) -> Result<(), Error>,
) -> Result<(), Error> {
    fs.mount().unwrap();
    fs.with_file(b"TEST", Open::Read, read).unwrap().io
}

fn message(result: Result<(), Error>) -> &'static [u8] {
    match result {
        Ok(()) => b"",
        Err(Error::PartialImport) => b"Partial SD import",
        Err(Error::Format) => b"Format err",
        Err(_) => b"Read err",
    }
}

const BOARDS: [(&str, u16); 2] = [("F072", 101), ("F303", 401)];
const PROPERTIES_MAGIC: u32 = vna_core::storage::PROPERTIES_MAGIC;

struct Record {
    points: u16,
    image: Vec<u8>,
    installed: bool,
}

impl calibration::Record for Record {
    fn max_points(&self) -> u16 {
        self.points
    }

    fn export(&mut self) -> &[u8] {
        let end = self.image.len() - 4;
        self.image[..4].copy_from_slice(&PROPERTIES_MAGIC.to_le_bytes());
        let words: Vec<_> = self.image[..end]
            .as_chunks::<4>()
            .0
            .iter()
            .map(|word| u32::from_le_bytes(*word))
            .collect();
        self.image[end..]
            .copy_from_slice(&vna_core::storage::checksum_step(0, &words).to_le_bytes());
        &self.image
    }

    fn image_mut(&mut self) -> &mut [u8] {
        &mut self.image
    }

    fn install(&mut self) {
        self.installed = true;
    }
}

#[test]
fn calibration_save_load_and_media_changes_match_c() {
    // matrix: P-CAL H,H4 [query,set,error,effect]
    // matrix: SD-CAL-SAVE H,H4 [set,effect]
    // matrix: SD-CAL-LOAD H,H4 [query,set,error]
    // matrix: SD-RECOVERY H,H4 [error]
    for (chip, points) in BOARDS {
        let oracle = Oracle::new(chip);
        let c_save = oracle.run("cal", None);
        let file = payload(&c_save);
        let initial = Trace::with_data(&oracle.run("cal", Some(b"")))
            .one(b'P')
            .to_vec();
        let mut record = Record {
            points,
            image: initial.clone(),
            installed: false,
        };
        let mut fs = Mock::default();
        calibration::save(&mut fs, b"TEST", &mut record).unwrap();
        assert_eq!(fs.log, c_save);
        assert_eq!(fs.file, file);

        let mut stale = file.clone();
        *stale.last_mut().unwrap() ^= 128;
        let cal_with_points = |cal_points: u16| {
            let mut image = file.clone();
            image[34..36].copy_from_slice(&cal_points.to_le_bytes());
            let mut rec = Record {
                points,
                image,
                installed: false,
            };
            calibration::Record::export(&mut rec).to_vec()
        };
        let cal_0 = cal_with_points(0);
        let cal_1 = cal_with_points(1);
        let cal_2 = cal_with_points(2);
        let cal_21 = cal_with_points(21);
        let cal_max = cal_with_points(points);
        let cal_over = cal_with_points(points + 1);
        let mut wrong_magic = file.clone();
        wrong_magic[0] ^= 16;
        for (data, limit, mutation, expected) in [
            (&file[..], None, None, &b""[..]),
            (&stale, None, None, b"Bad CRC! Loaded"),
            (&cal_0, None, None, b"Format err"),
            (&cal_1, None, None, b"Format err"),
            (&cal_2, None, None, b"Format err"),
            (&cal_21, None, None, &b""[..]),
            (&cal_max, None, None, &b""[..]),
            (&cal_over, None, None, b"Format err"),
            (&wrong_magic, None, None, b"Format err"),
            (&file[..file.len() - 1], None, None, b"Format err"),
            (&file, Some(0), None, b"Read err"),
            (&file, Some(64), None, b"Partial SD import"),
            (&file, None, Some((file.len() - 1, 1)), b"Partial SD import"),
        ] {
            let trace = Trace::with_data(&oracle.run_with("cal", Some(data), limit, mutation));
            let mut fs = Mock {
                file: data.to_vec(),
                second_limit: limit,
                change_on_rewind: mutation,
                ..Default::default()
            };
            let mut record = Record {
                points,
                image: initial.clone(),
                installed: false,
            };
            let mut stale = false;
            let result = read_result(&mut fs, &mut |handle, size| {
                stale =
                    calibration::load(handle, size, &mut [0; files::SCRATCH_BYTES], &mut record)?
                        == calibration::Loaded::StaleChecksum;
                Ok(())
            });
            let rust = if stale {
                &b"Bad CRC! Loaded"[..]
            } else {
                message(result)
            };
            assert_eq!(rust, expected, "{chip}");
            assert_eq!(trace.one(b'A'), expected, "{chip}");
            assert_eq!(fs.log, trace.fatfs);
            assert_eq!(record.installed, trace.one(b'I')[0] != 0);
            assert!(record.image == trace.one(b'P'), "{chip} {expected:?}");
        }
    }
}

const CHANNELS: [[f32; 2]; 2] = [[0.5, -0.25], [1.0, -0.5]];
const START: u32 = 1_000_000;
const STEP: u32 = 1_000;

struct Capture {
    before: touchstone::Capture,
    restored: bool,
    begin: bool,
    end: Option<(u32, u32, u16)>,
    channels: Vec<[[f32; 2]; 2]>,
}

impl Capture {
    fn new(points: u16) -> Self {
        Self {
            before: touchstone::Capture::Ready,
            restored: false,
            begin: false,
            end: None,
            channels: vec![CHANNELS; points.into()],
        }
    }

    fn expected_state(&self) -> Vec<u8> {
        let (a, b, n) = self.end.unwrap_or((0, 0, 21));
        let mut state: Vec<_> = [
            self.begin as u32,
            self.end.is_some() as u32,
            a,
            b,
            u32::from(n),
            if self.end.is_some() { 0 } else { 5 },
        ]
        .into_iter()
        .flat_map(u32::to_le_bytes)
        .collect();
        let delay: [f32; 2] = if self.end.is_some() {
            [0.0; 2]
        } else {
            [1.25, 2.0]
        };
        state.extend(delay.into_iter().flat_map(f32::to_le_bytes));
        state.extend(
            self.channels
                .iter()
                .flatten()
                .flatten()
                .flat_map(|v| v.to_le_bytes()),
        );
        state
    }
}

impl touchstone::Export for Capture {
    fn prepare(&mut self, _: touchstone::Ports) -> touchstone::Capture {
        self.before
    }

    fn points(&self) -> u16 {
        21
    }

    fn sample(&self, index: u16) -> (u32, [[f32; 2]; 2]) {
        (
            START + u32::from(index) * STEP,
            self.channels[usize::from(index)],
        )
    }

    fn restore_time_display(&mut self) {
        self.restored = true;
    }
}

impl touchstone::Import for Capture {
    fn begin(&mut self) {
        self.begin = true;
    }

    fn sample(&mut self, index: u16, values: [[f32; 2]; 2]) {
        self.channels[usize::from(index)] = values;
    }

    fn finish(&mut self, start: u32, stop: u32, count: u16) {
        self.end = Some((start, stop, count));
    }
}

fn compare_touchstone(
    oracle: &Oracle,
    format: &str,
    bytes: &[u8],
    points: u16,
    limit: Option<usize>,
    change: Option<(usize, u8)>,
    expected: Option<&[u8]>,
    max_ulp: u32,
) -> Capture {
    let c_trace = Trace::with_data(&oracle.run_with(format, Some(bytes), limit, change));
    let ports = if format == "s1p" {
        touchstone::Ports::One
    } else {
        touchstone::Ports::Two
    };
    let mut fs = Mock {
        file: bytes.to_vec(),
        second_limit: limit,
        change_on_rewind: change,
        ..Default::default()
    };
    let mut capture = Capture::new(points);
    let result = read_result(&mut fs, &mut |file, size| {
        touchstone::load(
            file,
            size,
            ports,
            points,
            &mut [0; files::SCRATCH_BYTES],
            &mut capture,
        )
    });
    assert_eq!(message(result), c_trace.one(b'A'), "{format}");
    if let Some(expected) = expected {
        assert_eq!(message(result), expected, "{format}");
    }
    assert_eq!(fs.log, c_trace.fatfs, "{format}");
    let c_state = c_trace.values(b'G').flatten().copied().collect::<Vec<_>>();
    let rust_state = capture.expected_state();
    let (c_metadata, c_samples) = c_state.split_at(32);
    let (rust_metadata, rust_samples) = rust_state.split_at(32);
    assert_eq!(rust_metadata, c_metadata);
    if max_ulp == 0 {
        assert_eq!(rust_samples, c_samples, "{format} S-parameter bits");
    } else {
        assert_eq!(rust_samples.len(), c_samples.len());
        for (idx, (r, c)) in rust_samples
            .chunks_exact(4)
            .zip(c_samples.chunks_exact(4))
            .enumerate()
        {
            let rb = u32::from_le_bytes(r.try_into().unwrap());
            let cb = u32::from_le_bytes(c.try_into().unwrap());
            assert!(
                rb.abs_diff(cb) <= max_ulp,
                "{format} sample {idx}: rust 0x{rb:08x} vs cb6427c 0x{cb:08x} (> {max_ulp} ULP)"
            );
        }
    }
    capture
}

#[test]
fn touchstone_save_load_wrong_grid_and_partial_import_match_c() {
    // matrix: SD-S1P-SAVE H,H4 [set,effect]
    // matrix: SD-S2P-SAVE H,H4 [set,effect]
    // matrix: SD-S1P-LOAD H,H4 [query,set,error]
    // matrix: SD-S2P-LOAD H,H4 [query,set,error]
    // matrix: SD-RECOVERY H,H4 [error]
    for (chip, points) in BOARDS {
        let oracle = Oracle::new(chip);
        for (format, ports) in [
            ("s1p", touchstone::Ports::One),
            ("s2p", touchstone::Ports::Two),
        ] {
            let c_save = oracle.run(format, None);
            let file = payload(&c_save);
            let mut fs = Mock::default();
            touchstone::save(
                &mut fs,
                b"TEST",
                ports,
                &mut [0; files::SCRATCH_BYTES],
                &mut Capture::new(points),
            )
            .unwrap();
            assert!(
                fs.file == file,
                "{chip} {format}: {} vs {}",
                String::from_utf8_lossy(&fs.file[..90]),
                String::from_utf8_lossy(&file[..90])
            );
            assert_eq!(fs.log, c_save);
            compare_touchstone(&oracle, format, &file, points, None, None, Some(b""), 0);

            // Baseline divergence control: cb6427c accepted permissive my_atof
            // tokens (`++1`, `1,5`) and extra trailing S1P columns; Rust adopts
            // caf53b4 and rejects them on pass 1 before rewind or installation.
            let mut permissive_cb6427c = String::from("# kHZ s ri r 50.0\r\n");
            for i in 0..21 {
                permissive_cb6427c.push_str(&format!("{}.0 ++1 .5 -1 1,5 ! comment\n", 1000 + i));
            }
            let c_permissive =
                Trace::with_data(&oracle.run(format, Some(permissive_cb6427c.as_bytes())));
            assert_eq!(c_permissive.one(b'A'), b"", "{chip} {format} cb6427c oracle");
            let mut fs = Mock {
                file: permissive_cb6427c.into_bytes(),
                ..Default::default()
            };
            let mut capture = Capture::new(points);
            let result = read_result(&mut fs, &mut |file, size| {
                touchstone::load(
                    file,
                    size,
                    ports,
                    points,
                    &mut [0; files::SCRATCH_BYTES],
                    &mut capture,
                )
            });
            assert_eq!(result, Err(Error::Format), "{chip} {format}");
            assert!(!capture.begin && capture.end.is_none());
            assert_eq!(capture.channels, Capture::new(points).channels);
            assert!(!fs.log.chunks_exact(5).any(|e| e[0] == b'L'));

            // Valid alternate header case, fractional integer Hz, and comments
            // (including quotes and control bytes inside `!` comments) still
            // match pinned C bit-for-bit on both boards.
            let mut alternate = Vec::from(&b"# kHZ s ri r 50.0\r\n"[..]);
            for i in 0..21 {
                let row = if ports == touchstone::Ports::One {
                    format!("{}.0 0.5 -0.25 ! \"comment\"", 1000 + i)
                } else {
                    format!("{}.0 0.5 -0.25 1 -0.5 ! \"comment\"", 1000 + i)
                };
                alternate.extend_from_slice(row.as_bytes());
                alternate.push(0x00);
                alternate.push(b'\n');
            }
            compare_touchstone(&oracle, format, &alternate, points, None, None, Some(b""), 0);

            // Non-dyadic decimals follow caf53b4's snp_parse_ri scaling (within
            // 2 ULP of cb6427c's my_atof) while matching status, FatFs trace,
            // and metadata against the pinned C oracle.
            let mut decimals = String::new();
            for row in 0..21u32 {
                let frequency = START + STEP * row;
                if ports == touchstone::Ports::One {
                    decimals.push_str(&format!("{frequency} 0.123456 -0.815679\n"));
                } else {
                    decimals.push_str(&format!(
                        "{frequency} 0.123456 -0.815679 0.050001 -0.999999\n"
                    ));
                }
            }
            let loaded_decimals = compare_touchstone(
                &oracle,
                format,
                decimals.as_bytes(),
                points,
                None,
                None,
                Some(b""),
                2,
            );
            let expected_s11 = [f32::from_bits(0x3dfc_d682), f32::from_bits(0xbf50_d058)];
            let expected_s21 = if ports == touchstone::Ports::Two {
                [f32::from_bits(0x3d4c_cddb), f32::from_bits(0xbf7f_fff0)]
            } else {
                [0.0, 0.0]
            };
            assert_eq!(loaded_decimals.channels[20], [expected_s11, expected_s21]);

            let mut rounded = String::new();
            for row in 0..21u32 {
                let nominal = START + (20_039 * row + 10) / 20;
                let stored = nominal + u32::from(row == 9);
                if ports == touchstone::Ports::One {
                    rounded.push_str(&format!("{stored} 0.5 -0.25\n"));
                } else {
                    rounded.push_str(&format!("{stored} 0.5 -0.25 1 -0.5\n"));
                }
            }
            compare_touchstone(
                &oracle,
                format,
                rounded.as_bytes(),
                points,
                None,
                None,
                Some(b""),
                0,
            );

            let row = file.windows(7).position(|b| b == b"1001000").unwrap();
            let mut wrong_grid = file.clone();
            wrong_grid[row + 6] = b'7';
            compare_touchstone(
                &oracle,
                format,
                &wrong_grid,
                points,
                None,
                None,
                Some(b"Format err"),
                0,
            );
            compare_touchstone(
                &oracle,
                format,
                &file,
                points,
                None,
                Some((row + 6, 7)),
                Some(b"Partial SD import"),
                0,
            );
            compare_touchstone(
                &oracle,
                format,
                &file,
                points,
                Some(row),
                None,
                Some(b"Partial SD import"),
                0,
            );
            compare_touchstone(
                &oracle,
                format,
                &file[..row],
                points,
                None,
                None,
                Some(b"Format err"),
                0,
            );
            for rejected in [
                b"# Hz S DB R 50\n".to_vec(),
                b"# Hz S RI R 75\n".to_vec(),
                vec![b'1'; 128],
            ] {
                compare_touchstone(
                    &oracle,
                    format,
                    &rejected,
                    points,
                    None,
                    None,
                    Some(b"Format err"),
                    0,
                );
            }
            let oversize = (0..=u32::from(points))
                .map(|i| {
                    if ports == touchstone::Ports::One {
                        format!("{} 0 0\n", START + STEP * i)
                    } else {
                        format!("{} 0 0 0 0\n", START + STEP * i)
                    }
                })
                .collect::<String>();
            compare_touchstone(
                &oracle,
                format,
                oversize.as_bytes(),
                points,
                None,
                None,
                Some(b"Format err"),
                0,
            );
        }
    }
}

fn load_touchstone(
    ports: touchstone::Ports,
    points: u16,
    bytes: Vec<u8>,
    change: Option<(usize, u8)>,
) -> (Result<(), Error>, Capture, Vec<u8>) {
    let mut fs = Mock {
        file: bytes,
        change_on_rewind: change,
        ..Default::default()
    };
    let mut capture = Capture::new(points);
    let result = read_result(&mut fs, &mut |file, size| {
        touchstone::load(
            file,
            size,
            ports,
            points,
            &mut [0; files::SCRATCH_BYTES],
            &mut capture,
        )
    });
    (result, capture, fs.log)
}

#[test]
fn touchstone_ri_validation_matches_caf53b4_on_both_boards() {
    // matrix: SD-S1P-LOAD H,H4 [query,set,error,effect]
    // matrix: SD-S2P-LOAD H,H4 [query,set,error,effect]
    for (chip, points) in BOARDS {
        let initial = Capture::new(points).channels;
        // Valid caf53b4 S2P 5-, 7-, and 9-column rows with exponents, near-FLT_MAX,
        // and extreme underflow (S12/S22 validated and ignored).
        for (cols, suffix) in [
            (5, ""),
            (7, " 0.25 -0.75"),
            (9, " 0.25 -0.75 340282356779733661637539395458142568447 -1e-99999999999999"),
        ] {
            let mut body = String::new();
            for i in 0..21u32 {
                body.push_str(&format!(
                    "{} +.125 -2.e-1 12345678901234567890e-19 -1E+2{suffix}\n",
                    1_000_000 + i * 1_000_000
                ));
            }
            let (res, cap, _) = load_touchstone(touchstone::Ports::Two, points, body.into_bytes(), None);
            assert_eq!(res, Ok(()), "{chip} s2p {cols}-col");
            assert_eq!(cap.end, Some((1_000_000, 21_000_000, 21)));
            assert!((cap.channels[20][0][0] - 0.125).abs() < 1e-6);
            assert!((cap.channels[20][0][1] + 0.2).abs() < 1e-6);
            assert!((cap.channels[20][1][0] - 1.2345679).abs() < 1e-6);
            assert_eq!(cap.channels[20][1][1], -100.0);
        }

        // Valid S1P 3-column with near-FLT_MAX, underflow, tabs, CRLF/CR/no-EOF, and 127-byte line.
        let mut s1p_valid = String::new();
        for i in 0..20u32 {
            s1p_valid.push_str(&format!(
                "{}\t340282356779733661637539395458142568447\t-1e-99999999999999\r\n",
                600 + i * 100
            ));
        }
        let padded = format!("{: <113}2600 0.5 -0.25! comment\x00\"ok\"", "");
        assert_eq!(padded.find('!').unwrap(), 127);
        s1p_valid.push_str(&padded);
        let (res, cap, _) = load_touchstone(touchstone::Ports::One, points, s1p_valid.into_bytes(), None);
        assert_eq!(res, Ok(()), "{chip} s1p boundary");
        assert_eq!(cap.end, Some((600, 2600, 21)));
        assert_eq!(cap.channels[0][0], [f32::MAX, -0.0]);
        assert_eq!(cap.channels[0][1], [0.0, 0.0]);
        assert_eq!(cap.channels[20][0], [0.5, -0.25]);

        // All caf53b4 malformed RI tokens, quotes, widths, and S12/S22 faults on the
        // final row must reject on pass 1 (no seek, no begin, prior samples untouched).
        let bad_cases: &[(touchstone::Ports, &str)] = &[
            (touchstone::Ports::One, "1junk 0"),
            (touchstone::Ports::One, "1e 0"),
            (touchstone::Ports::One, "0 -2e+"),
            (touchstone::Ports::One, "0 ."),
            (touchstone::Ports::One, "+ 0"),
            (touchstone::Ports::One, "0 1.2.3"),
            (touchstone::Ports::One, "1k 0"),
            (touchstone::Ports::One, "0 -Inf"),
            (touchstone::Ports::One, "NaN 0"),
            (touchstone::Ports::One, "4e38 0"),
            (touchstone::Ports::One, "0 -1e99999999999999999999999"),
            (touchstone::Ports::One, "3.4028236e38 0"),
            (touchstone::Ports::One, "340282356779733661637539395458142568448 0"),
            (touchstone::Ports::One, "-340282356779733661637539395458142568448 0"),
            (touchstone::Ports::One, "3402823567797336616375393954581425684480e-1 0"),
            (touchstone::Ports::One, "\"1\" 0"),
            (touchstone::Ports::One, "++1 0"),
            (touchstone::Ports::One, "0 1,5"),
            (touchstone::Ports::One, "0 1e2x"),
            // S1P row widths: only 3 tokens allowed (1, 2, 4, 5, 7, 9 rejected).
            (touchstone::Ports::One, ""),
            (touchstone::Ports::One, "1"),
            (touchstone::Ports::One, "1 2 3"),
            (touchstone::Ports::One, "1 2 3 4"),
            (touchstone::Ports::One, "1 2 3 4 5 6"),
            (touchstone::Ports::One, "1 2 3 4 5 6 7 8"),
            // S2P malformed tokens including S12 and S22, and invalid widths (3, 4, 6, 8, 10).
            (touchstone::Ports::Two, "1 2 3 4junk"),
            (touchstone::Ports::Two, "1 2 3 4 1junk 0"),
            (touchstone::Ports::Two, "1 2 3 4 0 NaN"),
            (touchstone::Ports::Two, "1 2 3 4 0 0 4e38 0"),
            (touchstone::Ports::Two, "1 2 3 4 0 0 0 1e-"),
            (touchstone::Ports::Two, "1 2 3 4 0 0 0 \"0\""),
            (touchstone::Ports::Two, "1 2"),
            (touchstone::Ports::Two, "1 2 3"),
            (touchstone::Ports::Two, "1 2 3 4 5"),
            (touchstone::Ports::Two, "1 2 3 4 5 6 7"),
            (touchstone::Ports::Two, "1 2 3 4 5 6 7 8 9"),
        ];
        for &(ports, bad) in bad_cases {
            let mut body = String::new();
            for i in 0..21u32 {
                let fields = if i == 20 {
                    bad
                } else if ports == touchstone::Ports::Two {
                    "2 3 4 5"
                } else {
                    "2 3"
                };
                body.push_str(&format!("{} {fields}\n", 2_000_000 + i * 1_000_000));
            }
            let (res, cap, log) = load_touchstone(ports, points, body.into_bytes(), None);
            assert_eq!(res, Err(Error::Format), "{chip} {ports:?} bad={bad:?}");
            assert!(!cap.begin && cap.end.is_none());
            assert_eq!(cap.channels, initial);
            assert!(!log.chunks_exact(5).any(|e| e[0] == b'L'));
        }

        // Control bytes outside comments (embedded NUL, VT, FF, ESC, US, DEL, 0x80) and quoted headers.
        for ctrl in [0x00u8, 0x01, 0x08, 0x0b, 0x0c, 0x1b, 0x1f, 0x7f, 0x80] {
            let mut body = Vec::new();
            for i in 0..20u32 {
                body.extend_from_slice(format!("{} 2 3\n", 2_000_000 + i * 1_000_000).as_bytes());
            }
            body.extend_from_slice(b"22000000 1");
            body.push(ctrl);
            body.extend_from_slice(b"2 3\n");
            let (res, cap, log) = load_touchstone(touchstone::Ports::One, points, body, None);
            assert_eq!(res, Err(Error::Format), "{chip} ctrl=0x{ctrl:02x}");
            assert!(!cap.begin && cap.end.is_none());
            assert_eq!(cap.channels, initial);
            assert!(!log.chunks_exact(5).any(|e| e[0] == b'L'));
        }
        for header in ["# \"Hz\" S RI\n", "# Hz S RI \"R\" 50\n"] {
            let mut body = String::from(header);
            for i in 0..21u32 {
                body.push_str(&format!("{} 0 0\n", 1_000_000 + i * 1_000));
            }
            let (res, cap, log) = load_touchstone(touchstone::Ports::One, points, body.into_bytes(), None);
            assert_eq!(res, Err(Error::Format), "{chip} header={header:?}");
            assert!(!cap.begin && cap.end.is_none() && !log.chunks_exact(5).any(|e| e[0] == b'L'));
        }

        // Board-specific point count and frequency bounds (H: 21..=101, H4: 21..=401; 600..=2_000_000_000 Hz).
        for (count, ok) in [(20u16, false), (points, true), (points + 1, false)] {
            let body: String = (0..u32::from(count))
                .map(|i| format!("{} 0.5 -0.25\n", 1_000_000 + i * 1_000))
                .collect();
            let (res, cap, _) = load_touchstone(touchstone::Ports::One, points, body.into_bytes(), None);
            assert_eq!(res.is_ok(), ok, "{chip} points={count}");
            assert_eq!(cap.end.map(|(_, _, n)| n), ok.then_some(count));
        }
        for (start, stop, ok) in [
            (599u32, 20_599u32, false),
            (600, 20_600, true),
            (1_999_980_000, 2_000_000_000, true),
            (1_999_980_001, 2_000_000_001, false),
        ] {
            let body: String = (0..21u32)
                .map(|i| format!("{} 0.5 -0.25\n", start + i * 1_000))
                .collect();
            let (res, cap, _) = load_touchstone(touchstone::Ports::One, points, body.into_bytes(), None);
            assert_eq!(res.is_ok(), ok, "{chip} {start}..={stop}");
            if ok {
                assert_eq!(cap.end, Some((start, stop, 21)));
            } else {
                assert!(!cap.begin && cap.end.is_none());
            }
        }

        // Pass-2 mutation in an S22 field on the last row triggers PartialImport.
        let mut s2p_9 = String::new();
        for i in 0..21u32 {
            s2p_9.push_str(&format!("{} 1 2 3 4 5 6 7 8\n", 1_000_000 + i * 1_000));
        }
        let s22_pos = s2p_9.len() - 2; // '8' in S22i on row 20
        let (res, cap, _) = load_touchstone(
            touchstone::Ports::Two,
            points,
            s2p_9.into_bytes(),
            Some((s22_pos, b'x')),
        );
        assert_eq!(res, Err(Error::PartialImport), "{chip} pass-2 S22 mutation");
        assert!(cap.begin && cap.end.is_none());
    }
}

#[derive(Default)]
struct QuietLines {
    lines: Vec<Vec<u8>>,
    draws: usize,
}

impl script::ScriptExecutor for QuietLines {
    fn execute_quiet(&mut self, line: &mut [u8], draw: &mut Scratch) {
        self.lines.push(line.to_vec());
        if line.starts_with(b"msg ") {
            self.draws += 1;
            draw.fill(self.draws as u8);
        }
        line.fill(b'!');
    }
}

fn compare_script(oracle: &Oracle, format: &str, data: &[u8]) {
    let trace = Trace::with_data(&oracle.run(format, Some(data)));
    let mut fs = Mock {
        file: data.to_vec(),
        ..Default::default()
    };
    let mut scratch: script::ScriptScratch = [0; script::SCRIPT_BYTES];
    let mut draw: Scratch = [0; files::SCRATCH_BYTES];
    let mut lines = QuietLines::default();
    if format == "config" {
        script::load_config(&mut fs, &mut scratch, &mut draw, &mut lines).unwrap();
        assert_eq!(trace.one(b'E'), [0; 4]);
    } else {
        read_result(&mut fs, &mut |f, _| {
            script::load_cmd(f, &mut scratch, &mut draw, &mut lines)
        })
        .unwrap();
        assert_eq!(trace.one(b'A'), b"");
    }
    assert_eq!(fs.log, trace.fatfs);
    assert_eq!(lines.lines, trace.values(b'Q').collect::<Vec<_>>());
}

#[test]
fn script_can_draw_through_the_whole_first_half_with_fatfs_open() {
    let mut disk = Fat12Disk::new();
    let mut workspace = HWorkspace::new();
    let lines = [
        b"msg 0 0 hello".as_slice(),
        b"freq 12000",
        b"msg 50 32 goodbye",
    ];
    let script_bytes = lines.repeat(21).join(&b'\n');
    for name in [b"DRAW.CMD".as_slice(), b"config.ini"] {
        files::with_script_fatfs(&mut workspace.storage(), &mut disk, |fs, draw, scratch| {
            files::create(fs, name, &mut |file| {
                files::dump_firmware(file, &script_bytes)
            })
            .unwrap();
            let mut executor = QuietLines::default();
            if name == b"config.ini" {
                script::load_config(fs, scratch, draw, &mut executor).unwrap();
            } else {
                let result = fs
                    .with_file(name, Open::Read, &mut |f, _| {
                        script::load_cmd(f, scratch, draw, &mut executor)
                    })
                    .unwrap();
                result.io.unwrap();
                result.close.unwrap();
            }
            assert_eq!(executor.lines, lines.repeat(21));
            assert_eq!(executor.draws, 42);
            assert!(draw.iter().all(|&b| b == 42));
        });
    }
}

#[test]
fn scripts_and_firmware_dump_match_c_calls_and_bytes() {
    // matrix: SD-SCRIPTS H,H4 [query,set,effect]
    // matrix: SD-FW-DUMP H,H4 [set,effect]
    let mut commands = b"\n\rinit\r\nfr\x00eq\t\x01 3\r".to_vec();
    commands.extend([b'x'; 490]);
    commands.extend_from_slice(b"\r\n\nend");
    let flash: Vec<_> = (0..=255).map(|byte| byte ^ 0x93).collect();
    for (chip, _) in BOARDS {
        let oracle = Oracle::new(chip);
        compare_script(&oracle, "cmd", &commands);
        compare_script(&oracle, "config", &commands);
        let mut fs = Mock::default();
        files::create(&mut fs, b"TEST", &mut |file| {
            files::dump_firmware(file, &flash)
        })
        .unwrap();
        assert_eq!(fs.log, oracle.run("bin", None));
    }
}

#[test]
fn save_open_write_and_close_errors_match_c_calls() {
    // matrix: SD-RECOVERY H,H4 [error]
    let flash: Vec<_> = (0..=255).map(|byte| byte ^ 0x93).collect();
    for (chip, _) in BOARDS {
        let oracle = Oracle::new(chip);
        for (mode, error) in [
            ("writer_full", Error::Write),
            ("writer_write_protected", Error::Fs(FsError::WriteProtected)),
            ("writer_removed", Error::Fs(FsError::Io)),
            ("writer_close", Error::Fs(FsError::Io)),
            ("writer_full_and_close", Error::Write),
        ] {
            let mut fs = Mock {
                short_write: matches!(mode, "writer_full" | "writer_full_and_close"),
                open_error: (mode == "writer_write_protected").then_some(FsError::WriteProtected),
                write_error: (mode == "writer_removed").then_some(FsError::Io),
                close_error: matches!(mode, "writer_close" | "writer_full_and_close")
                    .then_some(FsError::Io),
                ..Default::default()
            };
            let result = files::create(&mut fs, b"TEST", &mut |file| {
                files::dump_firmware(file, &flash)
            });
            assert_eq!(result, Err(error));
            let trace = oracle.run(mode, None);
            let (calls, status) = trace.split_at(trace.len() - 5);
            assert_eq!(status[0], b'E');
            assert_ne!(&status[1..], [0; 4]);
            assert_eq!(fs.log, calls);
        }
    }
}

#[derive(Default)]
struct Clock(Vec<u8>);

impl files::NameClock for Clock {
    fn fat_time(&mut self) -> u32 {
        self.0.push(b'F');
        0x5a8b7231
    }

    fn time_bcd(&mut self) -> u32 {
        self.0.push(b'T');
        0x235959
    }

    fn date_bcd(&mut self) -> u32 {
        self.0.push(b'D');
        0x241231
    }
}

#[test]
fn save_names_match_c_and_read_rtc_in_order() {
    // matrix: SD-NAMES H,H4 [query,effect]
    for (chip, _) in BOARDS {
        let oracle = Oracle::new(chip);
        let trace = Trace::with_data(&oracle.run("name", None));
        let long_names = chip == "F303";
        let mut args = trace.values(b'A');
        let mut clock = Clock::default();
        let automatic = files::auto_name(&mut clock, long_names);
        let mut full_name = [0; files::SAVE_NAME_BYTES];
        assert_eq!(
            files::file_name(automatic, Kind::Tiff, &mut full_name),
            args.next().unwrap()
        );
        let manual = files::FileName::Manual(b"12345678901234567890123456789");
        assert_eq!(
            files::file_name(manual, Kind::Bmp, &mut full_name),
            args.next().unwrap()
        );
        assert_eq!(clock.0, if long_names { &b"TD"[..] } else { b"F" });
    }
}

fn directory(size: usize) -> Vec<Entry> {
    [
        b"Z.S1P".as_slice(),
        b"DIR.S1P",
        b"MID.CAL",
        b"B.S1P",
        b"S.S2P",
        b"X.s1P",
    ]
    .into_iter()
    .enumerate()
    .map(|(i, text)| {
        let mut name = [0; files::ENTRY_NAME_BYTES];
        name[..text.len()].copy_from_slice(text);
        Entry {
            name,
            size: size as u64,
            directory: i == 1,
        }
    })
    .collect()
}

#[derive(Default)]
struct Recovery {
    domain: u8,
    frozen: bool,
    restore: Option<u8>,
    remeasure: Option<bool>,
}

impl browser::Recovery for Recovery {
    fn display_domain(&self) -> u8 {
        self.domain
    }
    fn capture_is_frozen(&self) -> bool {
        self.frozen
    }
    fn restore_calibration(&mut self, domain: u8) -> bool {
        self.restore = Some(domain);
        false
    }
    fn remeasure(&mut self, frozen: bool) {
        self.remeasure = Some(frozen);
    }
}

#[test]
fn browser_directory_order_delete_and_partial_recovery_match_c() {
    // matrix: SD-BROWSER H,H4 [query,set,error,effect]
    // matrix: SD-RECOVERY H,H4 [error]
    for (chip, points) in BOARDS {
        let oracle = Oracle::new(chip);
        let mut fs = Mock {
            entries: directory(0),
            ..Default::default()
        };
        let mut listing = Vec::new();
        let found = browser::page(&mut fs, Kind::S1p, 0, 2, false, &mut |i, entry| {
            assert_eq!(i, listing.len());
            listing.push(entry.name().to_vec());
        })
        .unwrap();
        assert_eq!(found, 3);
        assert_eq!(listing, [b"Z.S1P", b"B.S1P"]);

        let c_delete = Trace::with_data(&oracle.run("browser_delete", Some(b"")));
        fs.log.clear();
        browser::delete(&mut fs, Kind::S1p, 1).unwrap();
        assert_eq!(fs.log, c_delete.fatfs);

        let s1p = payload(&oracle.run("s1p", None));
        let s1p_change = s1p.windows(7).position(|row| row == b"1001000").unwrap() + 6;
        let cal = payload(&oracle.run("cal", None));
        for (mode, kind, contents, change, close_error) in [
            ("browser_snp", Kind::S1p, &s1p, (s1p_change, 7), None),
            (
                "browser_cal_recover",
                Kind::Cal,
                &cal,
                (cal.len() - 1, 1),
                Some(FsError::Io),
            ),
        ] {
            let c = Trace::with_data(&oracle.run_with(mode, Some(contents), None, Some(change)));
            let mut fs = Mock {
                file: contents.clone(),
                entries: directory(contents.len()),
                change_on_rewind: Some(change),
                close_error,
                ..Default::default()
            };
            let mut capture = Capture::new(points);
            let mut record = Record {
                points,
                image: vec![0; cal.len()],
                installed: false,
            };
            let mut recovery = Recovery {
                frozen: true,
                ..Default::default()
            };
            let mut scratch = [0; files::SCRATCH_BYTES];
            let report = browser::load(
                &mut fs,
                kind,
                usize::from(kind == Kind::S1p),
                &mut |file, entry| {
                    if kind == Kind::Cal {
                        return calibration::load(file, entry.size, &mut scratch, &mut record)
                            .map(|state| state == calibration::Loaded::StaleChecksum);
                    }
                    touchstone::load(
                        file,
                        entry.size,
                        touchstone::Ports::One,
                        points,
                        &mut scratch,
                        &mut capture,
                    )
                    .map(|()| false)
                },
                &mut recovery,
            )
            .unwrap();
            assert_eq!(fs.log, c.fatfs);
            assert_eq!(report.message().unwrap_or_default(), c.one(b'A'));
            assert_eq!(report.close_failed, c.one(b'T') == b"SD close failed");
            assert_eq!(recovery.restore, c.values(b'F').next().map(|b| b[0]));
            assert_eq!(recovery.remeasure, Some(c.one(b'I')[0] != 0));
        }
    }
}

#[test]
fn console_listing_read_delete_and_failures_match_c() {
    // matrix: SD-RECOVERY H,H4 [query,set,error]
    let data: Vec<_> = (0..900).map(|n| n as u8).collect();
    for (chip, _) in BOARDS {
        let oracle = Oracle::new(chip);
        for mode in [
            "sd_list",
            "sd_read",
            "sd_delete",
            "sd_no_card",
            "sd_no_file",
            "sd_close_fail",
            "sd_removed",
        ] {
            let trace = Trace::with_data(&oracle.run(mode, Some(&data)));
            let mut fs = Mock {
                file: data.clone(),
                entries: directory(data.len()),
                mount_error: (mode == "sd_no_card").then_some(FsError::NoCard),
                open_error: (mode == "sd_no_file").then_some(FsError::NoFile),
                close_error: (mode == "sd_close_fail").then_some(FsError::Io),
                read_error_after: (mode == "sd_removed").then_some(512),
                ..Default::default()
            };
            let mut bytes = Vec::new();
            let mut text = Vec::new();
            let result = match mode {
                "sd_list" => shell::list(&mut fs, b"*.s1p", &mut |entry| {
                    text.push(
                        format!(
                            "{} {}\r\n",
                            String::from_utf8_lossy(entry.name()),
                            entry.size
                        )
                        .into_bytes(),
                    );
                    Ok(())
                }),
                "sd_delete" => shell::delete(&mut fs, b"TEST")
                    .map(|()| {
                        text.push(b"delete: TEST OK\r\n".to_vec());
                    })
                    .map_err(Error::Fs),
                _ => shell::read(
                    &mut fs,
                    b"TEST",
                    shell::ReadMode::Legacy,
                    &mut [0; files::SCRATCH_BYTES],
                    &mut |chunk| {
                        bytes.push(chunk.to_vec());
                        Ok(())
                    },
                ),
            };
            match result {
                Err(Error::Fs(FsError::NoCard)) => text.push(b"err: no card\r\n".to_vec()),
                Err(Error::Fs(FsError::NoFile)) => text.push(b"err: no file\r\n".to_vec()),
                outcome => assert_eq!(outcome, Ok(())),
            }
            if matches!(mode, "sd_read" | "sd_close_fail" | "sd_removed") {
                // cb6427c requested 512 bytes through EOF. 7f646b9 requests exactly
                // the remaining payload and stops touching the card at the first fault.
                let mut historical = Vec::new();
                let mut current = Vec::new();
                for log in [&mut historical, &mut current] {
                    event(log, b'M', 1);
                    event(log, b'O', 1);
                    event(log, b'R', 512);
                }
                event(&mut historical, b'R', 512);
                event(&mut current, b'R', 388);
                if mode != "sd_removed" {
                    event(&mut historical, b'R', 512);
                }
                for log in [&mut historical, &mut current] {
                    event(log, b'C', 0);
                    if mode == "sd_close_fail" {
                        event(log, b'M', 0);
                    }
                }
                assert_eq!(trace.fatfs, historical, "{chip} {mode} cb6427c");
                assert_eq!(fs.log, current, "{chip} {mode} 7f646b9");
                if mode != "sd_read" {
                    assert_eq!(bytes.pop().unwrap(), b"err: read\r\n");
                    if mode == "sd_removed" {
                        assert_eq!(bytes.pop().unwrap(), vec![0; 388]);
                    }
                }
            } else {
                assert_eq!(fs.log, trace.fatfs, "{chip} {mode}");
            }
            assert_eq!(
                bytes,
                trace.values(b'H').collect::<Vec<_>>(),
                "{chip} {mode}"
            );
            assert_eq!(
                text,
                trace.values(b'T').collect::<Vec<_>>(),
                "{chip} {mode}"
            );
        }
    }
}

#[test]
#[ignore = "requires the original SD backup files from the campaign device"]
fn read_only_device_backups_match_the_c_loader() {
    let base =
        PathBuf::from(std::env::var_os("T09B_DEVICE_FIXTURES").expect("device backup directory"));
    for (chip, points) in BOARDS {
        let oracle = Oracle::new(chip);
        for (name, expected, max_ulp) in [
            ("TEST1.S1P", &b""[..], 1),
            ("BADSNP.S1P", b"Format err", 0),
        ] {
            let data = fs::read(base.join(name)).unwrap();
            compare_touchstone(
                &oracle,
                "s1p",
                &data,
                points,
                None,
                None,
                Some(expected),
                max_ulp,
            );
        }
        let mut mock = Mock {
            file: fs::read(base.join("BADCAL.CAL")).unwrap(),
            ..Default::default()
        };
        let c = Trace::with_data(&oracle.run("cal", Some(&mock.file)));
        let mut record = Record {
            points,
            image: vec![0; 212 + 40 * usize::from(points)],
            installed: false,
        };
        let result = read_result(&mut mock, &mut |file, size| {
            calibration::load(file, size, &mut [0; files::SCRATCH_BYTES], &mut record).map(|_| ())
        });
        assert_eq!(message(result), c.one(b'A'));
        assert_eq!(mock.log, c.fatfs);
        assert!(!record.installed);
        compare_script(&oracle, "cmd", &fs::read(base.join("SYN23.CMD")).unwrap());
        let data = fs::read(base.join("HELLO.TXT")).unwrap();
        let c = Trace::with_data(&oracle.run("sd_read", Some(&data)));
        let mut fs = Mock {
            file: data,
            ..Default::default()
        };
        let mut bytes = Vec::new();
        shell::read(
            &mut fs,
            b"HELLO.TXT",
            shell::ReadMode::Legacy,
            &mut [0; files::SCRATCH_BYTES],
            &mut |chunk| {
                bytes.push(chunk.to_vec());
                Ok(())
            },
        )
        .unwrap();
        assert_eq!(bytes, c.values(b'H').collect::<Vec<_>>());
        // The later reader accepts the same bytes without the baseline's EOF read.
        let mut expected = Vec::new();
        event(&mut expected, b'M', 1);
        event(&mut expected, b'O', 1);
        for block in fs.file.chunks(512) {
            event(&mut expected, b'R', block.len() as u32);
        }
        event(&mut expected, b'C', 0);
        assert_eq!(fs.log, expected);
    }
}

#[test]
fn both_screenshot_formats_match_c_bytes_and_write_calls() {
    // matrix: SD-BMP-SAVE H,H4 [set,effect]
    // matrix: SD-TIFF H,H4 [set,effect]
    for (chip, panel) in [("F072", Panel::H), ("F303", Panel::H4)] {
        let oracle = Oracle::new(chip);
        for (format, kind) in [("bmp", Kind::Bmp), ("tif", Kind::Tiff)] {
            let expected = oracle.run(format, None);
            let mut mock = Mock::default();
            image::save(
                &mut mock,
                b"TEST",
                kind,
                &panel,
                &mut [0; files::SCRATCH_BYTES],
                &mut Pixels::default(),
            )
            .unwrap();
            assert!(
                mock.log == expected,
                "{chip} {format}, first different byte {:?}",
                mock.log.iter().zip(&expected).position(|(a, b)| a != b)
            );
            assert_eq!(mock.file, payload(&expected));
        }
    }
}

#[test]
fn c_screenshots_load_on_both_targets_and_truncation_is_rejected() {
    // matrix: SD-BMP-LOAD H,H4 [query,error,effect]
    // matrix: SD-TIFF H,H4 [query,error,effect]
    for (chip, panel, width, height) in
        [("F072", Panel::H, 320, 240), ("F303", Panel::H4, 480, 320)]
    {
        let oracle = Oracle::new(chip);
        for (format, kind) in [("bmp", Kind::Bmp), ("tif", Kind::Tiff)] {
            let mut file = payload(&oracle.run(format, None));
            for malformed in [false, true] {
                if malformed {
                    file.truncate(file.len() - 1);
                }
                let reference = oracle.run(format, Some(&file));
                assert_eq!(reference[reference.len() - 5], b'E');
                let status =
                    u32::from_le_bytes(reference[reference.len() - 4..].try_into().unwrap());
                let mut mock = Mock {
                    file: file.clone(),
                    ..Default::default()
                };
                let mut display = Pixels::default();
                mock.mount().unwrap();
                let result = mock
                    .with_file(b"TEST", Open::Read, &mut |handle, _| {
                        image::load(
                            handle,
                            b"TEST",
                            kind,
                            &panel,
                            &mut [0; files::SCRATCH_BYTES],
                            &mut display,
                        )
                    })
                    .unwrap();
                assert_eq!(
                    result.io,
                    if status == 0 {
                        Ok(())
                    } else {
                        Err(Error::Format)
                    }
                );
                assert_eq!(status != 0, malformed);
                let mut trace = reference.as_slice();
                let mut fat = Vec::new();
                let mut drawn = Vec::new();
                while let Some((&op, rest)) = trace.split_first() {
                    let (parameter, after) = rest.split_at(4);
                    trace = after;
                    let n = u32::from_le_bytes(parameter.try_into().unwrap());
                    match op {
                        b'D' => {
                            event(&mut drawn, op, n);
                            let (bytes, after) = trace.split_at(width * 2);
                            trace = after;
                            drawn.extend_from_slice(bytes);
                        }
                        b'E' => break,
                        _ => event(&mut fat, op, n),
                    }
                }
                assert!(mock.log == fat, "{chip} {format}, malformed {malformed}");
                assert!(display.0 == drawn);
                assert_eq!(
                    drawn.len(),
                    (width * 2 + 5) * (height - usize::from(malformed))
                );
            }
        }
    }
}
