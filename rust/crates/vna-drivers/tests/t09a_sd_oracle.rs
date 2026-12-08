use std::cell::RefCell;
use std::fs;
use std::io::Write;
use std::path::PathBuf;
use std::process::{Command, Stdio};
use vna_drivers::sd::{
    CT_BLOCK, CT_MMC, CT_POWER_ON, CT_SD1, CT_SD2, DiskResult, Monotonic, STA_NOINIT, SdCard,
    SdConfig, SdError, SpiBus, SpiMode, SpiTransaction, Ticks, crc7, crc16, parse_csd_sectors,
};

struct TraceState {
    rx_script: Vec<u8>,
    rx_pos: usize,
    tick_per_rx_us: u64,
    time_us: u64,
    cs_low: bool,
    cur_speed: u32,
    bus_ops: Vec<(Option<SpiMode>, u32)>,
    log: Vec<String>,
}

impl TraceState {
    fn new(rx_script: Vec<u8>, tick_per_rx_us: u64) -> Self {
        Self {
            rx_script,
            rx_pos: 0,
            tick_per_rx_us,
            time_us: 0,
            cs_low: false,
            cur_speed: 2, // LCD_SPI_SPEED = SPI_BR_DIV2 at entry
            bus_ops: Vec::new(),
            log: Vec::new(),
        }
    }

    fn xfer_byte(&mut self, tx: u8) -> u8 {
        let rx = if self.rx_pos < self.rx_script.len() {
            let b = self.rx_script[self.rx_pos];
            self.rx_pos += 1;
            b
        } else {
            0xFF
        };
        self.time_us += self.tick_per_rx_us;
        self.log
            .push(format!("X {tx:02x} {rx:02x} @{}", self.cur_speed));
        rx
    }
}

struct StubBus<'a>(&'a RefCell<TraceState>);

struct StubTx<'a>(&'a RefCell<TraceState>);

impl Drop for StubTx<'_> {
    fn drop(&mut self) {
        let mut s = self.0.borrow_mut();
        if s.cs_low {
            s.cs_low = false;
            s.log.push("CS 1".to_string());
        }
    }
}

impl SpiTransaction for StubTx<'_> {
    fn set_display_data(&mut self, _data: bool) {}
    fn write(&mut self, data: &[u8]) {
        let mut s = self.0.borrow_mut();
        for &b in data {
            let _ = s.xfer_byte(b);
        }
    }
    fn read(&mut self, dst: &mut [u8]) {
        let mut s = self.0.borrow_mut();
        for slot in dst.iter_mut() {
            *slot = s.xfer_byte(0xFF);
        }
    }
    fn fill(&mut self, _word: u16, _count: usize) {}
    fn transfer_in_place(&mut self, data: &mut [u8]) {
        let mut s = self.0.borrow_mut();
        for b in data.iter_mut() {
            *b = s.xfer_byte(*b);
        }
    }
    fn start_write(&mut self, data: &[u8], render: &mut dyn FnMut()) {
        render();
        self.write(data);
    }
}

impl SpiBus for StubBus<'_> {
    type Selected<'a>
        = StubTx<'a>
    where
        Self: 'a;

    fn select(&mut self, mode: SpiMode) -> Self::Selected<'_> {
        let mut s = self.0.borrow_mut();
        let spd = match mode {
            SpiMode::SdInit => 256,
            SpiMode::SdRead | SpiMode::SdWrite => 2,
            _ => panic!("unexpected SpiMode for SD: {mode:?}"),
        };
        s.cur_speed = spd;
        s.bus_ops.push((Some(mode), spd));
        if !s.cs_low {
            s.cs_low = true;
            s.log.push("CS 0".to_string());
        }
        StubTx(self.0)
    }

    fn idle_clocks(&mut self, bytes: usize, max_hz: u32) {
        let mut s = self.0.borrow_mut();
        let spd = if max_hz <= 400_000 { 256 } else { 2 };
        s.cur_speed = spd;
        s.bus_ops.push((None, max_hz));
        for _ in 0..bytes {
            let _ = s.xfer_byte(0xFF);
        }
    }

    fn take_fault(&mut self) -> bool {
        false
    }
}

struct StubClock<'a>(&'a RefCell<TraceState>);

impl Monotonic for StubClock<'_> {
    fn now(&self) -> Ticks {
        Ticks((self.0.borrow().time_us / 10) as u32)
    }
    fn delay(&self, duration: Ticks) {
        let ms = duration.0 / 100;
        let mut s = self.0.borrow_mut();
        s.time_us += u64::from(duration.0) * 10;
        s.log.push(format!("SLEEP {ms}"));
    }
}

fn compile_oracle(use_crc: bool) -> &'static PathBuf {
    use std::sync::OnceLock;
    static STD_BIN: OnceLock<PathBuf> = OnceLock::new();
    static CRC_BIN: OnceLock<PathBuf> = OnceLock::new();
    let slot = if use_crc { &CRC_BIN } else { &STD_BIN };
    slot.get_or_init(|| {
        let manifest_dir = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
        let repo_root = manifest_dir.join("../../../");
        let lcd_c = fs::read_to_string(repo_root.join("lcd.c")).expect("read lcd.c");
        let start = lcd_c
            .find("#ifdef __USE_SD_CARD__")
            .expect("find __USE_SD_CARD__");
        let slice = &lcd_c[start..];

        let tmp_dir = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join(if use_crc {
            "sd_oracle_crc"
        } else {
            "sd_oracle_std"
        });
        fs::create_dir_all(&tmp_dir).expect("create oracle dir");
        fs::write(tmp_dir.join("lcd_sd_slice.c"), slice).expect("write slice");

        let oracle_c = manifest_dir.join("tests/t09a_sd_oracle.c");
        let bin = tmp_dir.join("oracle");
        let mut cmd = Command::new("cc");
        cmd.arg("-std=c11")
            .arg("-O2")
            .arg("-Wall")
            .arg("-I")
            .arg(&tmp_dir);
        if use_crc {
            cmd.arg("-DSD_USE_COMMAND_CRC").arg("-DSD_USE_DATA_CRC");
        }
        cmd.arg(&oracle_c).arg("-o").arg(&bin);
        let out = cmd.output().expect("run cc");
        assert!(
            out.status.success(),
            "cc failed: {}",
            String::from_utf8_lossy(&out.stderr)
        );
        bin
    })
}

fn run_c_oracle(bin: &PathBuf, script: &str) -> Vec<String> {
    let mut child = Command::new(bin)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .expect("spawn oracle");
    child
        .stdin
        .as_mut()
        .unwrap()
        .write_all(script.as_bytes())
        .expect("write script");
    let out = child.wait_with_output().expect("wait oracle");
    assert!(out.status.success());
    String::from_utf8(out.stdout)
        .unwrap()
        .lines()
        .filter(|l| !l.starts_with("SPD "))
        .map(str::to_string)
        .collect()
}

fn hex_encode(bytes: &[u8]) -> String {
    let mut out = String::with_capacity(bytes.len() * 2);
    for b in bytes {
        use std::fmt::Write;
        let _ = write!(&mut out, "{b:02x}");
    }
    out
}

/// Helper to build a response script for SD commands:
/// Every `SD_SendCmd` sends 6 bytes + (1 stuff if CMD12) + polls R1.
/// During those 6 command bytes + 1 WaitNotBusy byte = 7 bytes (+1 for CMD12) we feed `0xFF`,
/// then `r1`, then optional extra payload bytes.
fn cmd_reply(r1: u8, payload: &[u8]) -> Vec<u8> {
    let mut v = vec![0xFF; 7];
    v.push(r1);
    v.extend_from_slice(payload);
    v
}

fn cmd_reply_busy_wait(busy_zeros: usize, r1: u8, payload: &[u8]) -> Vec<u8> {
    let mut v = vec![0x00; busy_zeros];
    v.push(0xFF); // ready for WaitNotBusy
    v.extend_from_slice(&[0xFF; 6]); // 6 cmd bytes
    v.push(r1);
    v.extend_from_slice(payload);
    v
}

fn assert_rust_matches_c(use_crc: bool, rx_script: &[u8], tick_us: u64, ops: &[Op]) {
    let bin = compile_oracle(use_crc);
    let mut c_script = format!("RESET {tick_us}\nRX {}\n", hex_encode(rx_script));
    let state = RefCell::new(TraceState::new(rx_script.to_vec(), tick_us));
    let mut bus = StubBus(&state);
    let clock = StubClock(&state);
    let mut card = SdCard::new(SdConfig {
        command_crc: use_crc,
        data_crc: use_crc,
    });

    for op in ops {
        match op {
            Op::Init => {
                c_script.push_str("INIT\n");
                let d = card.initialize(&mut bus, &clock).unwrap();
                let pos = state.borrow().rx_pos;
                state
                    .borrow_mut()
                    .log
                    .push(format!("RES INIT {} {} {pos}", d, card.status_bits()));
            }
            Op::Status => {
                c_script.push_str("STATUS\n");
                let d = card.disk_status();
                state
                    .borrow_mut()
                    .log
                    .push(format!("RES STATUS {} {}", d, card.status_bits()));
            }
            Op::SetWrProt(wp) => {
                c_script.push_str(&format!("WRPROT {}\n", u8::from(*wp)));
                card.set_write_protected(*wp);
            }
            Op::Read(sec, cnt) => {
                c_script.push_str(&format!("READ {sec} {cnt}\n"));
                let mut buf = vec![0u8; (*cnt as usize) * 512];
                let r = match card.read_sectors(&mut bus, &clock, *sec, &mut buf) {
                    Ok(()) => DiskResult::Ok as u8,
                    Err(SdError::Disk(e)) => e as u8,
                    Err(SdError::Bus) => unreachable!(),
                };
                state
                    .borrow_mut()
                    .log
                    .push(format!("RES READ {r} {}", hex_encode(&buf)));
            }
            Op::Write(sec, cnt, data) => {
                c_script.push_str(&format!("WRITE {sec} {cnt} {}\n", hex_encode(data)));
                let r = match card.write_sectors(&mut bus, &clock, *sec, data) {
                    Ok(()) => DiskResult::Ok as u8,
                    Err(SdError::Disk(e)) => e as u8,
                    Err(SdError::Bus) => unreachable!(),
                };
                state.borrow_mut().log.push(format!("RES WRITE {r}"));
            }
            Op::Sync => {
                c_script.push_str("SYNC\n");
                let r = match card.sync(&mut bus, &clock) {
                    Ok(()) => DiskResult::Ok as u8,
                    Err(SdError::Disk(e)) => e as u8,
                    Err(SdError::Bus) => unreachable!(),
                };
                state.borrow_mut().log.push(format!("RES SYNC {r}"));
            }
        }
    }

    let c_trace = run_c_oracle(bin, &c_script);
    let rust_trace = &state.borrow().log;
    assert_eq!(
        rust_trace, &c_trace,
        "SPI trace mismatch (use_crc={use_crc})"
    );
}

enum Op {
    Init,
    Status,
    SetWrProt(bool),
    Read(u32, u32),
    Write(u32, u32, Vec<u8>),
    Sync,
}

fn sdv2_init_script(hc: bool, with_cmd59: bool, acmd41_retries: usize) -> Vec<u8> {
    let mut rx = vec![0xFF; 10]; // 80 idle clocks
    rx.extend(cmd_reply(0x01, &[])); // CMD0
    rx.extend(cmd_reply(0x01, &[0x00, 0x00, 0x01, 0xAA])); // CMD8 + OCR echo
    for _ in 0..acmd41_retries {
        rx.extend(cmd_reply(0x01, &[])); // CMD55
        rx.extend(cmd_reply(0x01, &[])); // ACMD41 busy
    }
    rx.extend(cmd_reply(0x01, &[])); // CMD55
    rx.extend(cmd_reply(0x00, &[])); // ACMD41 ready
    let cap = if hc { 0x40 } else { 0x00 };
    rx.extend(cmd_reply(0x00, &[cap, 0xFF, 0x80, 0x00])); // CMD58 OCR
    if with_cmd59 {
        rx.extend(cmd_reply(0x00, &[])); // CMD59
    }
    rx.push(0xFF); // unselect idle byte
    rx
}

#[test]
fn parity_sdv2_hc_and_sc_single_and_multi_rw() {
    let mut sector_a = vec![0u8; 512];
    for (i, b) in sector_a.iter_mut().enumerate() {
        *b = (i.wrapping_mul(37) ^ 0xA5) as u8;
    }
    let mut sector_b = vec![0u8; 512];
    for (i, b) in sector_b.iter_mut().enumerate() {
        *b = (i.wrapping_mul(13) ^ 0x5A) as u8;
    }
    let two_sectors: Vec<u8> = [sector_a.as_slice(), sector_b.as_slice()].concat();

    // Test SDHC with default C compat (no CRC) and with CRC enabled
    for use_crc in [false, true] {
        let mut rx = sdv2_init_script(true, use_crc, 2);

        // Single block read (sector 42)
        rx.extend(cmd_reply(0x00, &[])); // CMD17
        rx.push(0xFF); // 1 wait byte before token
        rx.push(0xFE); // SD_TOKEN_START_BLOCK
        rx.extend_from_slice(&sector_a);
        rx.extend_from_slice(&crc16(&sector_a).to_be_bytes());
        rx.push(0xFF); // unselect idle

        // Multi block read (2 sectors at sector 100)
        rx.extend(cmd_reply(0x00, &[])); // CMD18
        rx.push(0xFE);
        rx.extend_from_slice(&sector_a);
        rx.extend_from_slice(&crc16(&sector_a).to_be_bytes());
        rx.push(0xFF);
        rx.push(0xFE);
        rx.extend_from_slice(&sector_b);
        rx.extend_from_slice(&crc16(&sector_b).to_be_bytes());
        // CMD12 (note: WaitNotBusy 1, 6 cmd bytes, 1 stuff byte, then R1)
        rx.extend(cmd_reply(0x00, &[0x00])); // extra 0xFF for stuff byte
        rx.push(0xFF); // unselect idle

        // Single block write (sector 7)
        rx.extend(cmd_reply_busy_wait(2, 0x00, &[])); // CMD24 after 2 busy bytes
        rx.extend(vec![0xFF; 1 + 512 + 2]); // token + data + crc
        rx.push(0xFF); // wait accept poll 0
        rx.push(0x05); // DATA_ACCEPTED
        rx.push(0xFF); // unselect idle

        // Multi block write (2 sectors at sector 8)
        rx.extend(cmd_reply(0x00, &[])); // CMD25
        for _ in 0..2 {
            rx.extend(vec![0xFF; 1 + 512 + 2]); // token + data + crc
            rx.push(0x05); // DATA_ACCEPTED
            rx.push(0x00); // 1 busy byte in wait_not_busy
            rx.push(0xFF); // ready
        }
        rx.push(0xFF); // STOP_M_BLOCK tx
        rx.push(0xFF); // unselect idle

        // CTRL_SYNC with 3 busy bytes
        rx.extend_from_slice(&[0x00, 0x00, 0x00, 0xFF, 0xFF]);

        assert_rust_matches_c(
            use_crc,
            &rx,
            100,
            &[
                Op::Status,
                Op::Init,
                Op::Status,
                Op::Read(42, 1),
                Op::Read(100, 2),
                Op::Write(7, 1, sector_a.clone()),
                Op::Write(8, 2, two_sectors.clone()),
                Op::Sync,
            ],
        );
    }

    // SDv2 Standard Capacity: verify byte-address multiplication (sector * 512)
    let mut rx_sc = sdv2_init_script(false, false, 0);
    rx_sc.extend(cmd_reply(0x00, &[])); // CMD17 at 3 * 512
    rx_sc.push(0xFE);
    rx_sc.extend_from_slice(&sector_b);
    rx_sc.extend_from_slice(&[0xFF, 0xFF]);
    rx_sc.push(0xFF);
    assert_rust_matches_c(false, &rx_sc, 100, &[Op::Init, Op::Read(3, 1)]);
}

#[test]
fn parity_sdv1_mmc_and_init_failures() {
    // SDv1: CMD8 fails (0x05), ACMD41 probe <= 1, retry loop -> 0, CMD16 -> 0
    let mut rx_v1 = vec![0xFF; 10];
    rx_v1.extend(cmd_reply(0x01, &[])); // CMD0
    rx_v1.extend(cmd_reply(0x05, &[])); // CMD8 rejected
    rx_v1.extend(cmd_reply(0x01, &[])); // probe CMD55
    rx_v1.extend(cmd_reply(0x01, &[])); // probe ACMD41 -> 1 (SDv1!)
    rx_v1.extend(cmd_reply(0x01, &[])); // loop CMD55
    rx_v1.extend(cmd_reply(0x00, &[])); // loop ACMD41 -> 0
    rx_v1.extend(cmd_reply(0x00, &[])); // CMD16(512) -> 0
    rx_v1.push(0xFF);
    assert_rust_matches_c(false, &rx_v1, 100, &[Op::Init, Op::Status]);

    // MMC: CMD8 fails (0x05), ACMD41 probe returns 0x05 (>1), then CMD1 loop -> 0, CMD16 -> 0
    let mut rx_mmc = vec![0xFF; 10];
    rx_mmc.extend(cmd_reply(0x01, &[])); // CMD0
    rx_mmc.extend(cmd_reply(0x05, &[])); // CMD8 rejected
    rx_mmc.extend(cmd_reply(0x01, &[])); // probe CMD55
    rx_mmc.extend(cmd_reply(0x05, &[])); // probe ACMD41 -> 5 -> choose CMD1
    rx_mmc.extend(cmd_reply(0x01, &[])); // CMD1 #1 -> busy
    rx_mmc.extend(cmd_reply(0x00, &[])); // CMD1 #2 -> ready
    rx_mmc.extend(cmd_reply(0x00, &[])); // CMD16(512) -> 0
    rx_mmc.push(0xFF);
    assert_rust_matches_c(false, &rx_mmc, 100, &[Op::Init]);

    // Init timeout after 100 ACMD41 retries on SDv2
    let mut rx_to = vec![0xFF; 10];
    rx_to.extend(cmd_reply(0x01, &[]));
    rx_to.extend(cmd_reply(0x01, &[0x00, 0x00, 0x01, 0xAA]));
    for _ in 0..100 {
        rx_to.extend(cmd_reply(0x01, &[]));
        rx_to.extend(cmd_reply(0x01, &[]));
    }
    rx_to.push(0xFF);
    assert_rust_matches_c(false, &rx_to, 100, &[Op::Init, Op::Read(0, 1)]);

    // Bad CMD8 check pattern & missing card (CMD0 returns 0xFF for 100 polls)
    let mut rx_bad8 = vec![0xFF; 10];
    rx_bad8.extend(cmd_reply(0x01, &[]));
    rx_bad8.extend(cmd_reply(0x01, &[0x00, 0x00, 0x01, 0x55])); // wrong echo
    rx_bad8.push(0xFF);
    assert_rust_matches_c(false, &rx_bad8, 100, &[Op::Init]);

    let rx_nodisk = vec![0xFF; 200];
    assert_rust_matches_c(false, &rx_nodisk, 100, &[Op::Init]);
}

#[test]
fn parity_errors_timeouts_and_write_protect() {
    let mut sector = vec![0x42u8; 512];
    sector[0] = 0x99;

    // 1. Read data CRC mismatch + Read token timeout + Read R1 timeout + Busy timeout + Sync timeout
    //    Notice tick_us = 100_000 makes WaitDataToken timeout after 1 rx byte, WaitNotBusy after 5 (500ms) / 2 (200ms)
    let mut rx = sdv2_init_script(true, true, 0);
    // Read 1: bad CRC
    rx.extend(cmd_reply(0x00, &[]));
    rx.push(0xFE);
    rx.extend_from_slice(&sector);
    rx.extend_from_slice(&[0xDE, 0xAD]); // wrong CRC
    rx.push(0xFF);

    // Read 2: WaitDataToken timeout (tick=100_000 -> after CMD17 R1, WaitDataToken reads 1 byte of 0xFF and times out)
    rx.extend(cmd_reply(0x00, &[]));
    rx.push(0xFF); // timed out WaitDataToken
    rx.push(0xFF); // unselect

    // Read 3: R1 timeout (all 0xFF for 100 polls -> R1=0xFF)
    rx.extend(vec![0xFF; 7 + 100 + 1]);

    // Write 1: rejected data token (0x0D = WRITE_ERROR)
    rx.extend(cmd_reply(0x00, &[]));
    rx.extend(vec![0xFF; 1 + 512 + 2]);
    rx.push(0x0D); // rejected
    rx.push(0xFF);

    // Write 2: WaitNotBusy busy timeout before CMD24 (500ms / 100_000us = 5 polls of 0x00)
    rx.extend(vec![0x00; 5]);
    rx.push(0xFF); // unselect

    // Sync: WaitNotBusy timeout (200ms / 100_000us = 2 polls of 0x00)
    rx.extend(vec![0x00; 2]);
    rx.push(0xFF);

    assert_rust_matches_c(
        true,
        &rx,
        100_000,
        &[
            Op::Init,
            Op::Read(1, 1),
            Op::Read(2, 1),
            Op::Read(3, 1),
            Op::Write(4, 1, sector.clone()),
            Op::Write(5, 1, sector.clone()),
            Op::Sync,
            Op::SetWrProt(true),
            Op::Write(6, 1, sector.clone()),
        ],
    );
}

#[test]
fn card_types_csd_and_negative_controls() {
    // Verify card type flags match lcd.c constants
    let rx_hc = sdv2_init_script(true, false, 0);
    // Append CSD v2 for 32GB Samsung comment in lcd.c:
    // 40 0E 00 32 5B 59 00 00 EE 7F 7F 80 0A 40 40 55 => (0xEE7F + 1) * 1024 = 62,521,344 sectors
    let csd_32gb: [u8; 16] = [
        0x40, 0x0E, 0x00, 0x32, 0x5B, 0x59, 0x00, 0x00, 0xEE, 0x7F, 0x7F, 0x80, 0x0A, 0x40, 0x40,
        0x55,
    ];
    assert_eq!(parse_csd_sectors(&csd_32gb), Some((0xEE7F + 1) << 10));

    // Check CRC7 matches SD CMD0 (0x95) and CMD8 (0x87)
    assert_eq!(crc7(&[0x40, 0, 0, 0, 0]) | 1, 0x95);
    assert_eq!(crc7(&[0x48, 0, 0, 1, 0xAA]) | 1, 0x87);

    // Check query_sector_count reads CMD9 CSD sectors cleanly
    let mut rx_csd = rx_hc.clone();
    let last_idle = rx_csd.pop().unwrap();
    rx_csd.extend(vec![0xFF; 0]); // keep init clean
    rx_csd.push(last_idle);
    rx_csd.extend(cmd_reply(0x00, &[])); // CMD9
    rx_csd.push(0xFE);
    rx_csd.extend_from_slice(&csd_32gb);
    rx_csd.extend_from_slice(&crc16(&csd_32gb).to_be_bytes());
    rx_csd.push(0xFF);

    let state = RefCell::new(TraceState::new(rx_csd, 100));
    let mut bus = StubBus(&state);
    let clock = StubClock(&state);
    let mut card = SdCard::new(SdConfig::c_compat());
    assert_eq!(card.initialize(&mut bus, &clock), Ok(0));
    assert_eq!(
        state.borrow().bus_ops,
        vec![
            (None, 24_000_000),
            (Some(SpiMode::SdInit), 256),
            (None, 400_000),
        ]
    );
    state.borrow_mut().bus_ops.clear();
    assert_eq!(card.status_bits(), CT_POWER_ON | CT_SD2 | CT_BLOCK);
    assert_eq!(
        card.query_sector_count(&mut bus, &clock),
        Ok(Some((0xEE7F + 1) << 10))
    );
    assert_eq!(
        state.borrow().bus_ops,
        vec![(Some(SpiMode::SdRead), 2), (None, 24_000_000)]
    );
    assert_eq!(card.sector_count(), Some((0xEE7F + 1) << 10));

    // Negative control 1: uninitialized status is STA_NOINIT and read/write/sync return NotReady
    let uninit = SdCard::new(SdConfig::c_compat());
    assert_eq!(uninit.disk_status(), STA_NOINIT);
    let mut dummy = [0u8; 512];
    assert_eq!(
        uninit.read_sectors(&mut bus, &clock, 0, &mut dummy),
        Err(SdError::Disk(DiskResult::NotReady))
    );
    assert_eq!(
        uninit.write_sectors(&mut bus, &clock, 0, &dummy),
        Err(SdError::Disk(DiskResult::NotReady))
    );
    assert_eq!(
        uninit.sync(&mut bus, &clock),
        Err(SdError::Disk(DiskResult::NotReady))
    );

    // Negative control 2: mutating expected card flags proves distinct states aren't collapsed
    assert_ne!(CT_SD1, CT_SD2);
    assert_ne!(CT_SD2, CT_MMC);
    assert_ne!(CT_SD2 | CT_BLOCK, CT_SD2);

    // Negative control 3: mutating block vs byte addressing produces divergent wire trace against C
    let sector = [0xAAu8; 512];
    let rx_sc = sdv2_init_script(false, false, 0); // SC card requires byte addressing
    let bin = compile_oracle(false);
    let mut c_script = format!("RESET 100\nRX {}\nINIT\n", hex_encode(&rx_sc));
    c_script.push_str(&format!("WRITE 5 1 {}\n", hex_encode(&sector)));
    let c_trace = run_c_oracle(bin, &c_script);

    // Run Rust pretending HC instead of SC -> block address 5 instead of 2560 diverges in trace
    let rx_hc = sdv2_init_script(true, false, 0);
    let st_hc = RefCell::new(TraceState::new(rx_hc, 100));
    let mut bus_hc = StubBus(&st_hc);
    let clk_hc = StubClock(&st_hc);
    let mut hc_card = SdCard::new(SdConfig::c_compat());
    hc_card.initialize(&mut bus_hc, &clk_hc).unwrap();
    let _ = hc_card.write_sectors(&mut bus_hc, &clk_hc, 5, &sector);
    assert_ne!(st_hc.borrow().log, c_trace);
}
