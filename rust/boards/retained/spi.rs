use super::{Error, capabilities};
use core::ptr;
use vna_hal::board::DisplayController;
use vna_hal::{SpiBus, SpiMode, SpiTransaction};

unsafe extern "C" {
    fn vna_spi_begin(tx: *const u8, rx: *mut u8, n: usize, fill: u16) -> u8;
    fn vna_spi_transfer(tx: *const u8, rx: *mut u8, n: usize, fill: u16) -> u8;
    fn vna_spi_wait(source_only: bool) -> u8;
    fn vna_spi_cancel();
    fn vna_spi_select(chip: u8, divider: u8);
    fn vna_spi_release();
    fn vna_spi_dc(data: bool);
}

fn status(code: u8) -> Result<(), Error> {
    match code {
        0 => Ok(()),
        1 => Err(Error::Timeout),
        _ => Err(Error::Peripheral),
    }
}

pub struct Spi {
    selected: bool,
}
pub struct Selection<'a> {
    bus: &'a mut Spi,
    chip: u8,
}

// Also releases the borrowed source if the rendering callback unwinds.
struct SourceLoan;
impl Drop for SourceLoan {
    fn drop(&mut self) {
        unsafe { vna_spi_cancel() }
    }
}

impl Spi {
    pub(super) const fn new() -> Self {
        Self { selected: false }
    }
    fn claim(&mut self, chip: u8, divider: u8) -> Result<Selection<'_>, Error> {
        if self.selected {
            return Err(Error::Busy);
        }
        status(unsafe { vna_spi_wait(false) })?;
        self.selected = true;
        unsafe { vna_spi_select(chip, divider) };
        Ok(Selection { bus: self, chip })
    }
}

impl SpiBus for Spi {
    type Error = Error;
    type Selected<'a> = Selection<'a>;
    fn select(&mut self, mode: SpiMode) -> Result<Self::Selected<'_>, Error> {
        let (chip, divider) = match mode {
            SpiMode::DisplayIdentify => (1, 3),
            SpiMode::DisplayRead(DisplayController::St7789) => (1, 2),
            SpiMode::DisplayRead(DisplayController::St7796s) => (1, 1),
            SpiMode::DisplayWrite | SpiMode::DisplayRead(DisplayController::Ili9341) => (1, 0),
            SpiMode::SdInit => (2, 7),
            SpiMode::SdRead | SpiMode::SdWrite => (2, 0),
        };
        self.claim(chip, divider)
    }
    fn idle_clocks(&mut self, n: usize, max_hz: u32) -> Result<(), Error> {
        let clock = capabilities().core_hz;
        let divider = (0..=7)
            .find(|d| clock >> (d + 1) <= max_hz)
            .ok_or(Error::Range)?;
        let _idle = self.claim(0, divider)?;
        status(unsafe { vna_spi_transfer(ptr::null(), ptr::null_mut(), n, 0xffff) })
    }
}

impl Drop for Selection<'_> {
    fn drop(&mut self) {
        unsafe { vna_spi_release() };
        self.bus.selected = false;
    }
}

impl SpiTransaction for Selection<'_> {
    type Error = Error;
    fn set_display_data(&mut self, data: bool) -> Result<(), Error> {
        if self.chip != 1 {
            return Err(Error::Range);
        }
        self.finish()?;
        unsafe { vna_spi_dc(data) };
        Ok(())
    }
    fn write(&mut self, data: &[u8]) -> Result<(), Error> {
        status(unsafe { vna_spi_transfer(data.as_ptr(), ptr::null_mut(), data.len(), 0xffff) })
    }
    fn read(&mut self, dst: &mut [u8]) -> Result<(), Error> {
        status(unsafe { vna_spi_transfer(ptr::null(), dst.as_mut_ptr(), dst.len(), 0xffff) })
    }
    fn fill(&mut self, word: u16, count: usize) -> Result<(), Error> {
        let bytes = count.checked_mul(2).ok_or(Error::Range)?;
        status(unsafe { vna_spi_transfer(ptr::null(), ptr::null_mut(), bytes, word) })
    }
    fn transfer_in_place(&mut self, bytes: &mut [u8]) -> Result<(), Error> {
        let ptr = bytes.as_mut_ptr();
        // A received byte follows the corresponding transmitted byte. The last
        // operation drained the RX FIFO, so both streams start at the same index.
        status(unsafe { vna_spi_transfer(ptr, ptr, bytes.len(), 0xffff) })
    }
    fn start_write(&mut self, mut data: &[u8], render: &mut dyn FnMut()) -> Result<(), Error> {
        if self.chip != 1 {
            return Err(Error::Range);
        }
        // A complete 2048-byte display cell fits a single DMA request.
        while data.len() > 65535 {
            let (head, tail) = data.split_at(65535);
            self.write(head)?;
            data = tail;
        }
        if data.is_empty() {
            render();
            return Ok(());
        }
        status(unsafe { vna_spi_begin(data.as_ptr(), ptr::null_mut(), data.len(), 0xffff) })?;
        let loan = SourceLoan;
        render();
        status(unsafe { vna_spi_wait(true) })?;
        core::mem::forget(loan);
        Ok(())
    }
    fn finish(&mut self) -> Result<(), Error> {
        status(unsafe { vna_spi_wait(false) })
    }
}
