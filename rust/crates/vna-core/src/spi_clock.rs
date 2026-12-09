//! Shared SPI1 baud settings from lcd.c for a board or a timed bus model.
use vna_hal::{SpiMode, board::DisplayController};

/// BR field, where zero clocks at PCLK / 2.
pub const fn divider(mode: SpiMode) -> u8 {
    match mode {
        SpiMode::DisplayIdentify => 3,
        SpiMode::DisplayRead(DisplayController::St7789) => 2,
        SpiMode::DisplayRead(DisplayController::St7796s) => 1,
        SpiMode::SdInit => 7,
        SpiMode::DisplayWrite
        | SpiMode::DisplayRead(DisplayController::Ili9341)
        | SpiMode::SdRead
        | SpiMode::SdWrite => 0,
    }
}
pub fn at_most(core_hz: u32, max_hz: u32) -> Option<u8> {
    (0..=7).find(|d| core_hz >> (d + 1) <= max_hz)
}
