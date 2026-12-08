use super::capabilities;
use core::ptr;
use vna_core::spi_clock;
use vna_hal::{SpiBus, SpiMode, SpiTransaction};

unsafe extern "C" {
    fn vna_spi_begin(tx: *const u8, rx: *mut u8, n: usize, fill: u16) -> u8;
    fn vna_spi_transfer(tx: *const u8, rx: *mut u8, n: usize, fill: u16) -> u8;
    fn vna_spi_wait() -> u8;
    fn vna_spi_select(chip: u8, divider: u8) -> u8;
    fn vna_spi_release(faulted: bool) -> u8;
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
        *self.0 = unsafe { vna_spi_wait() } != 0;
    }
}

impl Spi {
    pub(super) const fn new() -> Self {
        Self { fault: false }
    }
    fn claim(&mut self, chip: u8, divider: u8) -> Selection<'_> {
        if self.fault {
            // Reclaim the CS of a forgotten faulted selection. Its DMA already stopped.
            unsafe { vna_spi_release(true) };
        } else {
            self.fault = unsafe { vna_spi_select(chip, divider) } != 0;
        }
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
            self.claim(0, divider)
                .transfer(ptr::null(), ptr::null_mut(), n, 0xffff);
        } else {
            unsafe { vna_spi_release(self.fault) };
            self.fault = true;
        }
    }
    fn take_fault(&mut self) -> bool {
        core::mem::take(&mut self.fault)
    }
}
impl Drop for Selection<'_> {
    fn drop(&mut self) {
        *self.fault |= unsafe { vna_spi_release(*self.fault) } != 0;
    }
}
impl Selection<'_> {
    // Synchronous transfer. The only callers supply pointers to borrowed slices
    // of this length, or null for the fixed dummy source and discard sink.
    fn transfer(&mut self, tx: *const u8, rx: *mut u8, n: usize, fill: u16) {
        if !*self.fault {
            *self.fault = unsafe { vna_spi_transfer(tx, rx, n, fill) } != 0;
        }
    }
    fn begin_display<'a>(&'a mut self, data: &'a [u8]) -> Option<SourceLoan<'a>> {
        if self.chip != 1 {
            *self.fault = true;
        }
        if *self.fault || data.is_empty() {
            return None;
        }
        let (head, cell) = data.split_at(data.len().saturating_sub(65535));
        if !head.is_empty() {
            self.write(head);
            if *self.fault {
                return None;
            }
        }
        if unsafe { vna_spi_begin(cell.as_ptr(), ptr::null_mut(), cell.len(), 0xffff) } != 0 {
            *self.fault = true;
            return None;
        }
        Some(SourceLoan(self.fault))
    }
}
impl SpiTransaction for Selection<'_> {
    fn faulted(&self) -> bool {
        *self.fault
    }
    fn set_display_data(&mut self, data: bool) {
        if self.chip != 1 {
            *self.fault = true;
        }
        if !*self.fault {
            unsafe { vna_spi_dc(data) };
        }
    }
    fn write(&mut self, src: &[u8]) {
        self.transfer(src.as_ptr(), ptr::null_mut(), src.len(), 0xffff);
    }
    fn read(&mut self, dst: &mut [u8]) {
        self.transfer(ptr::null(), dst.as_mut_ptr(), dst.len(), 0xffff);
        if *self.fault {
            dst.fill(0xff);
        }
    }
    fn fill(&mut self, word: u16, count: usize) {
        if let Some(bytes) = count.checked_mul(2) {
            self.transfer(ptr::null(), ptr::null_mut(), bytes, word);
        } else {
            *self.fault = true;
        }
    }
    fn transfer_in_place(&mut self, buf: &mut [u8]) {
        // RX for a byte follows its TX fetch. Both DMA channels start at byte zero.
        let p = buf.as_mut_ptr();
        self.transfer(p, p, buf.len(), 0xffff);
        if *self.fault {
            buf.fill(0xff);
        }
    }
    fn start_write(&mut self, data: &[u8], render: &mut dyn FnMut()) {
        let _source_loan = self.begin_display(data);
        render();
    }
}
