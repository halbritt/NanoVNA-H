//! Cell-buffer software rendering primitives (32x32 RGB565 cells for plot/UI).

use super::color::Pixel;
use super::font::FontSpec;

/// Default cell dimensions (`CELLWIDTH = 32`, `CELLHEIGHT = 32` in `nanovna.h`).
pub const CELL_WIDTH: usize = 32;
pub const CELL_HEIGHT: usize = 32;
pub const CELL_BYTES: usize = CELL_WIDTH * CELL_HEIGHT * 2;

/// Mutable view over one 2 KiB RGB565 cell buffer (`Workspace::cells()`).
pub struct CellSurface<'a> {
    buf: &'a mut [u8],
    width: usize,
    height: usize,
}

impl<'a> CellSurface<'a> {
    /// Wrap a cell buffer with default 32x32 dimensions.
    ///
    /// Returns `None` if `buf.len() < CELL_BYTES`.
    pub fn new(buf: &'a mut [u8]) -> Option<Self> {
        Self::with_size(buf, CELL_WIDTH, CELL_HEIGHT)
    }

    pub fn with_size(buf: &'a mut [u8], width: usize, height: usize) -> Option<Self> {
        if width == 0 || height == 0 || buf.len() < width * height * 2 {
            return None;
        }
        Some(Self { buf, width, height })
    }

    #[inline]
    pub fn width(&self) -> usize {
        self.width
    }

    #[inline]
    pub fn height(&self) -> usize {
        self.height
    }

    #[inline]
    pub fn as_bytes(&self) -> &[u8] {
        &self.buf[..self.width * self.height * 2]
    }

    #[inline]
    pub fn clear(&mut self, color: Pixel) {
        let px = color.to_wire_bytes();
        for chunk in self.buf[..self.width * self.height * 2].chunks_exact_mut(2) {
            chunk[0] = px[0];
            chunk[1] = px[1];
        }
    }

    #[inline]
    pub fn put_pixel(&mut self, x: usize, y: usize, color: Pixel) {
        if x < self.width && y < self.height {
            let idx = (y * self.width + x) * 2;
            let px = color.to_wire_bytes();
            self.buf[idx] = px[0];
            self.buf[idx + 1] = px[1];
        }
    }

    #[inline]
    pub fn get_pixel(&self, x: usize, y: usize) -> Option<Pixel> {
        if x < self.width && y < self.height {
            let idx = (y * self.width + x) * 2;
            Some(Pixel::from_wire_bytes([self.buf[idx], self.buf[idx + 1]]))
        } else {
            None
        }
    }

    /// Draw a clipped Bresenham line into the cell matching `cell_drawline` (`plot.c:236-268`).
    pub fn draw_line(&mut self, mut x0: i32, mut y0: i32, mut x1: i32, mut y1: i32, color: Pixel) {
        let cw = self.width as i32;
        let ch = self.height as i32;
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
            if (x0 as u32) < (self.width as u32) && (y0 as u32) < (self.height as u32) {
                let idx = ((y0 as usize) * self.width + (x0 as usize)) * 2;
                self.buf[idx] = px[0];
                self.buf[idx + 1] = px[1];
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
        if x1 <= 0 || y1 <= 0 || x >= self.width as i32 || y >= self.height as i32 {
            return;
        }
        let ch = self.height as i32;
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
            for r in 0..w {
                if (r & 7) == 0 {
                    bits = bmp.get(bmp_offset).copied().unwrap_or(0);
                    bmp_offset += 1;
                }
                if (bits & 0x80) != 0 {
                    let px_x = x + r as i32;
                    if (px_x as u32) < (self.width as u32) {
                        let idx = ((y as usize) * self.width + (px_x as usize)) * 2;
                        self.buf[idx] = fg_bytes[0];
                        self.buf[idx + 1] = fg_bytes[1];
                    }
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
        if x1 < 0 || y1 < 0 || x >= self.width as i32 || y >= self.height as i32 {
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
        let ch = self.height as i32;

        while y < y1 && y < ch {
            let mut sh0 = sh1;
            sh1 = sh2;
            sh2 = if y < y1 - 2 {
                let b0 = bmp.get(row_ptr).copied().unwrap_or(0) as u32;
                let b1 = bmp.get(row_ptr + 1).copied().unwrap_or(0) as u32;
                let b2 = bmp.get(row_ptr + 2).copied().unwrap_or(0) as u32;
                let b3 = bmp.get(row_ptr + 3).copied().unwrap_or(0) as u32;
                ((b0 << 24) | (b1 << 16) | (b2 << 8) | b3) & mask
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
            let mut idx = ((y as usize) * self.width + (x as usize)) * 2;
            let mut j = self.width - x as usize;
            while j > 0 && sh0 != 0 {
                if (b & (1 << 31)) != 0 {
                    self.buf[idx] = fg_bytes[0];
                    self.buf[idx + 1] = fg_bytes[1];
                } else if (sh0 & (1 << 31)) != 0 {
                    self.buf[idx] = sh_bytes[0];
                    self.buf[idx + 1] = sh_bytes[1];
                }
                j -= 1;
                sh0 <<= 1;
                b <<= 1;
                idx += 2;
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
        let cw = self.width as i32;
        let ch = self.height as i32;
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
