//! `vna-hal` trait adapters backed by the shared plain-C bus models and `vna-sim`.

use std::cell::{Cell, RefCell};
use std::rc::Rc;

use vna_hal::board::Capabilities;
use vna_hal::{
    AUDIO_FRAMES, Adc, AdcWatchdog, Address7, AudioBlock, AudioBlockSink, Calendar, Cdc, Dac,
    EdgeEvent, Flash, GpioPin, I2c, I2cError, InputEdges, Monotonic, PinMode, ProgramFlash, Rtc,
    RtcControl, SpiBus, SpiMode, SpiTransaction, SystemControl, Ticks, Uart,
};
use vna_sim::{InterruptSource, SimExit, VirtualClock};

use crate::ffi::{CdcPipeModel, FlashModel, I2cBusModel, LcdModel, Si5351Decode, ToneDutModel};
use crate::limits::{AUDIO_BLOCK_US, LimitExceeded, SimLimits, WFI_BOUND_US};

/// Monotonic 64-bit microsecond clock paired with `vna_sim::VirtualClock`.
#[derive(Default)]
pub struct SimClock {
    inner: VirtualClock,
    us: Cell<u64>,
}

impl SimClock {
    pub fn virtual_clock(&self) -> &VirtualClock {
        &self.inner
    }
    pub fn now_us(&self) -> u64 {
        let vt_us = u64::from(self.inner.now().0) * 10;
        let cur = self.us.get();
        let cur_mod = (cur / 10) & 0xFFFF_FFFF;
        let delta_ticks = ((vt_us / 10).wrapping_sub(cur_mod)) & 0xFFFF_FFFF;
        let updated = cur.saturating_add(delta_ticks * 10);
        self.us.set(updated);
        updated
    }
    pub fn now_ticks64(&self) -> u64 {
        self.now_us() / 10
    }
    pub fn advance_to_us(&self, target_us: u64) {
        let cur = self.now_us();
        if target_us > cur {
            self.us.set(target_us);
            self.inner.advance_to(target_us);
        }
    }
}

impl Monotonic for SimClock {
    fn now(&self) -> Ticks {
        self.inner.now()
    }
    fn delay(&self, duration: Ticks) {
        let cur = self.now_us();
        self.inner.delay(duration);
        self.us.set(cur.saturating_add(u64::from(duration.0) * 10));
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
            Err(_) => {
                self.bus.fault = true;
                0xFF
            }
        }
    }
}

impl Drop for SimDisplayTx<'_> {
    fn drop(&mut self) {
        if self.is_display() && self.bus.lcd.borrow_mut().deselect().is_err() {
            self.bus.fault = true;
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
            let _ = self.lcd.borrow_mut().reset();
        }
        self.high = high;
    }
    fn is_high(&self) -> bool {
        self.high
    }
}

/// `vna_hal::I2c` adapter backed by shared `i2c_bus` + `si5351_decode`.
pub struct SimI2c {
    bus: Rc<RefCell<I2cBusModel>>,
    si5351: Rc<RefCell<Si5351Decode>>,
    clock: Rc<SimClock>,
    latched_error: Option<I2cError>,
    injected_error: Option<I2cError>,
}

impl SimI2c {
    pub fn new(
        bus: Rc<RefCell<I2cBusModel>>,
        si5351: Rc<RefCell<Si5351Decode>>,
        clock: Rc<SimClock>,
    ) -> Self {
        Self { bus, si5351, clock, latched_error: None, injected_error: None }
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
        let tick = self.clock.now_ticks64();
        if self.bus.borrow_mut().write(tick, addr, bytes).is_err() {
            self.latched_error = Some(I2cError::Bus);
            return;
        }
        if addr == 0x60 {
            self.si5351.borrow_mut().write(bytes);
        }
    }

    fn write_read(&mut self, address: Address7, write: &[u8], read: &mut [u8]) {
        if self.latched_error.is_some() {
            return;
        }
        if !write.is_empty() {
            self.write(address, write);
            if self.latched_error.is_some() {
                return;
            }
        }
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
    ProgramError,
    TraceLimit,
}

/// `vna_hal::Flash` + `ProgramFlash` adapter backed by shared `flash.c`.
pub struct SimFlash {
    model: FlashModel,
    clock: Rc<SimClock>,
    storage_start: u32,
    storage_end: u32,
    page_size: u32,
}

impl SimFlash {
    pub fn for_board(board: &Capabilities, clock: Rc<SimClock>, max_trace_bytes: usize) -> Self {
        let base = 0x0800_0000u32;
        let size = board.storage.flash_end - base;
        let page_size = vna_hal::board::Storage::PAGE_BYTES;
        Self {
            model: FlashModel::new(base, size, page_size, max_trace_bytes),
            clock,
            storage_start: board.storage.start,
            storage_end: board.storage.flash_end,
            page_size,
        }
    }
    pub fn model(&self) -> &FlashModel {
        &self.model
    }
    pub fn model_mut(&mut self) -> &mut FlashModel {
        &mut self.model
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
        if (page_address - self.model.base()) % self.page_size != 0 {
            return Err(SimFlashError::Unaligned);
        }
        if page_address < self.storage_start
            || page_address.saturating_add(self.page_size) > self.storage_end
        {
            return Err(SimFlashError::OutOfBounds);
        }
        let tick = self.clock.now_ticks64();
        match self.model.erase_page(tick, page_address) {
            Ok(true) => Ok(()),
            Ok(false) => Err(SimFlashError::OutOfBounds),
            Err(_) => Err(SimFlashError::TraceLimit),
        }
    }

    fn program(&mut self, address: u32, halfwords: &[u16]) -> Result<(), Self::Error> {
        if address & 1 != 0 {
            return Err(SimFlashError::Unaligned);
        }
        let byte_len = halfwords
            .len()
            .checked_mul(2)
            .and_then(|n| u32::try_from(n).ok())
            .ok_or(SimFlashError::OutOfBounds)?;
        let end = address.checked_add(byte_len).ok_or(SimFlashError::OutOfBounds)?;
        if address < self.storage_start || end > self.storage_end {
            return Err(SimFlashError::OutOfBounds);
        }
        let tick = self.clock.now_ticks64();
        match self.model.program(tick, address, halfwords) {
            Ok(true) => Ok(()),
            Ok(false) => Err(SimFlashError::ProgramError),
            Err(_) => Err(SimFlashError::TraceLimit),
        }
    }
}

impl ProgramFlash for SimFlash {
    fn program_view(&self, address: u32, len: usize) -> Result<&[u8], Self::Error> {
        let base = self.model.base();
        self.slice_range(address, len, base, base + self.model.size())
    }
}

/// `vna_hal::Cdc` adapter backed by shared `cdc_pipe.c` with stall/reconfig support.
pub struct SimCdc {
    pipe: Rc<RefCell<CdcPipeModel>>,
    clock: Rc<SimClock>,
    connected: bool,
    generation: u32,
    stalled: bool,
}

impl SimCdc {
    pub fn new(pipe: Rc<RefCell<CdcPipeModel>>, clock: Rc<SimClock>) -> Self {
        Self { pipe, clock, connected: true, generation: 1, stalled: false }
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
        if self.pipe.borrow_mut().device_write(src).is_err() {
            return 0;
        }
        src.len()
    }
}

/// Minimal `vna_hal::Uart` adapter backed by a separate `CdcPipeModel` (USART console).
pub struct SimUart {
    pipe: Rc<RefCell<CdcPipeModel>>,
    baud: u32,
}

impl SimUart {
    pub fn new(pipe: Rc<RefCell<CdcPipeModel>>) -> Self {
        Self { pipe, baud: 115_200 }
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
        if self.pipe.borrow_mut().device_write(src).is_err() {
            0
        } else {
            src.len()
        }
    }
}

/// Periodic 192 kHz / 48-frame (250 us) audio DMA interrupt source fed by shared
/// `tone_dut.c`, driven strictly from I2C codec routing and `si5351_decode`.
pub struct SimAudioSource<S: AudioBlockSink> {
    dut: ToneDutModel,
    i2c: Rc<RefCell<I2cBusModel>>,
    si5351: Rc<RefCell<Si5351Decode>>,
    sink: S,
    fs_hz: u32,
    fallback_if_hz: u32,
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
            fallback_if_hz: 12_000,
            next_us: Some(AUDIO_BLOCK_US),
            sample_index: 0,
            sequence: 0,
        }
    }
    pub fn sink(&self) -> &S {
        &self.sink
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
        let (f_rf, f_if) = if vna.valid {
            let if_hz = vna.if_hz.abs().round();
            let if_u32 = if if_hz >= 1.0 && if_hz < (self.fs_hz as f64) {
                if_hz as u32
            } else {
                self.fallback_if_hz
            };
            (vna.rf_hz, if_u32)
        } else {
            (0.0, self.fallback_if_hz)
        };
        let mut block: AudioBlock = [[0; 2]; AUDIO_FRAMES];
        self.dut.fill(&mut block, input, f_rf, f_if, self.fs_hz, self.sample_index);
        self.sample_index = self.sample_index.saturating_add(AUDIO_FRAMES as u64);
        self.sequence = self.sequence.wrapping_add(1);
        self.sink.samples(self.sequence, false, &block);
    }
}

/// `vna_hal::SystemControl` enforcing the board-bounded 1 ms `wait_for_interrupt`
/// rule (advance to earliest scheduled source if <= now + 1 ms, else advance 1 ms)
/// and hard interrupt / virtual-time caps.
pub struct BoundedSystem<'a> {
    clock: Rc<SimClock>,
    sources: Vec<&'a mut dyn InterruptSource>,
    uid: [u32; 3],
    limits: SimLimits,
    directive_interrupts: u64,
    total_interrupts: u64,
    limit_hit: Option<LimitExceeded>,
}

impl<'a> BoundedSystem<'a> {
    pub fn new(
        clock: Rc<SimClock>,
        sources: Vec<&'a mut dyn InterruptSource>,
        uid: [u32; 3],
        limits: SimLimits,
    ) -> Self {
        Self {
            clock,
            sources,
            uid,
            limits,
            directive_interrupts: 0,
            total_interrupts: 0,
            limit_hit: None,
        }
    }
    pub fn reset_directive_budget(&mut self) {
        self.directive_interrupts = 0;
    }
    pub fn total_interrupts(&self) -> u64 {
        self.total_interrupts
    }
    pub fn limit_error(&self) -> Option<&LimitExceeded> {
        self.limit_hit.as_ref()
    }
    fn next_source(&self) -> Option<(u64, usize)> {
        self.sources
            .iter()
            .enumerate()
            .filter_map(|(i, s)| Some((s.next_us()?, i)))
            .min()
    }
    fn check_time_cap(&mut self, target_us: u64) -> bool {
        let ticks = target_us / 10;
        if ticks > self.limits.max_virtual_ticks {
            self.limit_hit = Some(LimitExceeded::VirtualTicks {
                ticks,
                cap: self.limits.max_virtual_ticks,
            });
            return false;
        }
        true
    }
    fn dispatch_source(&mut self, at_us: u64, idx: usize) -> bool {
        if !self.check_time_cap(at_us) {
            return false;
        }
        self.directive_interrupts += 1;
        if self.directive_interrupts > self.limits.max_interrupts_per_directive {
            self.limit_hit = Some(LimitExceeded::Interrupts {
                count: self.directive_interrupts,
                cap: self.limits.max_interrupts_per_directive,
            });
            return false;
        }
        self.total_interrupts += 1;
        self.clock.advance_to_us(at_us);
        let now = self.clock.now();
        self.sources[idx].dispatch(now);
        true
    }
}

impl SystemControl for BoundedSystem<'_> {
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
        if self.limit_hit.is_some() {
            return;
        }
        let end_us = self.clock.now_us().saturating_add(WFI_BOUND_US);
        while let Some((us, idx)) = self.next_source() {
            if us > end_us {
                break;
            }
            if !self.dispatch_source(us, idx) {
                return;
            }
        }
        if self.check_time_cap(end_us) {
            self.clock.advance_to_us(end_us);
        }
    }
    fn wait_for_interrupt(&mut self) {
        if self.limit_hit.is_some() {
            return;
        }
        let bound_us = self.clock.now_us().saturating_add(WFI_BOUND_US);
        if let Some((us, idx)) = self.next_source()
            && us <= bound_us
        {
            let _ = self.dispatch_source(us, idx);
        } else if self.check_time_cap(bound_us) {
            self.clock.advance_to_us(bound_us);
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

#[derive(Default)]
pub struct SimDac {
    pub last_code: u16,
}

impl Dac for SimDac {
    type Channel = u8;
    fn write(&mut self, _channel: Self::Channel, code: u16) {
        self.last_code = code & 0x0FFF;
    }
}

pub struct SimRtc {
    pub calendar: Calendar,
    pub trim_ppm: f32,
    pub output_512hz: bool,
    pub backup: [u32; 5],
}

impl Default for SimRtc {
    fn default() -> Self {
        Self {
            calendar: Calendar { year: 2026, month: 1, day: 1, hour: 0, minute: 0, second: 0 },
            trim_ppm: 0.0,
            output_512hz: false,
            backup: [0; 5],
        }
    }
}

impl Rtc for SimRtc {
    type Error = ();
    fn read(&self) -> Result<Calendar, Self::Error> {
        Ok(self.calendar)
    }
    fn set(&mut self, time: Calendar) -> Result<(), Self::Error> {
        self.calendar = time;
        Ok(())
    }
}

impl RtcControl for SimRtc {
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
