//! Text streaming, bounded printf sink, and display-target drawing primitives.

use super::color::{CTRL_BG_COLOR, CTRL_FG_COLOR, ColorId, ColorState, Pixel};
use super::font::{FontKind, FontSet, num_font_glyph};
use super::generated::{NUM_FONT_HEIGHT, NUM_FONT_WIDTH};
use super::primitives::{BresenhamSpans, VectorSegment, expand_bitmap_scaled_bytes};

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
pub trait DisplayTarget {
    fn width(&self) -> u16;
    fn height(&self) -> u16;

    fn fill(&mut self, x: u16, y: u16, w: u16, h: u16, color: Pixel) -> Result<(), ()>;

    fn bulk(&mut self, x: u16, y: u16, w: u16, h: u16, pixels: &[u8]) -> Result<(), ()>;

    fn fill_hline_spans(&mut self, color: Pixel, spans: &mut BresenhamSpans) -> Result<(), ()>;

    fn set_rotation(&mut self, rotation: u8) -> Result<(), ()>;
}

/// Errors returned by `Gfx` drawing helpers.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
#[repr(u8)]
pub enum GfxError {
    Target,
    ScratchTooSmall,
    InvalidGlyph,
}

/// Streaming cursor sinking formatted/text bytes straight to `DisplayTarget`.
pub struct TextStream<'a, D: DisplayTarget> {
    gfx: &'a mut Gfx,
    target: &'a mut D,
    scratch: &'a mut [u8],
    start_x: u16,
    x: u16,
    y: u16,
    ctrl_state: u8,
    err: Option<GfxError>,
}

impl<'a, D: DisplayTarget> TextStream<'a, D> {
    /// Complete streaming and return `Ok(())` or the first error.
    pub fn finish(self) -> Result<(), GfxError> {
        match self.err {
            Some(e) => Err(e),
            None => Ok(()),
        }
    }
}

impl<D: DisplayTarget> TextSink for TextStream<'_, D> {
    #[inline(never)]
    fn push_byte(&mut self, ch: u8) {
        if self.err.is_some() {
            return;
        }
        if self.ctrl_state != 0 {
            if self.ctrl_state == CTRL_BG_COLOR {
                self.gfx.set_background(ch);
            } else if self.ctrl_state == CTRL_FG_COLOR {
                self.gfx.set_foreground(ch);
            }
            self.ctrl_state = 0;
        } else if ch < 0x09 {
            self.ctrl_state = ch;
        } else if ch == b'\n' {
            self.x = self.start_x;
            let str_height = u16::from(self.gfx.fonts.get(self.gfx.active_font).str_height);
            self.y = self.y.saturating_add(str_height);
        } else {
            match self.gfx.draw_char(self.target, self.scratch, ch, self.x, self.y) {
                Ok(adv) => self.x = self.x.saturating_add(adv),
                Err(e) => self.err = Some(e),
            }
        }
    }
}

/// High-level display graphics and text context matching `lcd.c` state.
pub struct Gfx {
    pub colors: ColorState,
    pub fonts: &'static FontSet,
    pub active_font: FontKind,
}

impl Gfx {
    pub const fn new(colors: ColorState, fonts: &'static FontSet) -> Self {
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

    pub fn clear_screen<D: DisplayTarget>(&self, target: &mut D) -> Result<(), GfxError> {
        target
            .fill(0, 0, target.width(), target.height(), self.colors.background)
            .map_err(|()| GfxError::Target)
    }

    pub fn fill<D: DisplayTarget>(
        &self,
        target: &mut D,
        x: u16,
        y: u16,
        w: u16,
        h: u16,
    ) -> Result<(), GfxError> {
        target
            .fill(x, y, w, h, self.colors.background)
            .map_err(|()| GfxError::Target)
    }

    /// Blit a 1bpp bitmap (`lcd_blitBitmap`).
    ///
    /// Minimum `scratch.len()`: `width * height * 2` bytes.
    #[inline]
    pub fn blit_bitmap<D: DisplayTarget>(
        &self,
        target: &mut D,
        scratch: &mut [u8],
        x: u16,
        y: u16,
        width: u16,
        height: u16,
        bitmap: &[u8],
    ) -> Result<(), GfxError> {
        self.blit_bitmap_scale(target, scratch, x, y, width, height, 1, bitmap)
    }

    /// Blit a scaled 1bpp bitmap (`lcd_blitBitmapScale`).
    ///
    /// Minimum `scratch.len()`: `(width * scale) * (height * scale) * 2` bytes.
    #[inline(never)]
    pub fn blit_bitmap_scale<D: DisplayTarget>(
        &self,
        target: &mut D,
        scratch: &mut [u8],
        x: u16,
        y: u16,
        width: u16,
        height: u16,
        scale: u16,
        bitmap: &[u8],
    ) -> Result<(), GfxError> {
        let byte_count = expand_bitmap_scaled_bytes(
            width,
            height,
            scale,
            bitmap,
            self.colors.foreground,
            self.colors.background,
            scratch,
        );
        if byte_count == 0 {
            return Err(GfxError::ScratchTooSmall);
        }
        if let Some(buf) = scratch.get(..byte_count) {
            target
                .bulk(x, y, width * scale, height * scale, buf)
                .map_err(|()| GfxError::Target)?;
        }
        Ok(())
    }

    /// Single glyph helper backing `draw_char`, `draw_char_with`, and `draw_char_size`.
    /// `scale == 0` selects unscaled `1bpp` mode (`step` width); `scale >= 1` scales `glyph.width`.
    #[inline(never)]
    fn draw_glyph_scaled<D: DisplayTarget>(
        &self,
        target: &mut D,
        scratch: &mut [u8],
        kind: FontKind,
        ch: u8,
        x: u16,
        y: u16,
        scale: u8,
    ) -> Result<u16, GfxError> {
        let font = self.fonts.get(kind);
        let rows = font.glyph_rows(ch).ok_or(GfxError::InvalidGlyph)?;
        let (width, step) = font.glyph_metrics(rows).ok_or(GfxError::InvalidGlyph)?;
        let (bmp_w, eff_scale) = if scale == 0 {
            (u16::from(step), 1u16)
        } else {
            (u16::from(width), u16::from(scale))
        };
        self.blit_bitmap_scale(
            target,
            scratch,
            x,
            y,
            bmp_w,
            u16::from(font.height),
            eff_scale,
            rows,
        )?;
        Ok(u16::from(width).saturating_mul(eff_scale))
    }

    /// Draw one character using the given font variant (`lcd_drawchar` / `lcd_draw_smallchar`).
    #[inline]
    pub fn draw_char_with<D: DisplayTarget>(
        &self,
        target: &mut D,
        scratch: &mut [u8],
        kind: FontKind,
        ch: u8,
        x: u16,
        y: u16,
    ) -> Result<u16, GfxError> {
        self.draw_glyph_scaled(target, scratch, kind, ch, x, y, 0)
    }

    /// Draw one character using `self.active_font`.
    #[inline]
    pub fn draw_char<D: DisplayTarget>(
        &self,
        target: &mut D,
        scratch: &mut [u8],
        ch: u8,
        x: u16,
        y: u16,
    ) -> Result<u16, GfxError> {
        self.draw_glyph_scaled(target, scratch, self.active_font, ch, x, y, 0)
    }

    /// Draw a scaled normal-font glyph (`lcd_drawchar_size`).
    #[inline]
    pub fn draw_char_size<D: DisplayTarget>(
        &self,
        target: &mut D,
        scratch: &mut [u8],
        ch: u8,
        x: u16,
        y: u16,
        scale: u8,
    ) -> Result<u16, GfxError> {
        if scale == 0 {
            return Err(GfxError::ScratchTooSmall);
        }
        self.draw_glyph_scaled(target, scratch, FontKind::Normal, ch, x, y, scale)
    }

    /// Draw a string using `draw_char_size`.
    pub fn draw_string_size<D: DisplayTarget>(
        &self,
        target: &mut D,
        scratch: &mut [u8],
        bytes: &[u8],
        mut x: u16,
        y: u16,
        scale: u8,
    ) -> Result<(), GfxError> {
        for &ch in bytes {
            let adv = self.draw_char_size(target, scratch, ch, x, y, scale)?;
            x = x.saturating_add(adv);
        }
        Ok(())
    }

    /// Draw a keypad glyph from `NUMFONT16X22` (`lcd_drawfont`).
    pub fn draw_num_font<D: DisplayTarget>(
        &self,
        target: &mut D,
        scratch: &mut [u8],
        glyph_idx: u8,
        x: u16,
        y: u16,
    ) -> Result<(), GfxError> {
        let bitmap = num_font_glyph(glyph_idx).ok_or(GfxError::InvalidGlyph)?;
        self.blit_bitmap_scale(
            target,
            scratch,
            x,
            y,
            NUM_FONT_WIDTH,
            NUM_FONT_HEIGHT,
            1,
            bitmap,
        )
    }

    /// Open a streaming text cursor implementing [`TextSink`].
    #[inline]
    pub fn text_stream<'a, D: DisplayTarget>(
        &'a mut self,
        target: &'a mut D,
        scratch: &'a mut [u8],
        x: u16,
        y: u16,
    ) -> TextStream<'a, D> {
        TextStream {
            gfx: self,
            target,
            scratch,
            start_x: x,
            x,
            y,
            ctrl_state: 0,
            err: None,
        }
    }

    fn begin_vertical<D: DisplayTarget>(&mut self, target: &mut D) -> Result<(), GfxError> {
        self.colors.set_color_ids(ColorId::Fg, ColorId::Bg);
        target.set_rotation(3).map_err(|()| GfxError::Target)
    }

    /// Stream pre-formatted bytes with `lcd_put` semantics (`R_BGCOLOR`, `R_FGCOLOR`, `\n`).
    #[inline(never)]
    pub fn draw_text_bytes<D: DisplayTarget>(
        &mut self,
        target: &mut D,
        scratch: &mut [u8],
        start_x: u16,
        start_y: u16,
        bytes: &[u8],
    ) -> Result<(), GfxError> {
        let mut s = self.text_stream(target, scratch, start_x, start_y);
        s.push_bytes(bytes);
        s.finish()
    }

    /// Streaming printf-style text call forwarding bytes directly from a formatter sink.
    #[inline(always)]
    pub fn draw_printf<D: DisplayTarget, F: FnOnce(&mut TextStream<'_, D>)>(
        &mut self,
        target: &mut D,
        scratch: &mut [u8],
        x: u16,
        y: u16,
        format_fn: F,
    ) -> Result<(), GfxError> {
        let mut s = self.text_stream(target, scratch, x, y);
        format_fn(&mut s);
        s.finish()
    }

    /// Vertical streaming printf-style text call matching `lcd_printfV` (`lcd.c:871-888`).
    #[inline(always)]
    pub fn draw_printf_vertical<D: DisplayTarget, F: FnOnce(&mut TextStream<'_, D>)>(
        &mut self,
        target: &mut D,
        scratch: &mut [u8],
        x: u16,
        y: u16,
        format_fn: F,
    ) -> Result<(), GfxError> {
        self.begin_vertical(target)?;
        let res = self.draw_printf(target, scratch, x, y, format_fn);
        let _ = target.set_rotation(0);
        res
    }

    #[inline(never)]
    pub fn draw_line<D: DisplayTarget>(
        &self,
        target: &mut D,
        x0: i32,
        y0: i32,
        x1: i32,
        y1: i32,
    ) -> Result<(), GfxError> {
        let mut spans = BresenhamSpans::new(x0, y0, x1, y1, target.width());
        target
            .fill_hline_spans(self.colors.foreground, &mut spans)
            .map_err(|()| GfxError::Target)
    }

    pub fn vector_draw<D: DisplayTarget>(
        &self,
        target: &mut D,
        mut x: i32,
        mut y: i32,
        segments: &[VectorSegment],
    ) -> Result<(), GfxError> {
        for seg in segments {
            if (i32::from(seg.shift_x) | i32::from(seg.shift_y)) == 0 {
                break;
            }
            let x1 = x + i32::from(seg.shift_x);
            let y1 = y + i32::from(seg.shift_y);
            if !seg.transparent {
                self.draw_line(target, x, y, x1, y1)?;
            }
            x = x1;
            y = y1;
        }
        Ok(())
    }
}
