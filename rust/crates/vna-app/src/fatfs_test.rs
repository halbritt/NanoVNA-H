extern crate std;

use self::std::{vec, vec::Vec};
use vna_core::files::{self, Error, FsError, Kind, Open, browser, shell};
use vna_drivers::sd::DiskResult;
use vna_fatfs::DiskBackend;
use vna_hal::workspace::HWorkspace;

pub(super) struct Fat12Disk {
    pub(super) bytes: Vec<u8>,
    fail_sync: bool,
    fail_next_read: bool,
    bad_sector: Option<u32>,
}

impl Fat12Disk {
    pub(super) fn new() -> Self {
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
            fail_next_read: false,
            bad_sector: None,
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
        if core::mem::take(&mut self.fail_next_read) || self.bad_sector == Some(sector) {
            return DiskResult::Error;
        }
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

static VOLUME: std::sync::Mutex<()> = std::sync::Mutex::new(());

#[test]
fn mount_errors_report_no_card_and_the_same_workspace_can_retry() {
    let _guard = VOLUME.lock().unwrap_or_else(|e| e.into_inner());
    let mut disk = Fat12Disk::new();
    disk.fail_next_read = true;
    let mut workspace = HWorkspace::new();
    files::with_fatfs(&mut workspace.storage(), &mut disk, |fs, _| {
        assert!(matches!(
            super::files::mount_for_console(fs),
            Err(vna_core::console::backend::SdError::NoCard)
        ));
        assert_eq!(fs.mount(), Ok(()));
        assert_eq!(shell::delete(fs, b"MISSING.BIN"), Err(FsError::NoFile));
    });
}

#[test]
fn fatfs_adapter_preserves_scoped_close_and_workspace_reuse() {
    let _guard = VOLUME.lock().unwrap_or_else(|e| e.into_inner());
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

#[test]
fn a_stopped_root_scan_releases_the_directory_and_pattern() {
    let _guard = VOLUME.lock().unwrap_or_else(|e| e.into_inner());
    let mut disk = Fat12Disk::new();
    let mut workspace = HWorkspace::new();
    files::with_fatfs(&mut workspace.storage(), &mut disk, |fs, scratch| {
        scratch.fill(0xa5);
        for name in [b"BETA.BIN".as_slice(), b"SKIP.TXT", b"ALPHA.BIN"] {
            files::create(fs, name, &mut |_| Ok(())).unwrap();
        }
        let mut names = Vec::new();
        fs.walk_dir(Some(b"*.bin"), &mut |entry| {
            names.push(entry.name().to_vec());
            false
        })
        .unwrap();
        assert_eq!(names, [b"BETA.BIN"]);
        assert_eq!(
            fs.walk_dir(Some(b"bad\0name"), &mut |_| panic!(
                "invalid pattern visited an entry"
            )),
            Err(FsError::Io)
        );
        names.clear();
        fs.walk_dir(None, &mut |entry| {
            names.push(entry.name().to_vec());
            true
        })
        .unwrap();
        assert_eq!(names, [b"BETA.BIN".as_slice(), b"SKIP.TXT", b"ALPHA.BIN"]);
        assert!(scratch.iter().all(|&byte| byte == 0xa5));
    });
}

#[test]
fn browser_keeps_ordered_entries_before_a_directory_read_error() {
    let mut disk = Fat12Disk::new();
    let mut workspace = HWorkspace::new();
    files::with_fatfs(&mut workspace.storage(), &mut disk, |fs, _| {
        for index in 0..18 {
            let name = std::format!("D{index:02}.CAL");
            files::create(fs, name.as_bytes(), &mut |_| Ok(())).unwrap();
        }
    });
    // The FAT12 root begins in sector 19, with 16 entries per sector.
    for (sector, expected) in [(19, 0), (20, 16)] {
        disk.bad_sector = Some(sector);
        files::with_fatfs(&mut workspace.storage(), &mut disk, |fs, _| {
            let mut count = 0;
            assert_eq!(
                browser::page(fs, Kind::Cal, 0, 30, false, &mut |i, entry| {
                    assert_eq!(entry.name(), std::format!("D{i:02}.CAL").as_bytes());
                    count += 1;
                }),
                Ok(expected)
            );
            assert_eq!(count, expected);
            assert_eq!(fs.walk_dir(None, &mut |_| true), Err(FsError::Io));
        });
    }
}
