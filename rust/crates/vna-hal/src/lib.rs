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
/// The first poll starts a nonempty transfer, or reports an error. Pending allows
/// DMA to run while the other cell is rendered. Success means the wire is idle
/// and the controller has released the buffer.
pub trait SpiTransaction {
    type Error;
    /// Change LCD D/C while chip select stays asserted. Require the last bit
    /// to have left the wire and RX to be drained. A card selection returns an error.
    fn set_display_data(&mut self, data: bool) -> Result<(), Self::Error>;
    async fn write(&mut self, data: &[u8]) -> Result<(), Self::Error>;
    /// Read while transmitting ones.
    async fn read(&mut self, dst: &mut [u8]) -> Result<(), Self::Error>;
    /// Send a repeated 16-bit wire word, MSB first, without allocating a source buffer.
    async fn fill(&mut self, word: u16, count: usize) -> Result<(), Self::Error>;
    async fn transfer_in_place(&mut self, data: &mut [u8]) -> Result<(), Self::Error>;
}

/// Start a transfer, render into a separate cell, then join the transfer. An
/// immediately completed transfer is polled exactly once. The caller retains
/// the selected bus until this helper returns, including during rendering.
pub async fn transfer_while<F: core::future::Future, T>(
    mut transfer: core::pin::Pin<&mut F>,
    work: impl FnOnce() -> T,
) -> (F::Output, T) {
    use core::task::Poll;
    let first = core::future::poll_fn(|cx| Poll::Ready(transfer.as_mut().poll(cx))).await;
    let value = work();
    let result = match first {
        Poll::Ready(result) => result,
        Poll::Pending => transfer.await,
    };
    (result, value)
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
    fn set_display_data(&mut self, data: bool) -> Result<(), Self::Error>;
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
    fn select_blocking(&mut self, mode: SpiMode)
    -> Result<Self::BlockingSelected<'_>, Self::Error>;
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
/// On F072, TIM2 and USART1 (priority 2) can preempt audio (3). ADC shares
/// priority 3 and can delay entry while its own handler is active.
/// Called synchronously from the DMA interrupt with a completed half-buffer.
/// The next sequence wraps at u32::MAX. The driver flags an overrun explicitly.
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
    fn read(&self, address: u32, dst: &mut [u8]) -> Result<(), Self::Error> {
        let src = self.view(address, dst.len())?;
        assert!(src.len() == dst.len());
        dst.copy_from_slice(src);
        Ok(())
    }
    fn erase_page(&mut self, page_address: u32) -> Result<(), Self::Error>;
    fn program(&mut self, address: u32, halfwords: &[u16]) -> Result<(), Self::Error>;
}

/// A non-empty request waits for at least one byte or returns an error (including
/// disconnect). Partial writes preserve the unsent suffix with the caller.
pub trait Cdc {
    type Error;
    /// Reconfigure or disconnect the CDC queues on a console-mode change.
    fn reset(&mut self, enabled: bool);
    fn connected(&self) -> bool;
    async fn read(&mut self, dst: &mut [u8]) -> Result<usize, Self::Error>;
    async fn write(&mut self, src: &[u8]) -> Result<usize, Self::Error>;
}

pub trait Adc {
    /// Cached battery reading in millivolts with the board offset, or absent.
    fn vbat(&mut self) -> Option<i16>;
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

/// Microseconds since boot from the live counter, with at least 10 us resolution.
/// Reading now_us is safe in a task or interrupt. An expired deadline completes on its first poll.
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
    /// Flush both queues on a console-mode change.
    fn reset(&mut self);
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
/// A single flash owner implements both views. The firmware export spans
/// the complete physical device including saved data. The slice retains its
/// physical address alignment and excludes mutation through this same owner.
pub trait ProgramFlash: Flash {
    fn program_view(&self, address: u32, len: usize) -> Result<&[u8], Self::Error>;
}

#[cfg(test)]
mod tests {
    use super::transfer_while;
    use core::cell::Cell;
    use core::future::{Future, poll_fn};
    use core::pin::pin;
    use core::task::{Context, Poll, Waker};

    #[test]
    fn starts_before_render_and_joins_once() {
        for immediate in [false, true] {
            let polls = Cell::new(0);
            let rendered = Cell::new(false);
            let transfer = pin!(poll_fn(|_| {
                let n = polls.get();
                polls.set(n + 1);
                assert_eq!(rendered.get(), n != 0);
                if n == 0 && !immediate {
                    Poll::Pending
                } else {
                    Poll::Ready(7)
                }
            }));
            let mut joined = pin!(transfer_while(transfer, || {
                assert_eq!(polls.get(), 1);
                rendered.set(true);
                9
            }));
            assert_eq!(
                joined
                    .as_mut()
                    .poll(&mut Context::from_waker(Waker::noop())),
                Poll::Ready((7, 9))
            );
            assert_eq!(polls.get(), if immediate { 1 } else { 2 });
        }
    }
}
