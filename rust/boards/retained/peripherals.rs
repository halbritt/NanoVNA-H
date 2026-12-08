use super::{BoardClock, Error, WAIT_IO, capabilities, want};
use core::cell::RefCell;
use core::future::poll_fn;
use core::ops::Range;
use core::task::Poll;
use critical_section::Mutex;
use vna_hal::*;

unsafe extern "C" {
    fn vna_i2c_status() -> u32;
    fn vna_i2c_command(cmd: u32);
    fn vna_i2c_tx(b: u8);
    fn vna_i2c_rx() -> u8;
    fn vna_i2c_clear();
    fn vna_i2c_abort();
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
    fn vna_stream_read(uart: bool, dst: *mut u8, len: usize) -> usize;
    fn vna_stream_write(uart: bool, src: *const u8, len: usize) -> usize;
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

pub struct I2cPort {
    active: bool,
}
struct I2cTransfer<'a>(&'a mut I2cPort);
impl Drop for I2cTransfer<'_> {
    fn drop(&mut self) {
        if self.0.active {
            unsafe { vna_i2c_abort() };
            self.0.active = false;
        }
    }
}
impl I2cPort {
    pub(super) const fn new() -> Self {
        Self { active: false }
    }
    async fn wait(mask: u32, set: bool) -> Result<(), I2cError> {
        let deadline = BoardClock.now_us() + 20_000;
        poll_fn(|_| {
            let status = unsafe { vna_i2c_status() };
            if status & (1 << 4) != 0 {
                return Poll::Ready(Err(I2cError::Nack));
            }
            if status & (7 << 8) != 0 {
                return Poll::Ready(Err(I2cError::Bus));
            }
            if (status & mask != 0) == set {
                return Poll::Ready(Ok(()));
            }
            if BoardClock.now_us() >= deadline {
                return Poll::Ready(Err(I2cError::Timeout));
            }
            want(WAIT_IO);
            Poll::Pending
        })
        .await
    }
    async fn run(&mut self, addr: Address7, write: &[u8], read: &mut [u8]) -> Result<(), I2cError> {
        // A forgotten future cannot keep a pointer or permanent ownership of I2C.
        if self.active {
            unsafe { vna_i2c_abort() };
        }
        self.active = true;
        let transfer = I2cTransfer(self);
        unsafe { vna_i2c_clear() };
        Self::wait(1 << 15, false).await?;
        let address = u32::from(addr.get()) << 1;
        for (reading, len) in [(false, write.len()), (true, read.len())] {
            if len == 0 && (reading || !read.is_empty()) {
                continue;
            }
            let mut offset = 0;
            loop {
                let n = (len - offset).min(255);
                let last = offset + n == len;
                let mut cmd = address | (u32::from(reading) << 10) | ((n as u32) << 16);
                if offset == 0 {
                    cmd |= 1 << 13;
                }
                if !last {
                    cmd |= 1 << 24;
                } else if reading || read.is_empty() {
                    cmd |= 1 << 25;
                }
                unsafe { vna_i2c_command(cmd) };
                for i in offset..offset + n {
                    if reading {
                        Self::wait(1 << 2, true).await?;
                        read[i] = unsafe { vna_i2c_rx() };
                    } else {
                        Self::wait(1 << 1, true).await?;
                        unsafe { vna_i2c_tx(write[i]) };
                    }
                }
                offset += n;
                let flag = if !last {
                    7
                } else if !reading && !read.is_empty() {
                    6
                } else {
                    5
                };
                Self::wait(1 << flag, true).await?;
                if last {
                    break;
                }
            }
        }
        unsafe { vna_i2c_clear() };
        transfer.0.active = false;
        Ok(())
    }
}
impl I2c for I2cPort {
    async fn write(&mut self, addr: Address7, bytes: &[u8]) -> Result<(), I2cError> {
        self.run(addr, bytes, &mut []).await
    }
    async fn write_read(&mut self, addr: Address7, w: &[u8], r: &mut [u8]) -> Result<(), I2cError> {
        self.run(addr, w, r).await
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

pub struct Usb(pub(super) ());
pub struct Serial(pub(super) ());
async fn stream(
    uart: bool,
    mask: u32,
    len: usize,
    mut attempt: impl FnMut() -> usize,
) -> Result<usize, Error> {
    if len == 0 {
        return Ok(0);
    }
    poll_fn(|_| {
        if !uart && !unsafe { vna_cdc_connected() } {
            return Poll::Ready(Err(Error::Disconnected));
        }
        let n = attempt();
        if n != 0 {
            return Poll::Ready(Ok(n));
        }
        want(mask);
        Poll::Pending
    })
    .await
}
async fn read(uart: bool, b: &mut [u8]) -> Result<usize, Error> {
    stream(uart, if uart { 4 } else { 1 }, b.len(), || unsafe {
        vna_stream_read(uart, b.as_mut_ptr(), b.len())
    })
    .await
}
async fn write(uart: bool, b: &[u8]) -> Result<usize, Error> {
    stream(uart, if uart { 8 } else { 2 }, b.len(), || unsafe {
        vna_stream_write(uart, b.as_ptr(), b.len())
    })
    .await
}
impl Cdc for Usb {
    fn reset(&mut self, enabled: bool) {
        unsafe { vna_usb_reset(enabled) };
    }
    type Error = Error;
    fn connected(&self) -> bool {
        unsafe { vna_cdc_connected() }
    }
    async fn read(&mut self, b: &mut [u8]) -> Result<usize, Error> {
        read(false, b).await
    }
    async fn write(&mut self, b: &[u8]) -> Result<usize, Error> {
        write(false, b).await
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
    async fn read(&mut self, b: &mut [u8]) -> Result<usize, Error> {
        read(true, b).await
    }
    async fn write(&mut self, b: &[u8]) -> Result<usize, Error> {
        write(true, b).await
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
    super::READY.store(true, core::sync::atomic::Ordering::Relaxed);
}
pub struct Inputs(pub(super) ());
impl InputEdges for Inputs {
    type Input = Input;
    type Error = Error;
    async fn next(&mut self) -> Result<Event, Error> {
        poll_fn(|_| {
            critical_section::with(|cs| {
                let mut q = EDGES.borrow_ref_mut(cs);
                if core::mem::take(&mut q.lost) {
                    return Poll::Ready(Err(Error::Overrun));
                }
                if q.len == 0 {
                    return Poll::Pending;
                }
                let head = q.head;
                let event = q.events[head].take().unwrap();
                q.head = (head + 1) % q.events.len();
                q.len -= 1;
                Poll::Ready(Ok(event))
            })
        })
        .await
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
        cortex_m::asm::wfi()
    }
}
