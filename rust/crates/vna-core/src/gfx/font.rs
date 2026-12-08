//! Flash-resident font and icon tables and glyph metrics.

use super::generated::{
    BUTTON_ICONS, FONT_5X7_HEIGHT, FONT_5X7_STR_HEIGHT, FONT_5X7_WIDTH, FONT_6X10_HEIGHT,
    FONT_6X10_STR_HEIGHT, FONT_6X10_WIDTH, FONT_7X11B_HEIGHT, FONT_7X11B_STR_HEIGHT,
    FONT_7X11B_WIDTH, FONT_END_CHAR, FONT_START_CHAR, MARKER_BITMAP_SET1, MARKER_BITMAP_SET2,
    MARKER_SET1_HEIGHT, MARKER_SET1_WIDTH, MARKER_SET1_X_OFFSET, MARKER_SET1_Y_OFFSET,
    MARKER_SET2_HEIGHT, MARKER_SET2_WIDTH, MARKER_SET2_X_OFFSET, MARKER_SET2_Y_OFFSET,
    NUM_FONT_HEIGHT, NUMFONT16X22, X5X7_BITS, X6X10_BITS, X7X11B_BITS,
};

/// Font variant selected by `lcd_set_font` / `cell_set_font`.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum FontKind {
    Small,
    Normal,
}

/// Metrics and flash slice for a proportional 1bpp (<= 9 px wide) bitmap font.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct FontSpec {
    pub nominal_width: u8,
    pub height: u8,
    pub str_height: u8,
    pub data: &'static [u8],
}

pub const FONT_5X7: FontSpec = FontSpec {
    nominal_width: FONT_5X7_WIDTH,
    height: FONT_5X7_HEIGHT,
    str_height: FONT_5X7_STR_HEIGHT,
    data: &X5X7_BITS,
};

pub const FONT_6X10: FontSpec = FontSpec {
    nominal_width: FONT_6X10_WIDTH,
    height: FONT_6X10_HEIGHT,
    str_height: FONT_6X10_STR_HEIGHT,
    data: &X6X10_BITS,
};

pub const FONT_7X11B: FontSpec = FontSpec {
    nominal_width: FONT_7X11B_WIDTH,
    height: FONT_7X11B_HEIGHT,
    str_height: FONT_7X11B_STR_HEIGHT,
    data: &X7X11B_BITS,
};

/// Normal and small font pair configured per board.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct FontSet {
    pub normal: FontSpec,
    pub small: FontSpec,
}

impl FontSet {
    /// NanoVNA-H (`_USE_FONT_ = 1`, `_USE_SMALL_FONT_ = 0`).
    pub const H: Self = Self {
        normal: FONT_6X10,
        small: FONT_5X7,
    };

    /// NanoVNA-H4 (`_USE_FONT_ = 2`, `_USE_SMALL_FONT_ = 2`).
    pub const H4: Self = Self {
        normal: FONT_7X11B,
        small: FONT_7X11B,
    };

    #[inline]
    pub const fn get(&self, kind: FontKind) -> &FontSpec {
        match kind {
            FontKind::Small => &self.small,
            FontKind::Normal => &self.normal,
        }
    }
}

/// Decoded glyph dimensions and row bitmap slice.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Glyph<'a> {
    /// Advance width in pixels (`FONT_GET_WIDTH`).
    pub width: u8,
    /// Blit width in pixels (`step` in `lcd.c`).
    pub step: u8,
    /// Row-major MSB-first bitmap rows (`height` bytes).
    pub rows: &'a [u8],
}

impl FontSpec {
    /// Look up `ch` in `[0x16, 0x7f)`, returning its row-major bitmap slice.
    #[inline(never)]
    pub fn glyph_rows(&self, ch: u8) -> Option<&'static [u8]> {
        if ch < FONT_START_CHAR || ch >= FONT_END_CHAR {
            return None;
        }
        let stride = usize::from(self.height);
        let offset = usize::from(ch - FONT_START_CHAR) * stride;
        self.data.get(offset..offset + stride)
    }

    /// Decode `(width, step)` from a glyph row slice returned by [`Self::glyph_rows`].
    #[inline]
    pub fn glyph_metrics(&self, rows: &[u8]) -> Option<(u8, u8)> {
        let &first = rows.first()?;
        let width = 8 - (first & 0x07);
        let step = if self.nominal_width > 8 && width <= 8 {
            9
        } else {
            width
        };
        Some((width, step))
    }

    /// Look up `ch` in `[0x16, 0x7f)`. Returns `None` if outside the font range.
    #[inline]
    pub fn glyph(&self, ch: u8) -> Option<Glyph<'static>> {
        let rows = self.glyph_rows(ch)?;
        let (width, step) = self.glyph_metrics(rows)?;
        Some(Glyph { width, step, rows })
    }
}

/// Keypad glyph indices matching `KP_*` in `nanovna.h`.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
#[repr(u8)]
pub enum KpGlyph {
    Digit0 = 0,
    Digit1 = 1,
    Digit2 = 2,
    Digit3 = 3,
    Digit4 = 4,
    Digit5 = 5,
    Digit6 = 6,
    Digit7 = 7,
    Digit8 = 8,
    Digit9 = 9,
    Period = 10,
    Minus = 11,
    Backspace = 12,
    Kilo = 13,
    Mega = 14,
    Giga = 15,
    Milli = 16,
    Micro = 17,
    Nano = 18,
    Pico = 19,
    X1 = 20,
    Enter = 21,
    Percent = 22,
}

pub const NUM_FONT_GLYPH_BYTES: usize = 2 * NUM_FONT_HEIGHT as usize;
pub const NUM_FONT_GLYPH_COUNT: usize = NUMFONT16X22.len() / NUM_FONT_GLYPH_BYTES;

/// Return the 16x22 bitmap for keypad glyph index `idx` (`0..23`).
#[inline]
pub fn num_font_glyph(idx: u8) -> Option<&'static [u8]> {
    let start = usize::from(idx) * NUM_FONT_GLYPH_BYTES;
    NUMFONT16X22.get(start..start + NUM_FONT_GLYPH_BYTES)
}

/// Return the 11x11 menu button icon bitmap for index `idx` (`0..6`).
#[inline]
pub fn button_icon(idx: usize) -> Option<&'static [u8]> {
    const STRIDE: usize = 2 * 11;
    let start = idx.checked_mul(STRIDE)?;
    BUTTON_ICONS.get(start..start + STRIDE)
}

/// Marker bitmap metrics for a board target.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct MarkerSet {
    pub width: u16,
    pub height: u16,
    pub x_offset: u16,
    pub y_offset: u16,
    pub data: &'static [u8],
}

impl MarkerSet {
    pub const H: Self = Self {
        width: MARKER_SET1_WIDTH,
        height: MARKER_SET1_HEIGHT,
        x_offset: MARKER_SET1_X_OFFSET,
        y_offset: MARKER_SET1_Y_OFFSET,
        data: &MARKER_BITMAP_SET1,
    };

    pub const H4: Self = Self {
        width: MARKER_SET2_WIDTH,
        height: MARKER_SET2_HEIGHT,
        x_offset: MARKER_SET2_X_OFFSET,
        y_offset: MARKER_SET2_Y_OFFSET,
        data: &MARKER_BITMAP_SET2,
    };

    #[inline]
    pub fn bitmap(&self, index: usize) -> Option<&'static [u8]> {
        let stride = 4 * usize::from(self.height);
        let start = index.checked_mul(stride)?;
        self.data.get(start..start + 2 * usize::from(self.height))
    }

    #[inline]
    pub fn reverse_bitmap(&self, index: usize) -> Option<&'static [u8]> {
        let h = usize::from(self.height);
        let stride = 4 * h;
        let start = index.checked_mul(stride)? + 2 * h;
        self.data.get(start..start + 2 * h)
    }
}
