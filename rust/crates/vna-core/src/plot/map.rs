//! The dirty-cell map (plot.c:35–48, 377–430).

use super::board::CELL;

/// Rows of the largest board; each row holds one bit per cell column.
pub(super) const ROWS: usize = 10;

/// Cells that must be redrawn.
pub struct DirtyMap {
    pub(super) rows: [u16; ROWS],
}

impl DirtyMap {
    pub(super) const fn new() -> Self {
        Self { rows: [0; ROWS] }
    }

    pub(super) fn set_all(&mut self, value: u16) {
        self.rows = [value; ROWS];
    }

    /// Marks the cells of the columns `x0..=x1` in the rows `y0..=y1`.
    fn mark(&mut self, x0: i32, mut y0: i32, x1: i32, y1: i32) {
        let mask = (((1u32 << (x1 - x0 + 1)) - 1) << x0) as u16;
        while y0 <= y1 {
            if let Some(row) = self.rows.get_mut(y0 as usize) {
                *row |= mask;
            }
            y0 += 1;
        }
    }

    /// `invalidate_rect`: marks every cell that a pixel rectangle touches.
    pub fn invalidate(&mut self, x0: i32, y0: i32, x1: i32, y1: i32) {
        self.mark(x0 / CELL, y0 / CELL, x1 / CELL, y1 / CELL);
    }

    /// `mark_line`: marks the cells of the box around a line between two points.
    pub(super) fn line(&mut self, x1: u16, y1: u16, x2: u16, y2: u16) {
        let (x1, x2) = (i32::from(x1) / CELL, i32::from(x2) / CELL);
        let (y1, y2) = (i32::from(y1) / CELL, i32::from(y2) / CELL);
        self.mark(x1.min(x2), y1.min(y2), x1.max(x2), y1.max(y2));
    }
}
