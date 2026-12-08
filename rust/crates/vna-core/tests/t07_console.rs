use std::{
    cell::{Cell, RefCell},
    collections::VecDeque,
    fs::{self, File},
    future::{Future, pending, poll_fn},
    io::Write,
    path::{Path, PathBuf},
    pin::pin,
    process::Command as Process,
    task::{Context, Poll, Waker},
};
use vna_core::console::{
    self,
    backend::*,
    dispatch::{Activity, Admission, COMMANDS, CommandSpec, lookup},
    input::{Echo, Line, Tokens},
    wire::{Error, Wire, send_region},
};
use vna_hal::{Cdc, board::H};

struct CdcPort<'a> {
    input: VecDeque<u8>,
    output: &'a RefCell<Vec<u8>>,
    credit: &'a Cell<usize>,
    cap: usize,
}
impl Cdc for CdcPort<'_> {
    type Error = ();
    fn connected(&self) -> bool {
        true
    }
    async fn read(&mut self, dst: &mut [u8]) -> Result<usize, ()> {
        let Some(byte) = self.input.pop_front() else {
            return Err(());
        };
        dst[0] = byte;
        Ok(1)
    }
    async fn write(&mut self, src: &[u8]) -> Result<usize, ()> {
        poll_fn(|_| {
            let count = src.len().min(self.cap).min(self.credit.get());
            if count == 0 {
                return Poll::Pending;
            }
            self.credit.set(self.credit.get() - count);
            self.output.borrow_mut().extend_from_slice(&src[..count]);
            Poll::Ready(Ok(count))
        })
        .await
    }
}

#[derive(Default)]
struct SerialPort {
    output: Vec<u8>,
    input: VecDeque<u8>,
    baud: u32,
}
impl Uart for SerialPort {
    type Error = ();
    async fn read(&mut self, dst: &mut [u8], _: Option<u32>) -> Result<usize, ()> {
        if let Some(byte) = self.input.pop_front() {
            dst[0] = byte;
            Ok(1)
        } else {
            Ok(0)
        }
    }
    async fn write(&mut self, src: &[u8], _: Option<u32>) -> Result<usize, ()> {
        self.output.push(src[0]);
        Ok(1)
    }
    fn set_baud(&mut self, baud: u32) -> Result<(), ()> {
        self.baud = baud;
        Ok(())
    }
    fn reset_queues(&mut self) {
        self.input.clear();
    }
}

struct Fixture {
    activity: Activity,
    gate: Cell<bool>,
    grid: Cell<SweepGrid>,
    mutations: Cell<u32>,
    baud: Cell<u32>,
    compressed: bool,
}
impl Fixture {
    fn new(mode: u8, compressed: bool) -> Self {
        let activity = match mode {
            1 => Activity {
                ui: true,
                workspace_busy: true,
                ..Activity::default()
            },
            2 => Activity {
                measurement_io: true,
                ..Activity::default()
            },
            3 => Activity {
                ui: true,
                remote_modal: true,
                ..Activity::default()
            },
            _ => Activity::default(),
        };
        Self {
            activity,
            gate: Cell::new(false),
            grid: Cell::new(SweepGrid {
                start: 1_000_000,
                stop: 21_000_000,
                points: 21,
            }),
            mutations: Cell::new(0),
            baud: Cell::new(115200),
            compressed,
        }
    }
    fn change(&self) {
        self.mutations.set(self.mutations.get() + 1);
    }
}
struct Permit<'a>(&'a Cell<bool>);
impl Drop for Permit<'_> {
    fn drop(&mut self) {
        self.0.set(false);
    }
}
impl DispatchControl for Fixture {
    type Permit<'a> = Permit<'a>;
    async fn admit(&self, spec: &'static CommandSpec) -> Option<Permit<'_>> {
        if spec.admission(self.activity) == Admission::Busy || self.gate.replace(true) {
            None
        } else {
            Some(Permit(&self.gate))
        }
    }
}
impl SweepControl for Fixture {
    fn grid(&self) -> SweepGrid {
        self.grid.get()
    }
    fn point_count(&self) -> u16 {
        self.grid().points
    }
    fn frequency(&self, i: u16) -> u32 {
        let grid = self.grid();
        grid.start
            + if grid.points <= 1 {
                0
            } else {
                u32::from(i) * (grid.stop - grid.start) / u32::from(grid.points - 1)
            }
    }
    fn data(&self, array: u8, _: u16) -> [f32; 2] {
        match array {
            0 => [0.25, -0.5],
            1 => [0.125, 0.375],
            _ => [0.0; 2],
        }
    }
    fn bandwidth(&self) -> u16 {
        0
    }
    fn power(&self) -> u8 {
        255
    }
    fn smoothing(&self) -> u8 {
        0
    }
    fn electrical_delay(&self, _: u8) -> f32 {
        0.0
    }
    fn s21_offset(&self) -> f32 {
        0.0
    }
    async fn change_sweep(&self, _: SweepChange) {
        self.change();
    }
    async fn scan(&self, scan: Scan) {
        self.change();
        self.grid.set(SweepGrid {
            start: scan.start,
            stop: scan.stop,
            points: scan.points,
        });
    }
    async fn dump(&self, _: Option<bool>, samples: &mut [i16; 192]) {
        samples.fill(0);
    }
}
impl StorageControl for Fixture {
    fn cal_flags(&self) -> u16 {
        0
    }
    async fn calibrate(&self, _: u8) {
        self.change();
    }
    async fn save_config(&self) -> bool {
        true
    }
    async fn clear_config_and_slots(&self) -> bool {
        true
    }
    async fn save_slot(&self, _: u8) -> bool {
        true
    }
    async fn recall_slot(&self, _: u8) -> bool {
        false
    }
}
impl UiControl for Fixture {
    fn trace(&self, _: u8) -> Trace {
        Trace {
            enabled: false,
            name: b"LOGMAG",
            channel: 0,
            scale: 10.0,
            reference: 0.0,
        }
    }
    fn marker(&self, _: u8) -> Marker {
        Marker {
            enabled: false,
            index: 0,
            hz: 0,
        }
    }
    fn palette_rgb(&self, _: u8) -> u32 {
        0
    }
    async fn change_plot(&self, _: PlotChange) {
        self.change();
    }
    async fn touch_calibration(&self) -> [i16; 4] {
        [0; 4]
    }
    async fn touch_test(&self) {
        self.change();
    }
    async fn message(&self, _: u32, _: Option<&[u8]>, _: Option<&[u8]>) {
        self.change();
    }
    async fn refresh(&self, _: Option<bool>) {
        self.change();
    }
    fn remote_touch(&self, _: bool, _: i16, _: i16) {
        self.change();
    }
}
impl SynthControl for Fixture {
    fn offset(&self) -> i32 {
        12000
    }
    fn tcxo(&self) -> u32 {
        26_000_000
    }
    fn threshold(&self) -> u32 {
        300_000_110
    }
    async fn set_frequency(&self, _: u32) {
        self.change();
    }
    async fn set_offset(&self, _: i32) {
        self.change();
    }
    async fn set_tcxo(&self, _: u32) {
        self.change();
    }
    fn set_threshold(&self, _: u32) {
        self.change();
    }
}
impl System for Fixture {
    fn connection(&self) -> Connection {
        Connection::Usb
    }
    fn serial_speed(&self) -> u32 {
        self.baud.get()
    }
    fn update_serial_speed(&self, baud: u32) {
        self.baud.set(baud);
    }
    fn battery_mv(&self) -> i16 {
        4000
    }
    fn battery_offset(&self) -> i16 {
        450
    }
    fn set_battery_offset(&self, _: i16) {
        self.change();
    }
    fn rtc_bcd(&self) -> (u32, u32) {
        (0, 0)
    }
    fn set_rtc_bcd(&self, _: u32, _: u32) {
        self.change();
    }
    fn set_rtc_ppm(&self, _: f32) {
        self.change();
    }
    async fn configure(&self, _: u8, _: u32) {
        self.change();
    }
    fn request_reset(&self, _: bool) {
        self.change();
    }
    fn version(&self) -> &[u8] {
        b"1.2.50"
    }
    fn info(&self) -> &[&[u8]] {
        &[b"fixture"]
    }
    fn reset_usb_queues(&self) {}
    async fn wait_connection(&self) {
        pending().await
    }
}

struct EmptyDirectory;
impl Directory for EmptyDirectory {
    async fn next(&mut self) -> Result<Option<DirectoryEntry>, SdError> {
        Ok(None)
    }
    async fn close(self) -> Result<(), SdError> {
        Ok(())
    }
}
struct BytesFile<'a> {
    fixture: &'a Fixture,
    remaining: &'a [u8],
}
impl SdReader for BytesFile<'_> {
    fn len(&self) -> u32 {
        self.remaining.len() as u32
    }
    async fn read(&mut self, dst: &mut [u8]) -> Result<usize, SdError> {
        let size = 2.min(dst.len()).min(self.remaining.len());
        dst[..size].copy_from_slice(&self.remaining[..size]);
        self.remaining = &self.remaining[size..];
        Ok(size)
    }
    async fn close(self) -> Result<(), SdError> {
        self.fixture.change();
        Ok(())
    }
}
impl SdFiles for Fixture {
    type Directory<'a> = EmptyDirectory;
    type Reader<'a> = BytesFile<'a>;
    async fn check_mount(&self) -> Result<(), SdError> {
        Ok(())
    }
    async fn list(&self, _: &[u8]) -> Result<EmptyDirectory, SdError> {
        Ok(EmptyDirectory)
    }
    async fn open(&self, _: &[u8]) -> Result<BytesFile<'_>, SdError> {
        Ok(BytesFile {
            fixture: self,
            remaining: b"abc123",
        })
    }
    async fn remove(&self, _: &[u8]) -> Result<(), SdError> {
        Ok(())
    }
}
struct Capture {
    pixels: [u8; 640],
    compressed: bool,
}
impl ScreenRead for Capture {
    fn dimensions(&self) -> (u16, u16) {
        H.lcd_size
    }
    fn palette(&self) -> [u16; 32] {
        [0; 32]
    }
    async fn row(&mut self, y: u16) -> Result<&[u8], FrameError> {
        // The C fixture fills only the first row of a two-row raw read.
        if self.compressed || y % 2 == 0 {
            for (i, pixel) in self.pixels.chunks_exact_mut(2).enumerate() {
                pixel.copy_from_slice(&(0x1234 + i as u16).to_le_bytes());
            }
        } else {
            self.pixels.fill(0);
        }
        Ok(&self.pixels)
    }
}
impl DisplayRead for Fixture {
    type Capture<'a> = Capture;
    async fn capture(&self) -> Result<Capture, FrameError> {
        Ok(Capture {
            pixels: [0; 640],
            compressed: self.compressed,
        })
    }
    async fn next_region(&self) -> Region<'_> {
        pending().await
    }
}

fn poll<F: Future>(future: std::pin::Pin<&mut F>) -> Poll<F::Output> {
    future.poll(&mut Context::from_waker(Waker::noop()))
}
fn ready<F: Future>(future: F) -> F::Output {
    if let Poll::Ready(out) = poll(pin!(future)) {
        out
    } else {
        panic!("unexpected pending I/O")
    }
}

struct Scratch(PathBuf);
impl Drop for Scratch {
    fn drop(&mut self) {
        fs::remove_dir_all(&self.0).unwrap();
    }
}

fn transcripts(cases: &[(u8, &[u8])]) -> Vec<u8> {
    let here = Path::new(env!("CARGO_MANIFEST_DIR"));
    let repo = here.ancestors().nth(3).unwrap();
    let temp = Path::new(env!("CARGO_TARGET_TMPDIR"));
    let scratch = Scratch(temp.join(format!("t07-console-{}", std::process::id())));
    fs::create_dir_all(&scratch.0).unwrap();
    let c_fixture =
        fs::read_to_string(repo.join("tests/host/test_wi7_save_export_import.c")).unwrap();
    assert_eq!(c_fixture.matches("int main(void) {").count(), 1);
    fs::write(
        scratch.0.join("oracle_fixture.c"),
        c_fixture.replace("int main(void) {", "int wi7_test_main(void) {"),
    )
    .unwrap();
    let exe = scratch.0.join("oracle");
    let compiled = Process::new("cc")
        .args(["-std=c11", "-O2", "-Wno-int-to-pointer-cast"])
        .arg("-I")
        .arg(repo)
        .arg("-I")
        .arg(repo.join("tests/host"))
        .arg("-I")
        .arg(repo.join("tests/host/stubs"))
        .arg("-I")
        .arg(repo.join("NANOVNA_STM32_F072"))
        .arg("-I")
        .arg(&scratch.0)
        .arg(here.join("tests/t07_console_oracle.c"))
        .arg("-lm")
        .arg("-o")
        .arg(&exe)
        .output()
        .unwrap();
    assert!(
        compiled.status.success(),
        "{}",
        String::from_utf8_lossy(&compiled.stderr)
    );
    let path = scratch.0.join("input");
    let mut input = File::create(&path).unwrap();
    for (mode, line) in cases {
        input.write_all(&[*mode, line.len() as u8]).unwrap();
        input.write_all(line).unwrap();
    }
    drop(input);
    let output = Process::new(exe)
        .stdin(File::open(path).unwrap())
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "{:?}: {}",
        output.status,
        String::from_utf8_lossy(&output.stderr)
    );
    output.stdout
}

fn command_bytes(mode: u8, line: &[u8]) -> Vec<u8> {
    let fixture = Fixture::new(mode, line == b"capture compressed");
    let output = RefCell::new(Vec::new());
    let credit = Cell::new(usize::MAX);
    let mut usb = CdcPort {
        input: VecDeque::new(),
        output: &output,
        credit: &credit,
        cap: 7,
    };
    let mut uart = SerialPort::default();
    let mut wire = Wire::new(&mut usb, &mut uart, Connection::Usb);
    let result = if line == b"@region" {
        ready(send_region(
            &mut wire,
            Region {
                x: -1,
                y: 2,
                width: 3,
                height: 4,
                fill: true,
                pixels: &[0x34, 0x12],
            },
        ))
    } else {
        ready(console::execute(&fixture, &mut wire, H, line))
    };
    assert!(
        result.is_ok(),
        "command {:?}",
        String::from_utf8_lossy(line)
    );
    assert!(!fixture.gate.get());
    output.into_inner()
}

#[test]
fn command_replies_match_c() {
    let cases: &[(u8, &[u8])] = &[
        (0, b"help"),
        (0, b"dac"),
        (0, b"version"),
        (0, b"vbat"),
        (0, b"vbat_offset"),
        (0, b""),
        (0, b"whoami"),
        (0, b"freq a b c d e"),
        (0, b"freq"),
        (0, b"offset"),
        (0, b"cal bad"),
        (0, b"cal"),
        (0, b"config"),
        (0, b"transform"),
        (0, b"measure"),
        (0, b"msg"),
        (0, b"time"),
        (0, b"bandwidth"),
        (0, b"sweep"),
        (0, b"sweep q 1"),
        (0, b"trace 4"),
        (0, b"marker 9"),
        (0, b"clearconfig b"),
        (0, b"clearconfig"),
        (0, b"sd_read"),
        (0, b"sd_delete"),
        (0, b"usart_cfg"),
        (0, b"tcxo"),
        (0, b"threshold"),
        (0, b"smooth"),
        (0, b"color"),
        (0, b"data 9"),
        (0, b"frequencies"),
        (0, b"data 0"),
        (0, b"capture"),
        (0, b"capture compressed"),
        (0, b"@region"),
        (0, b"scan"),
        (0, b"scan 2000000 1000000"),
        (0, b"scan 1000000 2000000 102"),
        (0, b"scan 1000000 2000000 2 7"),
        (0, b"scan_bin 1000000 2000000 2 7"),
        (0, b"scan_bin 1000000 2000000 2"),
        (0, b"scan 1000000 1000000 1 129"),
        (1, b"capture"),
        (1, b"config"),
        (1, b"pause"),
        (1, b"touch 1 2"),
        (2, b"time"),
        (2, b"help"),
        (2, b"release"),
        (3, b"config"),
        (3, b"release"),
    ];
    let reference = transcripts(cases);
    let mut unread = reference.as_slice();
    for &(mode, line) in cases {
        let size = u32::from_le_bytes(unread[..4].try_into().unwrap()) as usize;
        let expected = &unread[4..4 + size];
        let actual = command_bytes(mode, line);
        let mismatch = actual.iter().zip(expected).position(|(a, b)| a != b);
        assert!(
            mismatch.is_none() && actual.len() == size,
            "{:?} in mode {mode}, len {} vs {size} at {mismatch:?}: {:?} versus {:?}",
            String::from_utf8_lossy(line),
            actual.len(),
            &actual[..actual.len().min(130)],
            &expected[..expected.len().min(130)]
        );
        unread = &unread[4 + size..];
    }
    assert!(unread.is_empty());
    println!("{} console responses from the C fixture", cases.len());
}

#[test]
fn stalled_host_keeps_measurement_reservation_and_writes_each_byte_once() {
    let fixture = Fixture::new(0, false);
    let output = RefCell::new(Vec::new());
    let credit = Cell::new(0);
    let mut usb = CdcPort {
        input: VecDeque::new(),
        output: &output,
        credit: &credit,
        cap: 2,
    };
    let mut uart = SerialPort::default();
    let mut wire = Wire::new(&mut usb, &mut uart, Connection::Usb);
    let mut task = pin!(console::execute(
        &fixture,
        &mut wire,
        H,
        b"scan_bin 1 2 2 7"
    ));
    assert!(poll(task.as_mut()).is_pending());
    assert!(fixture.gate.get());
    assert_eq!(fixture.mutations.get(), 1);
    assert!(output.borrow().is_empty());

    credit.set(3);
    assert!(poll(task.as_mut()).is_pending());
    assert_eq!(*output.borrow(), [0x87, 0, 2]);
    assert!(fixture.gate.get());

    credit.set(100);
    assert!(matches!(poll(task.as_mut()), Poll::Ready(Ok(()))));
    assert!(!fixture.gate.get());
    assert_eq!(fixture.mutations.get(), 1);
    let mut packet = vec![0x87, 0, 2, 0];
    for hz in [1u32, 2] {
        packet.extend(hz.to_le_bytes());
        for value in [0.25f32, -0.5, 0.125, 0.375] {
            packet.extend(value.to_le_bytes());
        }
    }
    assert_eq!(*output.borrow(), packet);
    let short_write_control = &output.borrow()[..43];
    assert_ne!(short_write_control, packet);
}

#[test]
fn line_echo_limits_and_connection_transport() {
    let output = RefCell::new(Vec::new());
    let credit = Cell::new(usize::MAX);
    let mut usb = CdcPort {
        input: b"vba\x7fat\r\n".iter().copied().collect(),
        output: &output,
        credit: &credit,
        cap: 1,
    };
    let mut uart = SerialPort::default();
    let mut wire = Wire::new(&mut usb, &mut uart, Connection::Usb);
    let fixture = Fixture::new(0, false);
    assert!(matches!(
        ready(console::session(&fixture, &mut wire, H)),
        Err(Error::Usb)
    ));
    assert_eq!(
        *output.borrow(),
        b"\r\nNanoVNA Shell\r\nch> vba\x08 \x08\0at\r\n4000 mV\r\nch> "
    );

    let mut line = Line::default();
    for _ in 0..63 {
        assert!(matches!(line.push(b'a'), Echo::Byte(b'a')));
    }
    assert!(matches!(line.push(b'b'), Echo::None));
    assert!(matches!(line.push(b'\r'), Echo::Complete));
    assert_eq!(line.bytes(), &[b'a'; 63]);
    assert!(matches!(line.push(0x08), Echo::Erase));
    assert_eq!(line.bytes().len(), 62);

    let words = Tokens::parse(b"msg 0 \"hello world\" \"\"")
        .ok()
        .flatten()
        .unwrap();
    assert_eq!(words.args(), &[&b"0"[..], &b"hello world"[..], &b""[..]]);

    output.borrow_mut().clear();
    let mut wire = Wire::new(&mut usb, &mut uart, Connection::Serial);
    assert!(ready(console::execute(&fixture, &mut wire, H, b"version")).is_ok());
    assert_eq!(uart.output, b"1.2.50\r\n");
    assert!(output.borrow().is_empty());
}

#[test]
fn dispatch_and_script_flags_are_applied() {
    let enabled: Vec<_> = COMMANDS.iter().filter(|entry| entry.enabled).collect();
    assert_eq!((COMMANDS.len(), enabled.len()), (60, 47));
    for cmd in enabled {
        assert!(
            cmd.admission(Activity {
                measurement_io: true,
                ..Activity::default()
            }) == Admission::Busy
        );
    }
    let capture = lookup(b"capture").unwrap();
    assert!(
        capture.admission(Activity {
            ui: true,
            ..Activity::default()
        }) == Admission::Busy
    );
    let config = lookup(b"config").unwrap();
    assert!(matches!(
        config.admission(Activity {
            ui: true,
            ..Activity::default()
        }),
        Admission::SweepUi { .. }
    ));
    let touch = lookup(b"touch").unwrap();
    assert!(matches!(
        touch.admission(Activity {
            ui: true,
            workspace_busy: true,
            ..Activity::default()
        }),
        Admission::Direct { .. }
    ));
    assert!(console::script_command(b"pause").is_some());
    assert!(console::script_command(b"capture").is_none());
}

#[test]
fn invalid_flash_slot_has_a_defined_usage_reply() {
    // main.c passes these two format arguments in reverse order, so the
    // pinned C branch cannot serve as a byte oracle for this usage reply.
    assert_eq!(command_bytes(0, b"save 5"), b"usage: save 0..4\r\n");
    assert_eq!(command_bytes(0, b"recall 5"), b"usage: recall 0..4\r\n");
}

#[test]
fn sd_chunks_and_serial_bridge_do_not_drop_short_writes() {
    let fixture = Fixture::new(0, false);
    let output = RefCell::new(Vec::new());
    let credit = Cell::new(usize::MAX);
    let mut usb = CdcPort {
        input: VecDeque::new(),
        output: &output,
        credit: &credit,
        cap: 1,
    };
    let mut uart = SerialPort::default();
    let mut wire = Wire::new(&mut usb, &mut uart, Connection::Usb);
    assert!(ready(console::execute(&fixture, &mut wire, H, b"sd_read file")).is_ok());
    assert_eq!(*output.borrow(), b"\x06\0\0\0abc123");
    assert_eq!(fixture.mutations.get(), 1, "file close was recorded");
    assert!(!fixture.gate.get());

    output.borrow_mut().clear();
    uart.input = b"uart\0".iter().copied().collect();
    let mut wire = Wire::new(&mut usb, &mut uart, Connection::Usb);
    assert!(
        ready(console::execute(
            &fixture,
            &mut wire,
            H,
            b"usart \"cmd line\" 17"
        ))
        .is_ok()
    );
    assert_eq!(uart.output, b"cmd line\r\n");
    assert_eq!(*output.borrow(), b"uart\0");
}

#[test]
fn script_uses_the_ui_reservation_and_suppresses_shell_text() {
    let fixture = Fixture::new(1, false);
    let output = RefCell::new(Vec::new());
    let credit = Cell::new(usize::MAX);
    let mut usb = CdcPort {
        input: VecDeque::new(),
        output: &output,
        credit: &credit,
        cap: 1,
    };
    let mut uart = SerialPort::default();
    let mut wire = Wire::new(&mut usb, &mut uart, Connection::Usb);
    assert!(
        ready(console::execute_script(
            &fixture,
            &mut wire,
            H,
            b"config flip 1"
        ))
        .is_ok()
    );
    assert!(
        ready(console::execute_script(
            &fixture,
            &mut wire,
            H,
            b"bandwidth"
        ))
        .is_ok()
    );
    assert!(
        ready(console::execute_script(
            &fixture,
            &mut wire,
            H,
            b"scan 1 20"
        ))
        .is_ok()
    );
    assert_eq!(fixture.mutations.get(), 1);
    assert!(output.borrow().is_empty());
    assert!(!fixture.gate.get());
    assert!(ready(console::execute(&fixture, &mut wire, H, b"config flip 1")).is_ok());
    assert_eq!(*output.borrow(), b"err: busy\r\n");
    assert_eq!(fixture.mutations.get(), 1);
}
