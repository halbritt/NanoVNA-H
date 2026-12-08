//! Text streaming, bounded printf sink, and display-target drawing primitives.

use super::color::{CTRL_BG_COLOR, CTRL_FG_COLOR, ColorId, ColorState, Pixel};
use super::font::{FontKind, FontSet, num_font_glyph};
use super::generated::{NUM_FONT_HEIGHT, NUM_FONT_WIDTH};
use super::primitives::{
    BresenhamSpans, HLineSpan, VectorSegment, expand_bitmap_1bpp, expand_bitmap_scaled,
    expand_char_1bpp, expand_char_scaled,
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
        &self.buf[..self.len]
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

    pub async fn clear_screen<D: DisplayTarget>(&self, target: &mut D) -> Result<(), D::Error> {
        target
            .fill(0, 0, target.width(), target.height(), self.colors.background)
            .await
    }

    pub async fn fill<D: DisplayTarget>(
        &self,
        target: &mut D,
        x: u16,
        y: u16,
        w: u16,
        h: u16,
    ) -> Result<(), D::Error> {
        target.fill(x, y, w, h, self.colors.background).await
    }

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
        target
            .bulk(x, y, width, height, &scratch[..byte_count])
            .await?;
        Ok(())
    }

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
        target
            .bulk(x, y, out_w, out_h, &scratch[..byte_count])
            .await?;
        Ok(())
    }

    /// Draw one character using the given font variant (`lcd_drawchar` / `lcd_draw_smallchar`).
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
        let (width, step, byte_count) = expand_char_1bpp(
            font,
            ch,
            self.colors.foreground,
            self.colors.background,
            scratch,
        )
        .ok_or_else(|| {
            if font.glyph(ch).is_none() {
                GfxError::InvalidGlyph
            } else {
                GfxError::ScratchTooSmall
            }
        })?;
        target
            .bulk(x, y, step, u16::from(font.height), &scratch[..byte_count])
            .await?;
        Ok(width)
    }

    pub async fn draw_char<D: DisplayTarget>(
        &self,
        target: &mut D,
        scratch: &mut [u8],
        ch: u8,
        x: u16,
        y: u16,
    ) -> Result<u16, GfxError<D::Error>> {
        self.draw_char_with(target, scratch, self.active_font, ch, x, y)
            .await
    }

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
        target
            .bulk(x, y, out_w, out_h, &scratch[..byte_count])
            .await?;
        Ok(out_w)
    }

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
            x = x.saturating_add(
                self.draw_char_size(target, scratch, ch, x, y, scale)
                    .await?,
            );
        }
        Ok(())
    }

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
                let font = self.fonts.get(self.active_font);
                let (adv, step, byte_count) = expand_char_1bpp(
                    font,
                    ch,
                    self.colors.foreground,
                    self.colors.background,
                    scratch,
                )
                .ok_or_else(|| {
                    if font.glyph(ch).is_none() {
                        GfxError::InvalidGlyph
                    } else {
                        GfxError::ScratchTooSmall
                    }
                })?;
                target
                    .bulk(x, y, step, u16::from(font.height), &scratch[..byte_count])
                    .await?;
                x = x.saturating_add(adv);
            }
        }
        Ok(bytes.len())
    }

    /// Bounded printf-style text call using a fixed-capacity `BoundedText` sink.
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
        self.draw_text_bytes(target, scratch, x, y, sink.as_bytes())
            .await?;
        Ok(sink.total_written())
    }

    /// Vertical bounded printf-style text call matching `lcd_printfV` (`lcd.c:871-888`).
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
        self.colors.set_color_ids(ColorId::Fg, ColorId::Bg);
        target.set_rotation(3).await?;
        let mut sink = BoundedText::<N>::new();
        format_fn(&mut sink);
        let res = self
            .draw_text_bytes(target, scratch, x, y, sink.as_bytes())
            .await;
        target.set_rotation(0).await?;
        res?;
        Ok(sink.total_written())
    }

    pub async fn draw_line<D: DisplayTarget>(
        &self,
        target: &mut D,
        x0: i32,
        y0: i32,
        x1: i32,
        y1: i32,
    ) -> Result<(), D::Error> {
        let spans = BresenhamSpans::new(x0, y0, x1, y1, target.width());
        target
            .fill_hline_spans(self.colors.foreground, spans)
            .await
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
