//! What the plot calls in other modules.
//!
//! The traits stand in for modules that have not landed, with their names, so
//! that each can later be replaced by the module itself: [`Math`] for
//! `vna_core::math`; the formatter types and [`Platform::format`] for
//! `vna_core::fmt`; the drawing part of [`Platform`] for `vna_core::gfx`'s
//! cell surface and tables; [`Screen`] for the display driver; [`Overlay`] for
//! `vna_core::measure`.

use super::board::CELL_BYTES;
use crate::app::{AppState, PlotHooks};

/// One argument of a formatter pattern (`vna_core::fmt::Arg`).
#[derive(Clone, Copy)]
pub enum Arg<'a> {
    Signed(i32),
    Unsigned(u32),
    Float(f32),
    Char(u8),
    Str(&'a [u8]),
}

/// The decimal separator of printed numbers.
#[derive(Clone, Copy)]
pub enum Decimal {
    Dot,
    Comma,
}

/// A formatter or sink failure.
pub struct Error;

/// A byte destination of the formatter.
pub trait Sink {
    fn write(&mut self, bytes: &[u8]) -> Result<(), Error>;
}

/// The `vna_math.c` routines, as the board computes them.
pub trait Math {
    fn sqrtf(x: f32) -> f32;
    /// Ten times the base-10 logarithm.
    fn log10f_x_10(x: f32) -> f32;
    /// `atan2(y, x)` in degrees.
    fn atan2f_deg(y: f32, x: f32) -> f32;
    /// C `(int)x`.
    fn f32_to_i32(x: f32) -> i32;
}

/// The formatter and the cell drawing. A cell is `CELL` by `CELL` RGB565
/// pixels, two bytes each in memory order.
pub trait Platform: Math {
    /// Marker icons: for the plate and then each marker number an upright and
    /// a reversed image, each two bytes per row.
    fn markers() -> &'static [u8];
    /// The 6 by 5 reference position mark.
    fn reference() -> &'static [u8];

    /// `fmt::format`: returns the number of bytes written.
    fn format(sink: &mut dyn Sink, pattern: &[u8], args: &[Arg<'_>], decimal: Decimal) -> usize;
    /// `fmt::format_buf`: returns the number of bytes stored.
    fn format_buf(buffer: &mut [u8], pattern: &[u8], args: &[Arg<'_>], decimal: Decimal) -> usize;

    /// Fills the whole cell.
    fn clear(cell: &mut [u8; CELL_BYTES], color: u16);
    fn pixel(cell: &mut [u8; CELL_BYTES], x: usize, y: usize, color: u16);
    /// `cell_drawline`.
    fn line(cell: &mut [u8; CELL_BYTES], x0: i32, y0: i32, x1: i32, y1: i32, color: u16);
    /// `cell_blit_bitmap`: a 1 bit per pixel image, `w` at most 16.
    fn bitmap(cell: &mut [u8; CELL_BYTES], x: i32, y: i32, w: u32, h: u32, bits: &[u8], color: u16);
    /// One glyph of the normal or small font with its shadow. Returns the
    /// advance.
    fn glyph(
        cell: &mut [u8; CELL_BYTES],
        small: bool,
        x: i32,
        y: i32,
        ch: u8,
        color: u16,
        shadow: u16,
    ) -> i32;
}

/// A screen rectangle in pixels.
#[derive(Clone, Copy)]
pub struct Rect {
    pub x: u16,
    pub y: u16,
    pub w: u16,
    pub h: u16,
}

/// The display (`lcd.c`).
pub trait Screen {
    /// Sends the cells that `next` draws until it returns `None`. `next`
    /// renders into the buffer it is given and returns that cell's screen
    /// rectangle, its rows packed to the rectangle's width. The driver calls it
    /// while the previous cell is on the wire (`lcd_bulk_continue`), may stop
    /// calling after a bus fault, and returns when the display is idle: true if
    /// it called `next` to the end, sent every cell and saw no fault, the last
    /// cell included.
    fn stream_cells(&mut self, next: &mut dyn FnMut(&mut [u8; CELL_BYTES]) -> Option<Rect>)
    -> bool;
    /// `lcd_fill`.
    fn fill(&mut self, rect: Rect, color: u16);
    /// `lcd_drawstring` in the small font.
    fn small_text(&mut self, x: u16, y: u16, text: &[u8], color: u16, background: u16);
    /// `lcd_blitBitmap`.
    fn bitmap(&mut self, rect: Rect, bits: &[u8], color: u16, background: u16);
}

/// Board services the plot reads while drawing.
pub trait System {
    /// `adc_vbat_read`.
    fn battery_millivolts(&mut self) -> i16;
    /// `lastsaveid`: the slot of the active calibration, `0xFFFF` if none.
    fn last_save_slot(&self) -> u16;
    /// `update_backup_data`.
    fn update_backup<const N: usize>(&mut self, state: &AppState<N>);
}

/// Text into the cell being drawn (`cell_printf`).
pub trait CellText {
    fn print(&mut self, x: i32, y: i32, pattern: &[u8], args: &[Arg<'_>]);
}

/// A plot area to redraw after a measurement changed.
pub struct Invalidation {
    pub x0: i32,
    pub y0: i32,
    pub x1: i32,
    pub y1: i32,
    /// Also redraw every marker.
    pub markers: bool,
}

/// The measurement results drawn over the plot (`vna_core::measure`).
pub trait Overlay<const N: usize> {
    /// `measure_set_flag`: why the results need recalculation
    /// ([`MEASURE_AFTER_SWEEP`](super::MEASURE_AFTER_SWEEP),
    /// [`MEASURE_AFTER_MARKER`](super::MEASURE_AFTER_MARKER)).
    fn set_flag(&mut self, flag: u8);
    /// `measure_prepare`, before the cells are drawn.
    fn prepare<H: PlotHooks>(
        &mut self,
        state: &mut AppState<N>,
        plot: &mut H,
    ) -> Option<Invalidation>;
    /// `cell_draw_measure` for the cell at plot position `(x0, y0)`. The plot
    /// calls it only when a measurement is shown, with the measurement color
    /// already selected.
    fn draw(&mut self, state: &AppState<N>, text: &mut dyn CellText, x0: i32, y0: i32);
}

/// No measurement module.
pub struct NoOverlay;

impl<const N: usize> Overlay<N> for NoOverlay {
    fn set_flag(&mut self, _flag: u8) {}
    fn prepare<H: PlotHooks>(&mut self, _: &mut AppState<N>, _: &mut H) -> Option<Invalidation> {
        None
    }
    fn draw(&mut self, _: &AppState<N>, _: &mut dyn CellText, _: i32, _: i32) {}
}
