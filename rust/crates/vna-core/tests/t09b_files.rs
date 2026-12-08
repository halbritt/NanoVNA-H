use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::atomic::{AtomicUsize, Ordering};

use vna_core::files::{
    self, ClosedFile, Entry, Error, FileSystem, FsError, Kind, Open, OpenFile,
    image::{self, Panel, Screen},
};

fn event(log: &mut Vec<u8>, tag: u8, len: u32) {
    log.push(tag);
    log.extend_from_slice(&len.to_le_bytes());
}

#[derive(Default)]
struct Mock {
    file: Vec<u8>,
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
}

impl OpenFile for Mock {
    fn read(&mut self, buf: &mut [u8]) -> Result<usize, FsError> {
        event(&mut self.log, b'R', buf.len() as u32);
        let mut end = self.file.len();
        if self.rewound
            && let Some(limit) = self.second_limit
        {
            end = end.min(limit);
        }
        let count = buf.len().min(end.saturating_sub(self.pos));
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

    fn seek(&mut self, offset: u64) -> Result<(), FsError> {
        event(&mut self.log, b'S', offset as u32);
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
        operation: &mut dyn FnMut(&mut dyn OpenFile, u64) -> Result<(), Error>,
    ) -> Result<ClosedFile, FsError> {
        event(&mut self.log, b'O', if mode == Open::Read { 1 } else { 11 });
        if mode == Open::Replace {
            self.file.clear();
        }
        self.pos = 0;
        self.rewound = false;
        let len = self.file.len() as u64;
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
        _: Option<&[u8]>,
        visit: &mut dyn FnMut(&Entry) -> bool,
    ) -> Result<(), FsError> {
        event(&mut self.log, b'L', 0);
        for entry in &self.entries {
            if !visit(entry) {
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
    let start = source.find(first).unwrap();
    let tail = &source[start..];
    &tail[..tail.find(next).unwrap()]
}

struct Oracle(PathBuf);

impl Oracle {
    fn new(chip: &str) -> Self {
        let crate_dir = Path::new(env!("CARGO_MANIFEST_DIR"));
        let repo = crate_dir.join("../../..");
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
        let functions = [
            between(
                &ui,
                "static __attribute__((noinline)) FRESULT sd_write_full",
                "static FILE_SAVE_CALLBACK(save_snp)",
            ),
            between(&common, "void swap_bytes(", "void _delay_8t("),
            between(&ui, "#define BMP_UINT32", "// Calibration save / load"),
            between(
                &ui,
                "static FRESULT ui_create_file(",
                "static bool save_retry_notice",
            ),
        ];
        fs::write(oracle.0.join("t09b-functions.inc"), functions.join("\n")).unwrap();
        let mut cc = Command::new(std::env::var_os("CC").unwrap_or_else(|| "cc".into()));
        cc.current_dir(&repo)
            .args([
                "-std=c11",
                "-O2",
                "-fno-fast-math",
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
        let mut command = Command::new(self.0.join("oracle"));
        command.args([format, if read.is_some() { "read" } else { "write" }]);
        if let Some(bytes) = read {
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

#[test]
fn both_screenshot_formats_match_c_bytes_and_write_calls() {
    for (chip, panel) in [("F072", Panel::H), ("F303", Panel::H4)] {
        let oracle = Oracle::new(chip);
        for (format, kind) in [("bmp", Kind::Bmp), ("tif", Kind::Tiff)] {
            let expected = oracle.run(format, None);
            let mut mock = Mock::default();
            image::save(
                &mut mock,
                b"TEST",
                kind,
                panel,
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
                            panel,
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
