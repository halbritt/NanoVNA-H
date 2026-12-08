//! The dirty-cell map (plot.c:35–48, 377–430).

use super::board::CELL;

/// Rows of the largest board; each row holds one bit per cell column.
pub(super) const ROWS: usize = 10;

/// The ARM shift by a register, which C relies on for rectangles that are
/// inverted or off the screen: the count is the low byte, and 32 or more
/// gives zero.
fn shift_left(value: u32, count: i32) -> u32 {
    value.checked_shl(count as u32 & 0xff).unwrap_or(0)
}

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
        let mask = shift_left(shift_left(1, x1 - x0 + 1).wrapping_sub(1), x0) as u16;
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

#[cfg(test)]
mod tests {
    use super::*;

    /// `x0, y0, x1, y1` in cells.
    type Cells = (i32, i32, i32, i32);

    /// What `invalidate_rect_func` of the cb6427c F072 image marks in its
    /// eight rows, run under an emulator. For inverted and off-screen columns
    /// that is the ARM shift, which gives zero for a count of 32 or more.
    const IMAGE: [(Cells, [u16; 8]); 12] = [
        ((1, 0, 3, 2), [0x000e, 0x000e, 0x000e, 0, 0, 0, 0, 0]),
        ((9, 7, 9, 7), [0, 0, 0, 0, 0, 0, 0, 0x0200]),
        ((5, 1, 4, 1), [0; 8]),
        ((5, 1, 2, 1), [0, 0xffe0, 0, 0, 0, 0, 0, 0]),
        ((0, 0, 31, 0), [0xffff, 0, 0, 0, 0, 0, 0, 0]),
        ((0, 0, 40, 0), [0xffff, 0, 0, 0, 0, 0, 0, 0]),
        ((14, 0, 18, 0), [0xc000, 0, 0, 0, 0, 0, 0, 0]),
        ((40, 0, 41, 0), [0; 8]),
        ((-1, 0, 2, 0), [0; 8]),
        ((0, 6, 0, 12), [0, 0, 0, 0, 0, 0, 1, 1]),
        ((0, 3, 3, 1), [0; 8]),
        ((0, 8, 3, 20), [0; 8]),
    ];

    fn marked((x0, y0, x1, y1): Cells) -> [u16; ROWS] {
        let mut map = DirtyMap::new();
        map.invalidate(x0 * CELL, y0 * CELL, x1 * CELL, y1 * CELL);
        map.rows
    }

    #[test]
    fn any_rectangle_marks_what_the_image_marks() {
        for (cells, expected) in IMAGE {
            assert_eq!(marked(cells)[..8], expected, "{cells:?}");
        }
        // Rows above the screen are skipped by the unsigned test in the C
        // source; the image, whose callers pass none, does not keep it.
        assert_eq!(marked((0, -2, 0, 1))[..3], [1, 1, 0]);
    }
}
