//! Bus-independent bitmap expansion and Bresenham line geometry.

use super::color::Pixel;
use super::font::FontSpec;

/// Horizontal pixel run emitted by `BresenhamSpans`, matching `lcd_line` in `lcd.c`.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct HLineSpan {
    pub x: u16,
    pub y: u16,
    pub window_w: u16,
    pub count: u16,
}

/// Segment descriptor matching C `vector_data` (`nanovna.h:1297-1301`).
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct VectorSegment {
    pub transparent: bool,
    pub shift_x: i8,
    pub shift_y: i8,
}

/// Expand a 1bpp MSB-first bitmap into wire-order RGB565 bytes.
///
/// Matches `lcd_blitBitmap` (`lcd.c:769-781`). Returns the byte count written
/// (`width * height * 2`), or `None` if `out` is smaller than required or
/// `bitmap` is truncated.
pub fn expand_bitmap_1bpp(
    width: u16,
    height: u16,
    bitmap: &[u8],
    fg: Pixel,
    bg: Pixel,
    out: &mut [u8],
) -> Option<usize> {
    let pixel_count = usize::from(width) * usize::from(height);
    let byte_count = pixel_count * 2;
    let row_bytes = usize::from(width).div_ceil(8);
    if out.len() < byte_count || bitmap.len() < row_bytes * usize::from(height) {
        return None;
    }
    let fg_bytes = fg.to_wire_bytes();
    let bg_bytes = bg.to_wire_bytes();
    let mut bmp_idx = 0usize;
    let mut out_idx = 0usize;

    for _ in 0..height {
        let mut bits = 0u8;
        for col in 0..width {
            if (col & 7) == 0 {
                bits = bitmap[bmp_idx];
                bmp_idx += 1;
            }
            let px = if (bits & 0x80) != 0 {
                fg_bytes
            } else {
                bg_bytes
            };
            out[out_idx] = px[0];
            out[out_idx + 1] = px[1];
            out_idx += 2;
            bits <<= 1;
        }
    }
    Some(byte_count)
}

/// Expand one proportional glyph into wire-order RGB565 bytes.
///
/// Returns `(advance_width, blit_step, byte_count)` or `None` if `ch` is out
/// of range or `out` is too small.
pub fn expand_char_1bpp(
    font: &FontSpec,
    ch: u8,
    fg: Pixel,
    bg: Pixel,
    out: &mut [u8],
) -> Option<(u16, u16, usize)> {
    let glyph = font.glyph(ch)?;
    let step = u16::from(glyph.step);
    let byte_count = expand_bitmap_1bpp(step, u16::from(font.height), glyph.rows, fg, bg, out)?;
    Some((u16::from(glyph.width), step, byte_count))
}

/// Expand a scaled 1bpp font glyph into wire-order RGB565 bytes.
///
/// Matches `lcd_drawchar_size` (`lcd.c:922-950`): each row reads one byte (`w <= 8`)
/// and writes `(w * scale) x (height * scale)` pixels. Returns `(pixel_w, pixel_h, byte_count)`.
pub fn expand_char_scaled(
    font: &FontSpec,
    ch: u8,
    scale: u8,
    fg: Pixel,
    bg: Pixel,
    out: &mut [u8],
) -> Option<(u16, u16, usize)> {
    if scale == 0 || font.bytes_per_row != 1 {
        return None;
    }
    let glyph = font.glyph(ch)?;
    let w = u16::from(glyph.width);
    let h = u16::from(font.height);
    let s = u16::from(scale);
    let out_w = w * s;
    let out_h = h * s;
    let byte_count = usize::from(out_w) * usize::from(out_h) * 2;
    if out.len() < byte_count {
        return None;
    }

    let fg_bytes = fg.to_wire_bytes();
    let bg_bytes = bg.to_wire_bytes();
    let mut out_idx = 0usize;

    for &row_bits in glyph.rows {
        for _ in 0..scale {
            let mut bits = row_bits;
            for _ in 0..glyph.width {
                let px = if (bits & 0x80) != 0 {
                    fg_bytes
                } else {
                    bg_bytes
                };
                for _ in 0..scale {
                    out[out_idx] = px[0];
                    out[out_idx + 1] = px[1];
                    out_idx += 2;
                }
                bits <<= 1;
            }
        }
    }
    Some((out_w, out_h, byte_count))
}

/// Expand a scaled 1bpp arbitrary-width bitmap into wire-order RGB565 bytes.
///
/// Matches `lcd_blitBitmapScale` (`lcd.c:904-920`). Returns `(out_w, out_h, byte_count)`.
pub fn expand_bitmap_scaled(
    width: u16,
    height: u16,
    scale: u16,
    bitmap: &[u8],
    fg: Pixel,
    bg: Pixel,
    out: &mut [u8],
) -> Option<(u16, u16, usize)> {
    if scale == 0 {
        return None;
    }
    let out_w = width.checked_mul(scale)?;
    let out_h = height.checked_mul(scale)?;
    let row_bytes = usize::from(width).div_ceil(8);
    let byte_count = usize::from(out_w).checked_mul(usize::from(out_h))?.checked_mul(2)?;
    if out.len() < byte_count || bitmap.len() < row_bytes * usize::from(height) {
        return None;
    }

    let fg_bytes = fg.to_wire_bytes();
    let bg_bytes = bg.to_wire_bytes();
    let mut out_idx = 0usize;
    let mut row_start = 0usize;

    for _ in 0..height {
        let mut next_row = row_start;
        for _ in 0..scale {
            let mut ptr = row_start;
            let mut bits = 0u8;
            for col in 0..width {
                if (col & 7) == 0 {
                    bits = bitmap[ptr];
                    ptr += 1;
                }
                let px = if (bits & 0x80) != 0 {
                    fg_bytes
                } else {
                    bg_bytes
                };
                for _ in 0..scale {
                    out[out_idx] = px[0];
                    out[out_idx + 1] = px[1];
                    out_idx += 2;
                }
                bits <<= 1;
            }
            next_row = ptr;
        }
        row_start = next_row;
    }
    Some((out_w, out_h, byte_count))
}

/// Iterator producing the exact horizontal runs emitted by C `lcd_line`.
pub struct BresenhamSpans {
    x0: i32,
    y0: i32,
    x1: i32,
    y1: i32,
    dx: i32,
    dy: i32,
    sy: i32,
    err: i32,
    lcd_width: u16,
    done: bool,
}

impl BresenhamSpans {
    /// Construct the modified Bresenham line stepper matching `lcd.c:732-750`.
    pub fn new(mut x0: i32, mut y0: i32, mut x1: i32, mut y1: i32, lcd_width: u16) -> Self {
        if x1 < x0 {
            core::mem::swap(&mut x0, &mut x1);
            core::mem::swap(&mut y0, &mut y1);
        }
        let dx = -(x1 - x0);
        let mut dy = y1 - y0;
        let sy = if dy < 0 {
            dy = -dy;
            -1
        } else {
            1
        };
        let err = -(if dx + dy < 0 { dx } else { dy }) / 2;
        Self {
            x0,
            y0,
            x1,
            y1,
            dx,
            dy,
            sy,
            err,
            lcd_width,
            done: false,
        }
    }
}

impl Iterator for BresenhamSpans {
    type Item = HLineSpan;

    fn next(&mut self) -> Option<Self::Item> {
        if self.done {
            return None;
        }
        let start_x = self.x0 as u16;
        let start_y = self.y0 as u16;
        let window_w = self.lcd_width.saturating_sub(start_x).max(1);
        let mut count = 0u16;

        loop {
            count += 1;
            if self.x0 == self.x1 && self.y0 == self.y1 {
                self.done = true;
                break;
            }
            let e2 = self.err;
            if e2 > self.dx {
                self.err -= self.dy;
                self.x0 += 1;
            }
            if e2 < self.dy {
                self.err -= self.dx;
                self.y0 += self.sy;
                break;
            }
        }

        Some(HLineSpan {
            x: start_x,
            y: start_y,
            window_w,
            count,
        })
    }
}
