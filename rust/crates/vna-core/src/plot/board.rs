//! Plot geometry of the two boards (nanovna.h:533–660, icons_marker.c).
//!
//! A firmware image has one board, so the geometry is a type and every value
//! below folds into the code.

/// Cell edge in pixels (`CELLWIDTH` and `CELLHEIGHT`).
pub const CELL: i32 = 32;
/// Bytes of one cell buffer: one half of the display workspace.
pub const CELL_BYTES: usize = (CELL * CELL) as usize * 2;
/// Left margin of the grid inside the plot area (`CELLOFFSETX`).
pub(super) const MARGIN: i32 = 5;
/// Horizontal grid divisions (`NGRIDY`).
pub(super) const DIVISIONS: i32 = 8;
/// Marker icon width and the horizontal offset of its tip.
pub(super) const MARKER_WIDTH: i32 = 11;
pub(super) const MARKER_TIP_X: i32 = 5;

/// A trace point as the plot keeps it.
pub trait Stored: Copy {
    const ZERO: Self;
    fn new(x: u16, y: u16) -> Self;
    fn x(self) -> u16;
    fn y(self) -> u16;
}

/// Three bytes: the column and a byte row, for a plot under 256 rows high.
impl Stored for [u8; 3] {
    const ZERO: Self = [0; 3];
    fn new(x: u16, y: u16) -> Self {
        let [low, high] = x.to_le_bytes();
        [low, high, y as u8]
    }
    fn x(self) -> u16 {
        u16::from_le_bytes([self[0], self[1]])
    }
    fn y(self) -> u16 {
        u16::from(self[2])
    }
}

impl Stored for [u16; 2] {
    const ZERO: Self = [0; 2];
    fn new(x: u16, y: u16) -> Self {
        [x, y]
    }
    fn x(self) -> u16 {
        self[0]
    }
    fn y(self) -> u16 {
        self[1]
    }
}

// Every row the placement code produces is 0 to HEIGHT.
const _: () = assert!(H::HEIGHT <= u8::MAX as i32);

pub trait Board {
    type Point: Stored;

    const LCD_WIDTH: i32;
    const LCD_HEIGHT: i32;
    /// Screen column of the plot area (`OFFSETX`; `OFFSETY` is zero).
    const OFFSET_X: i32;
    /// Grid size (`WIDTH`, `HEIGHT`).
    const WIDTH: i32;
    const HEIGHT: i32;
    /// Normal font: nominal width, glyph rows and line pitch.
    const FONT_WIDTH: i32;
    const FONT_HEIGHT: i32;
    const FONT_LINE: i32;
    /// Small font: nominal width, glyph rows and line pitch.
    const SMALL_WIDTH: i32;
    const SMALL_HEIGHT: i32;
    const SMALL_LINE: i32;
    const MARKER_HEIGHT: i32;
    /// Touch pick-up radius for a marker (`MARKER_PICKUP_DISTANCE`).
    const PICKUP: i32;
    const BATTERY_X: u16;
    const BATTERY_Y: u16;
    /// Text columns and row of the frequency line (`FREQUENCIES_*`).
    const FREQUENCIES_X2: i32;
    const FREQUENCIES_X3: i32;
    const FREQUENCIES_Y: i32;
    const MENU_BUTTON_WIDTH: i32;
    const FFT_SIZE: u32;
    /// `MARKER_FREQ` after the delta symbol, and the room it takes.
    const MARKER_FREQUENCY: &'static [u8];
    const MARKER_FREQUENCY_WIDTH: i32;

    const GRID_Y: i32 = Self::HEIGHT / DIVISIONS;
    /// Right column of the grid value labels (`GRID_X_TEXT`).
    const GRID_TEXT_X: i32 = Self::WIDTH - 5 * Self::SMALL_WIDTH;
    const AREA_WIDTH: i32 = MARGIN + Self::WIDTH + 1 + 4;
    const AREA_HEIGHT: i32 = Self::HEIGHT + 1;
    /// Center and radius of the Smith and polar charts.
    const CENTER_X: i32 = MARGIN + Self::WIDTH / 2;
    const CENTER_Y: i32 = Self::HEIGHT / 2;
    const RADIUS: i32 = Self::HEIGHT / 2;
    /// Rows of the dirty-cell map.
    const MAP_ROWS: usize = ((Self::LCD_HEIGHT + CELL - 1) / CELL) as usize;
}

/// NanoVNA-H, 320 × 240.
pub struct H;

impl Board for H {
    type Point = [u8; 3];

    const LCD_WIDTH: i32 = 320;
    const LCD_HEIGHT: i32 = 240;
    const OFFSET_X: i32 = 10;
    const WIDTH: i32 = 300;
    const HEIGHT: i32 = 232;
    const FONT_WIDTH: i32 = 6;
    const FONT_HEIGHT: i32 = 10;
    const FONT_LINE: i32 = 11;
    const SMALL_WIDTH: i32 = 5;
    const SMALL_HEIGHT: i32 = 7;
    const SMALL_LINE: i32 = 8;
    const MARKER_HEIGHT: i32 = 12;
    const PICKUP: i32 = 20;
    const BATTERY_X: u16 = 1;
    const BATTERY_Y: u16 = 1;
    const FREQUENCIES_X2: i32 = 205;
    const FREQUENCIES_X3: i32 = 130;
    const FREQUENCIES_Y: i32 = 233;
    const MENU_BUTTON_WIDTH: i32 = 79;
    const FFT_SIZE: u32 = 256;
    const MARKER_FREQUENCY: &'static [u8] = b"\x17%.3qHz";
    const MARKER_FREQUENCY_WIDTH: i32 = 67;
}

/// NanoVNA-H4, 480 × 320. Both font roles use the same 7 × 11 font.
pub struct H4;

impl Board for H4 {
    type Point = [u16; 2];

    const LCD_WIDTH: i32 = 480;
    const LCD_HEIGHT: i32 = 320;
    const OFFSET_X: i32 = 15;
    const WIDTH: i32 = 455;
    const HEIGHT: i32 = 304;
    const FONT_WIDTH: i32 = 7;
    const FONT_HEIGHT: i32 = 11;
    const FONT_LINE: i32 = 11;
    const SMALL_WIDTH: i32 = 7;
    const SMALL_HEIGHT: i32 = 11;
    const SMALL_LINE: i32 = 11;
    const MARKER_HEIGHT: i32 = 14;
    const PICKUP: i32 = 30;
    const BATTERY_X: u16 = 3;
    const BATTERY_Y: u16 = 2;
    const FREQUENCIES_X2: i32 = 326;
    const FREQUENCIES_X3: i32 = 206;
    const FREQUENCIES_Y: i32 = 307;
    const MENU_BUTTON_WIDTH: i32 = 91;
    const FFT_SIZE: u32 = 512;
    const MARKER_FREQUENCY: &'static [u8] = b"\x17%qHz";
    const MARKER_FREQUENCY_WIDTH: i32 = 116;
}
