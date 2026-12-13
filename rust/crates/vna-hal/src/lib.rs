//! Bus and peripheral contracts shared by board support and host device models.
//! Blocking operations run on the instrument thread with interrupts enabled.
//! Calling one from an interrupt or a masked section violates the board contract.
//! `Monotonic::now` is safe inside an interrupt.
#![no_std]
#![forbid(unsafe_code)]

pub mod board;
pub mod workspace;

/// Unshifted seven-bit bus address. The controller supplies the R/W bit.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Address7(u8);

impl Address7 {
    pub const fn new(value: u8) -> Option<Self> {
        if value < 128 { Some(Self(value)) } else { None }
    }

    pub const fn get(self) -> u8 {
        self.0
    }
}

/// The driver can distinguish a rejected address/data from a bus that stopped responding.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum I2cError {
    Nack,
    Timeout,
    Bus,
}

/// Raw STM32 I2C1/GPIOB/RCC register words for the temporary
/// `rfdbg` diagnostic (H4 warm-reset failure; removal tracked in
/// COMPAT.md with `rfdbg`). On STM32F303 these are I2C1 ISR, CR1
/// and TIMINGR, RCC CFGR3, and GPIOB IDR, MODER and AFRH.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub struct RfdbgMcu {
    pub isr: u32,
    pub cr1: u32,
    pub timingr: u32,
    pub cfgr3: u32,
    pub gpiob_idr: u32,
    pub gpiob_moder: u32,
    pub gpiob_afrh: u32,
}

/// Each transfer waits through STOP or a bounded hardware error. The first error
/// latches on the port. Later transfers skip the bus until `take_error` clears it.
/// Drivers and raw I²C/Si5351 console commands must call `take_error` at the
/// end of every public operation. The synthesizer and codec share I²C1.
pub trait I2c {
    /// Temporary `rfdbg` seam: sample the MCU-side registers
    /// above with plain reads only. It must not transfer, write
    /// any register, or touch PE, so the caller can sample before
    /// its first bus transfer alters PE/ISR. Ports without the
    /// STM32 registers keep the zero default.
    fn rfdbg_mcu(&self) -> RfdbgMcu {
        RfdbgMcu::default()
    }
    /// One START, address, payload and STOP.
    fn write(&mut self, address: Address7, bytes: &[u8]);
    /// A repeated START separates register selection and read. On a fault the
    /// destination may contain a received prefix. Check the latch before use.
    fn write_read(&mut self, address: Address7, write: &[u8], read: &mut [u8]);
    fn take_error(&mut self) -> Option<I2cError>;
}

/// Selects both chip and register clock. Display read rates depend on the detected panel.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum SpiMode {
    DisplayWrite,
    DisplayIdentify,
    DisplayRead(board::DisplayController),
    SdInit,
    SdRead,
    SdWrite,
}

/// Owns chip select and clock for one transaction. Each operation joins TX,
/// drains RX and releases DMA before returning. Drop waits for wire idle before
/// deasserting chip select. A bounded hardware fault cancels the transfer,
/// releases all caller memory and sets the bus fault latch. While faulted,
/// subsequent operations skip the wire and return without waiting for it.
pub trait SpiTransaction {
    /// Inspect the latch while holding chip select. Only the bus clears it.
    fn faulted(&self) -> bool;
    /// Change LCD D/C with the wire idle. A card selection latches a misuse fault.
    fn set_display_data(&mut self, data: bool);
    fn write(&mut self, data: &[u8]);
    /// Read while clocking out ones. A faulted read fills the destination with 0xff.
    fn read(&mut self, dst: &mut [u8]);
    /// Send count copies of word, most significant byte first.
    fn fill(&mut self, word: u16, count: usize);
    /// Exchange bytes in place. A faulted exchange fills the buffer with 0xff.
    fn transfer_in_place(&mut self, data: &mut [u8]);
    /// Call render exactly once, including for empty input and on any fault.
    /// On a display write the source stays borrowed across render, which may
    /// modify the other cell while DMA transmits. A fault skips wire traffic.
    /// The call joins the last wire bit, drains RX and releases DMA before
    /// returning. Unwinding through render also releases the source.
    fn start_write(&mut self, data: &[u8], render: &mut dyn FnMut());
}

pub trait SpiBus {
    type Selected<'a>: SpiTransaction
    where
        Self: 'a;
    /// Select the device at its register clock. Reclaim any forgotten selection
    /// with both selects high before asserting the new one. FatFs borrows this
    /// same bus across a synchronous filesystem operation and its callbacks.
    fn select(&mut self, mode: SpiMode) -> Self::Selected<'_>;
    /// Clock bytes of ones with both chip selects high, at or below max_hz.
    fn idle_clocks(&mut self, bytes: usize, max_hz: u32);
    /// Return and clear the accumulated fault at a command boundary.
    fn take_fault(&mut self) -> bool;
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum PinMode {
    Analog,
    Input,
    InputPullUp,
    InputPullDown,
    OutputLow,
    OutputHigh,
}

pub trait GpioPin {
    fn configure(&mut self, mode: PinMode);
    fn set_high(&mut self, high: bool);
    fn is_high(&self) -> bool;
}

pub const AUDIO_FRAMES: usize = 48;
/// Interleaved signed 16-bit [reference, measurement] at 192 kHz on both boards.
pub type AudioBlock = [[i16; 2]; AUDIO_FRAMES];

/// DMA invokes the sink with a completed half-buffer. TIM2 and USART1 at
/// priority 2 can preempt audio at priority 3 on both boards. ADC shares 3 on
/// F072 and ADC12 preempts audio at priority 2 on F303. DSP runs unmasked.
/// The sink may copy a completed accumulator of at most 32 bytes under a short
/// mask. The target critical section must save and restore the interrupt mask
/// in ISR and thread context. Ordinary ChibiOS calls are outside that section.
/// Sequence numbers wrap. A discontinuity marks an overrun or dropped half.
pub trait AudioBlockSink {
    fn samples(&mut self, sequence: u32, discontinuity: bool, block: &AudioBlock);
}

pub trait Flash {
    type Error;
    /// Absolute byte addresses in the board's saved-data region. Reject bad bounds,
    /// misalignment, and changes to a previously programmed halfword. The F0/F3
    /// programmer accepts an erased (0xffff) halfword. Identical data may be skipped.
    /// Lend exactly len bytes from saved data. Reject range overflow and addresses
    /// outside storage. A word-aligned address yields a word-aligned slice, including
    /// in the simulator. A live view excludes erase/program through their mutable borrow.
    fn view(&self, address: u32, len: usize) -> Result<&[u8], Self::Error>;
    fn erase_page(&mut self, page_address: u32) -> Result<(), Self::Error>;
    fn program(&mut self, address: u32, halfwords: &[u16]) -> Result<(), Self::Error>;
}

/// CDC returns the number of bytes actually transferred. Empty requests and
/// disconnected queues return zero. Read is immediate. Write returns an
/// accepted prefix within the timeout, with zero ticks probing available room.
/// The console owns the unsent suffix and its retry policy.
pub trait Cdc {
    fn reset(&mut self, enabled: bool);
    fn connected(&self) -> bool;
    /// Wrapping counter incremented on USB suspend, reset and configure. Compare
    /// by inequality to detect a completed reconfiguration between service passes.
    fn generation(&self) -> u32;
    fn read(&mut self, dst: &mut [u8]) -> usize;
    fn write(&mut self, src: &[u8], timeout: Ticks) -> usize;
}

pub trait Adc {
    /// Cached battery reading in millivolts with the board offset, or absent.
    fn vbat(&mut self) -> Option<i16>;
    type Channel: Copy;
    fn sample(&mut self, channel: Self::Channel) -> u16;
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Edge {
    Rising,
    Falling,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum EdgeEvent<I> {
    Edge { input: I, edge: Edge, at: Ticks },
    Overflow,
}

pub trait InputEdges {
    type Input: Copy;
    /// Report a queued edge or overflow without consuming either.
    fn pending(&self) -> bool;
    /// Return the next edge and its original hardware tick. Report overflow.
    fn poll(&mut self) -> Option<EdgeEvent<Self::Input>>;
}

pub trait Dac {
    type Channel: Copy;
    /// Write the low twelve bits of the code, matching the DAC register.
    fn write(&mut self, channel: Self::Channel, code: u16);
}

pub trait SystemControl {
    fn unique_id(&self) -> [u32; 3];
    fn reset(&mut self) -> !;
    fn enter_dfu(&mut self) -> !;
    /// Yield the paused instrument thread for a bounded interval. An event
    /// between the last check and sleep is served by the next pass even when
    /// I²S is inactive. The simulator advances virtual time before returning.
    fn idle(&mut self);
    /// Enter from thread context with interrupts enabled. Wait until the next
    /// interrupt, or for at most 1 ms. The handler runs before the caller resumes.
    /// An interrupt-context or masked call halts the target. The caller tests its
    /// condition again after every return.
    fn wait_for_interrupt(&mut self);
    /// A scheduler alarm lets acquisition waits expire with no audio interrupt.
    fn sleep_dma_ticks(&mut self, _: Ticks) {
        self.wait_for_interrupt();
    }
}

/// Gregorian civil date/time. The board adapter checks register validity.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Calendar {
    pub year: u16,
    pub month: u8,
    pub day: u8,
    pub hour: u8,
    pub minute: u8,
    pub second: u8,
}

pub trait Rtc {
    type Error;
    fn read(&self) -> Result<Calendar, Self::Error>;
    fn set(&mut self, time: Calendar) -> Result<(), Self::Error>;
}

/// A wrapping STM32 system timestamp or duration. One tick is exactly 10 µs.
#[derive(Clone, Copy, Default, Debug, Eq, PartialEq)]
#[repr(transparent)]
pub struct Ticks(pub u32);

impl Ticks {
    pub const ZERO: Self = Self(0);
    /// Round a nonzero sub-tick interval up, matching C's US2ST.
    pub const fn from_us(us: u32) -> Self {
        Self(us.div_ceil(10))
    }
    /// Saturate durations beyond the counter's range.
    pub const fn from_ms(ms: u32) -> Self {
        Self(ms.saturating_mul(100))
    }
    pub const fn wrapping_add(self, span: Self) -> Self {
        Self(self.0.wrapping_add(span.0))
    }
    pub const fn elapsed_since(self, start: Self) -> Self {
        Self(self.0.wrapping_sub(start.0))
    }
    /// Signed deadline comparison, valid when the instants are less than half
    /// the counter range apart. Equality means the deadline has arrived.
    pub const fn reached(self, deadline: Self) -> bool {
        self.0.wrapping_sub(deadline.0) as i32 >= 0
    }
}

pub trait Monotonic {
    /// Read the live wrapping hardware tick. Callable from an interrupt.
    fn now(&self) -> Ticks;
    /// Block the instrument thread or elapse host virtual time. Zero is immediate.
    fn delay(&self, duration: Ticks);
}

/// USART reads and writes return the transferred prefix within the timeout.
/// Zero ticks means immediate. A reset flushes both queues.
pub trait Uart {
    type Error;
    fn reset(&mut self);
    fn set_baud(&mut self, baud: u32) -> Result<(), Self::Error>;
    fn read(&mut self, dst: &mut [u8], timeout: Ticks) -> usize;
    fn write(&mut self, src: &[u8], timeout: Ticks) -> usize;
}

/// The STM32 calendar shadow registers as exposed by the instrument.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct RtcRegisters {
    pub date: u32,
    pub time: u32,
}

impl RtcRegisters {
    /// Discard weekday and reserved bits as hardware.h does on reads.
    pub fn masked(date: u32, time: u32) -> Self {
        Self {
            date: date & 0x00ff_1f3f,
            time: time & 0x007f_7f7f,
        }
    }

    pub fn from_calendar(c: Calendar) -> Option<Self> {
        let year = c.year.checked_sub(2000).filter(|&y| y < 100)?;
        let bcd = |v: u8| u32::from(v / 10) << 4 | u32::from(v % 10);
        Some(Self {
            date: bcd(year as u8) << 16 | bcd(c.month) << 8 | bcd(c.day),
            time: bcd(c.hour) << 16 | bcd(c.minute) << 8 | bcd(c.second),
        })
    }

    /// rtc_v2.c converts each field even if its digits are outside civil ranges.
    pub fn binary(self) -> (u32, u32) {
        let digits =
            |word, tens| (word & 0x000f_0f0f) + ((word & tens) >> 1) + ((word & tens) >> 3);
        (
            digits(self.date, 0x00f0_1030),
            digits(self.time, 0x0070_7070),
        )
    }

    pub fn calendar(self) -> Calendar {
        let (date, time) = self.binary();
        Calendar {
            year: 2000 + (date >> 16) as u16,
            month: (date >> 8) as u8,
            day: date as u8,
            hour: (time >> 16) as u8,
            minute: (time >> 8) as u8,
            second: time as u8,
        }
    }

    /// FatFs uses the entire converted byte of each field, including out-of-range values.
    pub fn fattime(self) -> u32 {
        let (d, t) = self.binary();
        (t & 255) >> 1
            | ((t >> 8) & 255) << 5
            | ((t >> 16) & 255) << 11
            | (d & 255) << 16
            | ((d >> 8) & 255) << 21
            | (((d >> 16) & 255) + 20) << 25
    }
}

/// Calibration output and retained words live in the RTC backup domain.
pub trait RtcControl: Rtc {
    /// Read TR before DR on hardware so the two words refer to the same instant.
    fn read_bcd(&self) -> RtcRegisters {
        self.read()
            .ok()
            .and_then(RtcRegisters::from_calendar)
            .unwrap_or_default()
    }
    /// Raw-capable devices write both input words as supplied. Adapters with only
    /// a civil calendar can accept a value they represent exactly.
    fn write_bcd(&mut self, date: u32, time: u32) -> bool {
        let raw = RtcRegisters { date, time };
        let calendar = raw.calendar();
        RtcRegisters::from_calendar(calendar) == Some(raw) && self.set(calendar).is_ok()
    }
    fn trim_ppm(&self) -> f32;
    fn set_trim_ppm(&mut self, ppm: f32) -> Result<(), Self::Error>;
    fn output_512hz(&self) -> bool;
    fn set_output_512hz(&mut self, enabled: bool);
    fn backup_word(&self, index: u8) -> Result<u32, Self::Error>;
    fn set_backup_word(&mut self, index: u8, word: u32) -> Result<(), Self::Error>;
}

/// Arm the board's touch window. A threshold crossing is reported through InputEdges.
pub trait AdcWatchdog: Adc {
    fn set_touch_watchdog(&mut self, enabled: bool);
}

/// Read-only memory view for the firmware dump. Writing saved data uses Flash instead.
/// A single flash owner implements both views. The firmware export spans
/// the complete physical device including saved data. The slice retains its
/// physical address alignment and excludes mutation through this same owner.
pub trait ProgramFlash: Flash {
    fn program_view(&self, address: u32, len: usize) -> Result<&[u8], Self::Error>;
}
