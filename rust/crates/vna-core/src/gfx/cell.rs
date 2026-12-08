//! Cell-buffer software rendering primitives (32x32 RGB565 cells for plot/UI).

use super::color::Pixel;
use super::font::FontSpec;

/// Default cell dimensions (`CELLWIDTH = 32`, `CELLHEIGHT = 32` in `nanovna.h`).
pub const CELL_WIDTH: usize = 32;
pub const CELL_HEIGHT: usize = 32;
pub const CELL_BYTES: usize = CELL_WIDTH * CELL_HEIGHT * 2;

/// Mutable view over one 2 KiB RGB565 cell buffer (`Workspace::cells()`, fixed 32x32 stride).
pub struct CellSurface<'a> {
    buf: &'a mut [[u8; 2]; CELL_WIDTH * CELL_HEIGHT],
}

impl<'a> CellSurface<'a> {
    /// Wrap a 32x32 cell buffer (`CELL_BYTES == 2048` bytes).
    ///
    /// Returns `None` if `buf.len() < CELL_BYTES`.
    pub fn new(buf: &'a mut [u8]) -> Option<Self> {
        let slice = buf.get_mut(..CELL_BYTES)?;
        let (chunks, _) = slice.as_chunks_mut::<2>();
        let arr: &'a mut [[u8; 2]; CELL_WIDTH * CELL_HEIGHT] = chunks.try_into().ok()?;
        Some(Self { buf: arr })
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

    #[inline]
    pub fn put_pixel(&mut self, x: usize, y: usize, color: Pixel) {
        if x < CELL_WIDTH && y < CELL_HEIGHT {
            self.buf[(y << 5) | x] = color.to_wire_bytes();
        }
    }

    #[inline]
    pub fn get_pixel(&self, x: usize, y: usize) -> Option<Pixel> {
        if x < CELL_WIDTH && y < CELL_HEIGHT {
            Some(Pixel::from_wire_bytes(self.buf[(y << 5) | x]))
        } else {
            None
        }
    }

    /// Draw a clipped Bresenham line into the cell matching `cell_drawline` (`plot.c:236-268`).
    pub fn draw_line(&mut self, mut x0: i32, mut y0: i32, mut x1: i32, mut y1: i32, color: Pixel) {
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

        if y0 < 0 {
            loop {
                let e2 = err;
                if e2 > dx {
                    err -= dy;
                    x0 += sx;
                }
                if e2 < dy {
                    err -= dx;
                    y0 += 1;
                    if y0 == 0 {
                        break;
                    }
                }
            }
        }

        let px = color.to_wire_bytes();
        loop {
            if (x0 as u32) < (CELL_WIDTH as u32) && (y0 as u32) < (CELL_HEIGHT as u32) {
                self.buf[((y0 as usize) << 5) | (x0 as usize)] = px;
            }
            if x0 == x1 && y0 == y1 {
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
    pub fn blit_bitmap(&mut self, x: i32, mut y: i32, w: u32, h: u32, bmp: &[u8], fg: Pixel) {
        if w == 0 || h == 0 {
            return;
        }
        let x1 = x + w as i32;
        let mut y1 = y + h as i32;
        if x1 <= 0 || y1 <= 0 || x >= CELL_WIDTH as i32 || y >= CELL_HEIGHT as i32 {
            return;
        }
        let ch = CELL_HEIGHT as i32;
        if y1 > ch {
            y1 = ch;
        }
        let row_bytes = (w as usize).div_ceil(8);
        let mut bmp_offset = 0usize;
        if y < 0 {
            bmp_offset = (-y as usize) * row_bytes;
            y = 0;
        }
        let fg_bytes = fg.to_wire_bytes();
        let mut bits = 0u8;
        while y < y1 {
            let row_base = (y as usize) << 5;
            for r in 0..w {
                if (r & 7) == 0 {
                    bits = bmp.get(bmp_offset).copied().unwrap_or(0);
                    bmp_offset += 1;
                }
                let px_x = x + r as i32;
                if (bits & 0x80) != 0 && (px_x as u32) < (CELL_WIDTH as u32) {
                    self.buf[row_base | (px_x as usize)] = fg_bytes;
                }
                bits <<= 1;
            }
            y += 1;
        }
    }

    /// Blit a 1bpp bitmap with 1px shadow border matching `cell_blit_bitmap_shadow` (`plot.c:288-309`).
    pub fn blit_bitmap_shadow(
        &mut self,
        mut x: i32,
        mut y: i32,
        w: u32,
        h: u32,
        bmp: &[u8],
        fg: Pixel,
        shadow: Pixel,
    ) {
        if w == 0 || w > 30 || h == 0 {
            return;
        }
        let x1 = x + w as i32 + 2;
        let y1 = y + h as i32 + 2;
        if x1 < 0 || y1 < 0 || x >= CELL_WIDTH as i32 || y >= CELL_HEIGHT as i32 {
            return;
        }
        let bmp_w = (w as usize).div_ceil(8);
        let mask = 0xFFFF_FFFFu32 << (32 - w);
        let mut sh1 = 0u32;
        let mut sh2 = 0u32;
        let mut bmp_off = 0u32;
        if x < 0 {
            bmp_off = (-x) as u32;
            x = 0;
        }
        let mut row_ptr = 0usize;
        let fg_bytes = fg.to_wire_bytes();
        let sh_bytes = shadow.to_wire_bytes();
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
            let row_base = (y as usize) << 5;
            let mut px_x = x as usize;
            while px_x < CELL_WIDTH && sh0 != 0 {
                if (b & (1 << 31)) != 0 {
                    self.buf[row_base | px_x] = fg_bytes;
                } else if (sh0 & (1 << 31)) != 0 {
                    self.buf[row_base | px_x] = sh_bytes;
                }
                px_x += 1;
                sh0 <<= 1;
                b <<= 1;
            }
            y += 1;
        }
    }

    /// Draw a single character into the cell, optionally with shadow (`_USE_SHADOW_TEXT_`).
    pub fn draw_char(
        &mut self,
        font: &FontSpec,
        ch: u8,
        x: i32,
        y: i32,
        fg: Pixel,
        shadow: Option<Pixel>,
    ) -> i32 {
        let Some(glyph) = font.glyph(ch) else {
            return 0;
        };
        if let Some(sh) = shadow {
            self.blit_bitmap_shadow(
                x - 1,
                y - 1,
                u32::from(glyph.step),
                u32::from(font.height),
                glyph.rows,
                fg,
                sh,
            );
        } else {
            self.blit_bitmap(
                x,
                y,
                u32::from(glyph.step),
                u32::from(font.height),
                glyph.rows,
                fg,
            );
        }
        i32::from(glyph.width)
    }

    /// Draw a byte string into the cell matching `cell_printf` clipping (`plot.c:351-375`).
    pub fn draw_text(
        &mut self,
        font: &FontSpec,
        mut x: i32,
        y: i32,
        bytes: &[u8],
        fg: Pixel,
        shadow: Option<Pixel>,
    ) -> i32 {
        let fh = i32::from(font.height);
        let cw = CELL_WIDTH as i32;
        let ch = CELL_HEIGHT as i32;
        if ((y + fh) as u32) >= ((ch + fh) as u32) || x >= cw {
            return 0;
        }
        for &b in bytes {
            if x >= cw {
                break;
            }
            x += self.draw_char(font, b, x, y, fg, shadow);
        }
        x
    }
}
