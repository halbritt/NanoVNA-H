use super::{BoardClock, Error, capabilities};
use core::cell::RefCell;
use core::ops::Range;
use critical_section::Mutex;
use vna_hal::*;

unsafe extern "C" {
    fn vna_i2c_transfer(addr: u8, tx: *const u8, wn: usize, rx: *mut u8, rn: usize) -> u8;
    fn vna_gpio_mode(id: u8, mode: u8);
    fn vna_gpio_set(id: u8, high: bool);
    fn vna_gpio_get(id: u8) -> bool;
    fn vna_adc_sample(channel: u8) -> i32;
    fn vna_watchdog(enabled: bool);
    fn vna_dac(channel: u8, value: u16);
    fn vna_usb_reset(enabled: bool);
    fn vna_uart_reset();
    fn adc_vbat_read() -> i16;
    fn vna_cdc_connected() -> bool;
    fn vna_cdc_write_ready() -> bool;
    fn vna_stream_read(uart: bool, dst: *mut u8, len: usize) -> usize;
    fn vna_stream_write(uart: bool, src: *const u8, len: usize, timeout_ticks: u32) -> usize;
    fn vna_uart_baud(baud: u32);
    fn vna_uart_clock() -> u32;
    fn flash_erase_pages(address: u32, count: u32) -> i32;
    fn vna_flash_program(address: u32, data: *const u16, count: usize) -> bool;
    fn rtc_get_tr_bin() -> u32;
    fn rtc_get_dr_bin() -> u32;
    fn rtc_set_time(date: u32, time: u32);
    fn rtc_get_cal() -> f32;
    fn vna_rtc_trim(ppm: f32) -> bool;
    fn vna_rtc_output() -> bool;
    fn vna_rtc_set_output(on: bool);
    fn vna_rtc_backup(index: u8) -> u32;
    fn vna_rtc_save(index: u8, word: u32);
    fn vna_reset() -> !;
    fn vna_dfu() -> !;
}

pub struct I2cPort(pub(super) ());
impl I2c for I2cPort {
    fn write(&mut self, addr: Address7, bytes: &[u8]) -> Result<(), I2cError> {
        self.write_read(addr, bytes, &mut [])
    }
    fn write_read(
        &mut self,
        addr: Address7,
        write: &[u8],
        read: &mut [u8],
    ) -> Result<(), I2cError> {
        // C finishes or resets the transfer before either slice borrow ends.
        match unsafe {
            vna_i2c_transfer(
                addr.get(),
                write.as_ptr(),
                write.len(),
                read.as_mut_ptr(),
                read.len(),
            )
        } {
            0 => Ok(()),
            1 => Err(I2cError::Nack),
            2 => Err(I2cError::Timeout),
            _ => Err(I2cError::Bus),
        }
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
    type Error = Error;
    fn configure(&mut self, mode: PinMode) -> Result<(), Error> {
        let bits = match mode {
            PinMode::Analog => 0,
            PinMode::Input => 1,
            PinMode::InputPullUp => 2,
            PinMode::InputPullDown => 3,
            PinMode::OutputLow => 4,
            PinMode::OutputHigh => 5,
        };
        unsafe { vna_gpio_mode(self.0, bits) };
        Ok(())
    }
    fn set_high(&mut self, high: bool) -> Result<(), Error> {
        unsafe { vna_gpio_set(self.0, high) };
        Ok(())
    }
    fn is_high(&self) -> Result<bool, Error> {
        Ok(unsafe { vna_gpio_get(self.0) })
    }
}

pub struct Analog(pub(super) ());
#[derive(Clone, Copy)]
pub enum AdcChannel {
    TouchX,
    TouchY,
    BatteryMillivolts,
}
impl Adc for Analog {
    fn vbat(&mut self) -> Option<i16> {
        let mv = unsafe { adc_vbat_read() };
        (mv != -1).then_some(mv)
    }
    type Channel = AdcChannel;
    type Error = Error;
    fn sample(&mut self, channel: AdcChannel) -> Result<u16, Error> {
        u16::try_from(unsafe { vna_adc_sample(channel as u8) }).map_err(|_| Error::Peripheral)
    }
}
impl AdcWatchdog for Analog {
    fn set_touch_watchdog(&mut self, enabled: bool) -> Result<(), Error> {
        unsafe { vna_watchdog(enabled) };
        Ok(())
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
    type Error = Error;
    fn write(&mut self, ch: DacChannel, code: u16) -> Result<(), Error> {
        if code > 4095 {
            return Err(Error::Range);
        }
        unsafe { vna_dac(ch as u8, code) };
        Ok(())
    }
}

pub struct Usb {
    stalled: bool,
}
impl Usb {
    pub(super) const fn new() -> Self {
        Self { stalled: false }
    }
}
pub struct Serial(pub(super) ());
fn read(uart: bool, b: &mut [u8]) -> Result<usize, Error> {
    if b.is_empty() {
        return Ok(0);
    }
    if !uart && !unsafe { vna_cdc_connected() } {
        return Err(Error::Disconnected);
    }
    Ok(unsafe { vna_stream_read(uart, b.as_mut_ptr(), b.len()) })
}
fn write(uart: bool, b: &[u8]) -> Result<usize, Error> {
    if b.is_empty() {
        return Ok(0);
    }
    if !uart && !unsafe { vna_cdc_connected() } {
        return Err(Error::Disconnected);
    }
    // Limit one write to one USB packet, including on a permanently full queue.
    let n = unsafe { vna_stream_write(uart, b.as_ptr(), b.len().min(64), 20) };
    if n == 0 && !uart && !unsafe { vna_cdc_connected() } {
        return Err(Error::Disconnected);
    }
    Ok(n)
}
impl Cdc for Usb {
    fn reset(&mut self, enabled: bool) {
        self.stalled = false;
        unsafe { vna_usb_reset(enabled) };
    }
    type Error = Error;
    fn connected(&self) -> bool {
        unsafe { vna_cdc_connected() }
    }
    fn read(&mut self, b: &mut [u8]) -> Result<usize, Error> {
        read(false, b)
    }
    fn write(&mut self, b: &[u8]) -> Result<usize, Error> {
        if self.stalled && !b.is_empty() {
            if !self.connected() {
                self.stalled = false;
                return Err(Error::Disconnected);
            }
            if !critical_section::with(|_| unsafe { vna_cdc_write_ready() }) {
                return Ok(0);
            }
        }
        let n = write(false, b)?;
        self.stalled = n < b.len().min(64);
        Ok(n)
    }
}
impl Uart for Serial {
    fn reset(&mut self) {
        unsafe { vna_uart_reset() };
    }
    type Error = Error;
    fn set_baud(&mut self, baud: u32) -> Result<(), Error> {
        if baud == 0 || !(16..=65535).contains(&(unsafe { vna_uart_clock() } / baud)) {
            return Err(Error::Range);
        }
        unsafe { vna_uart_baud(baud) };
        Ok(())
    }
    fn read(&mut self, b: &mut [u8]) -> Result<usize, Error> {
        read(true, b)
    }
    fn write(&mut self, b: &[u8]) -> Result<usize, Error> {
        write(true, b)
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
        fn bcd(v: u8) -> u32 {
            u32::from((v / 10) << 4 | (v % 10))
        }
        let d = bcd((c.year - 2000) as u8) << 16 | bcd(c.month) << 8 | bcd(c.day);
        let t = bcd(c.hour) << 16 | bcd(c.minute) << 8 | bcd(c.second);
        unsafe { rtc_set_time(d, t) };
        Ok(())
    }
}
impl RtcControl for RtcPort {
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

#[derive(Clone, Copy)]
pub enum Input {
    Lever1,
    Push,
    Lever2,
    Touch,
}
type Event = (Input, Edge, u64);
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
pub(super) fn post(input: Input) {
    let event = (input, Edge::Rising, BoardClock.now_us());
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
    type Error = Error;
    fn poll(&mut self) -> Result<Option<Event>, Error> {
        critical_section::with(|cs| {
            let mut q = EDGES.borrow_ref_mut(cs);
            if core::mem::take(&mut q.lost) {
                return Err(Error::Overrun);
            }
            if q.len == 0 {
                return Ok(None);
            }
            let head = q.head;
            let event = q.events[head].take();
            q.head = (head + 1) % q.events.len();
            q.len -= 1;
            Ok(event)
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
}
