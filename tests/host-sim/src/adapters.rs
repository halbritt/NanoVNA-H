//! `vna-hal` trait adapters backed by the shared plain-C bus models and `vna-sim`.

use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::time::{Duration, Instant};

use vna_hal::board::Capabilities;
use vna_hal::{
    AUDIO_FRAMES, Adc, AdcWatchdog, Address7, AudioBlock, AudioBlockSink, Calendar, Cdc, Dac,
    EdgeEvent, Flash, GpioPin, I2c, I2cError, InputEdges, Monotonic, PinMode, ProgramFlash, Rtc,
    RtcControl, SpiBus, SpiMode, SpiTransaction, SystemControl, Ticks, Uart,
};
use vna_sim::{InterruptSource, SimExit, VirtualClock};

use crate::ffi::{CdcPipeModel, FlashModel, I2cBusModel, LcdModel, Si5351Decode, ToneDutModel};
use crate::limits::{
    AUDIO_BLOCK_US, LimitExceeded, MAX_WAIT_LIMIT_TICKS, SimLimits, WFI_BOUND_US, abort_sim,
};

/// Shared interrupt scheduler consulted by both `BoundedSystem` (`idle`/`wfi`)
/// and `SimClock::delay` so audio DMA interrupts fire at their true virtual
/// timestamps during delays (F6) and caps immediately abort the run (F3).
pub struct SimScheduler {
    sources: Vec<Rc<RefCell<dyn InterruptSource>>>,
    limits: SimLimits,
    directive_interrupts: u64,
    total_interrupts: u64,
}

impl SimScheduler {
    pub fn new(limits: SimLimits) -> Self {
        Self {
            sources: Vec::new(),
            limits,
            directive_interrupts: 0,
            total_interrupts: 0,
        }
    }
    pub fn add_source(&mut self, source: Rc<RefCell<dyn InterruptSource>>) {
        self.sources.push(source);
    }
    pub fn reset_directive_budget(&mut self) {
        self.directive_interrupts = 0;
    }
    pub fn total_interrupts(&self) -> u64 {
        self.total_interrupts
    }
    pub fn limits(&self) -> SimLimits {
        self.limits
    }
    fn next_source(&self) -> Option<(u64, Rc<RefCell<dyn InterruptSource>>)> {
        self.sources
            .iter()
            .filter_map(|s| Some((s.borrow().next_us()?, Rc::clone(s))))
            .min_by_key(|(us, _)| *us)
    }
    fn charge_interrupt(&mut self) {
        self.directive_interrupts += 1;
        if self.directive_interrupts > self.limits.max_interrupts_per_directive {
            abort_sim(LimitExceeded::Interrupts {
                count: self.directive_interrupts,
                cap: self.limits.max_interrupts_per_directive,
            });
        }
        self.total_interrupts += 1;
    }
}

/// Optional cooperative time-stop hook used by the scenario runner to pause
/// execution cleanly at `run for` / `run until` deadlines (even mid-`delay()`).
pub trait TimeGate {
    fn deadline_us(&self) -> Option<u64>;
    fn on_deadline(&self, now_us: u64);
}

/// Monotonic 64-bit microsecond clock paired with `vna_sim::VirtualClock`.
/// Enforces `max_virtual_ticks` on every advance and `delay()` (F3) and
/// dispatches due interrupt sources during `delay()` when attached (F6).
pub struct SimClock {
    inner: VirtualClock,
    us: Cell<u64>,
    max_virtual_ticks: Cell<u64>,
    wall_start: Cell<Option<Instant>>,
    wall_cap_ms: Cell<Option<u64>>,
    scheduler: RefCell<Option<Rc<RefCell<SimScheduler>>>>,
    time_gate: RefCell<Option<Rc<dyn TimeGate>>>,
}

impl Default for SimClock {
    fn default() -> Self {
        Self::with_limit(MAX_WAIT_LIMIT_TICKS)
    }
}

impl SimClock {
    pub fn with_limit(max_virtual_ticks: u64) -> Self {
        Self {
            inner: VirtualClock::default(),
            us: Cell::new(0),
            max_virtual_ticks: Cell::new(max_virtual_ticks),
            wall_start: Cell::new(None),
            wall_cap_ms: Cell::new(None),
            scheduler: RefCell::new(None),
            time_gate: RefCell::new(None),
        }
    }
    pub fn attach_time_gate(&self, gate: Rc<dyn TimeGate>) {
        *self.time_gate.borrow_mut() = Some(gate);
    }
    pub fn time_gate(&self) -> Option<Rc<dyn TimeGate>> {
        self.time_gate.borrow().clone()
    }
    pub fn check_deadline(&self) {
        let cur = self.now_us();
        if let Some(gate) = self.time_gate() {
            if let Some(d) = gate.deadline_us() {
                if d <= cur {
                    gate.on_deadline(cur);
                }
            }
        }
    }
    pub fn set_wall_timeout_ms(&self, cap_ms: Option<u64>) {
        self.wall_start.set(cap_ms.map(|_| Instant::now()));
        self.wall_cap_ms.set(cap_ms);
    }
    pub fn check_wall_timeout(&self) {
        if let (Some(start), Some(cap_ms)) = (self.wall_start.get(), self.wall_cap_ms.get()) {
            let elapsed = start.elapsed();
            if elapsed > Duration::from_millis(cap_ms) {
                abort_sim(LimitExceeded::WallClock {
                    elapsed_ms: elapsed.as_millis() as u64,
                    cap_ms,
                });
            }
        }
    }
    pub fn set_max_virtual_ticks(&self, cap: u64) {
        self.max_virtual_ticks.set(cap);
    }
    pub fn attach_scheduler(&self, sched: Rc<RefCell<SimScheduler>>) {
        self.max_virtual_ticks.set(sched.borrow().limits().max_virtual_ticks);
        *self.scheduler.borrow_mut() = Some(sched);
    }
    pub fn virtual_clock(&self) -> &VirtualClock {
        &self.inner
    }
    fn check_time_cap(&self, target_us: u64) {
        let ticks = target_us / 10;
        let cap = self.max_virtual_ticks.get();
        if ticks > cap {
            abort_sim(LimitExceeded::VirtualTicks { ticks, cap });
        }
    }
    pub fn now_us(&self) -> u64 {
        self.check_wall_timeout();
        let vt_us = u64::from(self.inner.now().0) * 10;
        let cur = self.us.get();
        let cur_mod = (cur / 10) & 0xFFFF_FFFF;
        let delta_ticks = ((vt_us / 10).wrapping_sub(cur_mod)) & 0xFFFF_FFFF;
        let updated = cur.saturating_add(delta_ticks * 10);
        self.check_time_cap(updated);
        self.us.set(updated);
        updated
    }
    pub fn now_ticks64(&self) -> u64 {
        self.now_us() / 10
    }
    /// Read the current 10 us virtual tick without re-running wall-clock or
    /// virtual-tick cap guards (used when sampling final artifacts after a run
    /// has already stopped or aborted).
    pub fn raw_ticks64(&self) -> u64 {
        let vt_us = u64::from(self.inner.now().0) * 10;
        let cur = self.us.get();
        let cur_mod = (cur / 10) & 0xFFFF_FFFF;
        let delta_ticks = ((vt_us / 10).wrapping_sub(cur_mod)) & 0xFFFF_FFFF;
        cur.saturating_add(delta_ticks * 10) / 10
    }
    pub fn advance_to_us(&self, target_us: u64) {
        self.check_time_cap(target_us);
        let cur = self.now_us();
        if target_us > cur {
            self.us.set(target_us);
            self.inner.advance_to(target_us);
        }
    }
    pub(crate) fn dispatch_until(&self, end_us: u64) {
        self.check_time_cap(end_us);
        loop {
            let cur = self.now_us();
            let gate = self.time_gate();
            let deadline = gate.as_ref().and_then(|g| g.deadline_us());
            if let (Some(g), Some(d)) = (&gate, deadline) {
                if d <= cur {
                    g.on_deadline(cur);
                    continue;
                }
            }
            if cur >= end_us {
                break;
            }
            let step_end = match deadline {
                Some(d) if d < end_us => d,
                _ => end_us,
            };
            let sched = self.scheduler.borrow().clone();
            if let Some(sched) = sched {
                loop {
                    let next = {
                        let mut s = sched.borrow_mut();
                        match s.next_source() {
                            Some((at_us, src)) if at_us <= step_end => {
                                self.check_time_cap(at_us);
                                s.charge_interrupt();
                                Some((at_us, src))
                            }
                            _ => None,
                        }
                    };
                    let Some((at_us, src)) = next else { break };
                    self.advance_to_us(at_us);
                    let now = self.now();
                    src.borrow_mut().dispatch(now);
                }
            }
            self.advance_to_us(step_end);
            if let (Some(g), Some(d)) = (&gate, deadline) {
                if step_end == d {
                    g.on_deadline(step_end);
                }
            }
        }
    }
}

impl Monotonic for SimClock {
    fn now(&self) -> Ticks {
        let _ = self.now_us();
        self.inner.now()
    }
    fn delay(&self, duration: Ticks) {
        let target_us = self.now_us().saturating_add(u64::from(duration.0).saturating_mul(10));
        self.dispatch_until(target_us);
    }
}

/// SPI bus adapter forwarding display traffic to shared `lcd_ili9341`.
/// Wrap with `vna_sim::TimedSpi` for exact STM32 wire timing.
pub struct SimDisplaySpi {
    lcd: Rc<RefCell<LcdModel>>,
    clock: Rc<SimClock>,
    fault: bool,
}

impl SimDisplaySpi {
    pub fn new(lcd: Rc<RefCell<LcdModel>>, clock: Rc<SimClock>) -> Self {
        Self { lcd, clock, fault: false }
    }
}

pub struct SimDisplayTx<'a> {
    bus: &'a mut SimDisplaySpi,
    mode: SpiMode,
    data_mode: bool,
}

impl SimDisplayTx<'_> {
    fn is_display(&self) -> bool {
        matches!(
            self.mode,
            SpiMode::DisplayWrite | SpiMode::DisplayIdentify | SpiMode::DisplayRead(_)
        )
    }
    fn xfer_byte(&mut self, mosi: u8) -> u8 {
        if self.bus.fault {
            return 0xFF;
        }
        if !self.is_display() {
            return 0xFF;
        }
        let tick = self.bus.clock.now_ticks64();
        match self.bus.lcd.borrow_mut().xfer(tick, self.data_mode, mosi) {
            Ok(b) => b,
            Err(err) => abort_sim(err),
        }
    }
}

impl Drop for SimDisplayTx<'_> {
    fn drop(&mut self) {
        if self.is_display() && !std::thread::panicking() {
            if let Err(err) = self.bus.lcd.borrow_mut().deselect() {
                abort_sim(err);
            }
        }
    }
}

impl SpiTransaction for SimDisplayTx<'_> {
    fn faulted(&self) -> bool {
        self.bus.fault
    }
    fn set_display_data(&mut self, data: bool) {
        if !self.is_display() {
            self.bus.fault = true;
            return;
        }
        self.data_mode = data;
    }
    fn write(&mut self, data: &[u8]) {
        for &b in data {
            let _ = self.xfer_byte(b);
        }
    }
    fn read(&mut self, dst: &mut [u8]) {
        for slot in dst.iter_mut() {
            *slot = self.xfer_byte(0xFF);
        }
    }
    fn fill(&mut self, word: u16, count: usize) {
        let hi = (word >> 8) as u8;
        let lo = (word & 0xFF) as u8;
        for _ in 0..count {
            let _ = self.xfer_byte(hi);
            let _ = self.xfer_byte(lo);
        }
    }
    fn transfer_in_place(&mut self, data: &mut [u8]) {
        for slot in data.iter_mut() {
            *slot = self.xfer_byte(*slot);
        }
    }
    fn start_write(&mut self, data: &[u8], render: &mut dyn FnMut()) {
        if !self.bus.fault && self.is_display() {
            self.write(data);
        }
        render();
    }
}

impl SpiBus for SimDisplaySpi {
    type Selected<'a> = SimDisplayTx<'a>;
    fn select(&mut self, mode: SpiMode) -> Self::Selected<'_> {
        SimDisplayTx { bus: self, mode, data_mode: false }
    }
    fn idle_clocks(&mut self, _bytes: usize, _max_hz: u32) {}
    fn take_fault(&mut self) -> bool {
        std::mem::replace(&mut self.fault, false)
    }
}

/// Active-low LCD reset GPIO pin forwarding reset pulses to `lcd_ili9341`.
pub struct SimLcdResetPin {
    lcd: Rc<RefCell<LcdModel>>,
    high: bool,
}

impl SimLcdResetPin {
    pub fn new(lcd: Rc<RefCell<LcdModel>>) -> Self {
        Self { lcd, high: true }
    }
}

impl GpioPin for SimLcdResetPin {
    fn configure(&mut self, mode: PinMode) {
        if mode == PinMode::OutputLow {
            self.set_high(false);
        } else if mode == PinMode::OutputHigh {
            self.set_high(true);
        }
    }
    fn set_high(&mut self, high: bool) {
        if self.high && !high {
            if let Err(err) = self.lcd.borrow_mut().reset() {
                abort_sim(err);
            }
        }
        self.high = high;
    }
    fn is_high(&self) -> bool {
        self.high
    }
}

/// Unified GPIO pin for `vna_app::Hal::Pin` (LCD reset pin or touch line).
pub enum SimPin {
    LcdReset(SimLcdResetPin),
    Line(bool),
}

impl GpioPin for SimPin {
    fn configure(&mut self, mode: PinMode) {
        match self {
            Self::LcdReset(p) => p.configure(mode),
            Self::Line(high) => match mode {
                PinMode::OutputLow => *high = false,
                PinMode::OutputHigh => *high = true,
                _ => {}
            },
        }
    }
    fn set_high(&mut self, high: bool) {
        match self {
            Self::LcdReset(p) => p.set_high(high),
            Self::Line(h) => *h = high,
        }
    }
    fn is_high(&self) -> bool {
        match self {
            Self::LcdReset(p) => p.is_high(),
            Self::Line(h) => *h,
        }
    }
}

/// Known 7-bit I2C addresses wired on the NanoVNA-H/H4 board (codec + Si5351A).
pub const KNOWN_I2C_ADDRS: &[u8] = &[0x18, 0x60];

/// `vna_hal::I2c` adapter backed by shared `i2c_bus` + `si5351_decode`.
/// NACKs unknown 7-bit addresses (F6) and immediately aborts on trace-cap hits (F3).
pub struct SimI2c {
    bus: Rc<RefCell<I2cBusModel>>,
    si5351: Rc<RefCell<Si5351Decode>>,
    clock: Rc<SimClock>,
    allowed_addrs: Vec<u8>,
    latched_error: Option<I2cError>,
    injected_error: Option<I2cError>,
}

impl SimI2c {
    pub fn new(
        bus: Rc<RefCell<I2cBusModel>>,
        si5351: Rc<RefCell<Si5351Decode>>,
        clock: Rc<SimClock>,
    ) -> Self {
        Self {
            bus,
            si5351,
            clock,
            allowed_addrs: KNOWN_I2C_ADDRS.to_vec(),
            latched_error: None,
            injected_error: None,
        }
    }
    pub fn inject_error(&mut self, err: Option<I2cError>) {
        self.injected_error = err;
    }
}

impl I2c for SimI2c {
    fn write(&mut self, address: Address7, bytes: &[u8]) {
        if self.latched_error.is_some() {
            return;
        }
        if let Some(err) = self.injected_error.take() {
            self.latched_error = Some(err);
            return;
        }
        let addr = address.get();
        if !self.allowed_addrs.contains(&addr) {
            self.latched_error = Some(I2cError::Nack);
            return;
        }
        let tick = self.clock.now_ticks64();
        if let Err(err) = self.bus.borrow_mut().write(tick, addr, bytes) {
            abort_sim(err);
        }
        if addr == 0x60 {
            self.si5351.borrow_mut().write(bytes);
        }
    }

    fn write_read(&mut self, address: Address7, write: &[u8], read: &mut [u8]) {
        if self.latched_error.is_some() {
            return;
        }
        if let Some(err) = self.injected_error.take() {
            self.latched_error = Some(err);
            return;
        }
        let addr = address.get();
        if !self.allowed_addrs.contains(&addr) {
            self.latched_error = Some(I2cError::Nack);
            return;
        }
        if addr == 0x60 {
            if write.len() >= 2 {
                self.write(address, write);
                if self.latched_error.is_some() {
                    return;
                }
            }
            let start_reg = write.first().copied().unwrap_or(0);
            let dec = self.si5351.borrow();
            for (i, slot) in read.iter_mut().enumerate() {
                *slot = dec.read_reg(start_reg.wrapping_add(i as u8));
            }
            return;
        }
        if !write.is_empty() {
            self.write(address, write);
            if self.latched_error.is_some() {
                return;
            }
        }
        // Codec (0x18) register readback is not modelled in slice 1 (documented in README).
        read.fill(0);
    }

    fn take_error(&mut self) -> Option<I2cError> {
        self.latched_error.take()
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum SimFlashError {
    OutOfBounds,
    Unaligned,
    NotErased,
    ProgramError,
}

/// Read-only shadow of flash state and bus-level counters so the scenario runner
/// can inspect `flash.bin` and `expect-flash` while `Port` owns `SimFlash`.
#[derive(Clone, Debug)]
pub struct FlashSnapshot {
    pub base: u32,
    pub storage_start: u32,
    pub storage_end: u32,
    pub bytes: Vec<u8>,
    pub erases: u64,
    pub programs: u64,
    pub errors: u64,
}

impl FlashSnapshot {
    pub fn save_area_bytes(&self) -> &[u8] {
        let off = (self.storage_start - self.base) as usize;
        let len = (self.storage_end - self.storage_start) as usize;
        &self.bytes[off..off + len]
    }
    pub fn slice(&self, address: u32, size: u32) -> Option<&[u8]> {
        let end = address.checked_add(size)?;
        if address < self.storage_start || end > self.storage_end {
            return None;
        }
        let off = (address - self.base) as usize;
        Some(&self.bytes[off..off + size as usize])
    }
}

/// `vna_hal::Flash` + `ProgramFlash` adapter backed by shared `flash.c`.
/// Enforces the exact board rules (`rust/boards/retained/peripherals.rs:216-243`):
/// atomic pre-check before writing any halfword, identical rewrite -> `Ok`,
/// any `old != 0xFFFF && old != new` (including `0x0000` over data) -> `NotErased`,
/// and no underflow panic on addresses below flash base (F5).
pub struct SimFlash {
    model: FlashModel,
    storage_start: u32,
    storage_end: u32,
    page_size: u32,
    snapshot: Rc<RefCell<FlashSnapshot>>,
}

impl SimFlash {
    pub fn for_board(board: &Capabilities) -> Self {
        let base = 0x0800_0000u32;
        let size = board.storage.flash_end - base;
        let page_size = vna_hal::board::Storage::PAGE_BYTES;
        let model = FlashModel::new(base, size, page_size);
        let snapshot = Rc::new(RefCell::new(FlashSnapshot {
            base,
            storage_start: board.storage.start,
            storage_end: board.storage.flash_end,
            bytes: model.bytes().to_vec(),
            erases: 0,
            programs: 0,
            errors: 0,
        }));
        Self {
            model,
            storage_start: board.storage.start,
            storage_end: board.storage.flash_end,
            page_size,
            snapshot,
        }
    }
    pub fn snapshot(&self) -> Rc<RefCell<FlashSnapshot>> {
        Rc::clone(&self.snapshot)
    }
    fn sync_snapshot_range(&self, address: u32, len: usize) {
        let mut s = self.snapshot.borrow_mut();
        let off = (address - self.model.base()) as usize;
        s.bytes[off..off + len].copy_from_slice(&self.model.bytes()[off..off + len]);
        s.erases = self.model.erases();
        s.programs = self.model.programs();
        s.errors = self.model.errors();
    }
    pub fn model(&self) -> &FlashModel {
        &self.model
    }
    pub fn model_mut(&mut self) -> &mut FlashModel {
        &mut self.model
    }
    pub fn save_area_bytes(&self) -> &[u8] {
        let off = (self.storage_start - self.model.base()) as usize;
        let len = (self.storage_end - self.storage_start) as usize;
        &self.model.bytes()[off..off + len]
    }
    fn slice_range(&self, address: u32, len: usize, lo: u32, hi: u32) -> Result<&[u8], SimFlashError> {
        let end_addr = address
            .checked_add(u32::try_from(len).map_err(|_| SimFlashError::OutOfBounds)?)
            .ok_or(SimFlashError::OutOfBounds)?;
        if address < lo || end_addr > hi {
            return Err(SimFlashError::OutOfBounds);
        }
        let off = (address - self.model.base()) as usize;
        Ok(&self.model.bytes()[off..off + len])
    }
}

impl Flash for SimFlash {
    type Error = SimFlashError;

    fn view(&self, address: u32, len: usize) -> Result<&[u8], Self::Error> {
        self.slice_range(address, len, self.storage_start, self.storage_end)
    }

    fn erase_page(&mut self, page_address: u32) -> Result<(), Self::Error> {
        if !page_address.is_multiple_of(self.page_size) {
            return Err(SimFlashError::Unaligned);
        }
        let end = page_address
            .checked_add(self.page_size)
            .ok_or(SimFlashError::OutOfBounds)?;
        if page_address < self.storage_start || end > self.storage_end {
            return Err(SimFlashError::OutOfBounds);
        }
        if self.model.erase_page(page_address) {
            self.sync_snapshot_range(page_address, self.page_size as usize);
            Ok(())
        } else {
            self.snapshot.borrow_mut().errors = self.model.errors();
            Err(SimFlashError::OutOfBounds)
        }
    }

    fn program(&mut self, address: u32, halfwords: &[u16]) -> Result<(), Self::Error> {
        if !address.is_multiple_of(2) {
            return Err(SimFlashError::Unaligned);
        }
        let byte_len = halfwords
            .len()
            .checked_mul(2)
            .and_then(|n| u32::try_from(n).ok())
            .ok_or(SimFlashError::OutOfBounds)?;
        let before = self.slice_range(address, byte_len as usize, self.storage_start, self.storage_end)?;
        // Atomic board pre-check (peripherals.rs:229-235): validate every halfword
        // before mutating flash so a failing call writes nothing.
        let mut need_write = Vec::with_capacity(halfwords.len());
        for (old_bytes, &new_word) in before.chunks_exact(2).zip(halfwords) {
            let old = u16::from_le_bytes([old_bytes[0], old_bytes[1]]);
            if old != 0xFFFF && old != new_word {
                return Err(SimFlashError::NotErased);
            }
            need_write.push(old == 0xFFFF);
        }
        // Program contiguous runs of erased halfwords; identical rewrites stay no-ops.
        let mut i = 0usize;
        while i < halfwords.len() {
            if !need_write[i] {
                i += 1;
                continue;
            }
            let start = i;
            while i < halfwords.len() && need_write[i] {
                i += 1;
            }
            let run_addr = address + (start as u32) * 2;
            if !self.model.program(run_addr, &halfwords[start..i]) {
                self.sync_snapshot_range(address, byte_len as usize);
                return Err(SimFlashError::ProgramError);
            }
        }
        self.sync_snapshot_range(address, byte_len as usize);
        Ok(())
    }
}

impl ProgramFlash for SimFlash {
    fn program_view(&self, address: u32, len: usize) -> Result<&[u8], Self::Error> {
        let base = self.model.base();
        self.slice_range(address, len, base, base + self.model.size())
    }
}

/// `vna_hal::Cdc` adapter backed by shared `cdc_pipe.c` with stall, reconfig,
/// scriptable prefix chunking (F6), and immediate console-cap abort (F3).
pub struct SimCdc {
    pipe: Rc<RefCell<CdcPipeModel>>,
    clock: Rc<SimClock>,
    connected: bool,
    generation: u32,
    stalled: bool,
    max_write_chunk: Option<usize>,
}

impl SimCdc {
    pub fn new(pipe: Rc<RefCell<CdcPipeModel>>, clock: Rc<SimClock>) -> Self {
        Self {
            pipe,
            clock,
            connected: true,
            generation: 1,
            stalled: false,
            max_write_chunk: None,
        }
    }
    pub fn set_max_write_chunk(&mut self, max_chunk: Option<usize>) {
        self.max_write_chunk = max_chunk;
    }
    pub fn set_connected(&mut self, connected: bool) {
        if self.connected != connected {
            self.connected = connected;
            self.generation = self.generation.wrapping_add(1);
            if !connected {
                self.pipe.borrow_mut().rx_reset();
            }
        }
    }
    pub fn set_stalled(&mut self, stalled: bool) {
        self.stalled = stalled;
    }
    pub fn reconfigure(&mut self) {
        self.generation = self.generation.wrapping_add(1);
        self.pipe.borrow_mut().rx_reset();
    }
}

impl Cdc for SimCdc {
    fn reset(&mut self, enabled: bool) {
        self.connected = enabled;
        self.generation = self.generation.wrapping_add(1);
        self.pipe.borrow_mut().rx_reset();
    }
    fn connected(&self) -> bool {
        self.connected
    }
    fn generation(&self) -> u32 {
        self.generation
    }
    fn read(&mut self, dst: &mut [u8]) -> usize {
        if !self.connected || dst.is_empty() {
            return 0;
        }
        self.pipe.borrow_mut().device_read(dst)
    }
    fn write(&mut self, src: &[u8], timeout: Ticks) -> usize {
        if !self.connected || src.is_empty() {
            return 0;
        }
        if self.stalled {
            if timeout.0 > 0 {
                self.clock.delay(timeout);
            }
            return 0;
        }
        let n = match self.max_write_chunk {
            Some(lim) if lim > 0 => src.len().min(lim),
            _ => src.len(),
        };
        if let Err(err) = self.pipe.borrow_mut().device_write(&src[..n]) {
            abort_sim(err);
        }
        n
    }
}

/// Minimal `vna_hal::Uart` adapter backed by a separate `CdcPipeModel` (USART console)
/// with scriptable prefix chunking (F6) and immediate cap abort (F3).
pub struct SimUart {
    pipe: Rc<RefCell<CdcPipeModel>>,
    baud: u32,
    max_write_chunk: Option<usize>,
}

impl SimUart {
    pub fn new(pipe: Rc<RefCell<CdcPipeModel>>) -> Self {
        Self { pipe, baud: 115_200, max_write_chunk: None }
    }
    pub fn set_max_write_chunk(&mut self, max_chunk: Option<usize>) {
        self.max_write_chunk = max_chunk;
    }
    pub fn baud(&self) -> u32 {
        self.baud
    }
}

impl Uart for SimUart {
    type Error = ();
    fn reset(&mut self) {
        self.pipe.borrow_mut().rx_reset();
    }
    fn set_baud(&mut self, baud: u32) -> Result<(), Self::Error> {
        if baud == 0 {
            return Err(());
        }
        self.baud = baud;
        Ok(())
    }
    fn read(&mut self, dst: &mut [u8], _timeout: Ticks) -> usize {
        self.pipe.borrow_mut().device_read(dst)
    }
    fn write(&mut self, src: &[u8], _timeout: Ticks) -> usize {
        if src.is_empty() {
            return 0;
        }
        let n = match self.max_write_chunk {
            Some(lim) if lim > 0 => src.len().min(lim),
            _ => src.len(),
        };
        if let Err(err) = self.pipe.borrow_mut().device_write(&src[..n]) {
            abort_sim(err);
        }
        n
    }
}

/// Periodic 192 kHz / 48-frame (250 us) audio DMA interrupt source fed by shared
/// `tone_dut.c`, driven strictly from I2C codec routing and `si5351_decode`.
///
/// F4 contract: emits silence (all zeros) when Si5351 outputs are disabled,
/// unlocked, `|IF| < 1 Hz`, or `|IF| >= fs/2`; preserves IF sign (`LO < RF`
/// conjugates relative signal phase vs `LO > RF`).
pub struct SimAudioSource<S: AudioBlockSink> {
    dut: ToneDutModel,
    i2c: Rc<RefCell<I2cBusModel>>,
    si5351: Rc<RefCell<Si5351Decode>>,
    sink: S,
    fs_hz: u32,
    next_us: Option<u64>,
    sample_index: u64,
    sequence: u32,
}

impl<S: AudioBlockSink> SimAudioSource<S> {
    pub fn new(
        dut: ToneDutModel,
        i2c: Rc<RefCell<I2cBusModel>>,
        si5351: Rc<RefCell<Si5351Decode>>,
        sink: S,
    ) -> Self {
        Self {
            dut,
            i2c,
            si5351,
            sink,
            fs_hz: 192_000,
            next_us: Some(AUDIO_BLOCK_US),
            sample_index: 0,
            sequence: 0,
        }
    }
    pub fn sink(&self) -> &S {
        &self.sink
    }
    pub fn blocks_dispatched(&self) -> u64 {
        u64::from(self.sequence)
    }
    pub fn set_enabled(&mut self, enabled: bool, now_us: u64) {
        self.next_us = if enabled { Some(now_us.saturating_add(AUDIO_BLOCK_US)) } else { None };
    }
}

impl<S: AudioBlockSink> InterruptSource for SimAudioSource<S> {
    fn next_us(&self) -> Option<u64> {
        self.next_us
    }
    fn dispatch(&mut self, _now: Ticks) {
        let Some(at) = self.next_us else { return };
        self.next_us = Some(at.saturating_add(AUDIO_BLOCK_US));
        let input = self.i2c.borrow().codec_input();
        let vna = self.si5351.borrow().vna();
        let mut block: AudioBlock = [[0; 2]; AUDIO_FRAMES];
        let abs_if = vna.if_hz.abs();
        if vna.valid && vna.if_num != 0 && abs_if >= 1.0 && abs_if < (self.fs_hz as f64) * 0.5 {
            let f_if_u32 = abs_if.round() as u32;
            // Real mixing with negative IF (LO < RF) yields cos(-w*n + phi) = cos(w*n - phi),
            // conjugating the DUT phase phi = -f_rf / (1 or 2 MHz). Negating f_rf preserves
            // exact sign sensitivity through shared `tone_dut_fill` until `tone_dut_fill_exact`
            // lands in T12a's follow-up.
            let signed_rf = if vna.if_num < 0 { -vna.rf_hz } else { vna.rf_hz };
            self.dut.fill(&mut block, input, signed_rf, f_if_u32, self.fs_hz, self.sample_index);
        }
        self.sample_index = self.sample_index.saturating_add(AUDIO_FRAMES as u64);
        self.sequence = self.sequence.wrapping_add(1);
        self.sink.samples(self.sequence, false, &block);
    }
}

/// `vna_hal::SystemControl` enforcing the board-bounded 1 ms `wait_for_interrupt`
/// rule (advance to earliest scheduled source if <= now + 1 ms, else advance 1 ms)
/// and immediately aborting via `SimAbort` when any hard cap triggers (F3).
pub struct BoundedSystem {
    clock: Rc<SimClock>,
    scheduler: Rc<RefCell<SimScheduler>>,
    uid: [u32; 3],
}

impl BoundedSystem {
    pub fn new(
        clock: Rc<SimClock>,
        scheduler: Rc<RefCell<SimScheduler>>,
        uid: [u32; 3],
    ) -> Self {
        clock.attach_scheduler(Rc::clone(&scheduler));
        Self { clock, scheduler, uid }
    }
    pub fn reset_directive_budget(&mut self) {
        self.scheduler.borrow_mut().reset_directive_budget();
    }
    pub fn total_interrupts(&self) -> u64 {
        self.scheduler.borrow().total_interrupts()
    }
}

impl SystemControl for BoundedSystem {
    fn unique_id(&self) -> [u32; 3] {
        self.uid
    }
    fn reset(&mut self) -> ! {
        std::panic::panic_any(SimExit::Reset)
    }
    fn enter_dfu(&mut self) -> ! {
        std::panic::panic_any(SimExit::Dfu)
    }
    fn idle(&mut self) {
        let end_us = self.clock.now_us().saturating_add(WFI_BOUND_US);
        self.clock.dispatch_until(end_us);
    }
    fn wait_for_interrupt(&mut self) {
        let cur = self.clock.now_us();
        let gate = self.clock.time_gate();
        let deadline = gate.as_ref().and_then(|g| g.deadline_us());
        if let (Some(g), Some(d)) = (&gate, deadline) {
            if d <= cur {
                g.on_deadline(cur);
                return;
            }
        }
        let mut bound_us = cur.saturating_add(WFI_BOUND_US);
        if let Some(d) = deadline {
            if d < bound_us {
                bound_us = d;
            }
        }
        let next = {
            let mut sched = self.scheduler.borrow_mut();
            match sched.next_source() {
                Some((at_us, src)) if at_us <= bound_us => {
                    self.clock.advance_to_us(at_us);
                    sched.charge_interrupt();
                    Some((at_us, src))
                }
                _ => None,
            }
        };
        if let Some((at_us, src)) = next {
            let now = self.clock.now();
            src.borrow_mut().dispatch(now);
            if let (Some(g), Some(d)) = (&gate, deadline) {
                if at_us == d {
                    g.on_deadline(at_us);
                }
            }
        } else {
            self.clock.advance_to_us(bound_us);
            if let (Some(g), Some(d)) = (&gate, deadline) {
                if bound_us == d {
                    g.on_deadline(bound_us);
                }
            }
        }
    }
}

/// Idle input-edge adapter (slice 1 stub; slice 2 binds shared `inputs.c`).
#[derive(Default)]
pub struct SimInputs {
    queue: std::collections::VecDeque<EdgeEvent<u8>>,
}

impl SimInputs {
    pub fn push(&mut self, ev: EdgeEvent<u8>) {
        self.queue.push_back(ev);
    }
}

impl InputEdges for SimInputs {
    type Input = u8;
    fn pending(&self) -> bool {
        !self.queue.is_empty()
    }
    fn poll(&mut self) -> Option<EdgeEvent<Self::Input>> {
        self.queue.pop_front()
    }
}

pub struct SimAdc {
    pub vbat_mv: Option<i16>,
    pub touch_watchdog: bool,
}

impl Default for SimAdc {
    fn default() -> Self {
        Self { vbat_mv: Some(4100), touch_watchdog: false }
    }
}

impl Adc for SimAdc {
    type Channel = u8;
    fn vbat(&mut self) -> Option<i16> {
        self.vbat_mv
    }
    fn sample(&mut self, _channel: Self::Channel) -> u16 {
        0
    }
}

impl AdcWatchdog for SimAdc {
    fn set_touch_watchdog(&mut self, enabled: bool) {
        self.touch_watchdog = enabled;
    }
}

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub struct DacSnapshot {
    pub last_channel: Option<u8>,
    pub last_code: u16,
    pub writes: u64,
}

#[derive(Default)]
pub struct SimDac {
    pub last_code: u16,
    snapshot: Option<Rc<Cell<DacSnapshot>>>,
}

impl SimDac {
    pub fn with_snapshot(snapshot: Rc<Cell<DacSnapshot>>) -> Self {
        Self { last_code: 0, snapshot: Some(snapshot) }
    }
}

impl Dac for SimDac {
    type Channel = u8;
    fn write(&mut self, channel: Self::Channel, code: u16) {
        let masked = code & 0x0FFF;
        self.last_code = masked;
        if let Some(snap) = &self.snapshot {
            let mut s = snap.get();
            s.last_channel = Some(channel);
            s.last_code = masked;
            s.writes = s.writes.saturating_add(1);
            snap.set(s);
        }
    }
}

pub struct SimRtc {
    pub calendar: Calendar,
    raw: Option<vna_hal::RtcRegisters>,
    pub trim_ppm: f32,
    pub output_512hz: bool,
    pub backup: [u32; 5],
}

impl Default for SimRtc {
    fn default() -> Self {
        Self {
            calendar: Calendar { year: 2026, month: 12, day: 8, hour: 12, minute: 0, second: 0 },
            trim_ppm: 0.0,
            output_512hz: false,
            backup: [0; 5],
            raw: None,
        }
    }
}

impl Rtc for SimRtc {
    type Error = ();
    fn read(&self) -> Result<Calendar, Self::Error> {
        Ok(self.calendar)
    }
    fn set(&mut self, time: Calendar) -> Result<(), Self::Error> {
        self.raw = None;
        self.calendar = time;
        Ok(())
    }
}

impl RtcControl for SimRtc {
    fn read_bcd(&self) -> vna_hal::RtcRegisters {
        // The public calendar also allows a fixture to set civil time directly.
        self.raw.filter(|raw| raw.calendar() == self.calendar)
            .or_else(|| vna_hal::RtcRegisters::from_calendar(self.calendar))
            .unwrap_or_default()
    }
    fn write_bcd(&mut self, date: u32, time: u32) -> bool {
        let raw = vna_hal::RtcRegisters::masked(date, time);
        self.calendar = raw.calendar();
        self.raw = Some(raw);
        true
    }
    fn trim_ppm(&self) -> f32 {
        self.trim_ppm
    }
    fn set_trim_ppm(&mut self, ppm: f32) -> Result<(), Self::Error> {
        self.trim_ppm = ppm;
        Ok(())
    }
    fn output_512hz(&self) -> bool {
        self.output_512hz
    }
    fn set_output_512hz(&mut self, enabled: bool) {
        self.output_512hz = enabled;
    }
    fn backup_word(&self, index: u8) -> Result<u32, Self::Error> {
        self.backup.get(usize::from(index)).copied().ok_or(())
    }
    fn set_backup_word(&mut self, index: u8, word: u32) -> Result<(), Self::Error> {
        *self.backup.get_mut(usize::from(index)).ok_or(())? = word;
        Ok(())
    }
}
