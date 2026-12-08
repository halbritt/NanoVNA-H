//! Controller command bytes, init sequences, and MADCTL rotation tables from `lcd.c`.

use vna_hal::board::DisplayController;

// Level 1 commands (`lcd.c:200-248`)
pub const SWRESET: u8 = 0x01;
pub const RDDID: u8 = 0x04;
pub const SLPIN: u8 = 0x10;
pub const SLPOUT: u8 = 0x11;
pub const INVOFF: u8 = 0x20;
pub const INVON: u8 = 0x21;
pub const GAMSET: u8 = 0x26;
pub const DISPOFF: u8 = 0x28;
pub const DISPON: u8 = 0x29;
pub const CASET: u8 = 0x2A;
pub const RASET: u8 = 0x2B;
pub const RAMWR: u8 = 0x2C;
pub const RAMRD: u8 = 0x2E;
pub const MADCTL: u8 = 0x36;
pub const COLMOD: u8 = 0x3A;
pub const WRDISBV: u8 = 0x51;

// MADCTL bits (`lcd.c:251-257`)
pub const MADCTL_RGB: u8 = 0x00;
pub const MADCTL_BGR: u8 = 0x08;
pub const MADCTL_MV: u8 = 0x20;
pub const MADCTL_MX: u8 = 0x40;
pub const MADCTL_MY: u8 = 0x80;

// ST7789 panel IDs after `RDDID >> 7` (`lcd.c:465-467`)
pub const ST7789V_ID: u32 = 0x85_8552;
pub const ST7789P3_ID: u32 = 0x81_81B3;

// Packed init sequences: `[cmd, len, data..., ..., 0]` (`lcd.c:433-485, 513-537`)
pub static ILI9341_INIT_SEQ: [u8; 82] = [
    SWRESET, 0,
    DISPOFF, 0,
    0xC0, 1, 0x23,
    0xC1, 1, 0x10,
    0xC5, 2, 0x3E, 0x28,
    0xC7, 1, 0xBE,
    MADCTL, 1, MADCTL_MV | MADCTL_BGR,
    COLMOD, 1, 0x55,
    0xB1, 2, 0x00, 0x18,
    GAMSET, 1, 0x01,
    0xE0, 15, 0x0F, 0x31, 0x2B, 0x0C, 0x0E, 0x08, 0x4E, 0xF1, 0x37, 0x07, 0x10, 0x03, 0x0E, 0x09, 0x00,
    0xE1, 15, 0x00, 0x0E, 0x14, 0x03, 0x11, 0x07, 0x31, 0xC1, 0x48, 0x08, 0x0F, 0x0C, 0x31, 0x36, 0x0F,
    0xB7, 1, 0x06,
    0xB6, 3, 0x08, 0x82, 0x27,
    0xF6, 3, 0x00, 0x00, 0x00,
    SLPOUT, 0,
    DISPON, 0,
    0,
];

pub static ST7789V_INIT_SEQ: [u8; 22] = [
    SWRESET, 0,
    DISPOFF, 0,
    MADCTL, 1, MADCTL_MX | MADCTL_MV | MADCTL_RGB,
    COLMOD, 1, 0x55,
    0xBB, 1, 0x1F,
    0xC2, 2, 0x01, 0xC3,
    SLPOUT, 0,
    DISPON, 0,
    0,
];

pub static ST7796S_INIT_SEQ: [u8; 47] = [
    SWRESET, 0,
    DISPOFF, 0,
    0xB0, 1, 0x00,
    0xB1, 1, 0x0A,
    0xB4, 1, 0x02,
    0xB6, 3, 0x02, 0x02, 0x3B,
    0xB7, 1, 0xC6,
    0xC0, 2, 0x17, 0x15,
    0xC1, 1, 0x41,
    0xC5, 3, 0x00, 0x12, 0x80,
    MADCTL, 1, MADCTL_MV | MADCTL_BGR,
    COLMOD, 1, 0x55,
    WRDISBV, 1, 0xFF,
    SLPOUT, 0,
    DISPON, 0,
    0,
];

pub static BGR_ROTATIONS: [u8; 4] = [
    MADCTL_MV | MADCTL_BGR,
    MADCTL_MY | MADCTL_BGR,
    MADCTL_MX | MADCTL_MY | MADCTL_MV | MADCTL_BGR,
    MADCTL_MX | MADCTL_BGR,
];

pub static ST7789_ROTATIONS: [u8; 4] = [
    MADCTL_MX | MADCTL_MV | MADCTL_RGB,
    MADCTL_RGB,
    MADCTL_MY | MADCTL_MV | MADCTL_RGB,
    MADCTL_MX | MADCTL_MY | MADCTL_RGB,
];

#[inline]
pub fn init_sequence(controller: DisplayController) -> &'static [u8] {
    match controller {
        DisplayController::Ili9341 => &ILI9341_INIT_SEQ,
        DisplayController::St7789 => &ST7789V_INIT_SEQ,
        DisplayController::St7796s => &ST7796S_INIT_SEQ,
    }
}

#[inline]
pub fn madctl_for_rotation(controller: DisplayController, rotation: u8) -> u8 {
    let idx = (rotation & 3) as usize;
    match controller {
        DisplayController::Ili9341 | DisplayController::St7796s => BGR_ROTATIONS[idx],
        DisplayController::St7789 => ST7789_ROTATIONS[idx],
    }
}
