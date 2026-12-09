//! T09a size probe: the SD card SPI protocol driver (vna_drivers::sd) as the
//! F072 storage stack calls it. One export per lcd.c `disk_*` function that the
//! driver replaces; the caller owns the card state, as FatFs's hooks would.
//!
//! The board's blocking SPI bus and clock are `extern "C"` hooks, so no hardware
//! code is counted. Every bus operation can fail, as the F072 bus can (each wait
//! has a bounded timeout and returns an error on expiry), so the driver's error
//! paths stay live. The card configuration is a runtime value in `SdCard`.
//!
//! Feature `extra-ops` adds the public operations that the F072 C image has no
//! counterpart for (the `#if 0` high-speed switch and CSD query, the setter of a
//! write-protect flag that C never sets, getters, the CRC and CSD helpers).
//! Feature `infallible-bus` ignores the hooks' status, as the author's
//! measurement did: every bus operation succeeds and the error paths fold away.
#![no_std]
#![allow(improper_ctypes_definitions)] // Rust results are returned as they are.

use core::marker::PhantomData;
use vna_drivers::sd::{BlockingClock, BlockingSpiBus, BlockingSpiTransaction, SdCard, SdError};
use vna_hal::{SpiBus, SpiMode, SpiTransaction};

unsafe extern "C" {
    /// Wait for the display, select the card at the mode's clock; false on timeout.
    fn sd_bus_select(mode: u8) -> bool;
    /// End of the selection (Drop): cancel DMA, release chip select.
    fn sd_bus_release();
    fn sd_bus_idle_clocks(bytes: usize, max_hz: u32) -> bool;
    fn sd_spi_write(data: *const u8, len: usize) -> bool;
    fn sd_spi_read(dst: *mut u8, len: usize) -> bool;
    fn sd_spi_transfer(data: *mut u8, len: usize) -> bool;
    fn sd_spi_fill(word: u16, count: usize) -> bool;
    fn sd_now_us() -> u64;
    fn sd_sleep_ms(ms: u32);
}

type BusError = ();

#[cfg(not(feature = "infallible-bus"))]
fn status(ok: bool) -> Result<(), BusError> {
    if ok { Ok(()) } else { Err(()) }
}

#[cfg(feature = "infallible-bus")]
fn status(_: bool) -> Result<(), BusError> {
    Ok(())
}

fn mode_code(mode: SpiMode) -> u8 {
    match mode {
        SpiMode::SdInit => 0,
        SpiMode::SdRead => 1,
        SpiMode::SdWrite => 2,
        _ => 3,
    }
}

struct Bus;

struct Selected<'a>(PhantomData<&'a mut Bus>);

impl Drop for Selected<'_> {
    fn drop(&mut self) {
        unsafe { sd_bus_release() }
    }
}

impl BlockingSpiTransaction for Selected<'_> {
    type Error = BusError;
    fn write(&mut self, data: &[u8]) -> Result<(), BusError> {
        status(unsafe { sd_spi_write(data.as_ptr(), data.len()) })
    }
    fn read(&mut self, dst: &mut [u8]) -> Result<(), BusError> {
        status(unsafe { sd_spi_read(dst.as_mut_ptr(), dst.len()) })
    }
    fn transfer_in_place(&mut self, data: &mut [u8]) -> Result<(), BusError> {
        status(unsafe { sd_spi_transfer(data.as_mut_ptr(), data.len()) })
    }
}

// The asynchronous supertraits: required by the bound, not called by the driver.
impl SpiTransaction for Selected<'_> {
    type Error = BusError;
    async fn write(&mut self, data: &[u8]) -> Result<(), BusError> {
        BlockingSpiTransaction::write(self, data)
    }
    async fn read(&mut self, dst: &mut [u8]) -> Result<(), BusError> {
        BlockingSpiTransaction::read(self, dst)
    }
    async fn fill(&mut self, word: u16, count: usize) -> Result<(), BusError> {
        status(unsafe { sd_spi_fill(word, count) })
    }
    async fn transfer_in_place(&mut self, data: &mut [u8]) -> Result<(), BusError> {
        BlockingSpiTransaction::transfer_in_place(self, data)
    }
}

impl SpiBus for Bus {
    type Error = BusError;
    type Selected<'a> = Selected<'a>;
    fn select(&mut self, mode: SpiMode) -> Result<Selected<'_>, BusError> {
        self.select_blocking(mode)
    }
    async fn idle_clocks(&mut self, bytes: usize, max_hz: u32) -> Result<(), BusError> {
        self.idle_clocks_blocking(bytes, max_hz)
    }
}

impl BlockingSpiBus for Bus {
    type BlockingSelected<'a> = Selected<'a>;
    fn select_blocking(&mut self, mode: SpiMode) -> Result<Selected<'_>, BusError> {
        status(unsafe { sd_bus_select(mode_code(mode)) })?;
        Ok(Selected(PhantomData))
    }
    fn idle_clocks_blocking(&mut self, bytes: usize, max_hz: u32) -> Result<(), BusError> {
        status(unsafe { sd_bus_idle_clocks(bytes, max_hz) })
    }
}

struct Clock;

impl BlockingClock for Clock {
    fn now_us(&self) -> u64 {
        unsafe { sd_now_us() }
    }
    fn sleep_ms(&mut self, ms: u32) {
        unsafe { sd_sleep_ms(ms) }
    }
}

/// disk_initialize: card identification and initialization.
#[unsafe(no_mangle)]
pub extern "C" fn t09a_initialize(card: &mut SdCard) -> Result<u8, BusError> {
    card.initialize(&mut Bus, &mut Clock)
}

/// disk_status.
#[unsafe(no_mangle)]
pub extern "C" fn t09a_disk_status(card: &SdCard) -> u8 {
    card.disk_status()
}

/// disk_read: single (CMD17) or multiple (CMD18 + CMD12) block read.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn t09a_read_sectors(
    card: &SdCard,
    sector: u32,
    dst: *mut u8,
    len: usize,
) -> Result<(), SdError<BusError>> {
    let dst = unsafe { core::slice::from_raw_parts_mut(dst, len) };
    card.read_sectors(&mut Bus, &Clock, sector, dst)
}

/// disk_write: single (CMD24) or multiple (CMD25 + stop token) block write.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn t09a_write_sectors(
    card: &SdCard,
    sector: u32,
    src: *const u8,
    len: usize,
) -> Result<(), SdError<BusError>> {
    let src = unsafe { core::slice::from_raw_parts(src, len) };
    card.write_sectors(&mut Bus, &Clock, sector, src)
}

/// disk_ioctl(CTRL_SYNC): wait until the card is not busy.
#[unsafe(no_mangle)]
pub extern "C" fn t09a_sync(card: &SdCard) -> Result<(), SdError<BusError>> {
    card.sync(&mut Bus, &Clock)
}

#[cfg(feature = "extra-ops")]
mod extra {
    use super::{Bus, BusError, Clock};
    use vna_drivers::sd::{SdCard, SdConfig, SdError, crc7, crc16, parse_csd_sectors};

    #[unsafe(no_mangle)]
    pub extern "C" fn t09a_new(command_crc: bool, data_crc: bool) -> SdCard {
        SdCard::new(SdConfig { command_crc, data_crc })
    }

    #[unsafe(no_mangle)]
    pub extern "C" fn t09a_switch_high_speed(card: &mut SdCard) -> Result<bool, SdError<BusError>> {
        card.switch_high_speed(&mut Bus, &Clock)
    }

    #[unsafe(no_mangle)]
    pub extern "C" fn t09a_query_sector_count(card: &mut SdCard) -> Result<Option<u32>, SdError<BusError>> {
        card.query_sector_count(&mut Bus, &Clock)
    }

    #[unsafe(no_mangle)]
    pub extern "C" fn t09a_set_write_protected(card: &mut SdCard, protected: bool) {
        card.set_write_protected(protected)
    }

    #[unsafe(no_mangle)]
    pub extern "C" fn t09a_status_bits(card: &SdCard) -> u8 {
        card.status_bits()
    }

    #[unsafe(no_mangle)]
    pub extern "C" fn t09a_is_write_protected(card: &SdCard) -> bool {
        card.is_write_protected()
    }

    #[unsafe(no_mangle)]
    pub extern "C" fn t09a_is_initialized(card: &SdCard) -> bool {
        card.is_initialized()
    }

    #[unsafe(no_mangle)]
    pub extern "C" fn t09a_card_type(card: &SdCard) -> u8 {
        card.card_type()
    }

    #[unsafe(no_mangle)]
    pub extern "C" fn t09a_sector_count(card: &SdCard) -> Option<u32> {
        card.sector_count()
    }

    #[unsafe(no_mangle)]
    pub unsafe extern "C" fn t09a_crc7(data: *const u8, len: usize) -> u8 {
        crc7(unsafe { core::slice::from_raw_parts(data, len) })
    }

    #[unsafe(no_mangle)]
    pub unsafe extern "C" fn t09a_crc16(data: *const u8, len: usize) -> u16 {
        crc16(unsafe { core::slice::from_raw_parts(data, len) })
    }

    #[unsafe(no_mangle)]
    pub extern "C" fn t09a_parse_csd_sectors(csd: &[u8; 16]) -> Option<u32> {
        parse_csd_sectors(csd)
    }
}

#[panic_handler]
fn panic(_: &core::panic::PanicInfo<'_>) -> ! {
    loop {}
}
