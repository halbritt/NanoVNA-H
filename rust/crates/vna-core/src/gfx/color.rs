//! RGB565 wire-order pixels and NanoVNA palette definitions.

use super::generated::DEFAULT_PALETTE;

/// Total palette entries in `config_t._lcd_palette`.
pub const MAX_PALETTE: usize = 32;

/// Number of defined semantic palette indices in `nanovna.h`.
pub const DEFINED_PALETTE_COLORS: usize = 27;

/// Render control byte: next byte selects background palette index (`R_BGCOLOR`).
pub const CTRL_BG_COLOR: u8 = 0x01;
/// Render control byte: next byte selects foreground palette index (`R_FGCOLOR`).
pub const CTRL_FG_COLOR: u8 = 0x02;

/// Byte-swapped RGB565 pixel matching C `pixel_t` (`gggBBBbb RRRrrGGG`).
///
/// Little-endian storage `[lo, hi]` matches the MSB-first SPI wire order
/// `[RRRRRGGG, GGGBBBBB]` used by `spi_buffer` and `config._lcd_palette`.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
#[repr(transparent)]
pub struct Pixel(pub u16);

impl Pixel {
    pub const BLACK: Self = Self(0x0000);
    pub const WHITE: Self = Self(0xffff);

    /// Convert 8-bit `(r, g, b)` to C `RGB565(r, g, b)` pixel encoding.
    #[inline]
    pub const fn from_rgb(r: u8, g: u8, b: u8) -> Self {
        let r = r as u16;
        let g = g as u16;
        let b = b as u16;
        Self(((g & 0x1c) << 11) | ((b & 0xf8) << 5) | (r & 0xf8) | ((g & 0xe0) >> 5))
    }

    /// Convert 24-bit `0x00RRGGBB` hex color to C `RGBHEX(hex)`.
    #[inline]
    pub const fn from_hex(hex: u32) -> Self {
        let v = ((hex & 0x001c_00) << 3)
            | ((hex & 0x0000_f8) << 5)
            | ((hex & 0xf800_00) >> 16)
            | ((hex & 0x00e0_00) >> 13);
        Self(v as u16)
    }

    /// Convert back to 24-bit `0x00RRGGBB` matching C `HEXRGB(pixel)`.
    #[inline]
    pub const fn to_hex(self) -> u32 {
        let h = self.0 as u32;
        ((h >> 3) & 0x001c_00)
            | ((h >> 5) & 0x0000_f8)
            | ((h << 16) & 0xf800_00)
            | ((h << 13) & 0x00e0_00)
    }

    /// Two bytes in SPI wire order (`[wire_hi, wire_lo]`).
    #[inline]
    pub const fn to_wire_bytes(self) -> [u8; 2] {
        self.0.to_le_bytes()
    }

    /// Decode from two SPI wire bytes (`[wire_hi, wire_lo]`).
    #[inline]
    pub const fn from_wire_bytes(bytes: [u8; 2]) -> Self {
        Self(u16::from_le_bytes(bytes))
    }

    /// Standard big-endian RGB565 word (`RRRRRGGG_GGGBBBBB`) for `SpiTransaction::fill`.
    #[inline]
    pub const fn to_wire_word_be(self) -> u16 {
        self.0.swap_bytes()
    }
}

/// Palette indices matching the `LCD_*_COLOR` enum in `nanovna.h`.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
#[repr(u8)]
pub enum ColorId {
    Bg = 0,
    Fg = 1,
    Grid = 2,
    Menu = 3,
    MenuText = 4,
    MenuActive = 5,
    Trace1 = 6,
    Trace2 = 7,
    Trace3 = 8,
    Trace4 = 9,
    Trace5 = 10,
    Trace6 = 11,
    NormalBat = 12,
    LowBat = 13,
    SpecInput = 14,
    RiseEdge = 15,
    FallenEdge = 16,
    SweepLine = 17,
    BwText = 18,
    InputText = 19,
    InputBg = 20,
    Measure = 21,
    GridValue = 22,
    InterpCal = 23,
    DisableCal = 24,
    Link = 25,
    TxtShadow = 26,
}

impl ColorId {
    #[inline]
    pub const fn trace(index: usize) -> Self {
        match index {
            0 => Self::Trace1,
            1 => Self::Trace2,
            2 => Self::Trace3,
            3 => Self::Trace4,
            4 => Self::Trace5,
            _ => Self::Trace6,
        }
    }
}

/// Active foreground/background colors and 32-entry RGB565 palette.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct ColorState {
    pub foreground: Pixel,
    pub background: Pixel,
    pub palette: [u16; MAX_PALETTE],
}

impl Default for ColorState {
    fn default() -> Self {
        Self::new(DEFAULT_PALETTE)
    }
}

impl ColorState {
    pub const fn new(palette: [u16; MAX_PALETTE]) -> Self {
        Self {
            foreground: Pixel::BLACK,
            background: Pixel::BLACK,
            palette,
        }
    }

    #[inline]
    pub const fn palette_color(&self, idx: u8) -> Pixel {
        let i = idx as usize;
        if i < MAX_PALETTE {
            Pixel(self.palette[i])
        } else {
            Pixel::BLACK
        }
    }

    #[inline]
    pub fn set_palette_color(&mut self, idx: u8, color: Pixel) {
        let i = idx as usize;
        if i < MAX_PALETTE {
            self.palette[i] = color.0;
        }
    }

    #[inline]
    pub fn set_foreground(&mut self, idx: u8) {
        self.foreground = self.palette_color(idx);
    }

    #[inline]
    pub fn set_background(&mut self, idx: u8) {
        self.background = self.palette_color(idx);
    }

    #[inline]
    pub fn set_colors(&mut self, fg_idx: u8, bg_idx: u8) {
        self.foreground = self.palette_color(fg_idx);
        self.background = self.palette_color(bg_idx);
    }

    #[inline]
    pub fn set_foreground_id(&mut self, fg: ColorId) {
        self.set_foreground(fg as u8);
    }

    #[inline]
    pub fn set_background_id(&mut self, bg: ColorId) {
        self.set_background(bg as u8);
    }

    #[inline]
    pub fn set_color_ids(&mut self, fg: ColorId, bg: ColorId) {
        self.set_colors(fg as u8, bg as u8);
    }
}
