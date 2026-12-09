//! Cell-buffer software rendering primitives (32x32 RGB565 cells for plot/UI).

use super::color::Pixel;
use super::font::{FONT_5X7, FontSpec};
use super::text::{Arg, Decimal};

/// Default cell dimensions (`CELLWIDTH = 32`, `CELLHEIGHT = 32` in `nanovna.h`).
pub const CELL_WIDTH: usize = 32;
pub const CELL_HEIGHT: usize = 32;
pub const CELL_BYTES: usize = CELL_WIDTH * CELL_HEIGHT * 2;

/// Packed `(x, y)` coordinate passed in one register (`r1`) to avoid stack arguments.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
#[repr(transparent)]
pub struct CellPos(pub u32);

impl CellPos {
    #[inline]
    pub const fn new(x: i16, y: i16) -> Self {
        Self(((x as u16) as u32) | (((y as u16) as u32) << 16))
    }

    #[inline]
    pub const fn x(self) -> i32 {
        (self.0 as i16) as i32
    }

    #[inline]
    pub const fn y(self) -> i32 {
        (self.0 as i32) >> 16
    }
}

/// Mutable view over one 2 KiB RGB565 cell buffer (`Workspace::cells()`, fixed 32x32 stride).
pub struct CellSurface<'a> {
    buf: &'a mut [[u8; 2]; CELL_WIDTH * CELL_HEIGHT],
    pub fg: Pixel,
    pub shadow: Pixel,
    pub font: &'static FontSpec,
    pub decimal: Decimal,
}

impl<'a> CellSurface<'a> {
    /// Wrap a 32x32 cell buffer (`CELL_BYTES == 2048` bytes).
    ///
    /// Returns `None` if `buf.len() < CELL_BYTES`.
    pub fn new(buf: &'a mut [u8]) -> Option<Self> {
        let slice = buf.get_mut(..CELL_BYTES)?;
        let (chunks, _) = slice.as_chunks_mut::<2>();
        let arr: &'a mut [[u8; 2]; CELL_WIDTH * CELL_HEIGHT] = chunks.try_into().ok()?;
        Some(Self {
            buf: arr,
            fg: Pixel::WHITE,
            shadow: Pixel::BLACK,
            font: &FONT_5X7,
            decimal: Decimal::Dot,
        })
    }

    #[inline]
    pub fn set_decimal(&mut self, decimal: Decimal) {
        self.decimal = decimal;
    }

    #[inline]
    pub fn set_colors(&mut self, fg: Pixel, shadow: Pixel) {
        self.fg = fg;
        self.shadow = shadow;
    }

    #[inline]
    pub fn set_font(&mut self, font: &'static FontSpec) {
        self.font = font;
    }

    pub fn with_size(buf: &'a mut [u8], width: usize, height: usize) -> Option<Self> {
        if width != CELL_WIDTH || height != CELL_HEIGHT {
            return None;
        }
        Self::new(buf)
    }

    #[inline]
    pub const fn width(&self) -> usize {
        CELL_WIDTH
    }

    #[inline]
    pub const fn height(&self) -> usize {
        CELL_HEIGHT
    }

    #[inline]
    pub fn as_bytes(&self) -> &[u8] {
        self.buf.as_flattened()
    }

    #[inline]
    pub fn clear(&mut self, color: Pixel) {
        self.buf.fill(color.to_wire_bytes());
    }

    /// Write a pixel without bounds panics after clamping/checking `(x, y) < (32, 32)`.
    #[inline]
    fn write_cell_px(&mut self, x: usize, y: usize, px: [u8; 2]) {
        self.buf[((y & 31) << 5) | (x & 31)] = px;
    }

    #[inline]
    pub fn put_pixel(&mut self, x: usize, y: usize, color: Pixel) {
        if x < CELL_WIDTH && y < CELL_HEIGHT {
            self.write_cell_px(x, y, color.to_wire_bytes());
        }
    }

    #[inline]
    pub fn get_pixel(&self, x: usize, y: usize) -> Option<Pixel> {
        if x < CELL_WIDTH && y < CELL_HEIGHT {
            Some(Pixel::from_wire_bytes(self.buf[((y & 31) << 5) | (x & 31)]))
        } else {
            None
        }
    }

    /// Draw a clipped Bresenham line into the cell matching `cell_drawline` (`plot.c:236-268`).
    pub fn draw_line(&mut self, p0: CellPos, p1: CellPos, color: Pixel) {
        let (mut x0, mut y0, mut x1, mut y1) = (p0.x(), p0.y(), p1.x(), p1.y());
        let cw = CELL_WIDTH as i32;
        let ch = CELL_HEIGHT as i32;
        if (x0 < 0 && x1 < 0) || (y0 < 0 && y1 < 0) || (x0 >= cw && x1 >= cw) || (y0 >= ch && y1 >= ch) {
            return;
        }
        if y1 < y0 {
            core::mem::swap(&mut x0, &mut x1);
            core::mem::swap(&mut y0, &mut y1);
        }
        let mut dx = x0 - x1;
        let mut sx = 1;
        if dx > 0 {
            dx = -dx;
            sx = -1;
        }
        let dy = y1 - y0;
        let mut err = (if dy + dx < 0 { -dx } else { -dy }) / 2;
        let px = color.to_wire_bytes();
        let end_idx = y1 * cw + x1;
        loop {
            if (x0 as u32) < (CELL_WIDTH as u32) && (y0 as u32) < (CELL_HEIGHT as u32) {
                self.write_cell_px(x0 as usize, y0 as usize, px);
            }
            if y0 >= 0 && y0 * cw + x0 == end_idx {
                return;
            }
            let e2 = err;
            if e2 > dx {
                err -= dy;
                x0 += sx;
            }
            if e2 < dy {
                err -= dx;
                y0 += 1;
                if y0 >= ch {
                    return;
                }
            }
        }
    }

    /// Blit a 1bpp bitmap into the cell matching `cell_blit_bitmap` (`plot.c:271-284`).
    pub fn blit_bitmap(&mut self, x: i32, mut y: i32, w: u32, h: u32, bmp: &[u8]) {
        if w == 0 || h == 0 {
            return;
        }
        let x1 = x + w as i32;
        let mut y1 = y + h as i32;
        if x1 <= 0 || y1 <= 0 || x >= CELL_WIDTH as i32 {
            return;
        }
        let ch = CELL_HEIGHT as i32;
        if y1 > ch {
            y1 = ch;
        }
        let row_bytes = ((w as usize) + 7) >> 3;
        let mut bmp_offset = 0usize;
        if y < 0 {
            bmp_offset = (-y as usize) * row_bytes;
            y = 0;
        }
        let fg_bytes = self.fg.to_wire_bytes();
        let mut bits = 0u8;
        while y < y1 {
            let row_base = (y as usize & 31) << 5;
            for r in 0..w {
                if (r & 7) == 0 {
                    bits = bmp.get(bmp_offset).copied().unwrap_or(0);
                    bmp_offset += 1;
                }
                let px_x = x + r as i32;
                if (bits & 0x80) != 0 && (px_x as u32) < (CELL_WIDTH as u32) {
                    self.buf[row_base | (px_x as usize & 31)] = fg_bytes;
                }
                bits <<= 1;
            }
            y += 1;
        }
    }

    /// Blit a 1bpp bitmap with 1px shadow border matching `cell_blit_bitmap_shadow` (`plot.c:288-309`).
    pub fn blit_bitmap_shadow(&mut self, mut x: i32, mut y: i32, w: u32, h: u32, bmp: &[u8]) {
        if w.wrapping_sub(1) >= 30 || h == 0 {
            return;
        }
        let x1 = x + w as i32 + 2;
        let y1 = y + h as i32 + 2;
        if x1 <= 0 || y1 <= 0 || x >= CELL_WIDTH as i32 || y >= CELL_HEIGHT as i32 {
            return;
        }
        let bmp_w = ((w as usize) + 7) >> 3;
        let mask = 0xFFFF_FFFFu32 << (32 - w);
        let mut sh1 = 0u32;
        let mut sh2 = 0u32;
        let mut bmp_off = 0u32;
        if x < 0 {
            bmp_off = (-x) as u32;
            x = 0;
        }
        let mut row_ptr = 0usize;
        let fg_bytes = self.fg.to_wire_bytes();
        let sh_bytes = self.shadow.to_wire_bytes();
        let ch = CELL_HEIGHT as i32;

        while y < y1 && y < ch {
            let mut sh0 = sh1;
            sh1 = sh2;
            sh2 = if y < y1 - 2 {
                let mut v = 0u32;
                let mut k = 0usize;
                while k < bmp_w {
                    v = (v << 8) | u32::from(bmp.get(row_ptr + k).copied().unwrap_or(0));
                    k += 1;
                }
                (v << ((4 - bmp_w) * 8)) & mask
            } else {
                0
            };
            row_ptr += bmp_w;
            if y < 0 {
                y += 1;
                continue;
            }
            let mut b = sh1 >> 1;
            sh0 |= sh1 | sh2;
            sh0 |= (sh0 >> 1) | (sh0 >> 2);
            if bmp_off != 0 {
                b <<= bmp_off;
                sh0 <<= bmp_off;
            }
            let row_base = (y as usize & 31) << 5;
            let mut px_x = x as usize;
            while px_x < CELL_WIDTH && sh0 != 0 {
                let dst = &mut self.buf[row_base | (px_x & 31)];
                if (b & (1 << 31)) != 0 {
                    *dst = fg_bytes;
                } else if (sh0 & (1 << 31)) != 0 {
                    *dst = sh_bytes;
                }
                px_x += 1;
                sh0 <<= 1;
                b <<= 1;
            }
            y += 1;
        }
    }

    #[inline(never)]
    fn draw_char_inner(&mut self, pos: CellPos, ch: u8, shadow: bool) -> i32 {
        let Some(rows) = self.font.glyph_rows(ch) else {
            return 0;
        };
        let Some((width, _)) = self.font.glyph_metrics(rows) else {
            return 0;
        };
        let h = u32::from(self.font.height);
        if shadow {
            self.blit_bitmap_shadow(pos.x() - 1, pos.y() - 1, u32::from(width), h, rows);
        } else {
            self.blit_bitmap(pos.x(), pos.y(), u32::from(width), h, rows);
        }
        i32::from(width)
    }

    #[inline(never)]
    fn draw_text_inner(&mut self, pos: CellPos, bytes: &[u8], shadow: bool) -> i32 {
        let mut x = pos.x();
        let y = pos.y() as i16;
        let fh = i32::from(self.font.height);
        let cw = CELL_WIDTH as i32;
        let ch = CELL_HEIGHT as i32;
        if ((pos.y() + fh) as u32) >= ((ch + fh) as u32) || x >= cw {
            return 0;
        }
        for &b in bytes {
            if x >= cw {
                break;
            }
            x += self.draw_char_inner(CellPos::new(x as i16, y), b, shadow);
        }
        x
    }

    /// Draw one character without shadow at `pos`, returning horizontal advance width.
    #[inline]
    pub fn draw_char(&mut self, pos: CellPos, ch: u8) -> i32 {
        self.draw_char_inner(pos, ch, false)
    }

    /// Draw one character with 1px shadow at `pos`, returning horizontal advance width.
    #[inline]
    pub fn draw_char_shadow(&mut self, pos: CellPos, ch: u8) -> i32 {
        self.draw_char_inner(pos, ch, true)
    }

    /// Draw a byte string without shadow (`cell_printf` clipping, `plot.c:351-375`).
    #[inline]
    pub fn draw_text(&mut self, pos: CellPos, bytes: &[u8]) -> i32 {
        self.draw_text_inner(pos, bytes, false)
    }

    /// Draw a byte string with 1px shadow border (`_USE_SHADOW_TEXT_`).
    #[inline]
    pub fn draw_text_shadow(&mut self, pos: CellPos, bytes: &[u8]) -> i32 {
        self.draw_text_inner(pos, bytes, true)
    }

    #[inline(never)]
    fn draw_printf_inner(
        &mut self,
        pos: CellPos,
        pattern: &[u8],
        args: &[Arg<'_>],
        shadow: bool,
    ) -> usize {
        struct CellTextStream<'a, 'b> {
            cell: &'a mut CellSurface<'b>,
            x: i32,
            y: i16,
            shadow: bool,
        }
        impl crate::fmt::Sink for CellTextStream<'_, '_> {
            #[inline(never)]
            fn write(&mut self, bytes: &[u8]) -> Result<(), crate::fmt::Error> {
                for &ch in bytes {
                    if self.x < CELL_WIDTH as i32 {
                        self.x += self.cell.draw_char_inner(CellPos::new(self.x as i16, self.y), ch, self.shadow);
                    }
                }
                Ok(())
            }
        }
        let fh = i32::from(self.font.height);
        if ((pos.y() + fh) as u32) >= (CELL_HEIGHT as i32 + fh) as u32 || pos.x() >= CELL_WIDTH as i32 {
            return 0;
        }
        let dec = self.decimal;
        let mut s = CellTextStream {
            cell: self,
            x: pos.x(),
            y: pos.y() as i16,
            shadow,
        };
        crate::fmt::format(&mut s, pattern, args, dec).unwrap_or(0)
    }

    /// Formatted text into a cell without shadow via `vna_core::fmt::format` (`plot.c:359`).
    ///
    /// Any prefix bytes emitted before a `fmt::Error` stay drawn in the cell;
    /// returns `n` on `Ok(n)` or `0` on `fmt::Error`.
    #[inline]
    pub fn draw_printf(&mut self, pos: CellPos, pattern: &[u8], args: &[Arg<'_>]) -> usize {
        self.draw_printf_inner(pos, pattern, args, false)
    }

    /// Formatted text into a cell with 1px shadow border via `vna_core::fmt::format`.
    ///
    /// Any prefix bytes emitted before a `fmt::Error` stay drawn in the cell;
    /// returns `n` on `Ok(n)` or `0` on `fmt::Error`.
    #[inline]
    pub fn draw_printf_shadow(&mut self, pos: CellPos, pattern: &[u8], args: &[Arg<'_>]) -> usize {
        self.draw_printf_inner(pos, pattern, args, true)
    }
}
