//! The write position of an annotation, standing for C's `xp` and `yp`.
//!
//! Every print also moves down one line, which is what `measure.c` does between
//! most of its `cell_printf` calls, so call sites carry no position. The helpers
//! are not inlined: each builds its argument array once.

use super::CellText;
use crate::fmt::Arg;

pub(super) struct Cell<'a, T: ?Sized> {
    pub text: &'a mut T,
    pub x: i32,
    pub y: i32,
    /// Line pitch.
    pub height: i32,
}

impl<T: CellText + ?Sized> Cell<'_, T> {
    /// Leave a line empty.
    pub fn down(&mut self) {
        self.y += self.height;
    }

    #[inline(never)]
    pub fn print(&mut self, pattern: &[u8], args: &[Arg<'_>]) {
        self.text.print(self.x, self.y, pattern, args);
        self.down();
    }

    #[inline(never)]
    pub fn text(&mut self, pattern: &[u8]) {
        self.print(pattern, &[]);
    }

    #[inline(never)]
    pub fn float(&mut self, pattern: &[u8], value: f32) {
        self.print(pattern, &[Arg::Float(value)]);
    }

    #[inline(never)]
    pub fn floats(&mut self, pattern: &[u8], first: f32, second: f32) {
        self.print(pattern, &[Arg::Float(first), Arg::Float(second)]);
    }
}
