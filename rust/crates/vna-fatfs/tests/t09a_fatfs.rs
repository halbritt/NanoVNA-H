use std::cell::{Cell, RefCell};
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;
use vna_fatfs::{DiskBackend, FatError, OpenMode, SdDisk, attr, pack_fattime};
use vna_fatfs::{f072, f303};
use vna_hal::workspace::{H4Workspace, HWorkspace};
use vna_sd::sd::{
    DiskResult, Monotonic, SECTOR_SIZE, STA_NOINIT, SdCard, SpiBus, SpiMode, SpiTransaction, Ticks,
};

#[derive(Clone)]
struct RamDisk {
    sectors: Vec<u8>,
    ready: bool,
    present: bool,
    write_protect: bool,
    writes_remaining: Option<usize>,
    last_fattime: u32,
}

impl RamDisk {
    fn from_image(bytes: Vec<u8>) -> Self {
        assert_eq!(bytes.len() % SECTOR_SIZE, 0);
        Self {
            sectors: bytes,
            ready: false,
            present: true,
            write_protect: false,
            writes_remaining: None,
            last_fattime: pack_fattime(2026, 12, 8, 13, 30, 0),
        }
    }

    fn sector_count(&self) -> u32 {
        (self.sectors.len() / SECTOR_SIZE) as u32
    }
}

impl DiskBackend for RamDisk {
    fn initialize(&mut self) -> u8 {
        if !self.present {
            self.ready = false;
            return STA_NOINIT;
        }
        self.ready = true;
        0
    }

    fn status(&self) -> u8 {
        if self.present && self.ready {
            0
        } else {
            STA_NOINIT
        }
    }

    fn read(&mut self, sector: u32, dst: &mut [u8]) -> DiskResult {
        if !self.present || !self.ready {
            return DiskResult::NotReady;
        }
        let start = (sector as usize) * SECTOR_SIZE;
        let end = start + dst.len();
        if end > self.sectors.len() {
            return DiskResult::InvalidParameter;
        }
        dst.copy_from_slice(&self.sectors[start..end]);
        DiskResult::Ok
    }

    fn write(&mut self, sector: u32, src: &[u8]) -> DiskResult {
        if !self.present || !self.ready {
            return DiskResult::NotReady;
        }
        if self.write_protect {
            return DiskResult::WriteProtected;
        }
        let count = src.len() / SECTOR_SIZE;
        if let Some(rem) = &mut self.writes_remaining {
            if *rem == 0 {
                return DiskResult::Error;
            }
            if count > *rem {
                let partial = (*rem) * SECTOR_SIZE;
                let start = (sector as usize) * SECTOR_SIZE;
                self.sectors[start..start + partial].copy_from_slice(&src[..partial]);
                *rem = 0;
                return DiskResult::Error;
            }
            *rem -= count;
        }
        let start = (sector as usize) * SECTOR_SIZE;
        let end = start + src.len();
        if end > self.sectors.len() {
            return DiskResult::InvalidParameter;
        }
        self.sectors[start..end].copy_from_slice(src);
        DiskResult::Ok
    }

    fn sync(&mut self) -> DiskResult {
        if !self.present || !self.ready {
            return DiskResult::NotReady;
        }
        if self.writes_remaining == Some(0) {
            return DiskResult::Error;
        }
        DiskResult::Ok
    }

    fn sector_count(&self) -> Option<u32> {
        Some(self.sector_count())
    }

    fn fattime(&mut self) -> u32 {
        self.last_fattime
    }
}

fn create_mkfs_image(name: &str, size_mib: usize, kind: &str) -> (PathBuf, Vec<u8>) {
    let dir = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join("fatfs_imgs");
    fs::create_dir_all(&dir).expect("create image dir");
    let path = dir.join(format!("{name}.img"));
    let data = vec![0u8; size_mib * 1024 * 1024];
    fs::write(&path, &data).expect("write blank img");

    let out = match kind {
        "fat12" => Command::new("/usr/sbin/mkfs.fat")
            .args(["-F", "12", "-n", "VNAH12"])
            .arg(&path)
            .output()
            .expect("mkfs.fat -F 12"),
        "fat16" => Command::new("/usr/sbin/mkfs.fat")
            .args(["-F", "16", "-n", "VNAH16"])
            .arg(&path)
            .output()
            .expect("mkfs.fat -F 16"),
        "fat32" => Command::new("/usr/sbin/mkfs.fat")
            .args(["-F", "32", "-n", "VNAH32"])
            .arg(&path)
            .output()
            .expect("mkfs.fat -F 32"),
        "exfat" => Command::new("/usr/sbin/mkfs.exfat")
            .args(["-L", "VNAEXFAT"])
            .arg(&path)
            .output()
            .expect("mkfs.exfat"),
        _ => panic!("unknown kind {kind}"),
    };
    assert!(
        out.status.success(),
        "mkfs {kind} failed: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    let img = fs::read(&path).expect("read formatted img");
    (path, img)
}

fn run_fsck(path: &Path, is_exfat: bool) -> std::process::Output {
    if is_exfat {
        Command::new("/usr/sbin/fsck.exfat")
            .arg("-n")
            .arg(path)
            .output()
            .expect("fsck.exfat")
    } else {
        Command::new("/usr/sbin/fsck.fat")
            .arg("-n")
            .arg(path)
            .output()
            .expect("fsck.fat")
    }
}

fn assert_fsck_clean(path: &Path, bytes: &[u8], is_exfat: bool) {
    fs::write(path, bytes).expect("write updated img");
    let out = run_fsck(path, is_exfat);
    assert!(
        out.status.success(),
        "fsck failed:\nstdout: {}\nstderr: {}",
        String::from_utf8_lossy(&out.stdout),
        String::from_utf8_lossy(&out.stderr)
    );
}

#[test]
fn workspace_fit_bounds() {
    const {
        assert!(f072::WORKSPACE_REQUIRED_BYTES <= 2048);
        assert!(f303::WORKSPACE_REQUIRED_BYTES <= 2048);
    }
}

#[test]
fn unmounted_hooks_return_not_ready() {
    let mut sector = [0u8; 512];
    let mut word = 0u16;

    assert_eq!(f072::unmounted_hooks::disk_status(0), STA_NOINIT);
    assert_eq!(f072::unmounted_hooks::disk_initialize(0), STA_NOINIT);
    // SAFETY: `sector` holds 512 bytes for 1 sector, and `word` is valid for ioctl test.
    unsafe {
        assert_eq!(
            f072::unmounted_hooks::disk_read(0, sector.as_mut_ptr(), 0, 1),
            DiskResult::NotReady as u32
        );
        assert_eq!(
            f072::unmounted_hooks::disk_write(0, sector.as_ptr(), 0, 1),
            DiskResult::NotReady as u32
        );
        assert_eq!(
            f072::unmounted_hooks::disk_ioctl(0, 0, (&raw mut word).cast()),
            DiskResult::NotReady as u32
        );
    }
    assert_eq!(f072::unmounted_hooks::get_fattime(), 0);

    assert_eq!(f303::unmounted_hooks::disk_status(0), STA_NOINIT);
    assert_eq!(f303::unmounted_hooks::disk_initialize(0), STA_NOINIT);
    // SAFETY: `sector` holds 512 bytes for 1 sector, and `word` is valid for ioctl test.
    unsafe {
        assert_eq!(
            f303::unmounted_hooks::disk_read(0, sector.as_mut_ptr(), 0, 1),
            DiskResult::NotReady as u32
        );
        assert_eq!(
            f303::unmounted_hooks::disk_write(0, sector.as_ptr(), 0, 1),
            DiskResult::NotReady as u32
        );
        assert_eq!(
            f303::unmounted_hooks::disk_ioctl(0, 0, (&raw mut word).cast()),
            DiskResult::NotReady as u32
        );
    }
    assert_eq!(f303::unmounted_hooks::get_fattime(), 0);
}

fn exercise_fat_072(name: &str, kind: &str, size_mib: usize) {
    let (img_path, img_bytes) = create_mkfs_image(name, size_mib, kind);
    let mut disk = RamDisk::from_image(img_bytes);
    let mut ws = HWorkspace::new();

    {
        let mut storage = ws.storage();
        let mut vol = f072::MountedVolume::mount(&mut storage, &mut disk).expect("mount");

        vol.mkdir(&mut disk, b"SWEEPS").expect("mkdir");
        {
            let (fs, scratch) = vol.split();
            scratch[..12].copy_from_slice(b"S11 CALIB 01");
            fs.with_file(
                &mut disk,
                b"SWEEPS/CAL.S1P",
                OpenMode::READ_WRITE_CREATE_ALWAYS,
                &mut |file| {
                    assert_eq!(file.write(&scratch[..12]).unwrap(), 12);
                    file.sync().expect("sync");
                    file.seek(4).expect("seek");
                    assert_eq!(file.write(b"TRACE").unwrap(), 5);
                    assert_eq!(file.size(), 12);
                    assert_eq!(file.tell(), 9);
                },
            )
            .expect("create")
            .expect("close");
        }

        // Duplicate + rename + unlink + append + stat
        vol.with_file(
            &mut disk,
            b"TEMP.TXT",
            OpenMode::READ_WRITE_CREATE_ALWAYS,
            &mut |f2| {
                assert_eq!(f2.write(b"ABC").unwrap(), 3);
            },
        )
        .unwrap()
        .unwrap();
        vol.with_file(
            &mut disk,
            b"TEMP.TXT",
            OpenMode::WRITE.union(OpenMode::OPEN_APPEND),
            &mut |f2| {
                assert_eq!(f2.write(b"DEF").unwrap(), 3);
            },
        )
        .unwrap()
        .unwrap();
        vol.rename(&mut disk, b"TEMP.TXT", b"SWEEPS/KEEP.TXT")
            .unwrap();
        vol.with_file(
            &mut disk,
            b"JUNK.BIN",
            OpenMode::READ_WRITE_CREATE_ALWAYS,
            &mut |f_junk| {
                assert_eq!(f_junk.write(b"DEL").unwrap(), 3);
            },
        )
        .unwrap()
        .unwrap();
        vol.unlink(&mut disk, b"JUNK.BIN").unwrap();
        let mut st = f072::FileInfo::empty();
        assert_eq!(
            vol.stat(&mut disk, b"JUNK.BIN", &mut st),
            Err(FatError::NoFile)
        );

        // CP866 non-UTF-8 short filename round-trip through &[u8] paths and FileInfo::name_bytes()
        let cp866_name = b"CP866\x80.TXT";
        vol.with_file(
            &mut disk,
            cp866_name,
            OpenMode::READ_WRITE_CREATE_ALWAYS,
            &mut |f| {
                assert_eq!(f.write(b"CP").unwrap(), 2);
            },
        )
        .unwrap()
        .unwrap();
        vol.stat(&mut disk, cp866_name, &mut st).unwrap();
        assert_eq!(st.name_bytes(), cp866_name);
        assert_eq!(st.size, 2);

        vol.stat(&mut disk, b"SWEEPS/KEEP.TXT", &mut st).unwrap();
        let _: u32 = st.size;
        assert_eq!(st.size, 6);
        assert_ne!(st.attrib & attr::ARCHIVE, 0);
        assert!(st.date != 0);

        // Read dir and find pattern
        let mut dir = vol.opendir(&mut disk, b"SWEEPS").unwrap();
        let mut names = Vec::new();
        while dir.read_next(&mut disk, &mut st).unwrap() {
            names.push(st.name_str().unwrap().to_string());
        }
        dir.close(&mut disk).unwrap();
        assert!(names.contains(&"CAL.S1P".to_string()));
        assert!(names.contains(&"KEEP.TXT".to_string()));

        let (mut fdir, found) = vol
            .find_first(&mut disk, b"SWEEPS", b"*.S1P", &mut st)
            .unwrap();
        assert!(found);
        assert_eq!(st.name_str(), Some("CAL.S1P"));
        assert!(!fdir.find_next(&mut disk, &mut st).unwrap());
        fdir.close(&mut disk).unwrap();

        assert!(vol.free_clusters(&mut disk).unwrap() > 0);
    }

    assert_fsck_clean(&img_path, &disk.sectors, false);

    // Remount and read back modified content
    let mut disk2 = RamDisk::from_image(disk.sectors);
    let mut storage2 = ws.storage();
    let mut vol2 = f072::MountedVolume::mount(&mut storage2, &mut disk2).unwrap();
    vol2.with_file(&mut disk2, b"SWEEPS/CAL.S1P", OpenMode::READ, &mut |f| {
        let mut out = [0u8; 32];
        let n = f.read(&mut out).unwrap();
        assert_eq!(&out[..n], b"S11 TRACE 01");
    })
    .unwrap()
    .unwrap();
}

#[test]
fn fat12_fat16_fat32_f072_roundtrip_and_fsck() {
    exercise_fat_072("f072_12", "fat12", 2);
    exercise_fat_072("f072_16", "fat16", 16);
    exercise_fat_072("f072_32", "fat32", 36);
}

#[test]
fn fat32_f303_roundtrip_and_fsck() {
    let (img_path, img_bytes) = create_mkfs_image("f303_fat32", 36, "fat32");
    let mut disk = RamDisk::from_image(img_bytes);
    let mut ws = H4Workspace::new();
    {
        let mut storage = ws.storage();
        let mut vol =
            f303::MountedVolume::mount(&mut storage, &mut disk).expect("mount fat32 f303");
        vol.with_file(
            &mut disk,
            b"TRACE_01.S1P",
            OpenMode::READ_WRITE_CREATE_ALWAYS,
            &mut |f| {
                assert_eq!(f.write(b"F303_FAT32_OK").unwrap(), 13);
            },
        )
        .unwrap()
        .unwrap();
    }
    assert_fsck_clean(&img_path, &disk.sectors, false);
}

#[test]
fn exfat_and_lfn_f303_roundtrip_and_fsck() {
    let (img_path, img_bytes) = create_mkfs_image("f303_exfat", 16, "exfat");
    let mut disk = RamDisk::from_image(img_bytes);
    let mut ws = H4Workspace::new();

    {
        let mut storage = ws.storage();
        let mut vol = f303::MountedVolume::mount(&mut storage, &mut disk).expect("mount exfat");
        vol.mkdir(&mut disk, b"captures").unwrap();

        let lfn_name = b"captures/sweep_band_01.s2p";
        vol.with_file(
            &mut disk,
            lfn_name,
            OpenMode::READ_WRITE_CREATE_ALWAYS,
            &mut |f| {
                let payload = vec![0x5Au8; 4096];
                assert_eq!(f.write(&payload).unwrap(), 4096);
                f.seek(2048).unwrap();
                f.truncate().unwrap();
                let _: u64 = f.size();
                assert_eq!(f.size(), 2048);
            },
        )
        .unwrap()
        .unwrap();

        // Second file + rename + find
        vol.with_file(
            &mut disk,
            b"captures/temp_item.bmp",
            OpenMode::READ_WRITE_CREATE_ALWAYS,
            &mut |f2| {
                assert_eq!(f2.write(b"BM1234").unwrap(), 6);
            },
        )
        .unwrap()
        .unwrap();
        vol.rename(
            &mut disk,
            b"captures/temp_item.bmp",
            b"captures/screen_shot_1.bmp",
        )
        .unwrap();

        let mut info = f303::FileInfo::empty();
        let (mut fdir, found) = vol
            .find_first(&mut disk, b"captures", b"*.s2p", &mut info)
            .unwrap();
        assert!(found);
        assert_eq!(info.name_str(), Some("sweep_band_01.s2p"));
        let _: u64 = info.size;
        assert_eq!(info.size, 2048);
        assert!(!fdir.find_next(&mut disk, &mut info).unwrap());
        fdir.close(&mut disk).unwrap();

        let mut dir = vol.opendir(&mut disk, b"captures").unwrap();
        let mut seen = Vec::new();
        while dir.read_next(&mut disk, &mut info).unwrap() {
            seen.push(info.name_str().unwrap().to_string());
        }
        dir.close(&mut disk).unwrap();
        assert!(seen.contains(&"sweep_band_01.s2p".to_string()));
        assert!(seen.contains(&"screen_shot_1.bmp".to_string()));
    }

    assert_fsck_clean(&img_path, &disk.sectors, true);

    // Remount and verify data
    let mut disk2 = RamDisk::from_image(disk.sectors);
    let mut storage2 = ws.storage();
    let mut vol2 = f303::MountedVolume::mount(&mut storage2, &mut disk2).unwrap();
    vol2.with_file(
        &mut disk2,
        b"captures/sweep_band_01.s2p",
        OpenMode::READ,
        &mut |f| {
            let mut buf = vec![0u8; 2048];
            assert_eq!(f.read(&mut buf).unwrap(), 2048);
            assert!(buf.iter().all(|&b| b == 0x5A));
        },
    )
    .unwrap()
    .unwrap();
}

#[test]
fn failure_modes_full_disk_power_cut_card_removed_and_negatives() {
    // 1. Full disk (FAT12 2 MiB): write baseline file, fill disk with second file, verify prior file intact
    let (full_path, full_img) = create_mkfs_image("full_disk", 2, "fat12");
    let mut full_disk = RamDisk::from_image(full_img);
    let mut ws = HWorkspace::new();
    {
        let mut storage = ws.storage();
        let mut vol = f072::MountedVolume::mount(&mut storage, &mut full_disk).unwrap();
        vol.with_file(
            &mut full_disk,
            b"GOOD.DAT",
            OpenMode::READ_WRITE_CREATE_ALWAYS,
            &mut |keep| {
                assert_eq!(keep.write(b"INTACT").unwrap(), 6);
            },
        )
        .unwrap()
        .unwrap();
        vol.with_file(
            &mut full_disk,
            b"FILL.BIN",
            OpenMode::READ_WRITE_CREATE_ALWAYS,
            &mut |filler| {
                let chunk = [0xAAu8; 4096];
                let mut hit_full = false;
                for i in 0..1000 {
                    match filler.write(&chunk) {
                        Ok(n) if n < chunk.len() => {
                            hit_full = true;
                            break;
                        }
                        Err(FatError::Denied | FatError::DiskErr) => {
                            hit_full = true;
                            break;
                        }
                        Ok(_) => {}
                        Err(other) => panic!(
                            "unexpected full-disk err at i={i} size={}: {other:?}",
                            filler.size()
                        ),
                    }
                }
                assert!(hit_full, "expected FAT12 2 MiB disk to reach full capacity");
            },
        )
        .unwrap()
        .unwrap();
    }
    assert_fsck_clean(&full_path, &full_disk.sectors, false);

    // 2. Power-cut mid-write: limit allowed sector writes after baseline commit
    struct SharedRam<'a>(&'a RefCell<RamDisk>);
    impl DiskBackend for SharedRam<'_> {
        fn initialize(&mut self) -> u8 {
            self.0.borrow_mut().initialize()
        }
        fn status(&self) -> u8 {
            self.0.borrow().status()
        }
        fn read(&mut self, sector: u32, dst: &mut [u8]) -> DiskResult {
            self.0.borrow_mut().read(sector, dst)
        }
        fn write(&mut self, sector: u32, src: &[u8]) -> DiskResult {
            self.0.borrow_mut().write(sector, src)
        }
        fn sector_count(&self) -> Option<u32> {
            DiskBackend::sector_count(&*self.0.borrow())
        }
        fn sync(&mut self) -> DiskResult {
            self.0.borrow_mut().sync()
        }
        fn fattime(&mut self) -> u32 {
            self.0.borrow_mut().fattime()
        }
    }

    let (_, pwr_img) = create_mkfs_image("power_cut", 2, "fat12");
    let pwr_cell = RefCell::new(RamDisk::from_image(pwr_img));
    let mut pwr_disk = SharedRam(&pwr_cell);
    {
        let mut storage = ws.storage();
        let mut vol = f072::MountedVolume::mount(&mut storage, &mut pwr_disk).unwrap();
        vol.with_file(
            &mut pwr_disk,
            b"BASE.TXT",
            OpenMode::READ_WRITE_CREATE_ALWAYS,
            &mut |base| {
                assert_eq!(base.write(b"SAFE_DATA").unwrap(), 9);
            },
        )
        .unwrap()
        .unwrap();

        let mut victim_io = Ok(());
        let close_res = vol
            .with_file(
                &mut pwr_disk,
                b"CUT.BIN",
                OpenMode::READ_WRITE_CREATE_ALWAYS,
                &mut |victim| {
                    pwr_cell.borrow_mut().writes_remaining = Some(1);
                    let big = [0x77u8; 8192];
                    victim_io = victim.write(&big).map(|_| ());
                },
            )
            .unwrap();
        assert_eq!(victim_io, Err(FatError::DiskErr));
        // Close must also return error AND invalidate/unmount the volume (`MountInvalidated`).
        assert!(close_res.is_err());
        let mut st = f072::FileInfo::empty();
        assert_eq!(
            vol.stat(&mut pwr_disk, b"BASE.TXT", &mut st),
            Err(FatError::MountInvalidated)
        );
    }
    // Remount after power cycle (restore write ability) still reads BASE.TXT safely
    pwr_cell.borrow_mut().writes_remaining = None;
    {
        let mut storage = ws.storage();
        let mut vol = f072::MountedVolume::mount(&mut storage, &mut pwr_disk).unwrap();
        vol.with_file(&mut pwr_disk, b"BASE.TXT", OpenMode::READ, &mut |base| {
            let mut buf = [0u8; 16];
            let n = base.read(&mut buf).unwrap();
            assert_eq!(&buf[..n], b"SAFE_DATA");
        })
        .unwrap()
        .unwrap();
    }

    // 3. Card removed mid-session + negative open/unlink/bad-image controls
    {
        let mut storage = ws.storage();
        let mut vol = f072::MountedVolume::mount(&mut storage, &mut pwr_disk).unwrap();
        assert_eq!(
            vol.with_file(&mut pwr_disk, b"MISSING.TXT", OpenMode::READ, &mut |_| {})
                .err(),
            Some(FatError::NoFile)
        );
        assert_eq!(
            vol.with_file(
                &mut pwr_disk,
                b"BASE.TXT",
                OpenMode::CREATE_NEW,
                &mut |_| {}
            )
            .err(),
            Some(FatError::Exist)
        );
        assert_eq!(
            vol.with_file(&mut pwr_disk, b"BAD\0NAME", OpenMode::READ, &mut |_| {})
                .err(),
            Some(FatError::InvalidName)
        );
        let close_res = vol
            .with_file(&mut pwr_disk, b"BASE.TXT", OpenMode::READ, &mut |f| {
                assert_eq!(f.write(b"NO"), Err(FatError::Denied));
                pwr_cell.borrow_mut().present = false;
                let mut tmp = [0u8; 8];
                let _ = f.read(&mut tmp);
            })
            .unwrap();
        assert!(close_res.is_err());
    }

    // Negative controls:
    // 1) Corrupt FAT sector fails fsck.fat -n
    let mut bad_fat_img = full_disk.sectors.clone();
    bad_fat_img[512] ^= 0xFF;
    let bad_path = full_path.with_file_name("corrupt_fat_negative.img");
    std::fs::write(&bad_path, &bad_fat_img).unwrap();
    assert!(!run_fsck(&bad_path, false).status.success());

    // 2) Corrupt boot jump/signature fails mount
    let mut bad_img = full_disk.sectors.clone();
    bad_img[0] = 0x00;
    bad_img[510] = 0x00;
    let mut bad_disk = RamDisk::from_image(bad_img);
    let mut storage = ws.storage();
    assert_eq!(
        f072::MountedVolume::mount(&mut storage, &mut bad_disk).err(),
        Some(FatError::NoFilesystem)
    );
}

struct ImageSpiCard<'a> {
    sectors: &'a mut [u8],
    present: bool,
    rx_queue: Vec<u8>,
    rx_pos: usize,
    cmd_buf: [u8; 6],
    cmd_idx: usize,
    pending_write: Option<PendingWrite>,
}

struct PendingWrite {
    sector: usize,
    buf: Vec<u8>,
}

impl<'a> ImageSpiCard<'a> {
    fn new(sectors: &'a mut [u8]) -> Self {
        Self {
            sectors,
            present: true,
            rx_queue: Vec::new(),
            rx_pos: 0,
            cmd_buf: [0; 6],
            cmd_idx: 0,
            pending_write: None,
        }
    }

    fn xfer(&mut self, tx: u8) -> u8 {
        if !self.present {
            self.rx_queue.clear();
            self.rx_pos = 0;
            self.cmd_idx = 0;
            self.pending_write = None;
            return 0xFF;
        }
        if self.rx_pos < self.rx_queue.len() {
            let b = self.rx_queue[self.rx_pos];
            self.rx_pos += 1;
            return b;
        }
        if let Some(pw) = &mut self.pending_write {
            pw.buf.push(tx);
            // Expect start token (1) + 512 bytes data + 2 bytes CRC
            if pw.buf.len() == 1 + 512 + 2 && pw.buf[0] == 0xFE {
                let start = pw.sector * 512;
                self.sectors[start..start + 512].copy_from_slice(&pw.buf[1..513]);
                self.pending_write = None;
                self.rx_queue.clear();
                self.rx_pos = 0;
                self.rx_queue.push(0x05); // DATA_ACCEPTED
            }
            return 0xFF;
        }
        if self.cmd_idx > 0 || (tx & 0xC0) == 0x40 {
            self.cmd_buf[self.cmd_idx] = tx;
            self.cmd_idx += 1;
            if self.cmd_idx == 6 {
                self.cmd_idx = 0;
                self.handle_cmd();
            }
            return 0xFF;
        }
        0xFF
    }

    fn handle_cmd(&mut self) {
        let cmd = self.cmd_buf[0] & 0x3F;
        let arg = u32::from_be_bytes([
            self.cmd_buf[1],
            self.cmd_buf[2],
            self.cmd_buf[3],
            self.cmd_buf[4],
        ]);
        self.rx_queue.clear();
        self.rx_pos = 0;
        match cmd {
            0 | 55 => self.rx_queue.push(0x01),
            8 => self
                .rx_queue
                .extend_from_slice(&[0x01, 0x00, 0x00, 0x01, 0xAA]),
            41 => self.rx_queue.push(0x00),
            58 => self
                .rx_queue
                .extend_from_slice(&[0x00, 0x40, 0xFF, 0x80, 0x00]),
            17 => {
                self.rx_queue.push(0x00);
                self.rx_queue.push(0xFE);
                let start = (arg as usize) * 512;
                self.rx_queue
                    .extend_from_slice(&self.sectors[start..start + 512]);
                self.rx_queue.extend_from_slice(&[0xFF, 0xFF]);
            }
            24 => {
                self.rx_queue.push(0x00);
                self.pending_write = Some(PendingWrite {
                    sector: arg as usize,
                    buf: Vec::with_capacity(515),
                });
            }
            _ => self.rx_queue.push(0x05),
        }
    }
}

struct SpiImgBus<'a, 'b>(&'a RefCell<ImageSpiCard<'b>>);
struct SpiImgTx<'a, 'b>(&'a RefCell<ImageSpiCard<'b>>);

impl SpiTransaction for SpiImgTx<'_, '_> {
    fn faulted(&self) -> bool {
        false
    }
    fn set_display_data(&mut self, _data: bool) {}
    fn write(&mut self, data: &[u8]) {
        let mut c = self.0.borrow_mut();
        for &b in data {
            let _ = c.xfer(b);
        }
    }
    fn read(&mut self, dst: &mut [u8]) {
        let mut c = self.0.borrow_mut();
        for slot in dst {
            *slot = c.xfer(0xFF);
        }
    }
    fn fill(&mut self, _: u16, _: usize) {}
    fn transfer_in_place(&mut self, data: &mut [u8]) {
        let mut c = self.0.borrow_mut();
        for b in data {
            *b = c.xfer(*b);
        }
    }
    fn start_write(&mut self, data: &[u8], render: &mut dyn FnMut()) {
        render();
        self.write(data);
    }
}

impl<'b> SpiBus for SpiImgBus<'_, 'b> {
    type Selected<'a>
        = SpiImgTx<'a, 'b>
    where
        Self: 'a;
    fn select(&mut self, _: SpiMode) -> Self::Selected<'_> {
        SpiImgTx(self.0)
    }
    fn idle_clocks(&mut self, _: usize, _: u32) {}
    fn take_fault(&mut self) -> bool {
        false
    }
}

struct ImgClock(Cell<u32>);
impl Monotonic for ImgClock {
    fn now(&self) -> Ticks {
        Ticks(self.0.get())
    }
    fn delay(&self, duration: Ticks) {
        self.0.set(self.0.get().wrapping_add(duration.0));
    }
}

#[test]
fn end_to_end_fatfs_hooks_through_sd_spi_driver() {
    let (img_path, mut sectors) = create_mkfs_image("spi_e2e", 2, "fat12");
    {
        let card_model = RefCell::new(ImageSpiCard::new(&mut sectors));
        let mut bus = SpiImgBus(&card_model);
        let clock = ImgClock(Cell::new(0));
        let mut sd = SdCard::c_compat();
        let mut time_fn = || pack_fattime(2026, 12, 8, 13, 45, 0);
        let bus = RefCell::new(&mut bus);
        let mut disk = SdDisk::new_shared(&mut sd, &bus, &clock, &mut time_fn);

        let mut ws = HWorkspace::new();
        let mut storage = ws.storage();
        let mut vol = f072::MountedVolume::mount(&mut storage, &mut disk).unwrap();
        vol.with_file(
            &mut disk,
            b"SPI.TXT",
            OpenMode::READ_WRITE_CREATE_ALWAYS,
            &mut |f| {
                assert_eq!(f.write(b"VIA_SD_SPI").unwrap(), 10);
            },
        )
        .unwrap()
        .unwrap();

        // L4: card removal fails active sector I/O and fresh mounts; per-op re-mount recovers after reinsertion.
        card_model.borrow_mut().present = false;
        assert!(vol.free_clusters(&mut disk).is_err());
        drop(vol);
        {
            let mut ws2 = HWorkspace::new();
            let mut st2 = ws2.storage();
            assert!(f072::MountedVolume::mount(&mut st2, &mut disk).is_err());
        }

        // Reinsert card and verify per-operation re-mount reads back the file cleanly.
        card_model.borrow_mut().present = true;
        {
            let mut ws3 = HWorkspace::new();
            let mut st3 = ws3.storage();
            let mut vol3 = f072::MountedVolume::mount(&mut st3, &mut disk).unwrap();
            vol3.with_file(&mut disk, b"SPI.TXT", OpenMode::READ, &mut |f3| {
                let mut buf = [0u8; 10];
                assert_eq!(f3.read(&mut buf[..4]).unwrap(), 4);
                {
                    let mut bus = bus.try_borrow_mut().unwrap();
                    bus.select(SpiMode::DisplayWrite).fill(0, 16);
                }
                assert_eq!(f3.read(&mut buf[4..]).unwrap(), 6);
                assert_eq!(&buf, b"VIA_SD_SPI");
            })
            .unwrap()
            .unwrap();
        }
    }
    assert_fsck_clean(&img_path, &sectors, false);
}

#[test]
fn second_concurrent_mount_returns_error_without_deadlock_or_dangling_pointer() {
    let (_p0, img_a) = create_mkfs_image("m1_a", 2, "fat12");
    let (_p1, img_b) = create_mkfs_image("m1_b", 2, "fat12");

    // F072: second mount in a separate workspace must fail immediately with AlreadyMounted
    // rather than deadlocking or overwriting `FatFs[0]` while a file handle is live on A.
    let mut disk_a = RamDisk::from_image(img_a);
    let mut disk_b = RamDisk::from_image(img_b);
    let mut ws_a = HWorkspace::new();
    let mut ws_b = HWorkspace::new();
    let mut st_a = ws_a.storage();
    let vol_a = f072::MountedVolume::mount(&mut st_a, &mut disk_a).unwrap();
    {
        let mut st_b = ws_b.storage();
        assert!(matches!(
            f072::MountedVolume::mount(&mut st_b, &mut disk_b),
            Err(FatError::AlreadyMounted)
        ));
    }
    // Mount A's C `FatFs[0]` slot remained intact and usable after failed second mount + ws_b drop.
    let mut vol_a = vol_a;
    vol_a
        .with_file(
            &mut disk_a,
            b"KEEP.TXT",
            OpenMode::READ_WRITE_CREATE_ALWAYS,
            &mut |file_a| {
                assert_eq!(file_a.write(b"SAFE").unwrap(), 4);
            },
        )
        .unwrap()
        .unwrap();
    drop(vol_a);

    // After unmount, mounting B in a fresh workspace succeeds.
    let mut st_b = ws_b.storage();
    let vol_b = f072::MountedVolume::mount(&mut st_b, &mut disk_b).unwrap();
    drop(vol_b);

    // F303 enforces the same single-mount invariant independently of F072.
    let (_p2, img_f303_a) = create_mkfs_image("m1_303_a", 34, "fat32");
    let (_p3, img_f303_b) = create_mkfs_image("m1_303_b", 34, "fat32");
    let mut d3a = RamDisk::from_image(img_f303_a);
    let mut d3b = RamDisk::from_image(img_f303_b);
    let mut w3a = H4Workspace::new();
    let mut w3b = H4Workspace::new();
    let mut s3a = w3a.storage();
    let v3a = f303::MountedVolume::mount(&mut s3a, &mut d3a).unwrap();
    {
        let mut s3b = w3b.storage();
        assert!(matches!(
            f303::MountedVolume::mount(&mut s3b, &mut d3b),
            Err(FatError::AlreadyMounted)
        ));
    }
    drop(v3a);
    let mut s3b = w3b.storage();
    let _v3b = f303::MountedVolume::mount(&mut s3b, &mut d3b).unwrap();
}

#[test]
fn abandoning_1mib_written_file_closes_cleanly_on_fat12() {
    // M2 reviewer test: write 1 MiB to a new file on a 2 MiB FAT12 image, abandon/abort the
    // operation without manually calling close, unmount, and verify `fsck.fat -n` is clean.
    let (img_path, img_bytes) = create_mkfs_image("m2_1mib_abandon", 2, "fat12");
    let mut disk = RamDisk::from_image(img_bytes);
    let mut ws = HWorkspace::new();

    {
        let mut storage = ws.storage();
        let mut vol = f072::MountedVolume::mount(&mut storage, &mut disk).unwrap();
        let write_result: Result<(), FatError> = vol
            .with_file(
                &mut disk,
                b"ONE_MIB.BIN",
                OpenMode::READ_WRITE_CREATE_ALWAYS,
                &mut |file| {
                    let block = [0x5Cu8; 4096];
                    for _ in 0..256 {
                        assert_eq!(file.write(&block).unwrap(), block.len());
                    }
                    // Simulate caller returning early after writing 1 MiB (never calling close).
                },
            )
            .and_then(|close_res| close_res);
        assert_eq!(write_result, Ok(()));

        let mut info = f072::FileInfo::empty();
        vol.stat(&mut disk, b"ONE_MIB.BIN", &mut info).unwrap();
        assert_eq!(info.size, 1024 * 1024);
    }
    assert_fsck_clean(&img_path, &disk.sectors, false);

    // Also verify CloseGuard closes cleanly even across a panic unwind on host.
    let res = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        let mut storage = ws.storage();
        let mut vol = f072::MountedVolume::mount(&mut storage, &mut disk).unwrap();
        let _ = vol.with_file(
            &mut disk,
            b"UNWIND.BIN",
            OpenMode::READ_WRITE_CREATE_ALWAYS,
            &mut |file| {
                let block = [0xA3u8; 4096];
                for _ in 0..64 {
                    assert_eq!(file.write(&block).unwrap(), block.len());
                }
                panic!("simulated early unwind while file is written");
            },
        );
    }));
    assert!(res.is_err());
    assert_fsck_clean(&img_path, &disk.sectors, false);

    // OPEN 5: prove `CloseGuard::drop` actually closed and committed `UNWIND.BIN` (262,144 B vs 0 B no-op).
    let mut storage = ws.storage();
    let mut vol = f072::MountedVolume::mount(&mut storage, &mut disk).unwrap();
    let mut unwind_info = f072::FileInfo::empty();
    vol.stat(&mut disk, b"UNWIND.BIN", &mut unwind_info)
        .unwrap();
    assert_eq!(unwind_info.size, 64 * 4096);
}

#[test]
fn arm_fatfs_objects_match_firmware_flags() {
    fn find_arm_tool(name: &str) -> PathBuf {
        if let Some(dir) = std::env::var_os("ARM_GCC_BIN") {
            let p = PathBuf::from(dir).join(name);
            if p.exists() {
                return p;
            }
        }
        if let Some(home) = std::env::var_os("HOME") {
            let p = PathBuf::from(home)
                .join(".cache/toolchains/gcc-arm-none-eabi-8-2018-q4-major/bin")
                .join(name);
            if p.exists() {
                return p;
            }
        }
        PathBuf::from(name)
    }

    let manifest_dir = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    let workspace_dir = manifest_dir.join("../../");
    let baseline_out = Command::new(workspace_dir.join("checks/c-baseline"))
        .output()
        .expect("run checks/c-baseline");
    assert!(
        baseline_out.status.success(),
        "checks/c-baseline failed: {}",
        String::from_utf8_lossy(&baseline_out.stderr)
    );
    let fatfs_dir =
        PathBuf::from(String::from_utf8(baseline_out.stdout).unwrap().trim()).join("FatFs");
    let target_dir = std::env::var_os("CARGO_TARGET_DIR")
        .map(PathBuf::from)
        .unwrap_or_else(|| workspace_dir.join("target"));
    let gcc = find_arm_tool("arm-none-eabi-gcc");
    let ar = find_arm_tool("arm-none-eabi-ar");
    let objdump = find_arm_tool("arm-none-eabi-objdump");

    let ver_out = Command::new(&gcc).arg("-dumpfullversion").output().unwrap();
    assert!(ver_out.status.success());
    assert_eq!(String::from_utf8_lossy(&ver_out.stdout).trim(), "8.2.1");

    let cases: &[(&str, &[&str], &[&str])] = &[
        (
            "thumbv6m-none-eabi",
            &["-mcpu=cortex-m0", "-mthumb"],
            &["ff.o"],
        ),
        (
            "thumbv7em-none-eabihf",
            &[
                "-mcpu=cortex-m4",
                "-mthumb",
                "-mfloat-abi=hard",
                "-mfpu=fpv4-sp-d16",
                "-DNANOVNA_F303",
            ],
            &["ff.o", "ffunicode.o"],
        ),
    ];

    let tmp_root = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join("fatfs_obj_identity");
    let _ = fs::remove_dir_all(&tmp_root);
    fs::create_dir_all(&tmp_root).unwrap();

    for (rust_target, mcu_flags, expected_objs) in cases {
        let build_out = Command::new("cargo")
            .current_dir(&workspace_dir)
            .env("CARGO_TARGET_DIR", &target_dir)
            .args([
                "build",
                "--locked",
                "--release",
                "--target",
                rust_target,
                "-p",
                "vna-fatfs",
                "--message-format=json",
            ])
            .output()
            .unwrap();
        assert!(build_out.status.success());
        let stdout = String::from_utf8(build_out.stdout).unwrap();
        let out_dir = stdout
            .lines()
            .filter_map(|line| {
                if !line.contains("\"reason\":\"build-script-executed\"")
                    || !line.contains("vna-fatfs")
                {
                    return None;
                }
                let marker = "\"out_dir\":\"";
                let start = line.find(marker)? + marker.len();
                let rest = &line[start..];
                let end = rest.find('"')?;
                Some(PathBuf::from(&rest[..end]))
            })
            .next_back()
            .expect("vna-fatfs build-script out_dir");

        let archive = out_dir.join("libfatfs.a");
        let work = tmp_root.join(rust_target);
        fs::create_dir_all(&work).unwrap();

        for obj in *expected_objs {
            assert!(
                Command::new(&ar)
                    .current_dir(&work)
                    .args(["x"])
                    .arg(&archive)
                    .arg(obj)
                    .status()
                    .unwrap()
                    .success()
            );
            let built_obj = work.join(obj);
            let ref_obj = work.join(format!("ref_{obj}"));
            let src_c = if *obj == "ff.o" {
                "ff.c"
            } else {
                "ffunicode.c"
            };

            // Compile with Makefile's exact flags (-O2 ... + COLD_OBJS -Os).
            assert!(
                Command::new(&gcc)
                    .args(*mcu_flags)
                    .args([
                        "-O2",
                        "-fno-inline-small-functions",
                        "-fomit-frame-pointer",
                        "-falign-functions=16",
                        "-fno-reorder-blocks",
                        "-Os",
                        "-std=c11",
                        "-ffunction-sections",
                        "-fdata-sections",
                        "-fstack-usage",
                        "-I",
                    ])
                    .arg(&fatfs_dir)
                    .arg("-c")
                    .arg(fatfs_dir.join(src_c))
                    .arg("-o")
                    .arg(&ref_obj)
                    .status()
                    .unwrap()
                    .success()
            );

            let d_built = Command::new(&objdump)
                .arg("-d")
                .arg(&built_obj)
                .output()
                .unwrap();
            let d_ref = Command::new(&objdump)
                .arg("-d")
                .arg(&ref_obj)
                .output()
                .unwrap();
            assert!(d_built.status.success() && d_ref.status.success());
            let body_built: Vec<&str> = std::str::from_utf8(&d_built.stdout)
                .unwrap()
                .lines()
                .skip(2)
                .collect();
            let body_ref: Vec<&str> = std::str::from_utf8(&d_ref.stdout)
                .unwrap()
                .lines()
                .skip(2)
                .collect();
            assert_eq!(
                body_built, body_ref,
                "disassembly mismatch for {rust_target} {obj}"
            );
        }
    }
}

#[test]
fn hook_slot_clears_after_every_volume_file_and_dir_call_and_n3_boundaries() {
    // N1: verify the hook slot is empty (same-thread `disk_status(0) == STA_NOINIT`) after
    // every Volume, File, and Dir operation so a mutated `HookGuard::drop` cannot hide.
    assert_eq!(f072::unmounted_hooks::disk_status(0), STA_NOINIT);
    assert_eq!(f303::unmounted_hooks::disk_status(0), STA_NOINIT);

    // F072: full Volume + File + Dir lifecycle check
    let (_p0, img0) = create_mkfs_image("n1_f072", 2, "fat12");
    let mut disk0 = RamDisk::from_image(img0);
    let mut ws0 = HWorkspace::new();
    {
        let mut st0 = ws0.storage();
        let mut vol = f072::MountedVolume::mount(&mut st0, &mut disk0).unwrap();
        assert_eq!(f072::unmounted_hooks::disk_status(0), STA_NOINIT);

        vol.mkdir(&mut disk0, b"DIR").unwrap();
        assert_eq!(f072::unmounted_hooks::disk_status(0), STA_NOINIT);

        // N3 (12-char 8.3 SFN boundary): verify last byte of an exact 12-byte SFN survives copy_capped.
        vol.with_file(
            &mut disk0,
            b"DIR/ABCDEFGH.XYZ",
            OpenMode::READ_WRITE_CREATE_ALWAYS,
            &mut |file| {
                assert_eq!(f072::unmounted_hooks::disk_status(0), STA_NOINIT);
                assert_eq!(file.write(b"0123456789").unwrap(), 10);
                assert_eq!(f072::unmounted_hooks::disk_status(0), STA_NOINIT);
                file.sync().unwrap();
                assert_eq!(f072::unmounted_hooks::disk_status(0), STA_NOINIT);
                file.seek(2).unwrap();
                assert_eq!(f072::unmounted_hooks::disk_status(0), STA_NOINIT);
                let mut buf = [0u8; 4];
                assert_eq!(file.read(&mut buf).unwrap(), 4);
                assert_eq!(&buf, b"2345");
                assert_eq!(f072::unmounted_hooks::disk_status(0), STA_NOINIT);
            },
        )
        .unwrap()
        .unwrap();
        assert_eq!(f072::unmounted_hooks::disk_status(0), STA_NOINIT);

        let mut info = f072::FileInfo::empty();
        vol.stat(&mut disk0, b"DIR/ABCDEFGH.XYZ", &mut info)
            .unwrap();
        assert_eq!(f072::unmounted_hooks::disk_status(0), STA_NOINIT);
        assert_eq!(info.name_bytes(), b"ABCDEFGH.XYZ");
        assert_eq!(info.name_bytes()[11], b'Z');

        let (mut dir, found) = vol.find_first(&mut disk0, b"DIR", b"*", &mut info).unwrap();
        assert_eq!(f072::unmounted_hooks::disk_status(0), STA_NOINIT);
        assert!(found);
        assert_eq!(info.name_bytes(), b"ABCDEFGH.XYZ");
        assert!(!dir.find_next(&mut disk0, &mut info).unwrap());
        assert_eq!(f072::unmounted_hooks::disk_status(0), STA_NOINIT);
        drop(dir);
        assert_eq!(f072::unmounted_hooks::disk_status(0), STA_NOINIT);

        let mut dir2 = vol.opendir(&mut disk0, b"DIR").unwrap();
        assert_eq!(f072::unmounted_hooks::disk_status(0), STA_NOINIT);
        assert!(dir2.read_next(&mut disk0, &mut info).unwrap());
        assert_eq!(f072::unmounted_hooks::disk_status(0), STA_NOINIT);
        drop(dir2);
        assert_eq!(f072::unmounted_hooks::disk_status(0), STA_NOINIT);

        vol.rename(&mut disk0, b"DIR/ABCDEFGH.XYZ", b"DIR/RENAMED.TX1")
            .unwrap();
        assert_eq!(f072::unmounted_hooks::disk_status(0), STA_NOINIT);
        let _ = vol.free_clusters(&mut disk0).unwrap();
        assert_eq!(f072::unmounted_hooks::disk_status(0), STA_NOINIT);
        vol.unlink(&mut disk0, b"DIR/RENAMED.TX1").unwrap();
        assert_eq!(f072::unmounted_hooks::disk_status(0), STA_NOINIT);
    }
    assert_eq!(f072::unmounted_hooks::disk_status(0), STA_NOINIT);

    // F303: hook-slot clearing + N3 (95-byte path limit & 32-char LFN / 12-char SFN last-byte boundaries)
    let (_p3, img3) = create_mkfs_image("n1_n3_f303", 34, "fat32");
    let mut disk3 = RamDisk::from_image(img3);
    let mut ws3 = H4Workspace::new();
    {
        let mut st3 = ws3.storage();
        let mut vol3 = f303::MountedVolume::mount(&mut st3, &mut disk3).unwrap();
        assert_eq!(f303::unmounted_hooks::disk_status(0), STA_NOINIT);

        // N3 path limit: nested directories (each component <= FF_MAX_LFN = 22) reaching
        // an exact 95-byte path (`<= 95` succeeds) and a 96-byte path (`Err(InvalidName)`).
        vol3.mkdir(&mut disk3, b"D123456789012345678").unwrap(); // 19
        vol3.mkdir(&mut disk3, b"D123456789012345678/D123456789012345678")
            .unwrap(); // 39
        vol3.mkdir(
            &mut disk3,
            b"D123456789012345678/D123456789012345678/D123456789012345678",
        )
        .unwrap(); // 59
        vol3.mkdir(
            &mut disk3,
            b"D123456789012345678/D123456789012345678/D123456789012345678/D123456789012345678",
        )
        .unwrap(); // 79
        let p95 = b"D123456789012345678/D123456789012345678/D123456789012345678/D123456789012345678/FILE1234567.TXZ";
        assert_eq!(p95.len(), 95);
        vol3.with_file(
            &mut disk3,
            p95,
            OpenMode::READ_WRITE_CREATE_ALWAYS,
            &mut |file| {
                assert_eq!(file.write(b"95").unwrap(), 2);
                assert_eq!(f303::unmounted_hooks::disk_status(0), STA_NOINIT);
            },
        )
        .unwrap()
        .unwrap();
        assert_eq!(f303::unmounted_hooks::disk_status(0), STA_NOINIT);

        let mut info3 = f303::FileInfo::empty();
        vol3.stat(&mut disk3, p95, &mut info3).unwrap();
        assert_eq!(f303::unmounted_hooks::disk_status(0), STA_NOINIT);
        assert_eq!(info3.name_bytes(), b"FILE1234567.TXZ");

        // Exact 22-char F303 LFN (`FF_MAX_LFN = 22`) + 12-char SFN altname last byte.
        let lfn22 = b"LONGNAME_22CHARS_01.XY";
        assert_eq!(lfn22.len(), 22);
        vol3.with_file(
            &mut disk3,
            lfn22,
            OpenMode::READ_WRITE_CREATE_ALWAYS,
            &mut |file| {
                assert_eq!(file.write(b"22").unwrap(), 2);
            },
        )
        .unwrap()
        .unwrap();
        vol3.stat(&mut disk3, lfn22, &mut info3).unwrap();
        assert_eq!(info3.name_bytes(), lfn22);
        assert_eq!(info3.name_bytes()[21], b'Y');
        let lfn_alt12 = b"LONGFILENAME_12.XYZ";
        vol3.with_file(
            &mut disk3,
            lfn_alt12,
            OpenMode::READ_WRITE_CREATE_ALWAYS,
            &mut |file| {
                assert_eq!(file.write(b"12").unwrap(), 2);
            },
        )
        .unwrap()
        .unwrap();
        vol3.stat(&mut disk3, lfn_alt12, &mut info3).unwrap();
        assert_eq!(info3.altname_bytes().len(), 12);
        assert_eq!(info3.altname_bytes()[11], b'Z');

        let mut dir3 = vol3.opendir(&mut disk3, b"").unwrap();
        assert_eq!(f303::unmounted_hooks::disk_status(0), STA_NOINIT);
        assert!(dir3.read_next(&mut disk3, &mut info3).unwrap());
        assert_eq!(f303::unmounted_hooks::disk_status(0), STA_NOINIT);
        drop(dir3);
        assert_eq!(f303::unmounted_hooks::disk_status(0), STA_NOINIT);

        let p96 = [b'A'; 96];
        assert_eq!(
            vol3.stat(&mut disk3, &p96, &mut info3),
            Err(FatError::InvalidName)
        );
        assert_eq!(f303::unmounted_hooks::disk_status(0), STA_NOINIT);
    }
    assert_eq!(f303::unmounted_hooks::disk_status(0), STA_NOINIT);
}
