//! Synchronous polled PAC SPI1 + DMA1 CH2/CH3 bus (plan M4, section
//! 3.2 SPI row): the LCD and SD card share SPI1 exactly as in the
//! retained firmware.
//!
//! Transliterated from `rust/backend/spi_bus.c` (register sequence,
//! timeout and CCM handling) and `rust/boards/retained/spi.rs`
//! (the `SpiBus`/`SpiTransaction` shape, `SourceLoan` Drop-join and
//! fault latch). DMA completion is polled: the CH2/CH3 CCR writes
//! below never set TCIE/HTIE/TEIE, and clock.rs masked their NVIC
//! vectors after HAL init (plan section 3.1), so no DMA interrupt
//! can run for this bus. `DMA1->IFCR` writes use only `0xff0`
//! (CH2 bits 4-7, CH3 bits 8-11); CH4 flag bits 12-15 belong to the
//! L6 audio lane and are never cleared here.
//!
//! Public surface for L8: `Spi1Dma: vna_hal::SpiBus` with the same
//! `Selected: SpiTransaction` contract as the retained `spi::Spi`,
//! so `vna_sd::SdCard` and the `vna_fatfs` `SdDisk` hook
//! (`rust/crates/vna-fatfs/src/hook.rs`, generic over
//! `vna_sd::sd::SpiBus`, which is `vna_hal::SpiBus`) bind to it
//! unchanged.
use vna_core::spi_clock;
use vna_hal as hal;
use hal::{Monotonic as _, SpiBus, SpiMode, SpiTransaction};

fn rd(address: usize) -> u32 {
    unsafe { core::ptr::read_volatile(address as *const u32) }
}
fn wr(address: usize, value: u32) {
    unsafe { core::ptr::write_volatile(address as *mut u32, value) }
}

// SPI1 0x4001_3000, DMA1 0x4002_0000, RCC 0x4002_1000 (RM0316 map).
const SPI1_CR1: usize = 0x4001_3000;
const SPI1_CR2: usize = 0x4001_3004;
const SPI1_SR: usize = 0x4001_3008;
const SPI1_DR: usize = 0x4001_300C;
const DMA1_ISR: usize = 0x4002_0000;
const DMA1_IFCR: usize = 0x4002_0004;
// Channel register blocks: CCR, CNDTR, CPAR, CMAR at +0x00/04/08/0C.
const DMA_CH2: usize = 0x4002_001C; // RX
const DMA_CH3: usize = 0x4002_0030; // TX
const RCC_APB2RSTR: usize = 0x4002_100C;
const RCC_AHBENR: usize = 0x4002_1014;
const RCC_APB2ENR: usize = 0x4002_1018;

const CR1_CPHA: u32 = 1 << 0;
const CR1_CPOL: u32 = 1 << 1;
const CR1_MSTR: u32 = 1 << 2;
const CR1_BR_MASK: u32 = 0b111 << 3;
const CR1_SPE: u32 = 1 << 6;
const CR1_SSI: u32 = 1 << 8;
const CR1_SSM: u32 = 1 << 9;
// CR2: RXDMAEN | TXDMAEN | 8-bit DS (spi.h SPI_CR2_8BIT) | FRXTH.
const CR2_INIT: u32 = (1 << 0) | (1 << 1) | 0x0700 | (1 << 12);
const SR_RXNE: u32 = 1 << 0;
const SR_TXE: u32 = 1 << 1;
const SR_OVR: u32 = 1 << 6;
const SR_BSY: u32 = 1 << 7;
// DMA CCR bits (RM0316): EN, DIR (1 = memory-to-peripheral), MINC,
// PSIZE/MSIZE halfword, PL=1 (STM32_SPI_SPI1_DMA_PRIORITY,
// NANOVNA_STM32_F303/mcuconf.h:243). No interrupt-enable bits, ever.
const CCR_EN: u32 = 1 << 0;
const CCR_DIR_M2P: u32 = 1 << 4;
const CCR_MINC: u32 = 1 << 7;
const CCR_HWORD: u32 = (1 << 8) | (1 << 10);
const CCR_PL1: u32 = 1 << 12;
// TEIF of CH2 (bit 7) and CH3 (bit 11) in DMA1 ISR (spi_bus.c).
const DMA_SPI_TEIF: u32 = (1 << 7) | (1 << 11);
/// The only IFCR mask this bus writes (spi_bus.c `stop_dma`/`begin`).
const IFCR_SPI: u32 = 0xFF0;

const LCD_CS: u8 = 6; // PB6 (board.h GPIOB_LCD_CS)
const LCD_CD: u8 = 7; // PB7
const SD_CS: u8 = 11; // PB11

/// DMA sink for display writes and dummy source handling. The names
/// match the retained symbols so `invariants.ld` keeps asserting
/// main-SRAM placement (retained `spi_bus.c:9-13`).
#[unsafe(no_mangle)]
pub static mut vna_spi_discard: u8 = 0;
#[unsafe(no_mangle)]
pub static mut vna_spi_repeat_word: u16 = 0;
#[unsafe(no_mangle)]
pub static mut vna_spi_ccm_tail: u8 = 0;

fn now() -> hal::Ticks {
    crate::clock::BoardClock.now()
}

fn in_ccm(p: *const u8) -> bool {
    // spi_bus.c in_ccm: `(uintptr_t)p - 0x10000000 < 8192`, wrapping.
    (p as usize).wrapping_sub(0x1000_0000) < 8192
}

/// The polled SPI1 DMA bus. Only the instrument thread touches it,
/// as in the retained firmware (spi_bus.c header comment).
pub struct Spi1Dma {
    fault: bool,
    active: bool,
    started: hal::Ticks,
    allowance: u32,
}

impl Spi1Dma {
    pub fn new() -> Self {
        crate::gpio::init_spi_bus_pins();
        let mut bus = Self {
            fault: false,
            active: false,
            started: hal::Ticks::ZERO,
            allowance: 2000,
        };
        bus.init_regs();
        bus
    }

    /// `vna_spi_init` (spi_bus.c:17-24): SPI1 and DMA1 clocks on,
    /// master mode 3 (CPHA|CPOL) with software slave management,
    /// 8-bit frames with both DMA requests, channel peripherals
    /// fixed at SPI1 DR, then SPE.
    fn init_regs(&mut self) {
        wr(RCC_APB2ENR, rd(RCC_APB2ENR) | (1 << 12)); // SPI1EN
        wr(RCC_AHBENR, rd(RCC_AHBENR) | (1 << 0)); // DMA1EN
        wr(SPI1_CR1, CR1_MSTR | CR1_SSM | CR1_SSI | CR1_CPHA | CR1_CPOL);
        wr(SPI1_CR2, CR2_INIT);
        wr(DMA_CH2 + 8, SPI1_DR as u32);
        wr(DMA_CH3 + 8, SPI1_DR as u32);
        wr(SPI1_CR1, rd(SPI1_CR1) | CR1_SPE);
    }

    /// `rccResetSPI1` (spi_bus.c `vna_spi_cancel`): pulse the SPI1
    /// reset in APB2RSTR. This is the fault-recovery reset; it does
    // not touch DMA1, whose CH4 keeps running for audio.
    fn reset_spi1(&mut self) {
        wr(RCC_APB2RSTR, rd(RCC_APB2RSTR) | (1 << 12));
        wr(RCC_APB2RSTR, rd(RCC_APB2RSTR) & !(1 << 12));
    }

    /// `stop_dma` (spi_bus.c:26-33): both SPI channels off before
    /// any lent memory is released. The retained code halts if EN
    /// survives the CCR write; a plain write of 0 cannot leave EN
    /// set on this hardware, so the check is kept as a debug
    /// assertion of the same fact rather than a halt.
    fn stop_dma(&mut self) {
        wr(DMA_CH3, 0);
        wr(DMA_CH2, 0);
        debug_assert!(rd(DMA_CH2) & CCR_EN == 0 && rd(DMA_CH3) & CCR_EN == 0);
        cortex_m::asm::dsb();
        wr(DMA1_IFCR, IFCR_SPI);
    }

    /// `vna_spi_cancel` (spi_bus.c:35-42).
    fn cancel(&mut self) {
        if self.active
            || rd(SPI1_SR) & (SR_BSY | SR_OVR | SR_RXNE) != 0
            || rd(DMA1_ISR) & DMA_SPI_TEIF != 0
        {
            self.stop_dma();
            self.reset_spi1();
            self.init_regs();
        }
        self.active = false;
    }

    /// `vna_spi_release` (spi_bus.c:45-50): join unless already
    /// faulted, then raise both chip selects. Error 1 is a timeout,
    /// 2 a latched DMA/overrun error.
    #[inline(never)] // harness-callable join, like retained vna_spi_wait
    fn release(&mut self, faulted: bool) -> u8 {
        let error = if faulted { 0 } else { self.wait() };
        crate::gpio::set_pad(crate::gpio::GPIOB, LCD_CS, true);
        crate::gpio::set_pad(crate::gpio::GPIOB, SD_CS, true);
        error
    }

    /// `vna_spi_select` (spi_bus.c:52-60): release the previous
    /// selection, reprogram BR with SPE off, assert the chip select.
    fn select_regs(&mut self, chip: u8, divider: u8) -> u8 {
        let error = self.release(false);
        if error != 0 {
            return error;
        }
        wr(SPI1_CR1, rd(SPI1_CR1) & !CR1_SPE);
        wr(SPI1_CR1, (rd(SPI1_CR1) & !CR1_BR_MASK) | ((divider as u32) << 3));
        wr(SPI1_CR1, rd(SPI1_CR1) | CR1_SPE);
        if chip == 1 {
            crate::gpio::set_pad(crate::gpio::GPIOB, LCD_CS, false);
        }
        if chip == 2 {
            crate::gpio::set_pad(crate::gpio::GPIOB, SD_CS, false);
        }
        0
    }

    /// `vna_spi_wait` (spi_bus.c:68-89): the join. Completion needs
    /// both CNDTR at zero, BSY clear, and RXNE drained, in that
    /// order, so the last wire bit and its received byte are both
    /// accounted for before lent memory is released. The bound is
    /// the per-transfer allowance (2000 ticks + 5 per byte, at
    /// 100 kHz) or 2000 ticks when idle.
    #[inline(never)] // harness-callable join, like retained vna_spi_wait
    pub fn wait(&mut self) -> u8 {
        let start = if self.active { self.started } else { now() };
        let limit = if self.active { self.allowance } else { 2000 };
        let error;
        loop {
            if rd(DMA1_ISR) & DMA_SPI_TEIF != 0 || rd(SPI1_SR) & SR_OVR != 0 {
                error = 2;
                break;
            }
            if (!self.active || (rd(DMA_CH3 + 4) == 0 && rd(DMA_CH2 + 4) == 0))
                && rd(SPI1_SR) & SR_BSY == 0
            {
                if self.active {
                    self.stop_dma();
                    self.active = false;
                }
                if rd(SPI1_SR) & SR_RXNE == 0 {
                    return 0;
                }
                // Drain the final received byte (8-bit DR access).
                let _ = unsafe { core::ptr::read_volatile(SPI1_DR as *const u8) };
            }
            if now().elapsed_since(start).0 >= limit {
                error = 1;
                break;
            }
        }
        self.cancel();
        error
    }

    /// `cpu_transfer` (spi_bus.c:98-114, F303 only): byte-at-a-time
    /// transfer for CCM-resident buffers, which no DMA master can
    /// reach. A null TX repeats `fill` most-significant byte first.
    fn cpu_transfer(&mut self, tx: *const u8, rx: *mut u8, len: usize, fill: u16) -> u8 {
        let start = now();
        for i in 0..len {
            while rd(SPI1_SR) & SR_TXE == 0 {
                if now().elapsed_since(start).0 >= self.allowance {
                    self.cancel();
                    return 1;
                }
            }
            let byte = if !tx.is_null() {
                unsafe { *tx.add(i) }
            } else if i & 1 == 1 {
                fill as u8
            } else {
                (fill >> 8) as u8
            };
            unsafe { core::ptr::write_volatile(SPI1_DR as *mut u8, byte) };
            while rd(SPI1_SR) & SR_RXNE == 0 {
                if now().elapsed_since(start).0 >= self.allowance {
                    self.cancel();
                    return 1;
                }
            }
            let received = unsafe { core::ptr::read_volatile(SPI1_DR as *const u8) };
            if !rx.is_null() {
                unsafe { *rx.add(i) = received };
            }
        }
        self.wait()
    }

    /// `vna_spi_begin` (spi_bus.c:119-152): lend TX/RX to DMA until
    /// the matching `wait`. A null RX drains into `vna_spi_discard`;
    /// a null TX repeats `fill`, as 16-bit halfword DMA unless the
    /// fill is `0xffff`, which reads and idle clocks use as bytes.
    /// CCM sources take the CPU prefix plus the one-byte
    /// `vna_spi_ccm_tail` SRAM bounce for the final DMA byte, so a
    /// scoped display write still overlaps its last byte with the
    /// caller's render callback.
    fn begin(&mut self, tx: *const u8, rx: *mut u8, n: usize, fill: u16) -> u8 {
        let error = self.wait();
        if error != 0 || n == 0 {
            return error;
        }
        self.started = now();
        self.allowance = 2000 + (n as u32) * 5;
        let (mut tx, mut n) = (tx, n);
        if in_ccm(rx as *const u8) || (!rx.is_null() && in_ccm(tx)) {
            return self.cpu_transfer(tx, rx, n, fill);
        }
        if in_ccm(tx) {
            if n > 1 {
                let error = self.cpu_transfer(tx, core::ptr::null_mut(), n - 1, fill);
                if error != 0 {
                    return error;
                }
            }
            unsafe {
                (&raw mut vna_spi_ccm_tail).write(*tx.add(n - 1));
                tx = &raw const vna_spi_ccm_tail;
            }
            n = 1;
            self.started = now();
        }
        let mut tmode = if tx.is_null() { 0 } else { CCR_MINC };
        let mut tn = n;
        unsafe {
            (&raw mut vna_spi_repeat_word).write((fill << 8) | (fill >> 8));
        }
        if tx.is_null() && fill != 0xFFFF {
            tn = n / 2;
            tmode |= CCR_HWORD;
        }
        wr(DMA1_IFCR, IFCR_SPI);
        wr(
            DMA_CH2 + 12,
            if rx.is_null() {
                (&raw mut vna_spi_discard) as u32
            } else {
                rx as u32
            },
        );
        wr(
            DMA_CH3 + 12,
            if tx.is_null() {
                (&raw mut vna_spi_repeat_word) as u32
            } else {
                tx as u32
            },
        );
        wr(DMA_CH2 + 4, n as u32);
        wr(DMA_CH3 + 4, tn as u32);
        self.active = true;
        cortex_m::asm::dmb();
        wr(DMA_CH2, CCR_PL1 | if rx.is_null() { 0 } else { CCR_MINC } | CCR_EN);
        wr(DMA_CH3, CCR_PL1 | CCR_DIR_M2P | tmode | CCR_EN);
        0
    }

    /// `vna_spi_transfer` (spi_bus.c:154-168): synchronous chunks of
    /// at most 65534 bytes, keeping the even boundary that preserves
    /// the phase of a repeated 16-bit pixel.
    fn transfer_raw(&mut self, tx: *const u8, rx: *mut u8, len: usize, fill: u16) -> u8 {
        let (mut tx, mut rx, mut len) = (tx, rx, len);
        while len > 0 {
            let n = if len > 65534 { 65534 } else { len };
            let error = self.begin(tx, rx, n, fill);
            if error != 0 {
                return error;
            }
            let error = self.wait();
            if error != 0 {
                return error;
            }
            if !tx.is_null() {
                tx = unsafe { tx.add(n) };
            }
            if !rx.is_null() {
                rx = unsafe { rx.add(n) };
            }
            len -= n;
        }
        0
    }

    fn claim(&mut self, chip: u8, divider: u8) -> Selection<'_> {
        if self.fault {
            // Reclaim the CS of a forgotten faulted selection. Its
            // DMA already stopped (retained spi.rs claim).
            self.release(true);
        } else {
            self.fault = self.select_regs(chip, divider) != 0;
        }
        Selection { bus: self, chip }
    }
}

impl Default for Spi1Dma {
    fn default() -> Self {
        Self::new()
    }
}

/// The source stays borrowed until this join, including on callback
/// unwind (retained spi.rs `SourceLoan`).
struct SourceLoan<'a>(&'a mut Spi1Dma);
impl Drop for SourceLoan<'_> {
    fn drop(&mut self) {
        self.0.fault = self.0.wait() != 0;
    }
}

pub struct Selection<'a> {
    bus: &'a mut Spi1Dma,
    chip: u8,
}

impl Drop for Selection<'_> {
    fn drop(&mut self) {
        let faulted = self.bus.fault;
        self.bus.fault |= self.bus.release(faulted) != 0;
    }
}

impl Selection<'_> {
    fn transfer(&mut self, tx: *const u8, rx: *mut u8, n: usize, fill: u16) {
        if !self.bus.fault {
            self.bus.fault = self.bus.transfer_raw(tx, rx, n, fill) != 0;
        }
    }

    fn begin_display<'a>(&'a mut self, data: &'a [u8]) -> Option<SourceLoan<'a>> {
        if self.chip != 1 {
            self.bus.fault = true;
        }
        if self.bus.fault || data.is_empty() {
            return None;
        }
        let (head, cell) = data.split_at(data.len().saturating_sub(65535));
        if !head.is_empty() {
            self.write(head);
            if self.bus.fault {
                return None;
            }
        }
        if self.bus.begin(cell.as_ptr(), core::ptr::null_mut(), cell.len(), 0xFFFF) != 0 {
            self.bus.fault = true;
            return None;
        }
        Some(SourceLoan(&mut *self.bus))
    }
}

impl SpiTransaction for Selection<'_> {
    fn faulted(&self) -> bool {
        self.bus.fault
    }
    fn set_display_data(&mut self, data: bool) {
        // vna_spi_dc (spi_bus.c:62-65); a card selection is misuse.
        if self.chip != 1 {
            self.bus.fault = true;
        }
        if !self.bus.fault {
            crate::gpio::set_pad(crate::gpio::GPIOB, LCD_CD, data);
        }
    }
    fn write(&mut self, src: &[u8]) {
        self.transfer(src.as_ptr(), core::ptr::null_mut(), src.len(), 0xFFFF);
    }
    fn read(&mut self, dst: &mut [u8]) {
        self.transfer(core::ptr::null(), dst.as_mut_ptr(), dst.len(), 0xFFFF);
        if self.bus.fault {
            dst.fill(0xFF);
        }
    }
    fn fill(&mut self, word: u16, count: usize) {
        if let Some(bytes) = count.checked_mul(2) {
            self.transfer(core::ptr::null(), core::ptr::null_mut(), bytes, word);
        } else {
            self.bus.fault = true;
        }
    }
    fn transfer_in_place(&mut self, buf: &mut [u8]) {
        let p = buf.as_mut_ptr();
        self.transfer(p, p, buf.len(), 0xFFFF);
        if self.bus.fault {
            buf.fill(0xFF);
        }
    }
    fn start_write(&mut self, data: &[u8], render: &mut dyn FnMut()) {
        let _source_loan = self.begin_display(data);
        render();
    }
}

impl SpiBus for Spi1Dma {
    type Selected<'a> = Selection<'a>;
    fn select(&mut self, mode: SpiMode) -> Selection<'_> {
        let chip = match mode {
            SpiMode::SdInit | SpiMode::SdRead | SpiMode::SdWrite => 2,
            _ => 1,
        };
        self.claim(chip, spi_clock::divider(mode))
    }
    fn idle_clocks(&mut self, n: usize, max_hz: u32) {
        if let Some(divider) = spi_clock::at_most(hal::board::H4.core_hz, max_hz) {
            self.claim(0, divider)
                .transfer(core::ptr::null(), core::ptr::null_mut(), n, 0xFFFF);
        } else {
            let faulted = self.fault;
            self.release(faulted);
            self.fault = true;
        }
    }
    fn take_fault(&mut self) -> bool {
        core::mem::take(&mut self.fault)
    }
}
