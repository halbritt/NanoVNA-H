use std::cell::RefCell;
use std::fs;
use std::io::Write;
use std::path::PathBuf;
use std::process::{Command, Stdio};
use vna_drivers::sd::{
    CT_BLOCK, CT_HS50, CT_MMC, CT_POWER_ON, CT_SD1, CT_SD2, DiskResult, Monotonic, STA_NOINIT,
    SdCard, SdError, SpiBus, SpiMode, SpiTransaction, Ticks, crc7, crc16, parse_csd_sectors,
};

struct TraceState {
    rx_script: Vec<u8>,
    rx_pos: usize,
    tick_per_rx_us: u64,
    time_us: u64,
    cs_low: bool,
    cur_speed: u32,
    bus_ops: Vec<(Option<SpiMode>, u32)>,
    fail_after_bytes: Option<usize>,
    fault: bool,
    tx_bytes: Vec<u8>,
    log: Vec<String>,
}

impl TraceState {
    fn new(rx_script: Vec<u8>, tick_per_rx_us: u64) -> Self {
        Self::new_at(rx_script, tick_per_rx_us, 0)
    }

    fn new_at(rx_script: Vec<u8>, tick_per_rx_us: u64, start_us: u64) -> Self {
        Self {
            rx_script,
            rx_pos: 0,
            tick_per_rx_us,
            time_us: start_us,
            cs_low: false,
            cur_speed: 2, // LCD_SPI_SPEED = SPI_BR_DIV2 at entry
            bus_ops: Vec::new(),
            fail_after_bytes: None,
            fault: false,
            tx_bytes: Vec::new(),
            log: Vec::new(),
        }
    }

    fn xfer_byte(&mut self, tx: u8) -> u8 {
        if self.fault {
            self.time_us += self.tick_per_rx_us;
            return 0xFF;
        }
        if let Some(left) = self.fail_after_bytes.as_mut() {
            if *left == 0 {
                self.fault = true;
                return 0xFF;
            }
            *left -= 1;
        }
        let rx = if self.rx_pos < self.rx_script.len() {
            let b = self.rx_script[self.rx_pos];
            self.rx_pos += 1;
            b
        } else {
            0xFF
        };
        self.time_us += self.tick_per_rx_us;
        self.tx_bytes.push(tx);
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
    fn faulted(&self) -> bool {
        self.0.borrow().fault
    }
    fn set_display_data(&mut self, _data: bool) {}
    fn write(&mut self, data: &[u8]) {
        let mut s = self.0.borrow_mut();
        if s.fault {
            return;
        }
        for &b in data {
            let _ = s.xfer_byte(b);
            if s.fault {
                break;
            }
        }
    }
    fn read(&mut self, dst: &mut [u8]) {
        let mut s = self.0.borrow_mut();
        if s.fault {
            s.time_us += s.tick_per_rx_us;
            dst.fill(0xFF);
            return;
        }
        for slot in dst.iter_mut() {
            *slot = s.xfer_byte(0xFF);
            if s.fault {
                break;
            }
        }
    }
    fn fill(&mut self, _word: u16, _count: usize) {}
    fn transfer_in_place(&mut self, data: &mut [u8]) {
        let mut s = self.0.borrow_mut();
        if s.fault {
            data.fill(0xFF);
            return;
        }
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
        if s.fault {
            return;
        }
        let spd = if max_hz <= 400_000 { 256 } else { 2 };
        s.cur_speed = spd;
        s.bus_ops.push((None, max_hz));
        for _ in 0..bytes {
            let _ = s.xfer_byte(0xFF);
        }
    }

    fn take_fault(&mut self) -> bool {
        let mut s = self.0.borrow_mut();
        let fault = s.fault;
        s.fault = false;
        fault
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

const CB6427C_LCD_C_SHA256: &str =
    "3fb4960f3e048015004406dde0f4c8ac052c881f973941f0b5664302799b7f2e";

fn sha256_hex(data: &[u8]) -> String {
    const K: [u32; 64] = [
        0x428a2f98, 0x71374491, 0xb5c0fbcf, 0xe9b5dba5, 0x3956c25b, 0x59f111f1, 0x923f82a4,
        0xab1c5ed5, 0xd807aa98, 0x12835b01, 0x243185be, 0x550c7dc3, 0x72be5d74, 0x80deb1fe,
        0x9bdc06a7, 0xc19bf174, 0xe49b69c1, 0xefbe4786, 0x0fc19dc6, 0x240ca1cc, 0x2de92c6f,
        0x4a7484aa, 0x5cb0a9dc, 0x76f988da, 0x983e5152, 0xa831c66d, 0xb00327c8, 0xbf597fc7,
        0xc6e00bf3, 0xd5a79147, 0x06ca6351, 0x14292967, 0x27b70a85, 0x2e1b2138, 0x4d2c6dfc,
        0x53380d13, 0x650a7354, 0x766a0abb, 0x81c2c92e, 0x92722c85, 0xa2bfe8a1, 0xa81a664b,
        0xc24b8b70, 0xc76c51a3, 0xd192e819, 0xd6990624, 0xf40e3585, 0x106aa070, 0x19a4c116,
        0x1e376c08, 0x2748774c, 0x34b0bcb5, 0x391c0cb3, 0x4ed8aa4a, 0x5b9cca4f, 0x682e6ff3,
        0x748f82ee, 0x78a5636f, 0x84c87814, 0x8cc70208, 0x90befffa, 0xa4506ceb, 0xbef9a3f7,
        0xc67178f2,
    ];
    let mut h: [u32; 8] = [
        0x6a09e667, 0xbb67ae85, 0x3c6ef372, 0xa54ff53a, 0x510e527f, 0x9b05688c, 0x1f83d9ab,
        0x5be0cd19,
    ];
    let bit_len = (data.len() as u64) * 8;
    let mut msg = data.to_vec();
    msg.push(0x80);
    while (msg.len() % 64) != 56 {
        msg.push(0);
    }
    msg.extend_from_slice(&bit_len.to_be_bytes());
    for chunk in msg.as_chunks::<64>().0 {
        let mut w = [0u32; 64];
        for (i, b) in chunk.as_chunks::<4>().0.iter().enumerate() {
            w[i] = u32::from_be_bytes(*b);
        }
        for i in 16..64 {
            let s0 = w[i - 15].rotate_right(7) ^ w[i - 15].rotate_right(18) ^ (w[i - 15] >> 3);
            let s1 = w[i - 2].rotate_right(17) ^ w[i - 2].rotate_right(19) ^ (w[i - 2] >> 10);
            w[i] = w[i - 16]
                .wrapping_add(s0)
                .wrapping_add(w[i - 7])
                .wrapping_add(s1);
        }
        let [mut a, mut b, mut c, mut d, mut e, mut f, mut g, mut hh] = h;
        for i in 0..64 {
            let s1 = e.rotate_right(6) ^ e.rotate_right(11) ^ e.rotate_right(25);
            let ch = (e & f) ^ ((!e) & g);
            let t1 = hh
                .wrapping_add(s1)
                .wrapping_add(ch)
                .wrapping_add(K[i])
                .wrapping_add(w[i]);
            let s0 = a.rotate_right(2) ^ a.rotate_right(13) ^ a.rotate_right(22);
            let maj = (a & b) ^ (a & c) ^ (b & c);
            let t2 = s0.wrapping_add(maj);
            hh = g;
            g = f;
            f = e;
            e = d.wrapping_add(t1);
            d = c;
            c = b;
            b = a;
            a = t1.wrapping_add(t2);
        }
        for (slot, delta) in h.iter_mut().zip([a, b, c, d, e, f, g, hh]) {
            *slot = slot.wrapping_add(delta);
        }
    }
    hex_encode(
        &h.into_iter()
            .flat_map(u32::to_be_bytes)
            .collect::<Vec<u8>>(),
    )
}

fn c_baseline_dir() -> &'static PathBuf {
    use std::sync::OnceLock;
    static BASELINE_DIR: OnceLock<PathBuf> = OnceLock::new();
    BASELINE_DIR.get_or_init(|| {
        let manifest_dir = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
        let out = Command::new(manifest_dir.join("../../checks/c-baseline"))
            .output()
            .expect("run checks/c-baseline");
        assert!(
            out.status.success(),
            "checks/c-baseline failed: {}",
            String::from_utf8_lossy(&out.stderr)
        );
        PathBuf::from(String::from_utf8(out.stdout).unwrap().trim())
    })
}

fn compile_oracle(use_crc: bool) -> &'static PathBuf {
    use std::sync::OnceLock;
    static STD_BIN: OnceLock<PathBuf> = OnceLock::new();
    static CRC_BIN: OnceLock<PathBuf> = OnceLock::new();
    let slot = if use_crc { &CRC_BIN } else { &STD_BIN };
    slot.get_or_init(|| {
        let manifest_dir = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
        let baseline = c_baseline_dir();
        let lcd_bytes = fs::read(baseline.join("lcd.c")).expect("read lcd.c from c-baseline");
        assert_eq!(
            sha256_hex(&lcd_bytes),
            CB6427C_LCD_C_SHA256,
            "lcd.c SHA-256 drifted from pinned cb6427c reference"
        );
        let lcd_c = String::from_utf8(lcd_bytes).expect("lcd.c valid utf8");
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
    let mut stdin = child.stdin.take().expect("take stdin");
    let out = std::thread::scope(|scope| {
        let writer = scope.spawn(move || stdin.write_all(script.as_bytes()).expect("write script"));
        let out = child.wait_with_output().expect("wait oracle");
        writer.join().expect("join writer");
        out
    });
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

struct OracleTrace {
    rust: Vec<String>,
    c: Vec<String>,
    bus_ops: Vec<(Option<SpiMode>, u32)>,
}

fn run_traces_at(
    use_crc: bool,
    rx_script: &[u8],
    tick_us: u64,
    start_us: u32,
    rust_ops: &[Op],
    c_ops: &[Op],
) -> OracleTrace {
    let bin = compile_oracle(use_crc);
    let mut c_script = format!(
        "RESET {tick_us}\nSTART {start_us}\nRX {}\n",
        hex_encode(rx_script)
    );
    let state = RefCell::new(TraceState::new_at(
        rx_script.to_vec(),
        tick_us,
        u64::from(start_us),
    ));
    let mut bus = StubBus(&state);
    let clock = StubClock(&state);
    fn exec_ops<const CRC: bool>(
        mut card: SdCard<CRC>,
        state: &RefCell<TraceState>,
        bus: &mut StubBus<'_>,
        clock: &StubClock<'_>,
        rust_ops: &[Op],
    ) {
        for op in rust_ops {
            match op {
                Op::Init => {
                    let d = card.initialize(bus, clock).unwrap();
                    let pos = state.borrow().rx_pos;
                    state.borrow_mut().log.push(format!(
                        "RES INIT {} {} {pos}",
                        d,
                        card.status_bits()
                    ));
                }
                Op::Status => {
                    let d = card.disk_status();
                    state
                        .borrow_mut()
                        .log
                        .push(format!("RES STATUS {} {}", d, card.status_bits()));
                }
                Op::SetWrProt(wp) => {
                    card.set_write_protected(*wp);
                }
                Op::Read(sec, cnt) => {
                    let mut buf = vec![0u8; (*cnt as usize) * 512];
                    let r = match card.read_sectors(bus, clock, *sec, &mut buf) {
                        Ok(()) => DiskResult::Ok as u8,
                        Err(SdError::Disk(e)) => e as u8,
                        Err(SdError::Bus) => unreachable!(),
                    };
                    state
                        .borrow_mut()
                        .log
                        .push(format!("RES READ {r} {}", hex_encode(&buf)));
                }
                Op::Write(sec, _cnt, data) => {
                    let r = match card.write_sectors(bus, clock, *sec, data) {
                        Ok(()) => DiskResult::Ok as u8,
                        Err(SdError::Disk(e)) => e as u8,
                        Err(SdError::Bus) => unreachable!(),
                    };
                    state.borrow_mut().log.push(format!("RES WRITE {r}"));
                }
                Op::Sync => {
                    let r = match card.sync(bus, clock) {
                        Ok(()) => DiskResult::Ok as u8,
                        Err(SdError::Disk(e)) => e as u8,
                        Err(SdError::Bus) => unreachable!(),
                    };
                    state.borrow_mut().log.push(format!("RES SYNC {r}"));
                }
            }
        }
    }

    for op in c_ops {
        match op {
            Op::Init => c_script.push_str("INIT\n"),
            Op::Status => c_script.push_str("STATUS\n"),
            Op::SetWrProt(wp) => c_script.push_str(&format!("WRPROT {}\n", u8::from(*wp))),
            Op::Read(sec, cnt) => c_script.push_str(&format!("READ {sec} {cnt}\n")),
            Op::Write(sec, cnt, data) => {
                c_script.push_str(&format!("WRITE {sec} {cnt} {}\n", hex_encode(data)))
            }
            Op::Sync => c_script.push_str("SYNC\n"),
        }
    }

    if use_crc {
        exec_ops(SdCard::with_crc(), &state, &mut bus, &clock, rust_ops);
    } else {
        exec_ops(SdCard::c_compat(), &state, &mut bus, &clock, rust_ops);
    }

    let c_trace = run_c_oracle(bin, &c_script);
    let borrowed = state.borrow();
    OracleTrace {
        rust: borrowed.log.clone(),
        c: c_trace,
        bus_ops: borrowed.bus_ops.clone(),
    }
}

fn assert_rust_matches_c(use_crc: bool, rx_script: &[u8], tick_us: u64, ops: &[Op]) {
    let trace = run_traces_at(use_crc, rx_script, tick_us, 0, ops, ops);
    assert_eq!(
        trace.rust, trace.c,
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
    // matrix: SD-SPI H,H4 [query,set,effect]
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

        let ops = [
            Op::Status,
            Op::Init,
            Op::Status,
            Op::Read(42, 1),
            Op::Read(100, 2),
            Op::Write(7, 1, sector_a.clone()),
            Op::Write(8, 2, two_sectors.clone()),
            Op::Sync,
        ];
        let trace = run_traces_at(use_crc, &rx, 100, 0, &ops, &ops);
        assert_eq!(
            trace.rust, trace.c,
            "SPI trace mismatch (use_crc={use_crc})"
        );
        assert_eq!(
            trace.bus_ops,
            vec![
                (None, 24_000_000),
                (Some(SpiMode::SdInit), 256),
                (None, 400_000),
                (Some(SpiMode::SdRead), 2),
                (None, 24_000_000),
                (Some(SpiMode::SdRead), 2),
                (None, 24_000_000),
                (Some(SpiMode::SdWrite), 2),
                (None, 24_000_000),
                (Some(SpiMode::SdWrite), 2),
                (None, 24_000_000),
                (Some(SpiMode::SdRead), 2),
                (None, 24_000_000),
            ]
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
    // matrix: SD-SPI H,H4 [set,error,effect]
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
    // matrix: SD-SPI H,H4 [error,effect]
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

    // CSD v2 C_SIZE = 0x3F_FFFF overflows u32 sector count -> None (not Some(0)).
    let csd_v2_overflow: [u8; 16] = [
        0x40, 0x0E, 0x00, 0x32, 0x5B, 0x59, 0x00, 0x3F, 0xFF, 0xFF, 0x7F, 0x80, 0x0A, 0x40, 0x40,
        0x00,
    ];
    assert_eq!(parse_csd_sectors(&csd_v2_overflow), None);

    let csd_v2_max: [u8; 16] = [
        0x40, 0x0E, 0x00, 0x32, 0x5B, 0x59, 0x00, 0x3F, 0xFF, 0xFE, 0x7F, 0x80, 0x0A, 0x40, 0x40,
        0x00,
    ];
    assert_eq!(parse_csd_sectors(&csd_v2_max), Some(0xFFFF_FC00));

    // CSD v1 (bits [127:126] = 0): READ_BL_LEN=10, C_SIZE=1367 (0x557), C_SIZE_MULT=5
    // shift = (10 + 5 + 2) - 9 = 8 => sectors = (1367 + 1) * 256 = 350,208.
    let csd_v1: [u8; 16] = [
        0x00, 0x26, 0x00, 0x32, 0x5F, 0x5A, 0x81, 0x55, 0xC0, 0x02, 0x80, 0x00, 0x00, 0x00, 0x00,
        0x00,
    ];
    assert_eq!(parse_csd_sectors(&csd_v1), Some(350_208));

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
    let mut card = SdCard::c_compat();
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
    let uninit = SdCard::c_compat();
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

    // Negative control 3: symmetric harness passes identical SC script and diverges when one side is perturbed.
    let sector = [0xAAu8; 512];
    let mut rx_sc = sdv2_init_script(false, false, 0);
    rx_sc.extend(cmd_reply(0x00, &[])); // CMD24
    rx_sc.extend(vec![0xFF; 1 + 512 + 2]);
    rx_sc.push(0xE5);
    rx_sc.push(0xFF);
    let same_ops = [Op::Init, Op::Write(5, 1, sector.to_vec())];
    let same = run_traces_at(false, &rx_sc, 100, 0, &same_ops, &same_ops);
    assert_eq!(same.rust, same.c);

    let perturbed_rust_ops = [Op::Init, Op::Write(6, 1, sector.to_vec())];
    let perturbed = run_traces_at(false, &rx_sc, 100, 0, &perturbed_rust_ops, &same_ops);
    assert_ne!(perturbed.rust, perturbed.c);
}

#[test]
fn parity_mutants_accept_polls_multi_busy_r1_wrap_cmd6_and_bus_errors() {
    // matrix: SD-SPI H,H4 [error,effect]
    let sector = vec![0x3Cu8; 512];
    let two_sectors = [sector.as_slice(), sector.as_slice()].concat();

    // 1. DATA_ACCEPT_POLLS == 100 (kills 99) + data response & 0x1F (0xE5/0x65 accepted, 0xE7 rejected)
    let mut rx_accept = sdv2_init_script(true, false, 0);
    // Write 1: 99 x 0xFF polls then 0xE5 on 100th poll -> Ok
    rx_accept.extend(cmd_reply(0x00, &[]));
    rx_accept.extend(vec![0xFF; 1 + 512 + 2]);
    rx_accept.extend(vec![0xFF; 99]);
    rx_accept.push(0xE5);
    rx_accept.push(0xFF);
    // Write 2: 0x65 masked with 0x1F == 0x05 -> Ok
    rx_accept.extend(cmd_reply(0x00, &[]));
    rx_accept.extend(vec![0xFF; 1 + 512 + 2]);
    rx_accept.push(0x65);
    rx_accept.push(0xFF);
    // Write 3: 100 x 0xFF polls then 0xE5 on 101st -> fails (DiskResult::Error)
    rx_accept.extend(cmd_reply(0x00, &[]));
    rx_accept.extend(vec![0xFF; 1 + 512 + 2]);
    rx_accept.extend(vec![0xFF; 100]);
    rx_accept.push(0xE5);
    rx_accept.push(0xFF);
    // Write 4: 0xE7 (& 0x1F == 0x07 != 0x05) -> fails
    rx_accept.extend(cmd_reply(0x00, &[]));
    rx_accept.extend(vec![0xFF; 1 + 512 + 2]);
    rx_accept.push(0xE7);
    rx_accept.push(0xFF);
    // Write 5 (multi-block busy 250ms vs 200ms mutant): tick_us = 25_000, 8 zeros = 200ms -> 0xFF at 225ms
    assert_rust_matches_c(
        false,
        &rx_accept,
        100,
        &[
            Op::Init,
            Op::Write(1, 1, sector.clone()),
            Op::Write(2, 1, sector.clone()),
            Op::Write(3, 1, sector.clone()),
            Op::Write(4, 1, sector.clone()),
        ],
    );

    let mut rx_mbusy = sdv2_init_script(true, false, 0);
    // Multi-block write ok: block 1 waits 8 busy zeros (200ms < 250ms) then 0xFF; block 2 waits 0 zeros + 0xFF
    rx_mbusy.extend(cmd_reply(0x00, &[])); // CMD25
    rx_mbusy.extend(vec![0xFF; 1 + 512 + 2]);
    rx_mbusy.push(0xE5);
    rx_mbusy.extend(vec![0x00; 8]);
    rx_mbusy.push(0xFF);
    rx_mbusy.extend(vec![0xFF; 1 + 512 + 2]);
    rx_mbusy.push(0x05);
    rx_mbusy.push(0xFF);
    rx_mbusy.push(0xFF); // stop token
    rx_mbusy.push(0xFF); // unselect
    // Multi-block write timeout at 250ms: 10 busy zeros -> fails in both C and Rust
    rx_mbusy.extend(cmd_reply(0x00, &[])); // CMD25
    rx_mbusy.extend(vec![0xFF; 1 + 512 + 2]);
    rx_mbusy.push(0x05);
    rx_mbusy.extend(vec![0x00; 10]);
    rx_mbusy.push(0xFF); // stop token
    rx_mbusy.push(0xFF); // unselect
    assert_rust_matches_c(
        false,
        &rx_mbusy,
        25_000,
        &[
            Op::Init,
            Op::Write(10, 2, two_sectors.clone()),
            Op::Write(12, 2, two_sectors),
        ],
    );

    // 2. R1 check (r1 & 0x80) == 0 vs (r1 != 0xFF): card sends 0x81, 0x80, 0xFE before 0x00
    let mut rx_r1 = sdv2_init_script(true, false, 0);
    rx_r1.extend(vec![0xFF; 7]); // WaitNotBusy + CMD17 bytes
    rx_r1.extend([0x81, 0x80, 0xFE, 0x00]); // non-FF bytes with MSB set before R1=0x00
    rx_r1.push(0xFE);
    rx_r1.extend_from_slice(&sector);
    rx_r1.extend_from_slice(&[0xFF, 0xFF]);
    rx_r1.push(0xFF);
    assert_rust_matches_c(false, &rx_r1, 100, &[Op::Init, Op::Read(7, 1)]);

    // 3. u32 clock wrap near 2^32 us (kills saturating_sub)
    let start_near_wrap = u32::MAX - 99_999; // 100ms - 1us before wrap
    let mut rx_wrap = sdv2_init_script(true, false, 0);
    // Read WaitDataToken timeout: 100ms @ 1_000us/byte = 100 polls of 0xFF (wraps u32::MAX -> 0)
    rx_wrap.extend(cmd_reply(0x00, &[]));
    rx_wrap.extend(vec![0xFF; 100]);
    rx_wrap.push(0xFF); // unselect
    // Sync timeout: 200ms @ 1_000us/byte = 200 polls of 0x00 (across wrap)
    rx_wrap.extend(vec![0x00; 200]);
    rx_wrap.push(0xFF); // unselect
    let wrap_ops = [Op::Init, Op::Read(1, 1), Op::Sync];
    let wrap = run_traces_at(
        false,
        &rx_wrap,
        1_000,
        start_near_wrap,
        &wrap_ops,
        &wrap_ops,
    );
    assert_eq!(wrap.rust, wrap.c);
    // Also wrap Rust's 10us `Ticks` counter across 2^32 ticks directly.
    let st_tick_wrap = RefCell::new(TraceState::new_at(
        rx_wrap,
        1_000,
        (u64::from(u32::MAX) - 9_999) * 10,
    ));
    let mut bus_tw = StubBus(&st_tick_wrap);
    let clk_tw = StubClock(&st_tick_wrap);
    let mut card_tw = SdCard::c_compat();
    assert_eq!(card_tw.initialize(&mut bus_tw, &clk_tw), Ok(0));
    assert_eq!(
        card_tw.read_sectors(&mut bus_tw, &clk_tw, 1, &mut [0u8; 512]),
        Err(SdError::Disk(DiskResult::Error))
    );
    assert_eq!(
        card_tw.sync(&mut bus_tw, &clk_tw),
        Err(SdError::Disk(DiskResult::InvalidParameter))
    );
    assert_eq!(
        st_tick_wrap.borrow().tx_bytes.len(),
        wrap.rust.iter().filter(|l| l.starts_with("X ")).count()
    );

    // 4. CMD6 switch_high_speed argument 0x80FF_FFF1 and SpiMode::SdInit
    for accept_byte in [0x01u8, 0x00u8] {
        let mut rx_hs = sdv2_init_script(true, false, 0);
        rx_hs.extend(cmd_reply(0x00, &[])); // CMD6
        rx_hs.push(0xFE);
        let mut status = [0u8; 64];
        status[16] = accept_byte;
        rx_hs.extend_from_slice(&status);
        rx_hs.extend_from_slice(&[0xFF, 0xFF]);
        rx_hs.push(0xFF);
        let st = RefCell::new(TraceState::new(rx_hs, 100));
        let mut bus = StubBus(&st);
        let clock = StubClock(&st);
        let mut card = SdCard::c_compat();
        assert_eq!(card.initialize(&mut bus, &clock), Ok(0));
        st.borrow_mut().bus_ops.clear();
        st.borrow_mut().tx_bytes.clear();
        let res = card.switch_high_speed(&mut bus, &clock);
        assert_eq!(res, Ok(accept_byte == 0x01));
        assert_eq!((card.card_type() & CT_HS50) != 0, accept_byte == 0x01);
        assert_eq!(
            st.borrow().bus_ops,
            vec![(Some(SpiMode::SdInit), 256), (None, 400_000)]
        );
        // CMD6 wire bytes after initial WaitNotBusy (0xFF): [0x46, 0x80, 0xFF, 0xFF, 0xF1, 0x01]
        assert!(
            st.borrow()
                .tx_bytes
                .windows(6)
                .any(|w| w == [0x46, 0x80, 0xFF, 0xFF, 0xF1, 0x01])
        );
    }

    // 5. Bus error CS release across all `BusFault` boundary checks
    for fail_at in [0usize, 10, 12, 18] {
        let st = RefCell::new(TraceState::new(sdv2_init_script(true, false, 0), 100));
        st.borrow_mut().fail_after_bytes = Some(fail_at);
        let mut bus = StubBus(&st);
        let clock = StubClock(&st);
        let mut card = SdCard::c_compat();
        assert_eq!(
            card.initialize(&mut bus, &clock),
            Err(vna_drivers::sd::BusFault)
        );
        assert!(
            !st.borrow().cs_low,
            "CS left low on init error at {fail_at}"
        );
        assert!(
            st.borrow().time_us < 50_000,
            "faulted init at {fail_at} spun timeout ({} us)",
            st.borrow().time_us
        );
    }
    let rx_ready = sdv2_init_script(true, false, 0);
    for op_kind in 0..5 {
        let fail_points: &[usize] = if op_kind == 4 { &[0, 1] } else { &[0, 2, 12] };
        for &fail_at in fail_points {
            let st = RefCell::new(TraceState::new(rx_ready.clone(), 100));
            let mut bus = StubBus(&st);
            let clock = StubClock(&st);
            let mut card = SdCard::c_compat();
            assert_eq!(card.initialize(&mut bus, &clock), Ok(0));
            st.borrow_mut().fail_after_bytes = Some(fail_at);
            let mut buf = [0u8; 512];
            let err = match op_kind {
                0 => card.switch_high_speed(&mut bus, &clock).unwrap_err(),
                1 => card.query_sector_count(&mut bus, &clock).unwrap_err(),
                2 => card
                    .read_sectors(&mut bus, &clock, 0, &mut buf)
                    .unwrap_err(),
                3 => card.write_sectors(&mut bus, &clock, 0, &buf).unwrap_err(),
                _ => card.sync(&mut bus, &clock).unwrap_err(),
            };
            assert_eq!(err, SdError::Bus, "op {op_kind} at {fail_at}");
            assert!(
                !st.borrow().cs_low,
                "CS left low on op {op_kind} at {fail_at}"
            );
            assert!(
                st.borrow().time_us < 50_000,
                "faulted op {op_kind} at {fail_at} spun timeout ({} us)",
                st.borrow().time_us
            );
        }
    }

    // 6. Fault mid-way through first data block aborts multi-sector read/write via tx.faulted()
    let mut multi_rx = sdv2_init_script(true, false, 0);
    multi_rx.extend(cmd_reply(0x00, &[])); // CMD18
    multi_rx.push(0xFE);
    multi_rx.extend(vec![0xAAu8; 514]);
    let st_m = RefCell::new(TraceState::new(multi_rx, 100));
    let mut bus_m = StubBus(&st_m);
    let clock_m = StubClock(&st_m);
    let mut card_m = SdCard::c_compat();
    assert_eq!(card_m.initialize(&mut bus_m, &clock_m), Ok(0));
    // Fault right inside block 0 payload, before block 1 or CMD12.
    st_m.borrow_mut().fail_after_bytes = Some(20);
    let t_before = st_m.borrow().time_us;
    let mut two_sectors = [0u8; 1024];
    assert_eq!(
        card_m.read_sectors(&mut bus_m, &clock_m, 0, &mut two_sectors),
        Err(SdError::Bus)
    );
    assert!(!st_m.borrow().cs_low);
    assert!(st_m.borrow().time_us - t_before < 10_000);

    // 7. R08b A2: fault inside the SDv2 ACMD41 exchange after a good CMD8/R7, and inside a
    //    data-token wait, each terminating rapidly without hitting 1 s / 200 ms timeouts.
    let mut acmd41_script = vec![0xFF; 10]; // 80 idle clocks
    acmd41_script.extend(cmd_reply(0x01, &[])); // CMD0 -> idle
    acmd41_script.extend(cmd_reply(0x01, &[0x00, 0x00, 0x01, 0xAA])); // CMD8 -> SDv2 2.7-3.6V
    acmd41_script.extend(cmd_reply(0x01, &[])); // CMD55 -> R1=0x01 before ACMD41
    acmd41_script.extend(std::iter::repeat_n(0xFFu8, 64));
    let st_acmd = RefCell::new(TraceState::new(acmd41_script, 10));
    // 10 idle + 8 CMD0 + 12 CMD8/R7 + 8 CMD55 = 38 bytes; latch fault inside ACMD41 itself.
    st_acmd.borrow_mut().fail_after_bytes = Some(41);
    let mut bus_acmd = StubBus(&st_acmd);
    let clock_acmd = StubClock(&st_acmd);
    let mut card_acmd = SdCard::c_compat();
    assert_eq!(
        card_acmd.initialize(&mut bus_acmd, &clock_acmd),
        Err(vna_drivers::sd::BusFault)
    );
    assert!(!st_acmd.borrow().cs_low);
    assert!(
        st_acmd
            .borrow()
            .tx_bytes
            .windows(6)
            .any(|w| w == [0x48, 0x00, 0x00, 0x01, 0xAA, 0x87]),
        "fault fired before good CMD8/R7 exchange"
    );
    assert!(
        st_acmd
            .borrow()
            .tx_bytes
            .windows(6)
            .any(|w| w == [0x77, 0x00, 0x00, 0x00, 0x00, 0x01]),
        "fault fired before ACMD41 prefix (CMD55)"
    );
    assert!(
        st_acmd.borrow().tx_bytes.contains(&0x69),
        "fault fired before ACMD41 wire frame"
    );
    assert!(
        st_acmd.borrow().time_us < 10_000,
        "ACMD41 loop spun after fault ({} us)",
        st_acmd.borrow().time_us
    );

    let mut tok_rx = sdv2_init_script(true, false, 0);
    tok_rx.extend(cmd_reply(0x00, &[])); // CMD17 -> R1=0
    tok_rx.extend(std::iter::repeat_n(0xFFu8, 64)); // never sends 0xFE before fault
    let st_tok = RefCell::new(TraceState::new(tok_rx, 10));
    let mut bus_tok = StubBus(&st_tok);
    let clock_tok = StubClock(&st_tok);
    let mut card_tok = SdCard::c_compat();
    assert_eq!(card_tok.initialize(&mut bus_tok, &clock_tok), Ok(0));
    // CMD17 consumes 8 bytes; fault mid-way through `DATA_TOKEN_TIMEOUT` wait_byte loop.
    st_tok.borrow_mut().fail_after_bytes = Some(11);
    let t_tok = st_tok.borrow().time_us;
    let mut sec = [0u8; 512];
    assert_eq!(
        card_tok.read_sectors(&mut bus_tok, &clock_tok, 0, &mut sec),
        Err(SdError::Bus)
    );
    assert!(!st_tok.borrow().cs_low);
    assert!(
        st_tok
            .borrow()
            .tx_bytes
            .windows(6)
            .any(|w| w == [0x51, 0x00, 0x00, 0x00, 0x00, 0x01]),
        "fault fired before CMD17 data-token wait"
    );
    assert!(
        st_tok.borrow().time_us - t_tok < 5_000,
        "token wait spun after fault ({} us)",
        st_tok.borrow().time_us - t_tok
    );
}
