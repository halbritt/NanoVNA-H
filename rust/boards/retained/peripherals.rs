use super::{BoardClock, Error, capabilities};
use core::cell::RefCell;
use core::ops::Range;
use critical_section::Mutex;
use vna_hal::*;

unsafe extern "C" {
    #[cfg(all(board_h4, feature = "instrument"))]
    fn vna_i2c_initial_timing();
    fn vna_i2c_working_timing();
    fn vna_i2c_transfer(addr: u8, tx: *const u8, wn: usize, rx: *mut u8, rn: usize) -> u8;
    fn vna_gpio_mode(id: u8, mode: u8);
    fn vna_gpio_set(id: u8, high: bool);
    fn vna_gpio_get(id: u8) -> bool;
    fn vna_adc_sample(channel: u8) -> u16;
    fn vna_watchdog(enabled: bool);
    fn vna_dac(channel: u8, value: u16);
    fn vna_usb_reset(enabled: bool);
    fn vna_uart_reset();
    fn adc_vbat_read() -> i16;
    pub(super) fn vna_cdc_connected() -> bool;
    pub(super) fn vna_usb_generation() -> u32;
    fn vna_stream_read(uart: bool, dst: *mut u8, len: usize, timeout_ticks: u32) -> usize;
    pub(super) fn vna_stream_write(
        uart: bool,
        src: *const u8,
        len: usize,
        timeout_ticks: u32,
    ) -> usize;
    #[cfg(all(feature = "instrument", not(f072_headless)))]
    pub(super) fn vna_uart_display_write(src: *const u8, len: usize) -> usize;
    fn vna_uart_baud(baud: u32);
    fn vna_uart_clock() -> u32;
    fn flash_erase_pages(address: u32, count: u32) -> i32;
    fn vna_flash_program(address: u32, data: *const u16, count: usize) -> bool;
    fn rtc_get_tr_bin() -> u32;
    fn rtc_get_dr_bin() -> u32;
    fn vna_rtc_read_bcd() -> u64;
    fn vna_rtc_write_bcd(date: u32, time: u32) -> bool;
    fn rtc_get_cal() -> f32;
    fn vna_rtc_trim(ppm: f32) -> bool;
    fn vna_rtc_output() -> bool;
    fn vna_rtc_set_output(on: bool);
    fn vna_rtc_backup(index: u8) -> u32;
    fn vna_rtc_save(index: u8, word: u32);
    fn vna_reset() -> !;
    fn vna_dfu() -> !;
    fn vna_wait_for_interrupt();
}

pub struct I2cPort {
    error: Option<I2cError>,
}
impl I2cPort {
    #[cfg(all(board_h4, feature = "instrument"))]
    pub fn use_initial_timing(&mut self) {
        unsafe { vna_i2c_initial_timing() }
    }

    /// Switch from initialization timing to the board's working timing after codec setup.
    pub fn use_working_timing(&mut self) {
        unsafe { vna_i2c_working_timing() }
    }

    pub(super) const fn new() -> Self {
        Self { error: None }
    }
}
impl I2c for I2cPort {
    fn rfdbg_mcu(&self) -> RfdbgMcu {
        #[cfg(board_h4)]
        {
            // STM32F303 I2C1 (0x4000_5400, ISR +0x18, TIMINGR
            // +0x10), RCC CFGR3 and GPIOB, plain reads only; the
            // F072 build never calls this (`rf_debug` is H4-only).
            let rd = |address: usize| unsafe { (address as *const u32).read_volatile() };
            RfdbgMcu {
                isr: rd(0x4000_5418),
                cr1: rd(0x4000_5400),
                timingr: rd(0x4000_5410),
                cfgr3: rd(0x4002_1030),
                gpiob_idr: rd(0x4800_0410),
                gpiob_moder: rd(0x4800_0400),
                gpiob_afrh: rd(0x4800_0424),
            }
        }
        #[cfg(not(board_h4))]
        RfdbgMcu::default()
    }
    fn write(&mut self, addr: Address7, bytes: &[u8]) {
        self.write_read(addr, bytes, &mut []);
    }
    fn write_read(&mut self, addr: Address7, write: &[u8], read: &mut [u8]) {
        if self.error.is_some() {
            return;
        }
        // Both slices stay borrowed through STOP or peripheral recovery.
        self.error = match unsafe {
            vna_i2c_transfer(
                addr.get(),
                write.as_ptr(),
                write.len(),
                read.as_mut_ptr(),
                read.len(),
            )
        } {
            0 => None,
            1 => Some(I2cError::Nack),
            2 => Some(I2cError::Timeout),
            _ => Some(I2cError::Bus),
        };
    }
    fn take_error(&mut self) -> Option<I2cError> {
        self.error.take()
    }
}

pub struct Pin(u8);
pub struct Pins {
    pub touch_xp: Pin,
    pub touch_yp: Pin,
    pub touch_xn: Pin,
    pub touch_yn: Pin,
    pub lcd_reset: Pin,
    pub lcd_dc: Pin,
}
impl Pins {
    pub(super) const fn new() -> Self {
        Self {
            touch_xp: Pin(6),
            touch_yp: Pin(7),
            touch_xn: Pin(16),
            touch_yn: Pin(17),
            lcd_reset: Pin(15),
            lcd_dc: Pin(23),
        }
    }
}
impl GpioPin for Pin {
    fn configure(&mut self, mode: PinMode) {
        let bits = match mode {
            PinMode::Analog => 0,
            PinMode::Input => 1,
            PinMode::InputPullUp => 2,
            PinMode::InputPullDown => 3,
            PinMode::OutputLow => 4,
            PinMode::OutputHigh => 5,
        };
        unsafe { vna_gpio_mode(self.0, bits) };
    }
    fn set_high(&mut self, high: bool) {
        unsafe { vna_gpio_set(self.0, high) };
    }
    fn is_high(&self) -> bool {
        unsafe { vna_gpio_get(self.0) }
    }
}

pub struct Analog(pub(super) ());
#[derive(Clone, Copy)]
pub enum AdcChannel {
    TouchX,
    TouchY,
}
impl Adc for Analog {
    fn vbat(&mut self) -> Option<i16> {
        let mv = unsafe { adc_vbat_read() };
        (mv != -1).then_some(mv)
    }
    type Channel = AdcChannel;
    fn sample(&mut self, channel: AdcChannel) -> u16 {
        unsafe { vna_adc_sample(channel as u8) }
    }
}
impl AdcWatchdog for Analog {
    fn set_touch_watchdog(&mut self, enabled: bool) {
        unsafe { vna_watchdog(enabled) };
    }
}
pub struct DacPort(pub(super) ());
#[derive(Clone, Copy)]
pub enum DacChannel {
    One = 1,
    Two,
}
impl Dac for DacPort {
    type Channel = DacChannel;
    fn write(&mut self, ch: DacChannel, code: u16) {
        unsafe { vna_dac(ch as u8, code & 0xfff) };
    }
}

pub struct Usb(pub(super) ());
pub struct Serial(pub(super) ());
impl Cdc for Usb {
    fn reset(&mut self, enabled: bool) {
        unsafe { vna_usb_reset(enabled) };
    }
    fn connected(&self) -> bool {
        unsafe { vna_cdc_connected() }
    }
    fn generation(&self) -> u32 {
        unsafe { vna_usb_generation() }
    }
    fn read(&mut self, dst: &mut [u8]) -> usize {
        unsafe { vna_stream_read(false, dst.as_mut_ptr(), dst.len(), 0) }
    }
    fn write(&mut self, src: &[u8], timeout: Ticks) -> usize {
        unsafe { vna_stream_write(false, src.as_ptr(), src.len(), timeout.0) }
    }
}
impl Uart for Serial {
    type Error = Error;
    fn reset(&mut self) {
        unsafe { vna_uart_reset() };
    }
    fn set_baud(&mut self, baud: u32) -> Result<(), Error> {
        if baud == 0 || !(16..=65535).contains(&(unsafe { vna_uart_clock() } / baud)) {
            return Err(Error::Range);
        }
        unsafe { vna_uart_baud(baud) };
        Ok(())
    }
    fn read(&mut self, dst: &mut [u8], timeout: Ticks) -> usize {
        unsafe { vna_stream_read(true, dst.as_mut_ptr(), dst.len(), timeout.0) }
    }
    fn write(&mut self, src: &[u8], timeout: Ticks) -> usize {
        unsafe { vna_stream_write(true, src.as_ptr(), src.len(), timeout.0) }
    }
}

pub struct FlashPort(pub(super) ());
impl FlashPort {
    fn bytes(&self, range: Range<u32>, address: u32, len: usize) -> Result<&[u8], Error> {
        let end = address
            .checked_add(u32::try_from(len).map_err(|_| Error::Range)?)
            .ok_or(Error::Range)?;
        if address < range.start || end > range.end {
            return Err(Error::Range);
        }
        // One handle implements both flash traits. Even a full-device dump
        // borrows the handle that is required mutably to program saved data.
        Ok(unsafe { core::slice::from_raw_parts(address as *const u8, len) })
    }
}
impl ProgramFlash for FlashPort {
    fn program_view(&self, address: u32, len: usize) -> Result<&[u8], Error> {
        self.bytes(0x08000000..capabilities().storage.flash_end, address, len)
    }
}
impl Flash for FlashPort {
    type Error = Error;
    fn view(&self, address: u32, len: usize) -> Result<&[u8], Error> {
        let s = capabilities().storage;
        self.bytes(s.start..s.flash_end, address, len)
    }
    fn erase_page(&mut self, addr: u32) -> Result<(), Error> {
        let size = board::Storage::PAGE_BYTES;
        if !addr.is_multiple_of(size) {
            return Err(Error::Range);
        }
        self.view(addr, size as usize)?;
        if unsafe { flash_erase_pages(addr, size) } == 0 {
            Ok(())
        } else {
            Err(Error::Peripheral)
        }
    }
    fn program(&mut self, addr: u32, words: &[u16]) -> Result<(), Error> {
        if !addr.is_multiple_of(2) {
            return Err(Error::Range);
        }
        let before = self.view(addr, core::mem::size_of_val(words))?;
        for (old, new) in before.chunks_exact(2).zip(words) {
            let old = u16::from_le_bytes([old[0], old[1]]);
            if old != 0xffff && old != *new {
                return Err(Error::NotErased);
            }
        }
        if unsafe { vna_flash_program(addr, words.as_ptr(), words.len()) } {
            Ok(())
        } else {
            Err(Error::Peripheral)
        }
    }
}

pub struct RtcPort(pub(super) ());
impl RtcPort {
    /// Date/time in the representation required by FatFs get_fattime.
    pub fn fat_timestamp(&self) -> u32 {
        unsafe extern "C" {
            fn rtc_get_FAT() -> u32;
        }
        unsafe { rtc_get_FAT() }
    }
}
fn valid(c: Calendar) -> bool {
    let days = match c.month {
        2 => {
            if c.year.is_multiple_of(4) {
                29
            } else {
                28
            }
        }
        4 | 6 | 9 | 11 => 30,
        1 | 3 | 5 | 7 | 8 | 10 | 12 => 31,
        _ => 0,
    };
    (2000..=2099).contains(&c.year)
        && c.day >= 1
        && c.day <= days
        && c.hour < 24
        && c.minute < 60
        && c.second < 60
}
impl Rtc for RtcPort {
    type Error = Error;
    fn read(&self) -> Result<Calendar, Error> {
        // TR latches the shadow date; keep the ordering required by hardware.h.
        let (t, d) = critical_section::with(|_| unsafe { (rtc_get_tr_bin(), rtc_get_dr_bin()) });
        let c = Calendar {
            year: 2000 + ((d >> 16) as u16),
            month: (d >> 8) as u8,
            day: d as u8,
            hour: (t >> 16) as u8,
            minute: (t >> 8) as u8,
            second: t as u8,
        };
        if valid(c) { Ok(c) } else { Err(Error::Range) }
    }
    fn set(&mut self, c: Calendar) -> Result<(), Error> {
        if !valid(c) {
            return Err(Error::Range);
        }
        let raw = vna_hal::RtcRegisters::from_calendar(c).ok_or(Error::Range)?;
        if self.write_bcd(raw.date, raw.time) {
            Ok(())
        } else {
            Err(Error::Busy)
        }
    }
}
impl RtcControl for RtcPort {
    fn read_bcd(&self) -> vna_hal::RtcRegisters {
        let raw = critical_section::with(|_| unsafe { vna_rtc_read_bcd() });
        vna_hal::RtcRegisters {
            date: raw as u32,
            time: (raw >> 32) as u32,
        }
    }
    fn write_bcd(&mut self, date: u32, time: u32) -> bool {
        unsafe { vna_rtc_write_bcd(date, time) }
    }
    fn trim_ppm(&self) -> f32 {
        unsafe { rtc_get_cal() }
    }
    fn set_trim_ppm(&mut self, ppm: f32) -> Result<(), Error> {
        if !(-487.32758..=488.28125).contains(&ppm) {
            return Err(Error::Range);
        }
        if unsafe { vna_rtc_trim(ppm) } {
            Ok(())
        } else {
            Err(Error::Busy)
        }
    }
    fn output_512hz(&self) -> bool {
        unsafe { vna_rtc_output() }
    }
    fn set_output_512hz(&mut self, enabled: bool) {
        unsafe { vna_rtc_set_output(enabled) }
    }
    fn backup_word(&self, index: u8) -> Result<u32, Error> {
        if index >= 5 {
            return Err(Error::Range);
        }
        Ok(unsafe { vna_rtc_backup(index) })
    }
    fn set_backup_word(&mut self, index: u8, word: u32) -> Result<(), Error> {
        if index >= 5 {
            return Err(Error::Range);
        }
        unsafe { vna_rtc_save(index, word) };
        Ok(())
    }
}

#[derive(Clone, Copy, Eq, PartialEq)]
pub enum Input {
    Lever1,
    Push,
    Lever2,
    Touch,
}
type Event = (Input, Edge, Ticks);
struct Queue {
    events: [Option<Event>; 4],
    head: usize,
    len: usize,
    lost: bool,
}
static EDGES: Mutex<RefCell<Queue>> = Mutex::new(RefCell::new(Queue {
    events: [None; 4],
    head: 0,
    len: 0,
    lost: false,
}));
pub(super) fn post(input: Input, edge: Edge) {
    let event = (input, edge, BoardClock.now());
    critical_section::with(|cs| {
        let mut q = EDGES.borrow_ref_mut(cs);
        if q.len == q.events.len() {
            q.lost = true;
            return;
        }
        let tail = (q.head + q.len) % q.events.len();
        q.events[tail] = Some(event);
        q.len += 1;
    });
}
pub struct Inputs(pub(super) ());
impl InputEdges for Inputs {
    type Input = Input;
    fn pending(&self) -> bool {
        critical_section::with(|cs| {
            let q = EDGES.borrow_ref(cs);
            q.lost || q.len != 0
        })
    }
    fn poll(&mut self) -> Option<EdgeEvent<Input>> {
        critical_section::with(|cs| {
            let mut q = EDGES.borrow_ref_mut(cs);
            if core::mem::take(&mut q.lost) {
                return Some(EdgeEvent::Overflow);
            }
            if q.len == 0 {
                return None;
            }
            let head = q.head;
            let event = q.events[head].take();
            q.head = (head + 1) % q.events.len();
            q.len -= 1;
            event.map(|(input, edge, at)| EdgeEvent::Edge { input, edge, at })
        })
    }
}
pub struct System(pub(super) ());
impl SystemControl for System {
    fn unique_id(&self) -> [u32; 3] {
        // Same STM32 factory UID base used by the retained USB serial string.
        let p = 0x1fff_f7ac as *const u32;
        core::array::from_fn(|i| unsafe { p.add(i).read_volatile() })
    }
    fn reset(&mut self) -> ! {
        unsafe { vna_reset() }
    }
    fn enter_dfu(&mut self) -> ! {
        unsafe { vna_dfu() }
    }
    fn idle(&mut self) {
        vna_core::idle(&BoardClock)
    }
    fn wait_for_interrupt(&mut self) {
        unsafe { vna_wait_for_interrupt() }
    }
    fn sleep_dma_ticks(&mut self, ticks: Ticks) {
        BoardClock.delay(ticks);
    }
}
