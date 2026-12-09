//! SD card protocol constants and synchronous `vna-hal` re-exports.

pub use vna_hal::{Monotonic, SpiBus, SpiMode, SpiTransaction, Ticks};

pub const SECTOR_SIZE: usize = 512;

// Card type and status bits matching lcd.c.
pub const CT_SD1: u8 = 0x01;
pub const CT_SD2: u8 = 0x02;
pub const CT_MMC: u8 = 0x03;
pub const CT_BLOCK: u8 = 0x08;
pub const CT_HS50: u8 = 0x10;
pub const CT_CARD_IN: u8 = 0x20;
pub const CT_WRPROTECT: u8 = 0x40;
pub const CT_POWER_ON: u8 = 0x80;

// FatFs disk_status bits.
pub const STA_NOINIT: u8 = 0x01;
pub const STA_NODISK: u8 = 0x02;
pub const STA_PROTECT: u8 = 0x04;

// MMC/SDC SPI commands (bit 6 set on wire; bit 7 marks ACMD prefixed by CMD55).
pub(crate) const CMD0: u8 = 0x40;
pub(crate) const CMD1: u8 = 0x41;
pub(crate) const CMD6: u8 = 0x46;
pub(crate) const CMD8: u8 = 0x48;
pub(crate) const CMD9: u8 = 0x49;
pub(crate) const CMD12: u8 = 0x4C;
pub(crate) const CMD16: u8 = 0x50;
pub(crate) const CMD17: u8 = 0x51;
pub(crate) const CMD18: u8 = 0x52;
pub(crate) const CMD24: u8 = 0x58;
pub(crate) const CMD25: u8 = 0x59;
pub(crate) const CMD55: u8 = 0x77;
pub(crate) const CMD58: u8 = 0x7A;
pub(crate) const CMD59: u8 = 0x7B;
pub(crate) const ACMD41: u8 = 0xC0 + 41;

pub(crate) const SD_OCR_CAPACITY: u32 = 0x4000_0000;
pub(crate) const SD_CMD8_CHECK_PATTERN: u32 = 0x0000_01AA;

pub(crate) const SD_R1_IDLE: u8 = 0x01;
pub(crate) const SD_R1_NOT_R1: u8 = 0x80;

pub(crate) const SD_TOKEN_DATA_ACCEPTED: u8 = 0x05;
pub(crate) const SD_TOKEN_START_BLOCK: u8 = 0xFE;
pub(crate) const SD_TOKEN_START_M_BLOCK: u8 = 0xFC;
pub(crate) const SD_TOKEN_STOP_M_BLOCK: u8 = 0xFD;

pub(crate) const SD_INIT_MAX_HZ: u32 = 400_000;
pub(crate) const SD_WORK_MAX_HZ: u32 = 24_000_000;

pub(crate) const R1_POLLS: u32 = 100;
pub(crate) const DATA_ACCEPT_POLLS: u32 = 100;
pub(crate) const INIT_RETRIES: u32 = 100;
pub(crate) const INIT_RETRY_DELAY: Ticks = Ticks::from_ms(10);
pub(crate) const DATA_TOKEN_TIMEOUT: Ticks = Ticks::from_us(100_000);
pub(crate) const CMD_BUSY_TIMEOUT: Ticks = Ticks::from_us(500_000);
pub(crate) const MULTI_WRITE_BUSY_TIMEOUT: Ticks = Ticks::from_us(250_000);
pub(crate) const SYNC_BUSY_TIMEOUT: Ticks = Ticks::from_us(200_000);
