//! Bus-independent bitmap expansion and vector segment types.

use super::color::Pixel;
use super::font::FontSpec;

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
#[inline]
pub fn expand_bitmap_1bpp(
    width: u16,
    height: u16,
    bitmap: &[u8],
    fg: Pixel,
    bg: Pixel,
    out: &mut [u8],
) -> Option<usize> {
    let (_, _, byte_count) = expand_bitmap_scaled(width, height, 1, bitmap, fg, bg, out)?;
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
    let glyph = font.glyph(ch)?;
    expand_bitmap_scaled(
        u16::from(glyph.width),
        u16::from(font.height),
        u16::from(scale),
        glyph.rows,
        fg,
        bg,
        out,
    )
}

/// Expand a scaled 1bpp bitmap into wire-order RGB565 bytes, returning `byte_count` (or `0` on invalid input / small `out`).
pub fn expand_bitmap_scaled_bytes(
    width: u16,
    height: u16,
    scale: u16,
    bitmap: &[u8],
    fg: Pixel,
    bg: Pixel,
    out: &mut [u8],
) -> usize {
    if scale == 0 || width == 0 || height == 0 {
        return 0;
    }
    let out_w = usize::from(width) * usize::from(scale);
    let out_h = usize::from(height) * usize::from(scale);
    if ((out_w | out_h) >> 16) != 0 {
        return 0;
    }
    let Some(px_count) = out_w.checked_mul(out_h) else {
        return 0;
    };
    if px_count > (out.len() >> 1) {
        return 0;
    }
    let byte_count = px_count << 1;
    let w = usize::from(width);
    let h = usize::from(height);
    let s = usize::from(scale);
    let row_bytes = (w + 7) >> 3;
    let Some(bmp_rows) = bitmap.get(..row_bytes * h) else {
        return 0;
    };
    let Some(dst) = out.get_mut(..byte_count) else {
        return 0;
    };

    let fg_bytes = fg.to_wire_bytes();
    let bg_bytes = bg.to_wire_bytes();
    let (dst_pairs, _) = dst.as_chunks_mut::<2>();
    let mut dst_it = dst_pairs.iter_mut();
    let mut row_start = 0usize;

    for _ in 0..h {
        for _ in 0..s {
            let mut ptr = row_start;
            let mut bits = 0u8;
            for col in 0..w {
                if (col & 7) == 0 {
                    bits = bmp_rows.get(ptr).copied().unwrap_or(0);
                    ptr += 1;
                }
                let px = if (bits & 0x80) != 0 { fg_bytes } else { bg_bytes };
                for _ in 0..s {
                    if let Some(pair) = dst_it.next() {
                        *pair = px;
                    }
                }
                bits <<= 1;
            }
        }
        row_start += row_bytes;
    }
    byte_count
}

/// Expand a scaled 1bpp arbitrary-width bitmap into wire-order RGB565 bytes.
///
/// Matches `lcd_blitBitmapScale` (`lcd.c:904-920`). Returns `(out_w, out_h, byte_count)`.
#[inline]
pub fn expand_bitmap_scaled(
    width: u16,
    height: u16,
    scale: u16,
    bitmap: &[u8],
    fg: Pixel,
    bg: Pixel,
    out: &mut [u8],
) -> Option<(u16, u16, usize)> {
    let byte_count = expand_bitmap_scaled_bytes(width, height, scale, bitmap, fg, bg, out);
    if byte_count == 0 {
        None
    } else {
        Some((width * scale, height * scale, byte_count))
    }
}
