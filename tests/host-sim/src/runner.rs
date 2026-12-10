//! Production `vna-app` host scenario runner (T11 M2).
//!
//! Runs `no_std` `vna-app` (`load_config`, `boot`, `step`) against the shared
//! C bus models (`tests/sim-models/`) on a strictly lockstepped single worker
//! thread so `run for` / `run until console-wait` / `frame` pause cleanly even
//! inside `boot()` delays, with zero cross-thread sharing of `!Send` models.

use std::cell::{Cell, RefCell};
use std::fs;
use std::marker::PhantomData;
use std::path::Path;
use std::rc::Rc;
use std::sync::{Arc, Condvar, Mutex, Once};
use std::thread;

use vna_core::app::{self, AppState};
use vna_core::dsp::{Accumulate, F072Accumulator, F303Accumulator, SinCosTable};
use vna_core::plot;
use vna_core::storage::{H_POINTS, H4_POINTS};
use vna_core::sweep::{self, Acquisition};
use vna_hal::board::{Capabilities, H, H4};
use vna_hal::workspace::HWorkspace;
use vna_hal::{
    AUDIO_FRAMES, AudioBlock, AudioBlockSink, Cdc, Monotonic, SpiBus, SpiMode, SpiTransaction,
    SystemControl, Ticks,
};
use vna_sim::{SimExit, TimedSpi};

use crate::adapters::{
    BoundedSystem, DacSnapshot, FlashSnapshot, SimAdc, SimAudioSource, SimCdc, SimClock, SimDac,
    SimDisplaySpi, SimFlash, SimI2c, SimInputs, SimLcdResetPin, SimPin, SimRtc, SimScheduler,
    SimUart, TimeGate,
};
use crate::ffi::{CdcPipeModel, I2cBusModel, LcdModel, Si5351Decode, ToneDutModel};
use crate::limits::{
    DEFAULT_WALL_TIMEOUT_MS, LimitExceeded, SimAbort, SimLimits, abort_sim,
};
use crate::record::{RecordBundle, sha256_hex};
use crate::scenario::{BoardKind, Directive, Scenario, parse_scenario};

#[cfg(all(feature = "legacy-vna-app", feature = "fallible-capture"))]
compile_error!("features `legacy-vna-app` and `fallible-capture` are mutually exclusive");

thread_local! {
    static REFERENCE_TABLE: RefCell<SinCosTable> = const { RefCell::new(SinCosTable::ZERO) };
    #[cfg(not(feature = "legacy-vna-app"))]
    static START_CONSOLE_CALLS: Cell<u32> = const { Cell::new(0) };
}

#[derive(Clone, Copy)]
struct SimSums<A>(A);

impl<A: Accumulate + Copy> sweep::Accumulator for SimSums<A> {
    fn reset(&mut self) {
        self.0.reset();
    }
    fn process(&mut self, block: &AudioBlock) {
        REFERENCE_TABLE.with(|t| self.0.process(&t.borrow(), block));
    }
    fn gamma(&self) -> [f32; 2] {
        self.0.gamma()
    }
}

struct DumpState {
    buf: Vec<i16>,
    remaining: usize,
    lane: usize,
}

struct SimAudioState<A: Accumulate + Copy> {
    gate: Acquisition<SimSums<A>>,
    irq_sums: RefCell<SimSums<A>>,
    dump: RefCell<DumpState>,
}

struct SimAudio<A: Accumulate + Copy> {
    state: Rc<SimAudioState<A>>,
    #[cfg(not(feature = "legacy-vna-app"))]
    audio_src: Rc<RefCell<SimAudioSource<SimAudioSink<A>>>>,
    #[cfg(not(feature = "legacy-vna-app"))]
    clock: Rc<SimClock>,
    #[cfg(not(feature = "legacy-vna-app"))]
    start_calls: Rc<Cell<u32>>,
    #[cfg(feature = "fallible-capture")]
    bound_dma: bool,
}

impl<A: Accumulate + Copy> SimAudio<A> {
    fn capture_into_dump(
        &mut self,
        now: u32,
        delay: u32,
        bandwidth: u16,
        lane: Option<bool>,
        count: usize,
        system: &mut impl SystemControl,
    ) -> bool {
        {
            let mut d = self.state.dump.borrow_mut();
            d.buf.clear();
            d.remaining = count;
            if let Some(ch) = lane {
                d.lane = usize::from(ch);
            }
        }
        let blocks = (count / AUDIO_FRAMES) as u16;
        self.state.gate.start_blocks(now, delay, bandwidth.wrapping_add(2), blocks);
        #[cfg(feature = "fallible-capture")]
        let deadline = if self.bound_dma { sweep::dma_deadline(now, delay, blocks) } else { 0 };
        while self.state.dump.borrow().remaining != 0 {
            #[cfg(feature = "fallible-capture")]
            if self.bound_dma {
                let cur = self.clock.now().0;
                if sweep::deadline_reached(cur, deadline) {
                    let mut d = self.state.dump.borrow_mut();
                    if d.remaining == 0 {
                        return true;
                    }
                    self.state.gate.cancel_pending();
                    d.remaining = 0;
                    return false;
                }
                let rem = deadline.wrapping_sub(cur);
                if rem <= 100 {
                    system.sleep_dma_ticks(Ticks(rem.min(sweep::H4_DMA_BUFFER_TICKS)));
                } else {
                    system.wait_for_interrupt();
                }
                continue;
            }
            system.wait_for_interrupt();
        }
        true
    }
}

impl<A: Accumulate + Copy> vna_app::Audio for SimAudio<A> {
    type Sums = SimSums<A>;
    #[cfg(not(feature = "legacy-vna-app"))]
    fn start(&mut self) {
        self.start_calls.set(self.start_calls.get().saturating_add(1));
        self.audio_src.borrow_mut().set_enabled(true, self.clock.now_us());
    }
    fn gate(&self) -> &Acquisition<SimSums<A>> {
        &self.state.gate
    }
    fn reference(&mut self, offset: i32) {
        let mut table = SinCosTable::ZERO;
        table.generate(offset);
        REFERENCE_TABLE.with(|t| *t.borrow_mut() = table);
    }
    // Explicit ABI selection via Cargo features (no build.rs text probing):
    // - `--features fallible-capture` (`HOST_SIM_VNA_APP_ABI=integration-dma`, default):
    //   requires `Audio::start`, `Hal::start_console`, bounded-DMA helpers, and
    //   fallible `Audio::capture(&mut [[u8; 2]; 192]) -> bool`.
    // - `--features instrument` (`HOST_SIM_VNA_APP_ABI=integration`, e.g. b4c28ab):
    //   requires `Audio::start`, `Hal::start_console`, and infallible
    //   `Audio::capture(&mut [[u8; 2]; 192]) -> ()`.
    // - `--features legacy-vna-app` (`HOST_SIM_VNA_APP_ABI=legacy`):
    //   pre-boot-hooks `i16` capture ABI; fails compilation (E0034) if either
    //   boot hook exists.
    #[cfg(feature = "fallible-capture")]
    fn capture(
        &mut self,
        now: u32,
        delay: u32,
        bandwidth: u16,
        lane: Option<bool>,
        samples: &mut [[u8; 2]; 192],
        system: &mut impl SystemControl,
    ) -> bool {
        if !self.capture_into_dump(now, delay, bandwidth, lane, samples.len(), system) {
            return false;
        }
        let d = self.state.dump.borrow();
        for (dst, &sample) in samples.iter_mut().zip(&d.buf[..192]) {
            *dst = sample.to_le_bytes();
        }
        true
    }
    #[cfg(all(not(feature = "legacy-vna-app"), not(feature = "fallible-capture")))]
    fn capture(
        &mut self,
        now: u32,
        delay: u32,
        bandwidth: u16,
        lane: Option<bool>,
        samples: &mut [[u8; 2]; 192],
        system: &mut impl SystemControl,
    ) {
        let _ = self.capture_into_dump(now, delay, bandwidth, lane, samples.len(), system);
        let d = self.state.dump.borrow();
        for (dst, &sample) in samples.iter_mut().zip(&d.buf[..192]) {
            *dst = sample.to_le_bytes();
        }
    }
    #[cfg(feature = "legacy-vna-app")]
    fn capture(
        &mut self,
        now: u32,
        delay: u32,
        bandwidth: u16,
        lane: Option<bool>,
        samples: &mut [i16; 192],
        system: &mut impl SystemControl,
    ) {
        let _ = self.capture_into_dump(now, delay, bandwidth, lane, samples.len(), system);
        samples.copy_from_slice(&self.state.dump.borrow().buf[..192]);
    }
}

struct SimAudioSink<A: Accumulate + Copy> {
    state: Rc<SimAudioState<A>>,
    clock: Rc<SimClock>,
    #[cfg(feature = "fallible-capture")]
    bound_dma: bool,
}

impl<A: Accumulate + Copy> AudioBlockSink for SimAudioSink<A> {
    fn samples(&mut self, _seq: u32, _disc: bool, block: &AudioBlock) {
        #[cfg(feature = "fallible-capture")]
        if self.bound_dma && self.state.gate.pending() == 0 {
            self.state.gate.note_idle_callback();
            return;
        }
        let now = self.clock.now().0;
        let counted = {
            let mut sums = self.state.irq_sums.borrow_mut();
            self.state.gate.block(&mut *sums, now, block)
        };
        if counted {
            let mut d = self.state.dump.borrow_mut();
            if d.remaining > 0 {
                let count = d.remaining.min(block.len());
                let lane = d.lane;
                for sample in block.iter().take(count) {
                    d.buf.push(sample[lane]);
                }
                d.remaining -= count;
            }
        }
    }
}

/// SPI timing model selected for a host-sim scenario run.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub enum SpiTiming {
    /// Realistic STM32 SPI wire timing via `vna_sim::TimedSpi`.
    #[default]
    Timed,
    /// Zero-tick SPI matching the C oracle (`tests/reference-app/glue/app.c`)
    /// so C-against-Rust comparisons share one virtual-time model.
    ZeroTick,
}

impl SpiTiming {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Timed => "timed",
            Self::ZeroTick => "zero-tick",
        }
    }
}

enum HostSpi<'a> {
    Timed(TimedSpi<'a, SimDisplaySpi>),
    ZeroTick(SimDisplaySpi),
}

enum HostSpiTx<'a, 'b: 'a> {
    Timed(<TimedSpi<'b, SimDisplaySpi> as SpiBus>::Selected<'a>),
    ZeroTick(<SimDisplaySpi as SpiBus>::Selected<'a>),
}

impl<'a, 'b: 'a> SpiTransaction for HostSpiTx<'a, 'b> {
    fn faulted(&self) -> bool {
        match self {
            Self::Timed(t) => t.faulted(),
            Self::ZeroTick(t) => t.faulted(),
        }
    }
    fn set_display_data(&mut self, data: bool) {
        match self {
            Self::Timed(t) => t.set_display_data(data),
            Self::ZeroTick(t) => t.set_display_data(data),
        }
    }
    fn write(&mut self, data: &[u8]) {
        match self {
            Self::Timed(t) => t.write(data),
            Self::ZeroTick(t) => t.write(data),
        }
    }
    fn read(&mut self, dst: &mut [u8]) {
        match self {
            Self::Timed(t) => t.read(dst),
            Self::ZeroTick(t) => t.read(dst),
        }
    }
    fn fill(&mut self, word: u16, count: usize) {
        match self {
            Self::Timed(t) => t.fill(word, count),
            Self::ZeroTick(t) => t.fill(word, count),
        }
    }
    fn transfer_in_place(&mut self, data: &mut [u8]) {
        match self {
            Self::Timed(t) => t.transfer_in_place(data),
            Self::ZeroTick(t) => t.transfer_in_place(data),
        }
    }
    fn start_write(&mut self, data: &[u8], render: &mut dyn FnMut()) {
        match self {
            Self::Timed(t) => t.start_write(data, render),
            Self::ZeroTick(t) => t.start_write(data, render),
        }
    }
}

impl<'b> SpiBus for HostSpi<'b> {
    type Selected<'a> = HostSpiTx<'a, 'b> where Self: 'a;
    fn select(&mut self, mode: SpiMode) -> Self::Selected<'_> {
        match self {
            Self::Timed(s) => HostSpiTx::Timed(s.select(mode)),
            Self::ZeroTick(s) => HostSpiTx::ZeroTick(s.select(mode)),
        }
    }
    fn idle_clocks(&mut self, bytes: usize, max_hz: u32) {
        match self {
            Self::Timed(s) => s.idle_clocks(bytes, max_hz),
            Self::ZeroTick(s) => s.idle_clocks(bytes, max_hz),
        }
    }
    fn take_fault(&mut self) -> bool {
        match self {
            Self::Timed(s) => s.take_fault(),
            Self::ZeroTick(s) => s.take_fault(),
        }
    }
}

struct HostHal<'a, B, A, const BACKLIGHT: u8>(PhantomData<(&'a (), B, A)>);

impl<'a, B, A, const N: usize, const BACKLIGHT: u8> vna_app::Hal<N>
    for HostHal<'a, B, A, BACKLIGHT>
where
    B: vna_app::Profile<N>,
    A: Accumulate + Copy + 'static,
{
    type Board = B;
    type Pin = SimPin;
    type Spi = HostSpi<'a>;
    type I2c = SimI2c;
    type Flash = SimFlash;
    type Rtc = SimRtc;
    type Adc = SimAdc;
    type Dac = SimDac;
    const BACKLIGHT_CHANNEL: u8 = BACKLIGHT;
    type System = BoundedSystem;
    type Inputs = SimInputs;
    fn input_request(input: u8) -> u8 {
        if input == 0 { app::op::TOUCH } else { app::op::LEVER }
    }
    fn buttons(_inputs: &Self::Inputs) -> u8 {
        0
    }
    fn touch_channel(axis: vna_core::ui::TouchAxis) -> u8 {
        match axis {
            vna_core::ui::TouchAxis::X => 0,
            vna_core::ui::TouchAxis::Y => 1,
        }
    }
    type Clock = SimClock;
    type Audio = SimAudio<A>;
    #[cfg(not(feature = "legacy-vna-app"))]
    fn start_console(clock: &Self::Clock) {
        // Matches retained board_glue.c::vna_start_console (100 ms USB bus reconnect).
        START_CONSOLE_CALLS.with(|c| c.set(c.get().saturating_add(1)));
        clock.delay(Ticks::from_ms(100));
    }
}

#[cfg(feature = "legacy-vna-app")]
const _: () = {
    // Compile-time fail-closed guard: `legacy-vna-app` must never silently build
    // against a `vna-app` crate that exposes `Audio::start` or `Hal::start_console`.
    // If either trait defines that item, invoking it with both traits in scope
    // triggers E0034 (multiple applicable items in scope) instead of silently
    // leaving the hook at its default no-op.
    trait ForbidAudioStart {
        fn start(&mut self);
    }
    impl<T: vna_app::Audio> ForbidAudioStart for T {
        fn start(&mut self) {}
    }
    trait ForbidHalStartConsole {
        fn start_console(_clock: &SimClock);
    }
    impl<T: vna_app::Hal<H_POINTS, Clock = SimClock>> ForbidHalStartConsole for T {
        fn start_console(_clock: &SimClock) {}
    }

    #[allow(dead_code, unused_imports)]
    fn assert_no_vna_app_boot_hooks(audio: &mut SimAudio<F072Accumulator>, clock: &SimClock) {
        use vna_app::{Audio as _, Hal as _};
        audio.start();
        HostHal::<'_, plot::H, F072Accumulator, 0>::start_console(clock);
    }
};

struct RunnerShutdown;

fn install_quiet_shutdown_hook() {
    static HOOK: Once = Once::new();
    HOOK.call_once(|| {
        let prev = std::panic::take_hook();
        std::panic::set_hook(Box::new(move |info| {
            if info.payload().is::<RunnerShutdown>() {
                return;
            }
            prev(info);
        }));
    });
}

fn format_duration_ticks(ticks: u64) -> String {
    let us = ticks.saturating_mul(10);
    if us.is_multiple_of(1_000_000) {
        format!("{}s", us / 1_000_000)
    } else if us.is_multiple_of(1_000) {
        format!("{}ms", us / 1_000)
    } else {
        format!("{us}us")
    }
}

enum DriverCmd {
    RunFor { ticks: u64 },
    RunUntilConsoleWait { limit_ticks: u64 },
    SendConsole(Vec<u8>),
    SnapshotFrame,
    ReadConsoleSlice { start: usize, end: usize },
    ReadFlash { at: u32, size: u32 },
    Shutdown,
}

enum WorkerReply {
    StoppedTime { tick: u64 },
    StoppedConsoleWait { tick: u64, tx_len: usize },
    Sent { tick: u64, tx_before: usize },
    Frame { tick: u64, bytes: Vec<u8> },
    ConsoleSlice(Vec<u8>),
    FlashSlice(Option<Vec<u8>>),
    Aborted { tick: u64, reason: String, exit_status: i32 },
    Finished,
    WorkerClosed,
}

struct SyncState {
    cmd: Option<DriverCmd>,
    reply: Option<WorkerReply>,
    closed: bool,
}

struct SyncChannel {
    mu: Mutex<SyncState>,
    cv: Condvar,
}

impl SyncChannel {
    fn new() -> Self {
        Self {
            mu: Mutex::new(SyncState { cmd: None, reply: None, closed: false }),
            cv: Condvar::new(),
        }
    }
    fn request(&self, cmd: DriverCmd) -> WorkerReply {
        let mut g = self.mu.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(r) = g.reply.take() {
            return r;
        }
        if g.closed {
            return WorkerReply::WorkerClosed;
        }
        g.cmd = Some(cmd);
        self.cv.notify_one();
        while g.reply.is_none() && !g.closed {
            g = self.cv.wait(g).unwrap_or_else(|e| e.into_inner());
        }
        g.reply.take().unwrap_or(WorkerReply::WorkerClosed)
    }
    fn respond_and_wait(&self, reply: Option<WorkerReply>) -> DriverCmd {
        let mut g = self.mu.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(r) = reply {
            g.reply = Some(r);
            self.cv.notify_one();
        }
        while g.cmd.is_none() {
            g = self.cv.wait(g).unwrap_or_else(|e| e.into_inner());
        }
        g.cmd.take().unwrap()
    }
    fn send_final(&self, reply: WorkerReply) {
        let mut g = self.mu.lock().unwrap_or_else(|e| e.into_inner());
        g.reply = Some(reply);
        g.closed = true;
        self.cv.notify_all();
    }
    fn mark_closed(&self) {
        let mut g = self.mu.lock().unwrap_or_else(|e| e.into_inner());
        g.closed = true;
        self.cv.notify_all();
    }
}

/// Ensures any unexpected worker exit (including unwind outside catch_unwind)
/// wakes the scenario driver instead of leaving SyncChannel::request blocked.
struct WorkerCloseGuard(Arc<SyncChannel>);

impl Drop for WorkerCloseGuard {
    fn drop(&mut self) {
        self.0.mark_closed();
    }
}

struct WorkerBridge {
    deadline_us: Cell<Option<u64>>,
    stop_on_console_wait: Cell<bool>,
    console_waiting: Cell<bool>,
    console_in_bytes: Cell<usize>,
    clock: Rc<SimClock>,
    scheduler: Rc<RefCell<SimScheduler>>,
    lcd: Rc<RefCell<LcdModel>>,
    cdc_pipe: Rc<RefCell<CdcPipeModel>>,
    flash_snap: Rc<RefCell<FlashSnapshot>>,
    ch: Arc<SyncChannel>,
}

impl WorkerBridge {
    fn set_console_waiting(&self, waiting: bool) {
        self.console_waiting.set(waiting);
    }
    fn on_console_read_empty(&self) {
        self.console_waiting.set(true);
        if self.stop_on_console_wait.get() {
            let reply = WorkerReply::StoppedConsoleWait {
                tick: self.clock.now_ticks64(),
                tx_len: self.cdc_pipe.borrow().tx_bytes().len(),
            };
            self.service_driver(Some(reply));
        }
    }
    fn service_driver(&self, mut pending_reply: Option<WorkerReply>) {
        self.deadline_us.set(None);
        self.stop_on_console_wait.set(false);
        loop {
            let cmd = self.ch.respond_and_wait(pending_reply.take());
            match cmd {
                DriverCmd::RunFor { ticks } => {
                    self.scheduler.borrow_mut().reset_directive_budget();
                    let target = self.clock.now_us().saturating_add(ticks.saturating_mul(10));
                    self.deadline_us.set(Some(target));
                    self.stop_on_console_wait.set(false);
                    return;
                }
                DriverCmd::RunUntilConsoleWait { limit_ticks } => {
                    self.scheduler.borrow_mut().reset_directive_budget();
                    if self.console_waiting.get() && self.cdc_pipe.borrow().rx_available() == 0 {
                        pending_reply = Some(WorkerReply::StoppedConsoleWait {
                            tick: self.clock.now_ticks64(),
                            tx_len: self.cdc_pipe.borrow().tx_bytes().len(),
                        });
                        continue;
                    }
                    let target = self.clock.now_us().saturating_add(limit_ticks.saturating_mul(10));
                    self.deadline_us.set(Some(target));
                    self.stop_on_console_wait.set(true);
                    return;
                }
                DriverCmd::SendConsole(bytes) => {
                    let tx_before = self.cdc_pipe.borrow().tx_bytes().len();
                    if let Err(err) = self.cdc_pipe.borrow_mut().host_send(&bytes) {
                        abort_sim(err);
                    }
                    self.console_in_bytes
                        .set(self.console_in_bytes.get().saturating_add(bytes.len()));
                    self.console_waiting.set(false);
                    pending_reply = Some(WorkerReply::Sent {
                        tick: self.clock.now_ticks64(),
                        tx_before,
                    });
                }
                DriverCmd::SnapshotFrame => {
                    let bytes = self.lcd.borrow().frame_bytes();
                    pending_reply = Some(WorkerReply::Frame {
                        tick: self.clock.now_ticks64(),
                        bytes,
                    });
                }
                DriverCmd::ReadConsoleSlice { start, end } => {
                    let pipe = self.cdc_pipe.borrow();
                    let slice = pipe.tx_bytes().get(start..end).unwrap_or(&[]).to_vec();
                    pending_reply = Some(WorkerReply::ConsoleSlice(slice));
                }
                DriverCmd::ReadFlash { at, size } => {
                    let snap = self.flash_snap.borrow();
                    let slice = snap.slice(at, size).map(|s| s.to_vec());
                    pending_reply = Some(WorkerReply::FlashSlice(slice));
                }
                DriverCmd::Shutdown => std::panic::panic_any(RunnerShutdown),
            }
        }
    }
}

impl TimeGate for WorkerBridge {
    fn deadline_us(&self) -> Option<u64> {
        self.deadline_us.get()
    }
    fn on_deadline(&self, now_us: u64) {
        self.service_driver(Some(WorkerReply::StoppedTime { tick: now_us / 10 }));
    }
}

struct RunnerCdc {
    inner: SimCdc,
    bridge: Rc<WorkerBridge>,
}

impl Cdc for RunnerCdc {
    fn reset(&mut self, enabled: bool) {
        self.bridge.set_console_waiting(false);
        self.inner.reset(enabled);
    }
    fn connected(&self) -> bool {
        self.inner.connected()
    }
    fn generation(&self) -> u32 {
        self.inner.generation()
    }
    fn read(&mut self, dst: &mut [u8]) -> usize {
        let n = self.inner.read(dst);
        if n > 0 {
            self.bridge.set_console_waiting(false);
            return n;
        }
        if self.inner.connected() && !dst.is_empty() {
            self.bridge.on_console_read_empty();
            let n2 = self.inner.read(dst);
            if n2 > 0 {
                self.bridge.set_console_waiting(false);
                return n2;
            }
        }
        0
    }
    fn write(&mut self, src: &[u8], timeout: Ticks) -> usize {
        self.bridge.set_console_waiting(false);
        self.inner.write(src, timeout)
    }
}

struct WorkerArtifacts {
    tick: u64,
    audio_blocks: u64,
    steps: u64,
    lcd_commands: u64,
    lcd_pixels: u64,
    lcd_width: usize,
    lcd_height: usize,
    i2c_writes: u64,
    flash_erases: u64,
    flash_programs: u64,
    flash_errors: u64,
    console_out: usize,
    console_in: usize,
    console: Vec<u8>,
    i2c_trace: Vec<u8>,
    lcd_trace: Vec<u8>,
    flash_save: Vec<u8>,
}

fn run_worker(
    board: BoardKind,
    dut: ToneDutModel,
    limits: SimLimits,
    spi_timing: SpiTiming,
    wall_timeout_ms: Option<u64>,
    ch: Arc<SyncChannel>,
) -> WorkerArtifacts {
    match board {
        BoardKind::F072 => run_worker_board::<plot::H, F072Accumulator, H_POINTS, 0>(
            &H,
            LcdModel::new(Some(0x28), limits.max_trace_bytes),
            F072Accumulator::new(),
            false,
            dut,
            limits,
            spi_timing,
            wall_timeout_ms,
            ch,
        ),
        BoardKind::F303 => run_worker_board::<plot::H4, F303Accumulator, H4_POINTS, 2>(
            &H4,
            LcdModel::new_st7796s(Some(0x28), limits.max_trace_bytes),
            F303Accumulator::new(),
            true,
            dut,
            limits,
            spi_timing,
            wall_timeout_ms,
            ch,
        ),
    }
}

#[allow(clippy::too_many_arguments)]
fn run_worker_board<B, A, const N: usize, const BACKLIGHT: u8>(
    board_caps: &'static Capabilities,
    lcd_model: LcdModel,
    acc_init: A,
    bound_dma: bool,
    dut: ToneDutModel,
    limits: SimLimits,
    spi_timing: SpiTiming,
    wall_timeout_ms: Option<u64>,
    ch: Arc<SyncChannel>,
) -> WorkerArtifacts
where
    B: vna_app::Profile<N>,
    A: Accumulate + Copy + 'static,
{
    let _close_guard = WorkerCloseGuard(Arc::clone(&ch));
    #[cfg(not(feature = "fallible-capture"))]
    let _ = bound_dma;
    REFERENCE_TABLE.with(|t| *t.borrow_mut() = SinCosTable::ZERO);
    #[cfg(not(feature = "legacy-vna-app"))]
    START_CONSOLE_CALLS.with(|c| c.set(0));
    let clock = Rc::new(SimClock::with_limit(limits.max_virtual_ticks));
    clock.set_wall_timeout_ms(wall_timeout_ms);
    let scheduler = Rc::new(RefCell::new(SimScheduler::new(limits)));
    let lcd = Rc::new(RefCell::new(lcd_model));
    let i2c_bus = Rc::new(RefCell::new(I2cBusModel::new(limits.max_trace_bytes)));
    let si5351 = Rc::new(RefCell::new(Si5351Decode::new(26_000_000)));
    let cdc_pipe = Rc::new(RefCell::new(CdcPipeModel::new(limits.max_console_bytes)));
    let uart_pipe = Rc::new(RefCell::new(CdcPipeModel::new(limits.max_console_bytes)));
    let flash = SimFlash::for_board(board_caps);
    let flash_snap = flash.snapshot();
    let dac_snap = Rc::new(Cell::new(DacSnapshot::default()));

    let audio_state = Rc::new(SimAudioState {
        gate: Acquisition::new(SimSums(acc_init)),
        irq_sums: RefCell::new(SimSums(acc_init)),
        dump: RefCell::new(DumpState { buf: Vec::with_capacity(192), remaining: 0, lane: 0 }),
    });
    let audio_sink = SimAudioSink {
        state: Rc::clone(&audio_state),
        clock: Rc::clone(&clock),
        #[cfg(feature = "fallible-capture")]
        bound_dma,
    };
    let audio_src = Rc::new(RefCell::new(SimAudioSource::new(
        dut,
        Rc::clone(&i2c_bus),
        Rc::clone(&si5351),
        audio_sink,
    )));
    // Board startup (rust/backend/board_glue.c:82-89) waits 100 ms with USB
    // disconnected before starting USB + I2S DMA (`initI2S`) and entering
    // `vna_rust_main`. Keep audio DMA disabled until that 100 ms wait completes.
    audio_src.borrow_mut().set_enabled(false, 0);
    scheduler.borrow_mut().add_source(audio_src.clone());

    let bridge = Rc::new(WorkerBridge {
        deadline_us: Cell::new(None),
        stop_on_console_wait: Cell::new(false),
        console_waiting: Cell::new(false),
        console_in_bytes: Cell::new(0),
        clock: Rc::clone(&clock),
        scheduler: Rc::clone(&scheduler),
        lcd: Rc::clone(&lcd),
        cdc_pipe: Rc::clone(&cdc_pipe),
        flash_snap: Rc::clone(&flash_snap),
        ch: Arc::clone(&ch),
    });
    clock.attach_time_gate(Rc::clone(&bridge) as Rc<dyn TimeGate>);

    let steps = Rc::new(Cell::new(0u64));
    let steps_ref = Rc::clone(&steps);
    let run_res = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        // Pause at tick 0 before boot() so the driver initiates the first directive.
        bridge.service_driver(None);

        let mut app = Box::new(AppState::<N>::zeroed());
        let mut measurements = Box::new(vna_app::Measurements::new());
        let mut graph = Box::new(vna_app::Graph::<B, N>::zeroed());
        let mut workspace = Box::new(HWorkspace::new());

        // Hardware .init_array runs load_config before USB/I2S startup.
        vna_app::load_config::<B, N>(&mut app, &flash);

        // Legacy pins (`--features legacy-vna-app`, e.g. 58405c5) ran the 100 ms USB wait
        // and enabled I2S DMA in board_glue.c before entering vna_rust_main. Default
        // integration pins (`--features instrument`) drive both via Hal::start_console
        // and Audio::start inside boot().
        #[cfg(feature = "legacy-vna-app")]
        {
            clock.delay(Ticks::from_ms(100));
            audio_src.borrow_mut().set_enabled(true, clock.now_us());
        }

        let raw_spi = SimDisplaySpi::new(Rc::clone(&lcd), Rc::clone(&clock));
        let spi = match spi_timing {
            SpiTiming::Timed => {
                HostSpi::Timed(TimedSpi::new(raw_spi, clock.virtual_clock(), board_caps))
            }
            SpiTiming::ZeroTick => HostSpi::ZeroTick(raw_spi),
        };
        let i2c = SimI2c::new(Rc::clone(&i2c_bus), Rc::clone(&si5351), Rc::clone(&clock));
        let system = BoundedSystem::new(Rc::clone(&clock), Rc::clone(&scheduler), [0, 0, 0]);
        let mut cdc = RunnerCdc {
            inner: SimCdc::new(Rc::clone(&cdc_pipe), Rc::clone(&clock)),
            bridge: Rc::clone(&bridge),
        };
        let mut uart = SimUart::new(Rc::clone(&uart_pipe));
        let mut console_slot = None;
        let lcd_reset = SimPin::LcdReset(SimLcdResetPin::new(Rc::clone(&lcd)));
        let touch = [SimPin::Line(true), SimPin::Line(true), SimPin::Line(true), SimPin::Line(true)];
        #[cfg(not(feature = "legacy-vna-app"))]
        let audio_start_calls = Rc::new(Cell::new(0u32));
        let audio = SimAudio {
            state: Rc::clone(&audio_state),
            #[cfg(not(feature = "legacy-vna-app"))]
            audio_src: Rc::clone(&audio_src),
            #[cfg(not(feature = "legacy-vna-app"))]
            clock: Rc::clone(&clock),
            #[cfg(not(feature = "legacy-vna-app"))]
            start_calls: Rc::clone(&audio_start_calls),
            #[cfg(feature = "fallible-capture")]
            bound_dma,
        };

        let mut port = vna_app::boot(
            &mut app,
            vna_app::Hardware::<HostHal<'_, B, A, BACKLIGHT>, N> {
                measurements: &mut measurements,
                graph: &mut graph,
                workspace: &mut workspace,
                lcd_reset,
                touch,
                spi,
                i2c,
                flash,
                rtc: SimRtc::default(),
                adc: SimAdc::default(),
                dac: SimDac::with_snapshot(Rc::clone(&dac_snap)),
                system,
                inputs: SimInputs::default(),
                clock: &*clock,
                audio,
                cdc: &mut cdc,
                uart: &mut uart,
                console: &mut console_slot,
            },
        );
        #[cfg(not(feature = "legacy-vna-app"))]
        {
            let sc_calls = START_CONSOLE_CALLS.with(Cell::get);
            let as_calls = audio_start_calls.get();
            assert_eq!(
                sc_calls, 1,
                "vna_app::boot must invoke Hal::start_console once (got {sc_calls})"
            );
            assert_eq!(
                as_calls, 1,
                "vna_app::boot must invoke Audio::start once (got {as_calls})"
            );
            let dac_state = dac_snap.get();
            if board_caps.backlight_dac {
                assert!(
                    dac_state.writes >= 1,
                    "backlight_dac board must program DAC brightness during boot"
                );
                assert_eq!(
                    dac_state.last_channel,
                    Some(BACKLIGHT),
                    "backlight DAC write targeted wrong channel"
                );
            } else {
                assert_eq!(
                    dac_state.writes, 0,
                    "board without backlight_dac must not write DAC during boot"
                );
            }
        }
        // P3 (58405c5): board wrapper calls port.draw once after vna_app::boot returns.
        port.draw(&mut app);

        loop {
            clock.check_deadline();
            let s = steps_ref.get() + 1;
            if s > limits.max_loop_steps {
                abort_sim(LimitExceeded::LoopSteps { count: s, cap: limits.max_loop_steps });
            }
            steps_ref.set(s);
            vna_app::step(&mut app, &mut port);
        }
    }));

    let _ = lcd.borrow_mut().deselect();
    // Disarm the wall-clock guard and sample the final tick unguarded so a
    // wall-clock abort cannot re-throw outside catch_unwind and strand the driver.
    clock.set_wall_timeout_ms(None);
    let final_tick = clock.raw_ticks64();
    match run_res {
        Ok(()) => ch.send_final(WorkerReply::Finished),
        Err(payload) => {
            if payload.is::<RunnerShutdown>() {
                ch.send_final(WorkerReply::Finished);
            } else if let Some(abort) = payload.downcast_ref::<SimAbort>() {
                ch.send_final(WorkerReply::Aborted {
                    tick: final_tick,
                    reason: abort.0.to_string(),
                    exit_status: 3,
                });
            } else if let Some(exit) = payload.downcast_ref::<SimExit>() {
                ch.send_final(WorkerReply::Aborted {
                    tick: final_tick,
                    reason: format!("firmware requested {exit:?} (not modelled)"),
                    exit_status: 3,
                });
            } else if let Some(msg) = payload.downcast_ref::<&str>() {
                ch.send_final(WorkerReply::Aborted {
                    tick: final_tick,
                    reason: format!("firmware panic: {msg}"),
                    exit_status: 3,
                });
            } else if let Some(msg) = payload.downcast_ref::<String>() {
                ch.send_final(WorkerReply::Aborted {
                    tick: final_tick,
                    reason: format!("firmware panic: {msg}"),
                    exit_status: 3,
                });
            } else {
                ch.send_final(WorkerReply::Aborted {
                    tick: final_tick,
                    reason: "firmware panic (unknown payload)".into(),
                    exit_status: 3,
                });
            }
        }
    }

    let lcd_b = lcd.borrow();
    let i2c_b = i2c_bus.borrow();
    let cdc_b = cdc_pipe.borrow();
    let fl_b = flash_snap.borrow();
    WorkerArtifacts {
        tick: final_tick,
        audio_blocks: audio_src.borrow().blocks_dispatched(),
        steps: steps.get(),
        lcd_commands: lcd_b.commands(),
        lcd_pixels: lcd_b.pixels_written(),
        lcd_width: lcd_b.width(),
        lcd_height: lcd_b.height(),
        i2c_writes: i2c_b.writes(),
        flash_erases: fl_b.erases,
        flash_programs: fl_b.programs,
        flash_errors: fl_b.errors,
        console_out: cdc_b.tx_bytes().len(),
        console_in: bridge.console_in_bytes.get(),
        console: cdc_b.tx_bytes().to_vec(),
        i2c_trace: i2c_b.trace_bytes().to_vec(),
        lcd_trace: lcd_b.trace_bytes().to_vec(),
        flash_save: fl_b.save_area_bytes().to_vec(),
    }
}

struct LastSend {
    bytes: Vec<u8>,
    tx_before: usize,
    tx_after: Option<usize>,
}

fn escape_bytes(s: &[u8]) -> String {
    let mut out = String::new();
    for (i, &c) in s.iter().enumerate() {
        if i >= 200 {
            out.push_str("...");
            break;
        }
        match c {
            b'\r' => out.push_str("\\r"),
            b'\n' => out.push_str("\\n"),
            b'\t' => out.push_str("\\t"),
            b'"' => out.push_str("\\\""),
            b'\\' => out.push_str("\\\\"),
            0x20..=0x7e => out.push(c as char),
            _ => out.push_str(&format!("\\x{c:02x}")),
        }
    }
    out
}

fn extract_reply<'a>(last: Option<&LastSend>, raw: &'a [u8]) -> Result<&'a [u8], String> {
    let Some(last) = last else {
        return Err("no send followed by a console-wait".into());
    };
    if last.tx_after.is_none() {
        return Err("no send followed by a console-wait".into());
    }
    if last.bytes.len() < 2 || *last.bytes.last().unwrap() != b'\r' {
        return Err("the send is not one line ending in \\r".into());
    }
    let echo = &last.bytes[..last.bytes.len() - 1];
    if echo.iter().any(|&b| !(0x20..=0x7e).contains(&b)) {
        return Err("the send has a non-printable byte".into());
    }
    let nl = b"\r\n";
    let prompt = b"ch> ";
    if raw.len() < echo.len() + nl.len() + prompt.len()
        || !raw.starts_with(echo)
        || &raw[echo.len()..echo.len() + nl.len()] != nl
    {
        return Err("the console output does not start with the echo of the line".into());
    }
    if !raw.ends_with(prompt) {
        return Err("the console output does not end with the prompt".into());
    }
    Ok(&raw[echo.len() + nl.len()..raw.len() - prompt.len()])
}

fn strict_decimal(s: &[u8], integer: bool) -> bool {
    let mut i = 0;
    if !integer && s.first() == Some(&b'-') {
        i += 1;
    }
    let d0 = i;
    while i < s.len() && s[i].is_ascii_digit() {
        i += 1;
    }
    if i == d0 {
        return false;
    }
    if integer {
        return i == s.len();
    }
    if i < s.len() && s[i] == b'.' {
        i += 1;
        let f0 = i;
        while i < s.len() && s[i].is_ascii_digit() {
            i += 1;
        }
        if i == f0 {
            return false;
        }
    }
    i == s.len()
}

fn parse_rows(
    r: &[u8],
    points: usize,
    nfields: usize,
    first_integer: bool,
    trailing_space: bool,
) -> Result<Vec<f64>, String> {
    let mut vals = Vec::with_capacity(points * nfields);
    let mut pos = 0usize;
    let mut row = 0usize;
    while pos < r.len() {
        let Some(rel) = r[pos..].windows(2).position(|w| w == b"\r\n") else {
            return Err(format!("row {} does not end in a newline", row + 1));
        };
        if row >= points {
            return Err(format!("more than {points} rows"));
        }
        let line = &r[pos..pos + rel];
        let mut i = 0usize;
        for fidx in 0..nfields {
            let mut j = i;
            while j < line.len() && line[j] != b' ' {
                j += 1;
            }
            if !strict_decimal(&line[i..j], fidx == 0 && first_integer) {
                return Err(format!("row {} field {} is not a strict decimal", row + 1, fidx + 1));
            }
            let tok = std::str::from_utf8(&line[i..j])
                .map_err(|_| format!("row {} field {} invalid utf8", row + 1, fidx + 1))?;
            let v: f64 = tok
                .parse()
                .map_err(|_| format!("row {} field {} parse error", row + 1, fidx + 1))?;
            vals.push(v);
            let last_field = fidx + 1 == nfields;
            if last_field && !trailing_space {
                if j != line.len() {
                    return Err(format!("row {} has more than {nfields} fields", row + 1));
                }
            } else {
                if j >= line.len() || line[j] != b' ' {
                    return Err(format!("row {} has fewer than {nfields} fields", row + 1));
                }
                i = j + 1;
                if last_field && i != line.len() {
                    return Err(format!("row {} has more than {nfields} fields", row + 1));
                }
            }
        }
        row += 1;
        pos += rel + 2;
    }
    if row != points {
        return Err(format!("{row} rows, expected {points}"));
    }
    Ok(vals)
}

fn scan_args(line: &[u8]) -> Option<(usize, u32)> {
    let body = line.strip_prefix(b"scan ")?.strip_suffix(b"\r")?;
    let s = std::str::from_utf8(body).ok()?;
    let parts: Vec<&str> = s.split(' ').collect();
    if parts.len() != 4 || parts.iter().any(|p| p.is_empty() || !p.bytes().all(|b| b.is_ascii_digit())) {
        return None;
    }
    let points: usize = parts[2].parse().ok()?;
    let mask: u32 = parts[3].parse().ok()?;
    Some((points, mask))
}

fn check_magnitudes(
    vals: &[f64],
    stride: usize,
    offset: usize,
    want: f64,
    tol: f64,
    worst: &mut f64,
) -> bool {
    let mut ok = true;
    let mut i = offset;
    while i + 1 < vals.len() {
        let m = vals[i].hypot(vals[i + 1]);
        let dev = (m - want).abs();
        if dev > *worst {
            *worst = dev;
        }
        if !(dev <= tol) {
            ok = false;
        }
        i += stride;
    }
    ok
}

fn p_checksum(bytes: &[u8]) -> u32 {
    let mut sum = 0u32;
    for chunk in bytes.chunks_exact(4) {
        let word = u32::from_le_bytes([chunk[0], chunk[1], chunk[2], chunk[3]]);
        sum = sum.rotate_left(1).wrapping_add(word);
    }
    sum
}

enum ConsoleFetch {
    Ok(Vec<u8>),
    CheckErr(String),
    WorkerAbort { tick: u64, reason: String, exit_status: i32 },
}

fn fetch_last_reply(ch: &SyncChannel, last: Option<&LastSend>) -> ConsoleFetch {
    let Some(ls) = last else {
        return ConsoleFetch::CheckErr("no send followed by a console-wait".into());
    };
    let Some(end) = ls.tx_after else {
        return ConsoleFetch::CheckErr("no send followed by a console-wait".into());
    };
    let raw = match ch.request(DriverCmd::ReadConsoleSlice { start: ls.tx_before, end }) {
        WorkerReply::ConsoleSlice(b) => b,
        WorkerReply::Aborted { tick, reason, exit_status } => {
            return ConsoleFetch::WorkerAbort { tick, reason, exit_status };
        }
        WorkerReply::WorkerClosed => {
            return ConsoleFetch::WorkerAbort {
                tick: 0,
                reason: "firmware worker closed unexpectedly".into(),
                exit_status: 3,
            };
        }
        _ => return ConsoleFetch::CheckErr("unexpected reply reading console slice".into()),
    };
    match extract_reply(Some(ls), &raw) {
        Ok(slice) => ConsoleFetch::Ok(slice.to_vec()),
        Err(why) => ConsoleFetch::CheckErr(why),
    }
}

fn execute_directives(
    sc: &Scenario,
    ch: &SyncChannel,
    events: &mut String,
    frames: &mut Vec<(String, Vec<u8>)>,
) -> (i32, bool) {
    let mut last_send: Option<LastSend> = None;
    let mut last_tick = 0u64;
    let mut checks_failed = 0usize;
    let mut aborted: Option<(i32, String, bool)> = None;

    for dir in &sc.directives {
        match dir {
            Directive::RunFor { ticks, .. } => match ch.request(DriverCmd::RunFor { ticks: *ticks }) {
                WorkerReply::StoppedTime { tick } => {
                    last_tick = tick;
                    events.push_str(&format!(
                        "{tick} run for {} -> ok\n",
                        format_duration_ticks(*ticks)
                    ));
                }
                WorkerReply::Aborted { tick, reason, exit_status } => {
                    last_tick = tick;
                    aborted = Some((exit_status, reason, false));
                    break;
                }
                WorkerReply::WorkerClosed => {
                    aborted = Some((3, "firmware worker closed unexpectedly during run for".into(), false));
                    break;
                }
                _ => {
                    aborted = Some((3, "unexpected worker reply during run for".into(), false));
                    break;
                }
            },
            Directive::RunUntilConsoleWait { limit_ticks, .. } => {
                match ch.request(DriverCmd::RunUntilConsoleWait { limit_ticks: *limit_ticks }) {
                    WorkerReply::StoppedConsoleWait { tick, tx_len } => {
                        last_tick = tick;
                        if let Some(ls) = &mut last_send {
                            if ls.tx_after.is_none() {
                                ls.tx_after = Some(tx_len);
                            }
                        }
                        events.push_str(&format!("{tick} run until console-wait -> console-wait\n"));
                    }
                    WorkerReply::StoppedTime { tick } => {
                        last_tick = tick;
                        aborted = Some((1, "run until console-wait: no console wait within the limit".into(), true));
                        break;
                    }
                    WorkerReply::Aborted { tick, reason, exit_status } => {
                        last_tick = tick;
                        aborted = Some((exit_status, reason, false));
                        break;
                    }
                    WorkerReply::WorkerClosed => {
                        aborted = Some((3, "firmware worker closed unexpectedly during console-wait".into(), false));
                        break;
                    }
                    _ => {
                        aborted = Some((3, "unexpected worker reply during console-wait".into(), false));
                        break;
                    }
                }
            }
            Directive::Send { bytes, .. } => match ch.request(DriverCmd::SendConsole(bytes.clone())) {
                WorkerReply::Sent { tick, tx_before } => {
                    last_tick = tick;
                    last_send = Some(LastSend { bytes: bytes.clone(), tx_before, tx_after: None });
                    events.push_str(&format!(
                        "{tick} send \"{}\" -> {} bytes\n",
                        escape_bytes(bytes),
                        bytes.len()
                    ));
                }
                WorkerReply::Aborted { tick, reason, exit_status } => {
                    last_tick = tick;
                    aborted = Some((exit_status, reason, false));
                    break;
                }
                WorkerReply::WorkerClosed => {
                    aborted = Some((3, "firmware worker closed unexpectedly during send".into(), false));
                    break;
                }
                _ => {
                    aborted = Some((3, "unexpected worker reply during send".into(), false));
                    break;
                }
            },
            Directive::Frame { name, .. } => match ch.request(DriverCmd::SnapshotFrame) {
                WorkerReply::Frame { tick, bytes } => {
                    last_tick = tick;
                    frames.push((name.clone(), bytes));
                    events.push_str(&format!("{tick} frame {name} -> {name}.rgb565 {name}.ppm\n"));
                }
                WorkerReply::Aborted { tick, reason, exit_status } => {
                    last_tick = tick;
                    aborted = Some((exit_status, reason, false));
                    break;
                }
                WorkerReply::WorkerClosed => {
                    aborted = Some((3, "firmware worker closed unexpectedly during frame".into(), false));
                    break;
                }
                _ => {
                    aborted = Some((3, "unexpected worker reply during frame".into(), false));
                    break;
                }
            },
            Directive::ExpectCapture { .. } => {
                let fb = match ch.request(DriverCmd::SnapshotFrame) {
                    WorkerReply::Frame { tick, bytes } => { last_tick = tick; bytes }
                    WorkerReply::Aborted { tick, reason, exit_status } => {
                        last_tick = tick;
                        aborted = Some((exit_status, reason, false));
                        break;
                    }
                    WorkerReply::WorkerClosed => {
                        aborted = Some((3, "firmware worker closed unexpectedly during expect-capture".into(), false));
                        break;
                    }
                    _ => { aborted = Some((3, "unexpected worker reply".into(), false)); break; }
                };
                match fetch_last_reply(ch, last_send.as_ref()) {
                    ConsoleFetch::Ok(r) if last_send.as_ref().is_some_and(|l| l.bytes == b"capture\r") && r == fb => {
                        events.push_str(&format!("{last_tick} expect-capture -> pass {} bytes equal the framebuffer\n", r.len()));
                    }
                    ConsoleFetch::Ok(r) => {
                        checks_failed += 1;
                        events.push_str(&format!("{last_tick} expect-capture -> FAIL reply {} bytes != framebuffer {} bytes\n", r.len(), fb.len()));
                    }
                    ConsoleFetch::CheckErr(why) => {
                        checks_failed += 1;
                        events.push_str(&format!("{last_tick} expect-capture -> FAIL {why}\n"));
                    }
                    ConsoleFetch::WorkerAbort { tick, reason, exit_status } => {
                        if tick != 0 { last_tick = tick; }
                        aborted = Some((exit_status, reason, false));
                        break;
                    }
                }
            }
            Directive::ExpectReply { bytes, .. } => match fetch_last_reply(ch, last_send.as_ref()) {
                ConsoleFetch::Ok(r) if r == *bytes => {
                    events.push_str(&format!("{last_tick} expect-reply -> pass {} bytes\n", r.len()));
                }
                ConsoleFetch::Ok(r) => {
                    checks_failed += 1;
                    events.push_str(&format!(
                        "{last_tick} expect-reply -> FAIL got \"{}\" ({} bytes)\n",
                        escape_bytes(&r),
                        r.len()
                    ));
                }
                ConsoleFetch::CheckErr(why) => {
                    checks_failed += 1;
                    events.push_str(&format!("{last_tick} expect-reply -> FAIL {why}\n"));
                }
                ConsoleFetch::WorkerAbort { tick, reason, exit_status } => {
                    if tick != 0 { last_tick = tick; }
                    aborted = Some((exit_status, reason, false));
                    break;
                }
            },
            Directive::ExpectMagnitudeData { mag, points, tol, .. } => {
                let is_data = last_send.as_ref().is_some_and(|l| {
                    l.bytes.len() >= 5 && l.bytes.starts_with(b"data") && matches!(l.bytes[4], b'\r' | b' ')
                });
                let res = if !is_data {
                    Err("the last send is not a data command".into())
                } else {
                    match fetch_last_reply(ch, last_send.as_ref()) {
                        ConsoleFetch::Ok(r) => parse_rows(&r, *points, 2, false, false),
                        ConsoleFetch::CheckErr(why) => Err(why),
                        ConsoleFetch::WorkerAbort { tick, reason, exit_status } => {
                            if tick != 0 { last_tick = tick; }
                            aborted = Some((exit_status, reason, false));
                            break;
                        }
                    }
                };
                match res {
                    Ok(vals) => {
                        let mut worst = 0.0;
                        let ok = check_magnitudes(&vals, 2, 0, *mag, *tol, &mut worst);
                        if !ok { checks_failed += 1; }
                        events.push_str(&format!(
                            "{last_tick} expect-magnitude data s={mag} points={points} tol={tol} -> {} {points} rows, largest deviation {worst:.3e}\n",
                            if ok { "pass" } else { "FAIL" }
                        ));
                    }
                    Err(why) => {
                        checks_failed += 1;
                        events.push_str(&format!("{last_tick} expect-magnitude data -> FAIL {why}\n"));
                    }
                }
            }
            Directive::ExpectMagnitudeScan { s11, s21, tol, .. } => {
                let args = last_send.as_ref().and_then(|l| scan_args(&l.bytes));
                let res = match args {
                    None => Err("the last send is not 'scan START STOP POINTS MASK\\r'".into()),
                    Some((_, m)) if m & 0x80 != 0 => Err("binary scan output is not checked".into()),
                    Some((_, m)) if (s11.is_some() && m & 2 == 0) || (s21.is_some() && m & 4 == 0) => {
                        Err("a channel the outmask does not select".into())
                    }
                    Some((pts, m)) => {
                        let nf = usize::from(m & 1 != 0) + 2 * usize::from(m & 2 != 0) + 2 * usize::from(m & 4 != 0);
                        if nf == 0 {
                            Err("the outmask selects no output".into())
                        } else {
                            match fetch_last_reply(ch, last_send.as_ref()) {
                                ConsoleFetch::Ok(r) => parse_rows(&r, pts, nf, m & 1 != 0, true)
                                    .map(|vals| (pts, m, nf, vals)),
                                ConsoleFetch::CheckErr(why) => Err(why),
                                ConsoleFetch::WorkerAbort { tick, reason, exit_status } => {
                                    if tick != 0 { last_tick = tick; }
                                    aborted = Some((exit_status, reason, false));
                                    break;
                                }
                            }
                        }
                    }
                };
                match res {
                    Ok((pts, m, nf, vals)) => {
                        let mut worst = 0.0;
                        let mut ok = true;
                        let base = usize::from(m & 1 != 0);
                        if let Some(w) = s11 { ok &= check_magnitudes(&vals, nf, base, *w, *tol, &mut worst); }
                        if let Some(w) = s21 {
                            ok &= check_magnitudes(&vals, nf, base + 2 * usize::from(m & 2 != 0), *w, *tol, &mut worst);
                        }
                        if !ok { checks_failed += 1; }
                        events.push_str(&format!(
                            "{last_tick} expect-magnitude scan -> {} {pts} rows, largest deviation {worst:.3e}\n",
                            if ok { "pass" } else { "FAIL" }
                        ));
                    }
                    Err(why) => {
                        checks_failed += 1;
                        events.push_str(&format!("{last_tick} expect-magnitude scan -> FAIL {why}\n"));
                    }
                }
            }
            Directive::ExpectFlashErased { at, size, .. } => {
                match ch.request(DriverCmd::ReadFlash { at: *at, size: *size }) {
                    WorkerReply::FlashSlice(Some(b)) => {
                        if let Some((idx, &val)) = b.iter().enumerate().find(|(_, v)| **v != 0xFF) {
                            checks_failed += 1;
                            events.push_str(&format!(
                                "{last_tick} expect-flash erased at=0x{at:08x} size={size} -> FAIL byte at 0x{:08x} is 0x{val:02x}\n",
                                at + idx as u32
                            ));
                        } else {
                            events.push_str(&format!(
                                "{last_tick} expect-flash erased at=0x{at:08x} size={size} -> pass {size} bytes erased\n"
                            ));
                        }
                    }
                    WorkerReply::Aborted { tick, reason, exit_status } => {
                        last_tick = tick;
                        aborted = Some((exit_status, reason, false));
                        break;
                    }
                    WorkerReply::WorkerClosed => {
                        aborted = Some((3, "firmware worker closed unexpectedly during expect-flash".into(), false));
                        break;
                    }
                    _ => {
                        checks_failed += 1;
                        events.push_str(&format!(
                            "{last_tick} expect-flash erased at=0x{at:08x} size={size} -> FAIL outside save area\n"
                        ));
                    }
                }
            }
            Directive::ExpectFlashRecord { at, size, magic, .. } => {
                match ch.request(DriverCmd::ReadFlash { at: *at, size: *size }) {
                    WorkerReply::FlashSlice(Some(b)) if b.len() >= 8 => {
                        let got_magic = u32::from_le_bytes([b[0], b[1], b[2], b[3]]);
                        let stored = u32::from_le_bytes([b[b.len()-4], b[b.len()-3], b[b.len()-2], b[b.len()-1]]);
                        let sum = p_checksum(&b[..b.len() - 4]);
                        if got_magic != *magic {
                            checks_failed += 1;
                            events.push_str(&format!(
                                "{last_tick} expect-flash record at=0x{at:08x} size={size} magic=0x{magic:08x} -> FAIL magic 0x{got_magic:08x}\n"
                            ));
                        } else if sum != stored {
                            checks_failed += 1;
                            events.push_str(&format!(
                                "{last_tick} expect-flash record at=0x{at:08x} size={size} magic=0x{magic:08x} -> FAIL checksum 0x{sum:08x}, stored 0x{stored:08x}\n"
                            ));
                        } else {
                            events.push_str(&format!(
                                "{last_tick} expect-flash record at=0x{at:08x} size={size} magic=0x{magic:08x} -> pass magic, checksum 0x{sum:08x}\n"
                            ));
                        }
                    }
                    WorkerReply::Aborted { tick, reason, exit_status } => {
                        last_tick = tick;
                        aborted = Some((exit_status, reason, false));
                        break;
                    }
                    WorkerReply::WorkerClosed => {
                        aborted = Some((3, "firmware worker closed unexpectedly during expect-flash".into(), false));
                        break;
                    }
                    _ => {
                        checks_failed += 1;
                        events.push_str(&format!(
                            "{last_tick} expect-flash record at=0x{at:08x} size={size} magic=0x{magic:08x} -> FAIL outside save area\n"
                        ));
                    }
                }
            }
        }
    }

    if let Some((code, reason, worker_paused)) = aborted {
        events.push_str(&format!("{last_tick} FAIL {reason}\n"));
        eprintln!("host-sim: {reason}");
        (code, worker_paused)
    } else {
        events.push_str(&format!("{last_tick} end\n"));
        let _ = ch.request(DriverCmd::Shutdown);
        if checks_failed > 0 {
            eprintln!("host-sim: {checks_failed} check(s) failed");
            (1, false)
        } else {
            (0, false)
        }
    }
}

pub fn run_scenario(scenario_path: &Path, out_dir: &Path) -> Result<i32, String> {
    run_scenario_with_timing(scenario_path, out_dir, SpiTiming::Timed)
}

pub fn run_scenario_with_timing(
    scenario_path: &Path,
    out_dir: &Path,
    spi_timing: SpiTiming,
) -> Result<i32, String> {
    run_scenario_with_options(scenario_path, out_dir, spi_timing, Some(DEFAULT_WALL_TIMEOUT_MS))
}

pub fn run_scenario_with_options(
    scenario_path: &Path,
    out_dir: &Path,
    spi_timing: SpiTiming,
    wall_timeout_ms: Option<u64>,
) -> Result<i32, String> {
    install_quiet_shutdown_hook();
    let raw = fs::read(scenario_path)
        .map_err(|e| format!("read {}: {e}", scenario_path.display()))?;
    let scenario_sha256 = sha256_hex(&raw);
    let text = String::from_utf8(raw)
        .map_err(|e| format!("utf8 {}: {e}", scenario_path.display()))?;
    let sc = parse_scenario(&text)?;
    let board = sc.board;
    let board_str = match board {
        BoardKind::F072 => "F072",
        BoardKind::F303 => "F303",
    };

    let limits = SimLimits::default();
    let dut = ToneDutModel { refl_mag: sc.dut.refl, trans_mag: sc.dut.trans };
    let ch = Arc::new(SyncChannel::new());
    let ch_worker = Arc::clone(&ch);
    let worker = thread::Builder::new()
        .name("host-sim-firmware".into())
        .stack_size(8 * 1024 * 1024)
        .spawn(move || run_worker(board, dut, limits, spi_timing, wall_timeout_ms, ch_worker))
        .map_err(|e| format!("spawn firmware thread: {e}"))?;

    let mut events = format!(
        "0 nanovna-scenario 1\n0 scenario {}\n0 board {}\n0 dut tone refl={} trans={}\n",
        sc.name, board_str, sc.dut.refl, sc.dut.trans
    );
    let mut frames: Vec<(String, Vec<u8>)> = Vec::new();
    let (exit_status, worker_paused) = execute_directives(&sc, &ch, &mut events, &mut frames);

    if worker_paused {
        let _ = ch.request(DriverCmd::Shutdown);
    }

    let art = worker
        .join()
        .map_err(|_| "firmware worker thread panicked unexpectedly".to_string())?;
    events.push_str(&format!(
        "{} summary tick={} audio_blocks={} steps={} lcd_commands={} lcd_pixels={} i2c_writes={} flash_erases={} flash_programs={} flash_errors={} console_out={} console_in={}\n",
        art.tick,
        art.tick,
        art.audio_blocks,
        art.steps,
        art.lcd_commands,
        art.lcd_pixels,
        art.i2c_writes,
        art.flash_erases,
        art.flash_programs,
        art.flash_errors,
        art.console_out,
        art.console_in,
    ));

    let frame_refs: Vec<(&str, Vec<u8>)> = frames.iter().map(|(n, b)| (n.as_str(), b.clone())).collect();
    let bundle = RecordBundle {
        scenario_name: &sc.name,
        scenario_sha256: &scenario_sha256,
        board: board_str,
        frame_width: art.lcd_width,
        frame_height: art.lcd_height,
        console: &art.console,
        frames: frame_refs,
        i2c_trace: &art.i2c_trace,
        lcd_trace: &art.lcd_trace,
        flash_bytes: Some(&art.flash_save),
        events_log: &events,
        limits,
        spi_timing: spi_timing.as_str(),
        exit_status,
    };
    bundle.write_to(out_dir)?;
    Ok(exit_status)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::PathBuf;

    #[test]
    fn s0_m1_runs_deterministically_in_timed_and_zero_tick_modes() {
        let manifest_dir = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
        let scn = manifest_dir.join("scenarios/S0_m1.scn");
        let base = std::env::var_os("CARGO_TARGET_DIR")
            .map(PathBuf::from)
            .unwrap_or_else(|| manifest_dir.join("target"))
            .join("runner-det-test");
        let _ = fs::remove_dir_all(&base);

        let mut last_tick = [0u64; 2];
        for (idx, timing) in [SpiTiming::Timed, SpiTiming::ZeroTick].into_iter().enumerate() {
            let d1 = base.join(format!("{}-1", timing.as_str()));
            let d2 = base.join(format!("{}-2", timing.as_str()));
            assert_eq!(run_scenario_with_timing(&scn, &d1, timing).unwrap(), 0);
            assert_eq!(run_scenario_with_timing(&scn, &d2, timing).unwrap(), 0);
            let s1 = fs::read_to_string(d1.join("SHA256SUMS")).unwrap();
            let s2 = fs::read_to_string(d2.join("SHA256SUMS")).unwrap();
            assert_eq!(s1, s2, "two Rust S0_m1 runs ({timing:?}) must be bit-identical");
            assert_eq!(fs::read(d1.join("flash.bin")).unwrap().len(), 32 * 1024);
            assert_eq!(fs::read(d1.join("main.rgb565")).unwrap().len(), 320 * 240 * 2);
            let man = fs::read_to_string(d1.join("manifest.json")).unwrap();
            assert!(man.contains(&format!("\"spi_timing\": \"{}\"", timing.as_str())));
            let ev = fs::read_to_string(d1.join("events.log")).unwrap();
            let summary = ev.lines().rev().find(|l| l.contains(" summary ")).unwrap();
            last_tick[idx] = summary.split_whitespace().next().unwrap().parse().unwrap();
            if timing == SpiTiming::ZeroTick {
                let i2c_txt = fs::read_to_string(d1.join("i2c.trace")).unwrap();
                let first_line = i2c_txt
                    .lines()
                    .find(|l| !l.is_empty() && !l.starts_with('#'))
                    .expect("i2c.trace must have at least one event");
                let first_tick: u64 = first_line
                    .split_whitespace()
                    .next()
                    .unwrap()
                    .parse()
                    .unwrap();
                #[cfg(not(feature = "legacy-vna-app"))]
                assert!(
                    first_tick < 10_000,
                    "integration boot hooks must run synth init before the 100 ms start_console delay (first I2C tick={first_tick})"
                );
                #[cfg(feature = "legacy-vna-app")]
                assert!(
                    first_tick >= 10_000,
                    "legacy pre-boot delay must place first I2C write at/after 100 ms (first I2C tick={first_tick})"
                );
            }
        }
        // ZeroTick SPI charges 0 wire ticks vs TimedSpi's 24 MHz SPI wire time.
        assert!(
            last_tick[1] < last_tick[0],
            "zero-tick SPI ({}) must finish strictly earlier than timed SPI ({})",
            last_tick[1],
            last_tick[0]
        );
        let _ = fs::remove_dir_all(&base);
    }

    #[test]
    fn wall_timeout_terminates_cleanly_and_writes_manifest() {
        let manifest_dir = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
        let base = std::env::var_os("CARGO_TARGET_DIR")
            .map(PathBuf::from)
            .unwrap_or_else(|| manifest_dir.join("target"))
            .join("runner-wall-timeout-test");
        let _ = fs::remove_dir_all(&base);
        fs::create_dir_all(&base).unwrap();
        // Long virtual window so a 1 ms wall-clock cap is guaranteed to expire
        // inside a real production vna-app run.
        let scn = base.join("long.scn");
        fs::write(
            &scn,
            "nanovna-scenario 1\nscenario wall_timeout_ctrl\nboard F072\ndut tone refl=0.5 trans=0.8\nrun for 30s\nend\n",
        )
        .unwrap();
        let out = base.join("out");
        let t0 = std::time::Instant::now();
        let rc = run_scenario_with_options(&scn, &out, SpiTiming::ZeroTick, Some(1)).unwrap();
        assert_eq!(rc, 3, "wall-clock timeout must return exit code 3");
        assert!(
            t0.elapsed() < std::time::Duration::from_secs(5),
            "wall-clock timeout must not strand the driver thread"
        );
        let man = fs::read_to_string(out.join("manifest.json")).unwrap();
        assert!(man.contains("\"exit_status\": 3"), "manifest missing exit_status=3: {man}");
        let ev = fs::read_to_string(out.join("events.log")).unwrap();
        assert!(ev.contains("FAIL wall-clock limit exceeded"), "events.log missing wall-clock FAIL: {ev}");
        assert!(ev.contains(" summary "), "events.log missing summary line: {ev}");
        let sums = fs::read_to_string(out.join("SHA256SUMS")).unwrap();
        assert!(sums.contains("events.log"), "SHA256SUMS missing events.log: {sums}");
        let _ = fs::remove_dir_all(&base);
    }

    #[test]
    fn sync_channel_wakes_driver_when_worker_exits_unexpectedly() {
        let ch = Arc::new(SyncChannel::new());
        let ch_w = Arc::clone(&ch);
        let handle = thread::spawn(move || {
            let _guard = WorkerCloseGuard(Arc::clone(&ch_w));
            let _ = ch_w.respond_and_wait(None);
            // Simulate worker exiting without sending a reply.
        });
        let reply = ch.request(DriverCmd::RunFor { ticks: 10 });
        assert!(matches!(reply, WorkerReply::WorkerClosed));
        handle.join().unwrap();
        // Subsequent requests after closure also return immediately without blocking.
        assert!(matches!(ch.request(DriverCmd::Shutdown), WorkerReply::WorkerClosed));
    }

    #[test]
    fn s0_h4_runs_deterministically_in_timed_and_zero_tick_modes() {
        let manifest_dir = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
        let scn = manifest_dir.join("scenarios/S0_h4.scn");
        let base = std::env::var_os("CARGO_TARGET_DIR")
            .map(PathBuf::from)
            .unwrap_or_else(|| manifest_dir.join("target"))
            .join("runner-h4-det-test");
        let _ = fs::remove_dir_all(&base);

        let mut last_tick = [0u64; 2];
        for (idx, timing) in [SpiTiming::Timed, SpiTiming::ZeroTick].into_iter().enumerate() {
            let d1 = base.join(format!("{}-1", timing.as_str()));
            let d2 = base.join(format!("{}-2", timing.as_str()));
            assert_eq!(run_scenario_with_timing(&scn, &d1, timing).unwrap(), 0);
            assert_eq!(run_scenario_with_timing(&scn, &d2, timing).unwrap(), 0);
            let s1 = fs::read_to_string(d1.join("SHA256SUMS")).unwrap();
            let s2 = fs::read_to_string(d2.join("SHA256SUMS")).unwrap();
            assert_eq!(s1, s2, "two Rust S0_h4 runs ({timing:?}) must be bit-identical");
            assert_eq!(fs::read(d1.join("flash.bin")).unwrap().len(), 116_736);
            assert_eq!(fs::read(d1.join("main.rgb565")).unwrap().len(), 480 * 320 * 2);
            let man = fs::read_to_string(d1.join("manifest.json")).unwrap();
            assert!(man.contains("\"board\": \"F303\""));
            assert!(man.contains(&format!("\"spi_timing\": \"{}\"", timing.as_str())));
            let ev = fs::read_to_string(d1.join("events.log")).unwrap();
            assert!(ev.contains("0 board F303"));
            assert!(ev.contains("expect-capture -> pass 307200 bytes equal the framebuffer"));
            let summary = ev.lines().rev().find(|l| l.contains(" summary ")).unwrap();
            last_tick[idx] = summary.split_whitespace().next().unwrap().parse().unwrap();
        }
        assert!(
            last_tick[1] < last_tick[0],
            "zero-tick SPI ({}) must finish strictly earlier than timed SPI ({})",
            last_tick[1],
            last_tick[0]
        );
        let _ = fs::remove_dir_all(&base);
    }

    #[test]
    fn f072_board_rejects_h4_401_point_and_flash_contract() {
        let manifest_dir = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
        let scn_text = fs::read_to_string(manifest_dir.join("scenarios/S0_h4.scn")).unwrap();
        let f072_text = scn_text.replacen("board F303\n", "board F072\n", 1);
        assert_ne!(f072_text, scn_text);
        let base = std::env::var_os("CARGO_TARGET_DIR")
            .map(PathBuf::from)
            .unwrap_or_else(|| manifest_dir.join("target"))
            .join("runner-h4-f072-ctrl");
        let _ = fs::remove_dir_all(&base);
        fs::create_dir_all(&base).unwrap();
        let f072_scn = base.join("S0_h4_on_F072.scn");
        fs::write(&f072_scn, f072_text).unwrap();
        let out = base.join("out");
        let rc = run_scenario_with_timing(&f072_scn, &out, SpiTiming::ZeroTick).unwrap();
        assert_eq!(rc, 1, "F072 must reject the H4 401-point and flash scenario");
        let ev = fs::read_to_string(out.join("events.log")).unwrap();
        assert!(ev.contains("expect-reply -> FAIL got \"10000000 12000000 101\\r\\n\""));
        assert!(ev.contains("expect-magnitude scan -> FAIL"));
        assert!(ev.contains("expect-magnitude data -> FAIL 101 rows, expected 401"));
        assert!(ev.contains("expect-reply -> FAIL got \"usage: save 0..4\\r\\n\""));
        assert!(ev.contains("expect-flash record at=0x0803b800 size=16252 magic=0x434f4e54 -> FAIL outside save area"));
        assert!(ev.contains("expect-flash record at=0x0803f800 size=116 magic=0x434f4e56 -> FAIL outside save area"));
        assert_eq!(fs::read(out.join("main.rgb565")).unwrap().len(), 320 * 240 * 2);
        assert_eq!(fs::read(out.join("flash.bin")).unwrap().len(), 32 * 1024);
        let _ = fs::remove_dir_all(&base);
    }
}
