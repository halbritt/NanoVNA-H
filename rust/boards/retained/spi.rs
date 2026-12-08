use super::{BoardClock, Error, WAIT_IO, want};
use core::future::poll_fn;
use core::task::Poll;
use vna_hal::board::DisplayController;
use vna_hal::{BlockingSpiBus, BlockingSpiTransaction, Monotonic, SpiBus, SpiMode, SpiTransaction};

unsafe extern "C" {
    fn vna_spi_dc(data: bool);
    fn vna_spi_poll() -> i32;
    fn vna_spi_select(chip: u8, divider: u8);
    fn vna_spi_release();
    fn vna_spi_start(bytes: *const u8, len: usize, fill: u16) -> bool;
    fn vna_spi_copy(bytes: *mut u8, len: usize);
    fn vna_spi_cancel();
}

pub struct Spi {
    selected: bool,
}
pub struct Selection<'a>(&'a mut Spi, bool);
enum Payload<'a> {
    Write(&'a [u8]),
    Read(&'a mut [u8]),
    Duplex(&'a mut [u8]),
    Fill(u16, usize),
}

impl Payload<'_> {
    fn len(&self) -> usize {
        match self {
            Self::Write(b) => b.len(),
            Self::Read(b) | Self::Duplex(b) => b.len(),
            Self::Fill(_, bytes) => *bytes,
        }
    }
    fn start(&self, offset: usize, len: usize) -> Result<Frame, Error> {
        let (ptr, fill) = match self {
            Self::Write(b) => (b[offset..].as_ptr(), 0),
            Self::Duplex(b) => (b[offset..].as_ptr(), 0),
            Self::Read(_) => (core::ptr::null(), 0xffff),
            Self::Fill(word, _) => (core::ptr::null(), *word),
        };
        // The C routine copies len <= 32 bytes before returning; both DMA
        // channels point at its private staging arrays.
        if !unsafe { vna_spi_start(ptr, len, fill) } {
            return Err(Error::Busy);
        }
        Ok(Frame {
            deadline: BoardClock.now_us() + 20_000,
            done: false,
        })
    }
    fn finish(&mut self, offset: usize, len: usize) {
        if let Self::Read(b) | Self::Duplex(b) = self {
            unsafe { vna_spi_copy(b[offset..].as_mut_ptr(), len) };
        }
    }
}
struct Frame {
    deadline: u64,
    done: bool,
}
impl Frame {
    fn poll(&mut self) -> Poll<Result<(), Error>> {
        match unsafe { vna_spi_poll() } {
            1 => {
                self.done = true;
                Poll::Ready(Ok(()))
            }
            0 if BoardClock.now_us() < self.deadline => Poll::Pending,
            0 => Poll::Ready(Err(Error::Timeout)),
            _ => Poll::Ready(Err(Error::Peripheral)),
        }
    }
}
impl Drop for Frame {
    fn drop(&mut self) {
        if !self.done {
            unsafe { vna_spi_cancel() }
        }
    }
}
fn rate(mode: SpiMode) -> (u8, u8) {
    match mode {
        SpiMode::DisplayIdentify => (1, 3),
        SpiMode::DisplayRead(DisplayController::St7789) => (1, 2),
        SpiMode::DisplayRead(DisplayController::St7796s) => (1, 1),
        SpiMode::DisplayWrite | SpiMode::DisplayRead(DisplayController::Ili9341) => (1, 0),
        SpiMode::SdInit => (2, 7),
        SpiMode::SdRead | SpiMode::SdWrite => (2, 0),
    }
}
impl Spi {
    pub(super) const fn new() -> Self {
        Self { selected: false }
    }
    fn select_chip(&mut self, config: (u8, u8), blocking: bool) -> Result<Selection<'_>, Error> {
        if self.selected {
            return Err(Error::Busy);
        }
        let deadline = BoardClock.now_us() + 20_000;
        loop {
            match unsafe { vna_spi_poll() } {
                1 => break,
                0 if !blocking => return Err(Error::Busy),
                0 if BoardClock.now_us() < deadline => {}
                0 => {
                    unsafe { vna_spi_release() };
                    return Err(Error::Timeout);
                }
                _ => {
                    unsafe { vna_spi_release() };
                    return Err(Error::Peripheral);
                }
            }
        }
        self.selected = true;
        unsafe { vna_spi_select(config.0, config.1) };
        Ok(Selection(self, config.0 == 1))
    }
    fn idle_config(max_hz: u32) -> Result<(u8, u8), Error> {
        let clock = super::capabilities().core_hz;
        (0..=7)
            .find(|d| clock >> (d + 1) <= max_hz)
            .map(|d| (0, d))
            .ok_or(Error::Range)
    }
}
impl Drop for Selection<'_> {
    fn drop(&mut self) {
        unsafe { vna_spi_release() };
        self.0.selected = false;
    }
}
impl Selection<'_> {
    fn display_data(&mut self, data: bool) -> Result<(), Error> {
        if !self.1 {
            return Err(Error::Range);
        }
        match unsafe { vna_spi_poll() } {
            1 => {
                unsafe { vna_spi_dc(data) };
                Ok(())
            }
            0 => Err(Error::Busy),
            _ => Err(Error::Peripheral),
        }
    }
    async fn drive(&mut self, mut payload: Payload<'_>) -> Result<(), Error> {
        for offset in (0..payload.len()).step_by(32) {
            let len = (payload.len() - offset).min(32);
            let mut frame = payload.start(offset, len)?;
            poll_fn(|_| {
                let p = frame.poll();
                if p.is_pending() {
                    want(WAIT_IO);
                }
                p
            })
            .await?;
            payload.finish(offset, len);
        }
        Ok(())
    }
    fn drive_blocking(&mut self, mut payload: Payload<'_>) -> Result<(), Error> {
        for offset in (0..payload.len()).step_by(32) {
            let len = (payload.len() - offset).min(32);
            let mut frame = payload.start(offset, len)?;
            loop {
                if let Poll::Ready(r) = frame.poll() {
                    r?;
                    break;
                }
            }
            payload.finish(offset, len);
        }
        Ok(())
    }
}
impl SpiBus for Spi {
    type Error = Error;
    type Selected<'a> = Selection<'a>;
    fn select(&mut self, mode: SpiMode) -> Result<Selection<'_>, Error> {
        self.select_chip(rate(mode), false)
    }
    async fn idle_clocks(&mut self, bytes: usize, max_hz: u32) -> Result<(), Error> {
        self.select_chip(Self::idle_config(max_hz)?, false)?
            .drive(Payload::Fill(0xffff, bytes))
            .await
    }
}
impl BlockingSpiBus for Spi {
    type BlockingSelected<'a> = Selection<'a>;
    fn select_blocking(&mut self, mode: SpiMode) -> Result<Selection<'_>, Error> {
        self.select_chip(rate(mode), true)
    }
    fn idle_clocks_blocking(&mut self, bytes: usize, max_hz: u32) -> Result<(), Error> {
        self.select_chip(Self::idle_config(max_hz)?, true)?
            .drive_blocking(Payload::Fill(0xffff, bytes))
    }
}
impl SpiTransaction for Selection<'_> {
    fn set_display_data(&mut self, data: bool) -> Result<(), Error> {
        self.display_data(data)
    }
    type Error = Error;
    async fn write(&mut self, bytes: &[u8]) -> Result<(), Error> {
        self.drive(Payload::Write(bytes)).await
    }
    async fn read(&mut self, bytes: &mut [u8]) -> Result<(), Error> {
        self.drive(Payload::Read(bytes)).await
    }
    async fn fill(&mut self, word: u16, count: usize) -> Result<(), Error> {
        self.drive(Payload::Fill(
            word,
            count.checked_mul(2).ok_or(Error::Range)?,
        ))
        .await
    }
    async fn transfer_in_place(&mut self, b: &mut [u8]) -> Result<(), Error> {
        self.drive(Payload::Duplex(b)).await
    }
}
impl BlockingSpiTransaction for Selection<'_> {
    fn set_display_data(&mut self, data: bool) -> Result<(), Error> {
        self.display_data(data)
    }
    type Error = Error;
    fn write(&mut self, b: &[u8]) -> Result<(), Error> {
        self.drive_blocking(Payload::Write(b))
    }
    fn read(&mut self, b: &mut [u8]) -> Result<(), Error> {
        self.drive_blocking(Payload::Read(b))
    }
    fn transfer_in_place(&mut self, b: &mut [u8]) -> Result<(), Error> {
        self.drive_blocking(Payload::Duplex(b))
    }
}
