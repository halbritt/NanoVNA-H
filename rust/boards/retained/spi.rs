use super::capabilities;
use core::ptr;
use vna_core::spi_clock;
use vna_hal::{SpiBus, SpiMode, SpiTransaction};

unsafe extern "C" {
    fn vna_spi_begin(tx: *const u8, rx: *mut u8, n: usize, fill: u16) -> u8;
    fn vna_spi_transfer(tx: *const u8, rx: *mut u8, n: usize, fill: u16) -> u8;
    fn vna_spi_wait() -> u8;
    fn vna_spi_select(chip: u8, divider: u8) -> u8;
    fn vna_spi_release() -> u8;
    fn vna_spi_dc(data: bool);
}

pub struct Spi {
    fault: bool,
}
pub struct Selection<'a> {
    fault: &'a mut bool,
    chip: u8,
}

/// The source stays borrowed until this join, including on callback unwind.
struct SourceLoan<'a>(&'a mut bool);
impl Drop for SourceLoan<'_> {
    fn drop(&mut self) {
        *self.0 |= unsafe { vna_spi_wait() } != 0;
    }
}

impl Spi {
    pub(super) const fn new() -> Self {
        Self { fault: false }
    }
    fn claim(&mut self, chip: u8, divider: u8) -> Selection<'_> {
        self.fault |= unsafe { vna_spi_select(chip, divider) } != 0;
        Selection {
            fault: &mut self.fault,
            chip,
        }
    }
}
impl SpiBus for Spi {
    type Selected<'a> = Selection<'a>;
    fn select(&mut self, mode: SpiMode) -> Selection<'_> {
        let chip = match mode {
            SpiMode::SdInit | SpiMode::SdRead | SpiMode::SdWrite => 2,
            _ => 1,
        };
        self.claim(chip, spi_clock::divider(mode))
    }
    fn idle_clocks(&mut self, n: usize, max_hz: u32) {
        if let Some(divider) = spi_clock::at_most(capabilities().core_hz, max_hz) {
            let idle = self.claim(0, divider);
            *idle.fault |=
                unsafe { vna_spi_transfer(ptr::null(), ptr::null_mut(), n, 0xffff) } != 0;
        } else {
            unsafe { vna_spi_release() };
            self.fault = true;
        }
    }
    fn take_fault(&mut self) -> bool {
        core::mem::take(&mut self.fault)
    }
}
impl Drop for Selection<'_> {
    fn drop(&mut self) {
        *self.fault |= unsafe { vna_spi_release() } != 0;
    }
}
impl SpiTransaction for Selection<'_> {
    fn set_display_data(&mut self, data: bool) {
        if self.chip == 1 {
            unsafe { vna_spi_dc(data) };
        } else {
            *self.fault = true;
        }
    }
    fn write(&mut self, src: &[u8]) {
        *self.fault |=
            unsafe { vna_spi_transfer(src.as_ptr(), ptr::null_mut(), src.len(), 0xffff) } != 0;
    }
    fn read(&mut self, dst: &mut [u8]) {
        *self.fault |=
            unsafe { vna_spi_transfer(ptr::null(), dst.as_mut_ptr(), dst.len(), 0xffff) } != 0;
    }
    fn fill(&mut self, word: u16, count: usize) {
        if let Some(bytes) = count.checked_mul(2) {
            *self.fault |=
                unsafe { vna_spi_transfer(ptr::null(), ptr::null_mut(), bytes, word) } != 0;
        } else {
            *self.fault = true;
        }
    }
    fn transfer_in_place(&mut self, buf: &mut [u8]) {
        let p = buf.as_mut_ptr();
        // RX for a byte follows its TX fetch. Both DMA channels start at byte zero.
        *self.fault |= unsafe { vna_spi_transfer(p, p, buf.len(), 0xffff) } != 0;
    }
    fn start_write(&mut self, data: &[u8], render: &mut dyn FnMut()) {
        if self.chip != 1 {
            *self.fault = true;
            return;
        }
        let prefix = data.len().saturating_sub(65535);
        let (head, cell) = data.split_at(prefix);
        if !head.is_empty()
            && unsafe { vna_spi_transfer(head.as_ptr(), ptr::null_mut(), head.len(), 0xffff) } != 0
        {
            *self.fault = true;
            return;
        }
        if cell.is_empty() {
            render();
            return;
        }
        if unsafe { vna_spi_begin(cell.as_ptr(), ptr::null_mut(), cell.len(), 0xffff) } != 0 {
            *self.fault = true;
            return;
        }
        let _loan = SourceLoan(self.fault);
        render();
    }
}
