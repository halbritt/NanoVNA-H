//! Bus and peripheral contracts shared by board support and host device models.
#![no_std]
#![forbid(unsafe_code)]
#![allow(async_fn_in_trait)] // Single-core tasks have no Send requirement.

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

pub trait I2c {
    /// One START, address, payload and STOP.
    async fn write(&mut self, address: Address7, bytes: &[u8]) -> Result<(), I2cError>;
    /// One transaction with a repeated START between register selection and read.
    async fn write_read(
        &mut self,
        address: Address7,
        write: &[u8],
        read: &mut [u8],
    ) -> Result<(), I2cError>;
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

/// Owns chip select and bus configuration exclusively until dropped. Implementations
/// must end all access to borrowed buffers even if a future is cancelled or forgotten.
/// Hardware DMA needs owned static storage or internal staging for that guarantee.
pub trait SpiTransaction {
    type Error;
    async fn write(&mut self, data: &[u8]) -> Result<(), Self::Error>;
    /// Read while transmitting ones.
    async fn read(&mut self, dst: &mut [u8]) -> Result<(), Self::Error>;
    /// Send a repeated 16-bit wire word, MSB first, without allocating a source buffer.
    async fn fill(&mut self, word: u16, count: usize) -> Result<(), Self::Error>;
    async fn transfer_in_place(&mut self, data: &mut [u8]) -> Result<(), Self::Error>;
}

pub trait SpiBus {
    type Error;
    type Selected<'a>: SpiTransaction<Error = Self::Error>
    where
        Self: 'a;

    /// Assert exactly one chip select at the board's rate for this operation. Deselect on release.
    fn select(&mut self, mode: SpiMode) -> Result<Self::Selected<'_>, Self::Error>;
    /// Clock bytes of ones at the indicated SD rate with both chips deselected.
    async fn idle_clocks(&mut self, bytes: usize, max_hz: u32) -> Result<(), Self::Error>;
}

/// Exclusive synchronous wire access inside a FatFs call. Each wait has a finite
/// timeout. Interrupts (including audio) keep running while both tasks are parked.
/// Dropping the selection cancels its DMA and releases the chip select.
pub trait BlockingSpiTransaction {
    type Error;
    fn write(&mut self, data: &[u8]) -> Result<(), Self::Error>;
    fn read(&mut self, dst: &mut [u8]) -> Result<(), Self::Error>;
    fn transfer_in_place(&mut self, data: &mut [u8]) -> Result<(), Self::Error>;
}

/// Implemented by the same exclusive owner as the asynchronous SPI bus. The
/// filesystem borrows that owner for its entire synchronous call, including
/// any callbacks that temporarily deselect the card.
pub trait BlockingSpiBus: SpiBus {
    type BlockingSelected<'a>: BlockingSpiTransaction<Error = Self::Error>
    where
        Self: 'a;

    /// Wait a bounded time for any trailing display DMA and wire activity.
    /// Return Timeout on expiry. Reject an open selection immediately (possible
    /// after a forgotten guard, unreachable with normal workspace ownership).
    fn select_blocking(&mut self, mode: SpiMode) -> Result<Self::BlockingSelected<'_>, Self::Error>;
    fn idle_clocks_blocking(&mut self, bytes: usize, max_hz: u32) -> Result<(), Self::Error>;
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
    type Error;
    fn configure(&mut self, mode: PinMode) -> Result<(), Self::Error>;
    fn set_high(&mut self, high: bool) -> Result<(), Self::Error>;
    fn is_high(&self) -> Result<bool, Self::Error>;
}

pub const AUDIO_FRAMES: usize = 48;
/// Interleaved signed 16-bit [reference, measurement] at 192 kHz on both boards.
pub type AudioBlock = [[i16; 2]; AUDIO_FRAMES];

/// Allocation-free, lock-free callback at the retained board's audio priority.
/// On F072, the system timer, UART and ADC interrupts can preempt it.
/// Called synchronously from the DMA interrupt with a completed half-buffer.
/// The next sequence wraps at u32::MAX. The driver flags an overrun explicitly.
pub trait AudioBlockSink {
    fn samples(&mut self, sequence: u32, discontinuity: bool, block: &AudioBlock);
}

pub trait Flash {
    type Error;
    /// Absolute byte addresses in the board's saved-data region. Reject bad bounds,
    /// misalignment, and attempts to program a zero back to one without erase.
    /// Lend exactly len bytes from saved data. Reject range overflow and addresses
    /// outside storage. A word-aligned address yields a word-aligned slice, including
    /// in the simulator. A live view excludes erase/program through their mutable borrow.
    fn view(&self, address: u32, len: usize) -> Result<&[u8], Self::Error>;
    fn read(&self, address: u32, dst: &mut [u8]) -> Result<(), Self::Error> {
        dst.copy_from_slice(self.view(address, dst.len())?);
        Ok(())
    }
    fn erase_page(&mut self, page_address: u32) -> Result<(), Self::Error>;
    fn program(&mut self, address: u32, halfwords: &[u16]) -> Result<(), Self::Error>;
}

/// A non-empty request waits for at least one byte or returns an error (including
/// disconnect). Partial writes preserve the unsent suffix with the caller.
pub trait Cdc {
    type Error;
    fn connected(&self) -> bool;
    async fn read(&mut self, dst: &mut [u8]) -> Result<usize, Self::Error>;
    async fn write(&mut self, src: &[u8]) -> Result<usize, Self::Error>;
}

pub trait Adc {
    type Channel: Copy;
    type Error;
    fn sample(&mut self, channel: Self::Channel) -> Result<u16, Self::Error>;
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Edge {
    Rising,
    Falling,
}

pub trait InputEdges {
    type Input: Copy;
    type Error;
    /// EXTI edge, input identity and monotonic timestamp in microseconds.
    async fn next(&mut self) -> Result<(Self::Input, Edge, u64), Self::Error>;
}

pub trait Dac {
    type Channel: Copy;
    type Error;
    /// Write a 12-bit code, rejecting values above 4095.
    fn write(&mut self, channel: Self::Channel, code: u16) -> Result<(), Self::Error>;
}

pub trait SystemControl {
    fn unique_id(&self) -> [u32; 3];
    fn reset(&mut self) -> !;
    fn enter_dfu(&mut self) -> !;
    fn idle(&mut self);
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

/// Microseconds since boot, with at least 10 us resolution. An expired deadline completes on its first poll.
pub trait Monotonic {
    fn now_us(&self) -> u64;
    async fn wait_until(&self, deadline_us: u64);
    async fn delay_us(&self, microseconds: u64) {
        self.wait_until(self.now_us().saturating_add(microseconds))
            .await;
    }
}

/// USART console transport. Nonempty reads and writes follow the CDC partial-byte contract.
pub trait Uart {
    type Error;
    fn set_baud(&mut self, baud: u32) -> Result<(), Self::Error>;
    async fn read(&mut self, dst: &mut [u8]) -> Result<usize, Self::Error>;
    async fn write(&mut self, src: &[u8]) -> Result<usize, Self::Error>;
}

/// Calibration output and retained words live in the RTC backup domain.
pub trait RtcControl: Rtc {
    fn trim_ppm(&self) -> f32;
    fn set_trim_ppm(&mut self, ppm: f32) -> Result<(), Self::Error>;
    fn output_512hz(&self) -> bool;
    fn set_output_512hz(&mut self, enabled: bool);
    fn backup_word(&self, index: u8) -> Result<u32, Self::Error>;
    fn set_backup_word(&mut self, index: u8, word: u32) -> Result<(), Self::Error>;
}

/// Arm the board's touch window. A threshold crossing is reported through InputEdges.
pub trait AdcWatchdog: Adc {
    fn set_touch_watchdog(&mut self, enabled: bool) -> Result<(), Self::Error>;
}

/// Read-only memory view for the firmware dump. Writing saved data uses Flash instead.
pub trait ProgramFlash {
    type Error;
    fn program_view(&self, address: u32, len: usize) -> Result<&[u8], Self::Error>;
}
