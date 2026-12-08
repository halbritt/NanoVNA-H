//! `cell_printf` (plot.c:343–377): formatter output drawn glyph by glyph into
//! the cell being rendered.

use core::marker::PhantomData;

use super::board::{CELL, CELL_BYTES};
use super::seam::{Arg, CellText, Decimal, Error, Platform, Sink};

/// The cell buffer and the drawing state that C keeps in globals.
pub(super) struct Painter<'a, P> {
    pub(super) cell: &'a mut [u8; CELL_BYTES],
    pub(super) small: bool,
    /// The C `foreground_color`.
    pub(super) color: u16,
    pub(super) shadow: u16,
    pub(super) decimal: Decimal,
    /// The normal font height, which C clips by even for small text.
    pub(super) height: i32,
    pub(super) platform: PhantomData<P>,
}

struct Cursor<'a, 'b, P> {
    painter: &'a mut Painter<'b, P>,
    x: i32,
    y: i32,
}

impl<P: Platform> Sink for Cursor<'_, '_, P> {
    fn write(&mut self, bytes: &[u8]) -> Result<(), Error> {
        let painter = &mut *self.painter;
        for &ch in bytes {
            if self.x < CELL {
                self.x += P::glyph(
                    painter.cell,
                    painter.small,
                    self.x,
                    self.y,
                    ch,
                    painter.color,
                    painter.shadow,
                );
            }
        }
        Ok(())
    }
}

impl<P: Platform> Painter<'_, P> {
    /// Returns the formatted length, or zero for text that starts above, below
    /// or right of the cell, which C does not format.
    pub(super) fn print(&mut self, x: i32, y: i32, pattern: &[u8], args: &[Arg<'_>]) -> usize {
        if (y + self.height) as u32 >= (CELL + self.height) as u32 || x >= CELL {
            return 0;
        }
        let decimal = self.decimal;
        let mut cursor = Cursor {
            painter: self,
            x,
            y,
        };
        P::format(&mut cursor, pattern, args, decimal)
    }
}

impl<P: Platform> CellText for Painter<'_, P> {
    fn print(&mut self, x: i32, y: i32, pattern: &[u8], args: &[Arg<'_>]) {
        Painter::print(self, x, y, pattern, args);
    }
}
