use std::cell::{Cell, RefCell};
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;
use vna_drivers::sd::{
    DiskResult, Monotonic, SECTOR_SIZE, STA_NOINIT, SdCard, SdConfig, SpiBus, SpiMode,
    SpiTransaction, Ticks,
};
use vna_fatfs::{DiskBackend, FatError, OpenMode, SdDisk, attr, pack_fattime};
use vna_fatfs::{f072, f303};
use vna_hal::workspace::{H4Workspace, HWorkspace};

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
    assert_eq!(f072::unmounted_hooks::get_fattime(), 0);

    assert_eq!(f303::unmounted_hooks::disk_status(0), STA_NOINIT);
    assert_eq!(f303::unmounted_hooks::disk_initialize(0), STA_NOINIT);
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
    assert_eq!(f303::unmounted_hooks::get_fattime(), 0);
}

fn exercise_fat_072(name: &str, kind: &str, size_mib: usize) {
    let (img_path, img_bytes) = create_mkfs_image(name, size_mib, kind);
    let mut disk = RamDisk::from_image(img_bytes);
    let mut ws = HWorkspace::new();

    {
        let mut storage = ws.storage();
        let mut vol = f072::MountedVolume::mount(&mut storage, &mut disk).expect("mount");

        vol.mkdir(&mut disk, "SWEEPS").expect("mkdir");
        {
            let (fs, scratch) = vol.split();
            scratch[..12].copy_from_slice(b"S11 CALIB 01");
            let mut file = fs
                .open(
                    &mut disk,
                    "SWEEPS/CAL.S1P",
                    OpenMode::READ_WRITE_CREATE_ALWAYS,
                )
                .expect("create");
            assert_eq!(file.write(&mut disk, &scratch[..12]).unwrap(), 12);
            file.sync(&mut disk).expect("sync");
            file.seek(&mut disk, 4).expect("seek");
            assert_eq!(file.write(&mut disk, b"TRACE").unwrap(), 5);
            assert_eq!(file.size(), 12);
            assert_eq!(file.tell(), 9);
            file.close(&mut disk).expect("close");
        }

        // Duplicate + rename + unlink + append + stat
        {
            let mut f2 = vol
                .open(&mut disk, "TEMP.TXT", OpenMode::READ_WRITE_CREATE_ALWAYS)
                .unwrap();
            assert_eq!(f2.write(&mut disk, b"ABC").unwrap(), 3);
            f2.close(&mut disk).unwrap();
        }
        {
            let mut f2 = vol
                .open(
                    &mut disk,
                    "TEMP.TXT",
                    OpenMode::WRITE.union(OpenMode::OPEN_APPEND),
                )
                .unwrap();
            assert_eq!(f2.write(&mut disk, b"DEF").unwrap(), 3);
            f2.close(&mut disk).unwrap();
        }
        vol.rename(&mut disk, "TEMP.TXT", "SWEEPS/KEEP.TXT")
            .unwrap();
        let mut f_junk = vol
            .open(&mut disk, "JUNK.BIN", OpenMode::READ_WRITE_CREATE_ALWAYS)
            .unwrap();
        f_junk.write(&mut disk, b"DEL").unwrap();
        f_junk.close(&mut disk).unwrap();
        vol.unlink(&mut disk, "JUNK.BIN").unwrap();
        assert_eq!(vol.stat(&mut disk, "JUNK.BIN"), Err(FatError::NoFile));

        let st = vol.stat(&mut disk, "SWEEPS/KEEP.TXT").unwrap();
        assert_eq!(st.size, 6);
        assert_ne!(st.attrib & attr::ARCHIVE, 0);
        assert!(st.date != 0);

        // Read dir and find pattern
        let mut dir = vol.opendir(&mut disk, "SWEEPS").unwrap();
        let mut names = Vec::new();
        while let Some(entry) = dir.read_next(&mut disk).unwrap() {
            names.push(entry.name_str().unwrap().to_string());
        }
        dir.close(&mut disk).unwrap();
        assert!(names.contains(&"CAL.S1P".to_string()));
        assert!(names.contains(&"KEEP.TXT".to_string()));

        let (mut fdir, first) = vol.find_first(&mut disk, "SWEEPS", "*.S1P").unwrap();
        let first = first.expect("findfirst match");
        assert_eq!(first.name_str(), Some("CAL.S1P"));
        assert!(fdir.find_next(&mut disk).unwrap().is_none());
        fdir.close(&mut disk).unwrap();

        assert!(vol.free_clusters(&mut disk).unwrap() > 0);
    }

    assert_fsck_clean(&img_path, &disk.sectors, false);

    // Remount and read back modified content
    let mut disk2 = RamDisk::from_image(disk.sectors);
    let mut storage2 = ws.storage();
    let mut vol2 = f072::MountedVolume::mount(&mut storage2, &mut disk2).unwrap();
    let mut f = vol2
        .open(&mut disk2, "SWEEPS/CAL.S1P", OpenMode::READ)
        .unwrap();
    let mut out = [0u8; 32];
    let n = f.read(&mut disk2, &mut out).unwrap();
    assert_eq!(&out[..n], b"S11 TRACE 01");
    f.close(&mut disk2).unwrap();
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
        let mut f = vol
            .open(
                &mut disk,
                "TRACE_01.S1P",
                OpenMode::READ_WRITE_CREATE_ALWAYS,
            )
            .unwrap();
        assert_eq!(f.write(&mut disk, b"F303_FAT32_OK").unwrap(), 13);
        f.close(&mut disk).unwrap();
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
        vol.mkdir(&mut disk, "captures").unwrap();

        let lfn_name = "captures/sweep_band_01.s2p";
        {
            let mut f = vol
                .open(&mut disk, lfn_name, OpenMode::READ_WRITE_CREATE_ALWAYS)
                .unwrap();
            let payload = vec![0x5Au8; 4096];
            assert_eq!(f.write(&mut disk, &payload).unwrap(), 4096);
            f.seek(&mut disk, 2048).unwrap();
            f.truncate(&mut disk).unwrap();
            assert_eq!(f.size(), 2048);
            f.close(&mut disk).unwrap();
        }

        // Second file + rename + find
        {
            let mut f2 = vol
                .open(
                    &mut disk,
                    "captures/temp_item.bmp",
                    OpenMode::READ_WRITE_CREATE_ALWAYS,
                )
                .unwrap();
            f2.write(&mut disk, b"BM1234").unwrap();
            f2.close(&mut disk).unwrap();
        }
        vol.rename(
            &mut disk,
            "captures/temp_item.bmp",
            "captures/screen_shot_1.bmp",
        )
        .unwrap();

        let (mut fdir, first) = vol.find_first(&mut disk, "captures", "*.s2p").unwrap();
        let info = first.expect("exfat findfirst");
        assert_eq!(info.name_str(), Some("sweep_band_01.s2p"));
        assert_eq!(info.size, 2048);
        assert!(fdir.find_next(&mut disk).unwrap().is_none());
        fdir.close(&mut disk).unwrap();

        let mut dir = vol.opendir(&mut disk, "captures").unwrap();
        let mut seen = Vec::new();
        while let Some(e) = dir.read_next(&mut disk).unwrap() {
            seen.push(e.name_str().unwrap().to_string());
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
    let mut f = vol2
        .open(&mut disk2, "captures/sweep_band_01.s2p", OpenMode::READ)
        .unwrap();
    let mut buf = vec![0u8; 2048];
    assert_eq!(f.read(&mut disk2, &mut buf).unwrap(), 2048);
    assert!(buf.iter().all(|&b| b == 0x5A));
    f.close(&mut disk2).unwrap();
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
        {
            let mut keep = vol
                .open(
                    &mut full_disk,
                    "GOOD.DAT",
                    OpenMode::READ_WRITE_CREATE_ALWAYS,
                )
                .unwrap();
            keep.write(&mut full_disk, b"INTACT").unwrap();
            keep.close(&mut full_disk).unwrap();
        }
        {
            let mut filler = vol
                .open(
                    &mut full_disk,
                    "FILL.BIN",
                    OpenMode::READ_WRITE_CREATE_ALWAYS,
                )
                .unwrap();
            let chunk = [0xAAu8; 4096];
            let mut hit_full = false;
            for i in 0..1000 {
                match filler.write(&mut full_disk, &chunk) {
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
            filler.close(&mut full_disk).unwrap();
        }
    }
    assert_fsck_clean(&full_path, &full_disk.sectors, false);

    // 2. Power-cut mid-write: limit allowed sector writes after baseline commit
    let (_, pwr_img) = create_mkfs_image("power_cut", 2, "fat12");
    let mut pwr_disk = RamDisk::from_image(pwr_img);
    {
        let mut storage = ws.storage();
        let mut vol = f072::MountedVolume::mount(&mut storage, &mut pwr_disk).unwrap();
        let mut base = vol
            .open(
                &mut pwr_disk,
                "BASE.TXT",
                OpenMode::READ_WRITE_CREATE_ALWAYS,
            )
            .unwrap();
        base.write(&mut pwr_disk, b"SAFE_DATA").unwrap();
        base.close(&mut pwr_disk).unwrap();

        let mut victim = vol
            .open(&mut pwr_disk, "CUT.BIN", OpenMode::READ_WRITE_CREATE_ALWAYS)
            .unwrap();
        pwr_disk.writes_remaining = Some(1);
        let big = [0x77u8; 8192];
        assert_eq!(victim.write(&mut pwr_disk, &big), Err(FatError::DiskErr));
        // Close must also return error AND invalidate/unmount the volume (`MountInvalidated`).
        assert!(victim.close(&mut pwr_disk).is_err());
        assert_eq!(
            vol.stat(&mut pwr_disk, "BASE.TXT"),
            Err(FatError::MountInvalidated)
        );
    }
    // Remount after power cycle (restore write ability) still reads BASE.TXT safely
    pwr_disk.writes_remaining = None;
    {
        let mut storage = ws.storage();
        let mut vol = f072::MountedVolume::mount(&mut storage, &mut pwr_disk).unwrap();
        let mut base = vol.open(&mut pwr_disk, "BASE.TXT", OpenMode::READ).unwrap();
        let mut buf = [0u8; 16];
        let n = base.read(&mut pwr_disk, &mut buf).unwrap();
        assert_eq!(&buf[..n], b"SAFE_DATA");
        base.close(&mut pwr_disk).unwrap();
    }

    // 3. Card removed mid-session + negative open/unlink/bad-image controls
    {
        let mut storage = ws.storage();
        let mut vol = f072::MountedVolume::mount(&mut storage, &mut pwr_disk).unwrap();
        assert_eq!(
            vol.open(&mut pwr_disk, "MISSING.TXT", OpenMode::READ).err(),
            Some(FatError::NoFile)
        );
        assert_eq!(
            vol.open(&mut pwr_disk, "BASE.TXT", OpenMode::CREATE_NEW)
                .err(),
            Some(FatError::Exist)
        );
        assert_eq!(
            vol.open(&mut pwr_disk, "BAD\0NAME", OpenMode::READ).err(),
            Some(FatError::InvalidName)
        );
        let mut f = vol.open(&mut pwr_disk, "BASE.TXT", OpenMode::READ).unwrap();
        assert_eq!(f.write(&mut pwr_disk, b"NO"), Err(FatError::Denied));
        pwr_disk.present = false;
        let mut tmp = [0u8; 8];
        let _ = f.read(&mut pwr_disk, &mut tmp);
        assert!(f.close(&mut pwr_disk).is_err());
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
            rx_queue: Vec::new(),
            rx_pos: 0,
            cmd_buf: [0; 6],
            cmd_idx: 0,
            pending_write: None,
        }
    }

    fn xfer(&mut self, tx: u8) -> u8 {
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
        let mut sd = SdCard::new(SdConfig::c_compat());
        let mut time_fn = || pack_fattime(2026, 12, 8, 13, 45, 0);
        let mut disk = SdDisk::new(&mut sd, &mut bus, &clock, &mut time_fn);

        let mut ws = HWorkspace::new();
        let mut storage = ws.storage();
        let mut vol = f072::MountedVolume::mount(&mut storage, &mut disk).unwrap();
        let mut f = vol
            .open(&mut disk, "SPI.TXT", OpenMode::READ_WRITE_CREATE_ALWAYS)
            .unwrap();
        assert_eq!(f.write(&mut disk, b"VIA_SD_SPI").unwrap(), 10);
        f.close(&mut disk).unwrap();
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
    let mut vol_a = f072::MountedVolume::mount(&mut st_a, &mut disk_a).unwrap();
    {
        let mut st_b = ws_b.storage();
        assert!(matches!(
            f072::MountedVolume::mount(&mut st_b, &mut disk_b),
            Err(FatError::AlreadyMounted)
        ));
    }
    // Mount A's C `FatFs[0]` slot remained intact and usable after failed second mount + ws_b drop.
    let mut file_a = vol_a
        .open(&mut disk_a, "KEEP.TXT", OpenMode::READ_WRITE_CREATE_ALWAYS)
        .unwrap();
    assert_eq!(file_a.write(&mut disk_a, b"SAFE").unwrap(), 4);
    file_a.close(&mut disk_a).unwrap();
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
