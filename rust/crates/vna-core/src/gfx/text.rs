//! Text streaming, bounded printf sink, and display-target drawing primitives.

use core::future::Future;

use super::color::{CTRL_BG_COLOR, CTRL_FG_COLOR, ColorId, ColorState, Pixel};
use super::font::{FontKind, FontSet, num_font_glyph};
use super::generated::{NUM_FONT_HEIGHT, NUM_FONT_WIDTH};
use super::primitives::{
    BresenhamSpans, HLineSpan, VectorSegment, expand_bitmap_1bpp, expand_bitmap_scaled,
    expand_char_scaled,
};

/// Minimal synchronous byte sink for `vna_core::fmt` (T07) integration.
///
/// Until T07 lands, callers can implement or write directly into `BoundedText`
/// and pass its bytes to `Gfx::draw_printf`.
pub trait TextSink {
    fn push_byte(&mut self, byte: u8);

    fn push_bytes(&mut self, bytes: &[u8]) {
        for &b in bytes {
            self.push_byte(b);
        }
    }
}

/// Fixed-capacity stack buffer implementing `TextSink` with silent truncation.
pub struct BoundedText<const N: usize> {
    buf: [u8; N],
    len: usize,
    total: usize,
}

impl<const N: usize> Default for BoundedText<N> {
    fn default() -> Self {
        Self::new()
    }
}

impl<const N: usize> BoundedText<N> {
    pub const fn new() -> Self {
        Self {
            buf: [0; N],
            len: 0,
            total: 0,
        }
    }

    #[inline]
    pub fn clear(&mut self) {
        self.len = 0;
        self.total = 0;
    }

    #[inline]
    pub fn as_bytes(&self) -> &[u8] {
        self.buf.get(..self.len).unwrap_or(&self.buf)
    }

    /// Total bytes written (including any truncated suffix, matching `snprintf`/`chvprintf`).
    #[inline]
    pub const fn total_written(&self) -> usize {
        self.total
    }

    #[inline]
    pub const fn is_truncated(&self) -> bool {
        self.total > N
    }
}

impl<const N: usize> TextSink for BoundedText<N> {
    #[inline]
    fn push_byte(&mut self, byte: u8) {
        if self.len < N {
            self.buf[self.len] = byte;
            self.len += 1;
        }
        self.total += 1;
    }
}

/// Abstract display backend implemented by LCD drivers and host test mocks.
#[allow(async_fn_in_trait)]
pub trait DisplayTarget {
    type Error;

    fn width(&self) -> u16;
    fn height(&self) -> u16;

    async fn fill(
        &mut self,
        x: u16,
        y: u16,
        w: u16,
        h: u16,
        color: Pixel,
    ) -> Result<(), Self::Error>;

    async fn bulk(
        &mut self,
        x: u16,
        y: u16,
        w: u16,
        h: u16,
        pixels: &[u8],
    ) -> Result<(), Self::Error>;

    async fn fill_hline_spans<I>(&mut self, color: Pixel, spans: I) -> Result<(), Self::Error>
    where
        I: IntoIterator<Item = HLineSpan>;

    async fn set_rotation(&mut self, rotation: u8) -> Result<(), Self::Error>;
}

/// Errors returned by `Gfx` drawing helpers.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum GfxError<E> {
    Target(E),
    ScratchTooSmall,
    InvalidGlyph,
}

impl<E> From<E> for GfxError<E> {
    fn from(err: E) -> Self {
        Self::Target(err)
    }
}

/// High-level display graphics and text context matching `lcd.c` state.
pub struct Gfx {
    pub colors: ColorState,
    pub fonts: FontSet,
    pub active_font: FontKind,
}

impl Gfx {
    pub const fn new(colors: ColorState, fonts: FontSet) -> Self {
        Self {
            colors,
            fonts,
            active_font: FontKind::Normal,
        }
    }

    #[inline]
    pub fn set_font(&mut self, kind: FontKind) {
        self.active_font = kind;
    }

    #[inline]
    pub fn set_foreground(&mut self, idx: u8) {
        self.colors.set_foreground(idx);
    }

    #[inline]
    pub fn set_background(&mut self, idx: u8) {
        self.colors.set_background(idx);
    }

    #[inline]
    pub fn set_colors(&mut self, fg_idx: u8, bg_idx: u8) {
        self.colors.set_colors(fg_idx, bg_idx);
    }

    pub fn clear_screen<'a, D: DisplayTarget>(
        &self,
        target: &'a mut D,
    ) -> impl Future<Output = Result<(), D::Error>> + 'a {
        target.fill(0, 0, target.width(), target.height(), self.colors.background)
    }

    pub fn fill<'a, D: DisplayTarget>(
        &self,
        target: &'a mut D,
        x: u16,
        y: u16,
        w: u16,
        h: u16,
    ) -> impl Future<Output = Result<(), D::Error>> + 'a {
        target.fill(x, y, w, h, self.colors.background)
    }

    /// Blit a 1bpp bitmap (`lcd_blitBitmap`).
    ///
    /// Minimum `scratch.len()`: `width * height * 2` bytes. Standard UI bitmaps
    /// fit well inside the 2,048 B H scratch half (`BUTTON_ICONS` 11x11 = 242 B;
    /// `TOUCH_BITMAP` 9x9 = 162 B; `NUMFONT16X22` 16x22 = 704 B).
    #[inline(never)]
    pub async fn blit_bitmap<D: DisplayTarget>(
        &self,
        target: &mut D,
        scratch: &mut [u8],
        x: u16,
        y: u16,
        width: u16,
        height: u16,
        bitmap: &[u8],
    ) -> Result<(), GfxError<D::Error>> {
        let byte_count = expand_bitmap_1bpp(
            width,
            height,
            bitmap,
            self.colors.foreground,
            self.colors.background,
            scratch,
        )
        .ok_or(GfxError::ScratchTooSmall)?;
        if let Some(buf) = scratch.get(..byte_count) {
            target.bulk(x, y, width, height, buf).await?;
        }
        Ok(())
    }

    /// Blit a scaled 1bpp bitmap (`lcd_blitBitmapScale`).
    ///
    /// Minimum `scratch.len()`: `(width * scale) * (height * scale) * 2` bytes.
    /// Fits the 2,048 B H scratch half whenever `(width * height * scale^2) <= 1024`.
    pub async fn blit_bitmap_scale<D: DisplayTarget>(
        &self,
        target: &mut D,
        scratch: &mut [u8],
        x: u16,
        y: u16,
        width: u16,
        height: u16,
        scale: u16,
        bitmap: &[u8],
    ) -> Result<(), GfxError<D::Error>> {
        let (out_w, out_h, byte_count) = expand_bitmap_scaled(
            width,
            height,
            scale,
            bitmap,
            self.colors.foreground,
            self.colors.background,
            scratch,
        )
        .ok_or(GfxError::ScratchTooSmall)?;
        if let Some(buf) = scratch.get(..byte_count) {
            target.bulk(x, y, out_w, out_h, buf).await?;
        }
        Ok(())
    }

    /// Draw one character using the given font variant (`lcd_drawchar` / `lcd_draw_smallchar`).
    ///
    /// Minimum `scratch.len()`: `glyph.step * font.height * 2` bytes (max 112 B for
    /// 5x7, 160 B for 6x10, 198 B for 7x11b; well within the 2,048 B H scratch half).
    #[inline(never)]
    pub async fn draw_char_with<D: DisplayTarget>(
        &self,
        target: &mut D,
        scratch: &mut [u8],
        kind: FontKind,
        ch: u8,
        x: u16,
        y: u16,
    ) -> Result<u16, GfxError<D::Error>> {
        let font = self.fonts.get(kind);
        let glyph = font.glyph(ch).ok_or(GfxError::InvalidGlyph)?;
        let step = u16::from(glyph.step);
        self.blit_bitmap(
            target,
            scratch,
            x,
            y,
            step,
            u16::from(font.height),
            glyph.rows,
        )
        .await?;
        Ok(u16::from(glyph.width))
    }

    /// Draw one character using `self.active_font`.
    ///
    /// Minimum `scratch.len()`: `glyph.step * font.height * 2` bytes (at most 198 B;
    /// fits within the 2,048 B H scratch half).
    pub fn draw_char<'a, D: DisplayTarget>(
        &'a self,
        target: &'a mut D,
        scratch: &'a mut [u8],
        ch: u8,
        x: u16,
        y: u16,
    ) -> impl Future<Output = Result<u16, GfxError<D::Error>>> + 'a {
        self.draw_char_with(target, scratch, self.active_font, ch, x, y)
    }

    /// Draw a scaled normal-font glyph (`lcd_drawchar_size`).
    ///
    /// Minimum `scratch.len()`: `(glyph.width * scale) * (font.height * scale) * 2`
    /// bytes. With a 2,048 B H scratch half (mounted SD), `scale <= 3` fits every
    /// H/H4 glyph (max `8*3 * 11*3 * 2 = 1,584 B`), whereas `scale >= 4` on wide
    /// glyphs can exceed 2,048 B and requires the full workspace or smaller scale.
    /// Draw a single normal-font scaled character directly or via `draw_string_size`.
    pub async fn draw_char_size<D: DisplayTarget>(
        &self,
        target: &mut D,
        scratch: &mut [u8],
        ch: u8,
        x: u16,
        y: u16,
        scale: u8,
    ) -> Result<u16, GfxError<D::Error>> {
        let (out_w, out_h, byte_count) = expand_char_scaled(
            &self.fonts.normal,
            ch,
            scale,
            self.colors.foreground,
            self.colors.background,
            scratch,
        )
        .ok_or(GfxError::ScratchTooSmall)?;
        if let Some(buf) = scratch.get(..byte_count) {
            target.bulk(x, y, out_w, out_h, buf).await?;
        }
        Ok(out_w)
    }

    /// Draw a string using `draw_char_size`.
    ///
    /// Minimum `scratch.len()`: same per-glyph requirement as [`Self::draw_char_size`].
    pub async fn draw_string_size<D: DisplayTarget>(
        &self,
        target: &mut D,
        scratch: &mut [u8],
        bytes: &[u8],
        mut x: u16,
        y: u16,
        scale: u8,
    ) -> Result<(), GfxError<D::Error>> {
        for &ch in bytes {
            let (out_w, out_h, byte_count) = expand_char_scaled(
                &self.fonts.normal,
                ch,
                scale,
                self.colors.foreground,
                self.colors.background,
                scratch,
            )
            .ok_or(GfxError::ScratchTooSmall)?;
            if let Some(buf) = scratch.get(..byte_count) {
                target.bulk(x, y, out_w, out_h, buf).await?;
            }
            x = x.saturating_add(out_w);
        }
        Ok(())
    }

    /// Draw a keypad glyph from `NUMFONT16X22` (`lcd_drawfont`).
    ///
    /// Minimum `scratch.len()`: `16 * 22 * 2 = 704` bytes (fits in the 2,048 B H
    /// scratch half).
    pub async fn draw_num_font<D: DisplayTarget>(
        &self,
        target: &mut D,
        scratch: &mut [u8],
        glyph_idx: u8,
        x: u16,
        y: u16,
    ) -> Result<(), GfxError<D::Error>> {
        let bitmap = num_font_glyph(glyph_idx).ok_or(GfxError::InvalidGlyph)?;
        self.blit_bitmap(
            target,
            scratch,
            x,
            y,
            NUM_FONT_WIDTH,
            NUM_FONT_HEIGHT,
            bitmap,
        )
        .await
    }

    /// Stream pre-formatted bytes with `lcd_put` semantics (`R_BGCOLOR`, `R_FGCOLOR`, `\n`).
    ///
    /// Minimum `scratch.len()`: one glyph (`glyph.step * font.height * 2`, at most
    /// 198 B across 5x7/6x10/7x11b; fits within the 2,048 B H scratch half).
    #[inline(never)]
    pub async fn draw_text_bytes<D: DisplayTarget>(
        &mut self,
        target: &mut D,
        scratch: &mut [u8],
        start_x: u16,
        start_y: u16,
        bytes: &[u8],
    ) -> Result<usize, GfxError<D::Error>> {
        let mut x = start_x;
        let mut y = start_y;
        let mut ctrl_state = 0u8;
        let str_height = u16::from(self.fonts.get(self.active_font).str_height);

        for &ch in bytes {
            if ctrl_state != 0 {
                if ctrl_state == CTRL_BG_COLOR {
                    self.set_background(ch);
                } else if ctrl_state == CTRL_FG_COLOR {
                    self.set_foreground(ch);
                }
                ctrl_state = 0;
            } else if ch < 0x09 {
                ctrl_state = ch;
            } else if ch == b'\n' {
                x = start_x;
                y = y.saturating_add(str_height);
            } else {
                let adv = self.draw_char(target, scratch, ch, x, y).await?;
                x = x.saturating_add(adv);
            }
        }
        Ok(bytes.len())
    }

    #[inline(never)]
    async fn draw_printf_inner<D: DisplayTarget>(
        &mut self,
        target: &mut D,
        scratch: &mut [u8],
        x: u16,
        y: u16,
        bytes: &[u8],
        total: usize,
        vertical: bool,
    ) -> Result<usize, GfxError<D::Error>> {
        if vertical {
            self.colors.set_color_ids(ColorId::Fg, ColorId::Bg);
            target.set_rotation(3).await?;
        }
        let res = self.draw_text_bytes(target, scratch, x, y, bytes).await;
        if vertical {
            target.set_rotation(0).await?;
        }
        res?;
        Ok(total)
    }

    /// Bounded printf-style text call using a fixed-capacity `BoundedText` sink.
    ///
    /// Minimum `scratch.len()`: same single-glyph requirement as [`Self::draw_text_bytes`]
    /// (at most 198 B across 5x7/6x10/7x11b; fits within the 2,048 B H scratch half).
    pub async fn draw_printf<const N: usize, D: DisplayTarget, F>(
        &mut self,
        target: &mut D,
        scratch: &mut [u8],
        x: u16,
        y: u16,
        format_fn: F,
    ) -> Result<usize, GfxError<D::Error>>
    where
        F: FnOnce(&mut BoundedText<N>),
    {
        let mut sink = BoundedText::<N>::new();
        format_fn(&mut sink);
        self.draw_printf_inner(
            target,
            scratch,
            x,
            y,
            sink.as_bytes(),
            sink.total_written(),
            false,
        )
        .await
    }

    /// Vertical bounded printf-style text call matching `lcd_printfV` (`lcd.c:871-888`).
    ///
    /// Minimum `scratch.len()`: same single-glyph requirement as [`Self::draw_text_bytes`]
    /// (at most 198 B across 5x7/6x10/7x11b; fits within the 2,048 B H scratch half).
    pub async fn draw_printf_vertical<const N: usize, D: DisplayTarget, F>(
        &mut self,
        target: &mut D,
        scratch: &mut [u8],
        x: u16,
        y: u16,
        format_fn: F,
    ) -> Result<usize, GfxError<D::Error>>
    where
        F: FnOnce(&mut BoundedText<N>),
    {
        let mut sink = BoundedText::<N>::new();
        format_fn(&mut sink);
        self.draw_printf_inner(
            target,
            scratch,
            x,
            y,
            sink.as_bytes(),
            sink.total_written(),
            true,
        )
        .await
    }

    pub fn draw_line<'a, D: DisplayTarget>(
        &self,
        target: &'a mut D,
        x0: i32,
        y0: i32,
        x1: i32,
        y1: i32,
    ) -> impl Future<Output = Result<(), D::Error>> + 'a {
        let spans = BresenhamSpans::new(x0, y0, x1, y1, target.width());
        target.fill_hline_spans(self.colors.foreground, spans)
    }

    pub async fn vector_draw<D: DisplayTarget>(
        &self,
        target: &mut D,
        mut x: i32,
        mut y: i32,
        segments: &[VectorSegment],
    ) -> Result<(), D::Error> {
        for seg in segments {
            if seg.shift_x == 0 && seg.shift_y == 0 {
                break;
            }
            let x1 = x + i32::from(seg.shift_x);
            let y1 = y + i32::from(seg.shift_y);
            if !seg.transparent {
                self.draw_line(target, x, y, x1, y1).await?;
            }
            x = x1;
            y = y1;
        }
        Ok(())
    }
}
