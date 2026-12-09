//! Text streaming, bounded printf sink, and display-target drawing primitives.

use super::cell::CELL_BYTES;
use super::color::{CTRL_BG_COLOR, CTRL_FG_COLOR, ColorId, ColorState, Pixel};
use super::font::{FontKind, FontSet, num_font_glyph};
use super::generated::{NUM_FONT_HEIGHT, NUM_FONT_WIDTH};
use super::primitives::{VectorSegment, expand_bitmap_scaled_bytes};

pub use crate::fmt::{Arg, Decimal};

/// Minimal synchronous byte sink for `vna_core::fmt` (T07) integration.
///
/// Callers can implement or write into `BoundedText`, or pass `pattern: &[u8]`
/// and `&[Arg<'_>]` directly to `Gfx::draw_printf` (via `vna_core::fmt::format`).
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

impl<const N: usize> crate::fmt::Sink for BoundedText<N> {
    #[inline]
    fn write(&mut self, bytes: &[u8]) -> Result<(), crate::fmt::Error> {
        self.push_bytes(bytes);
        Ok(())
    }
}

/// Screen rectangle in pixels shared by [`Screen`] display operations and driver cell streaming.
#[repr(C, align(4))]
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Rect {
    pub x: u16,
    pub y: u16,
    pub w: u16,
    pub h: u16,
}

/// Plot-facing synchronous display seam (`T08b` / `T08d` / UI).
///
/// # Latched SPI fault contract
///
/// [`Screen::fill`], [`Screen::small_text`], and [`Screen::bitmap`] are **non-reporting**:
/// they return `()` and leave any SPI bus fault latched in the HAL bus. Only
/// [`Screen::stream_cells`] reports/clears the latch (returning `true` iff every cell
/// transmitted cleanly and no bus fault occurred, so the plot redoes the pass on `false`).
pub trait Screen {
    /// Stream dirty cells until `next` returns `None`.
    ///
    /// **Reporting**: converts each yielded [`Rect`] to driver `CellRect` and returns
    /// `is_ok()` (`true` iff every yielded cell finished transmitting and no SPI bus fault
    /// occurred, including any pre-latched fault or fault on the final cell; `BufferTooSmall`
    /// returns `false` without clearing a latched fault). On `false`, a partial cell or
    /// spare pre-render may remain unsent, so callers must redo the full pass.
    fn stream_cells(&mut self, next: &mut dyn FnMut(&mut [u8; CELL_BYTES]) -> Option<Rect>) -> bool;

    /// **Non-reporting**: fills `rect` and leaves any SPI bus fault latched until the next
    /// reporting call (`stream_cells`).
    fn fill(&mut self, rect: Rect, color: Pixel);

    /// **Non-reporting**: draws small text and leaves any SPI bus fault latched until the next
    /// reporting call (`stream_cells`).
    fn small_text(&mut self, x: u16, y: u16, text: &[u8], color: Pixel, background: Pixel);

    /// **Non-reporting**: blits a 1bpp bitmap and leaves any SPI bus fault latched until the
    /// next reporting call (`stream_cells`).
    fn bitmap(&mut self, rect: Rect, bits: &[u8], color: Pixel, background: Pixel);
}

/// Abstract display backend implemented by LCD drivers and host test mocks.
///
/// `fill`, `bulk`, `fill_hline`, and `set_rotation` are **non-reporting** and leave any
/// SPI bus fault latched in the HAL bus until the next reporting driver call.
pub trait DisplayTarget {
    fn width(&self) -> u16;
    fn height(&self) -> u16;

    fn fill(&mut self, x: u16, y: u16, w: u16, h: u16, color: Pixel);

    fn bulk(&mut self, x: u16, y: u16, w: u16, h: u16, pixels: &[u8]);

    fn fill_hline(&mut self, x: u16, y: u16, count: u16, color: Pixel);

    fn set_rotation(&mut self, rotation: u8);
}

/// Shared display-target and scratch-buffer context passed to `Gfx` drawing helpers.
pub struct DrawCtx<'a, D: DisplayTarget> {
    pub target: &'a mut D,
    pub scratch: &'a mut [u8],
}

/// Streaming cursor sinking formatted/text bytes straight to `DisplayTarget`.
///
/// Matches C `lcdPrintStream` (`lcd.c:769, 824`): both `x` (per glyph advance) and
/// `y` (on `\n`) wrap modulo 65,536 via `wrapping_add` (`uint16_t` truncation in C),
/// whereas [`Gfx::draw_string_size`] saturates `x`.
pub struct TextStream<'a, 'b, 'c, D: DisplayTarget> {
    gfx: &'a mut Gfx<'b>,
    ctx: &'a mut DrawCtx<'c, D>,
    start_x: u16,
    x: u16,
    y: u16,
    ctrl_state: u8,
}

impl<D: DisplayTarget> TextStream<'_, '_, '_, D> {
    #[inline(never)]
    fn prepare_byte(&mut self, ch: u8) -> Option<Rect> {
        let state = self.ctrl_state;
        if state != 0 {
            self.ctrl_state = 0;
            let color = self.gfx.colors.palette_color(ch);
            if state == CTRL_BG_COLOR {
                self.gfx.colors.background = color;
            } else if state == CTRL_FG_COLOR {
                self.gfx.colors.foreground = color;
            }
        } else if ch < 0x09 {
            self.ctrl_state = ch;
        } else if ch == b'\n' {
            self.x = self.start_x;
            let str_height = u16::from(self.gfx.fonts.get(self.gfx.active_font).str_height);
            // Wrap modulo 65,536 matching C `int` -> `uint16_t` truncation at `lcd_blitBitmap`.
            self.y = self.y.wrapping_add(str_height);
        } else {
            let (w, h, bytes) = self.gfx.prepare_glyph(
                self.ctx.scratch, self.gfx.active_font, ch, 1,
            );
            let x = self.x;
            self.x = self.x.wrapping_add(w);
            if bytes != 0 {
                return Some(Rect { x, y: self.y, w, h });
            }
        }
        None
    }

    #[inline(always)]
    fn emit_byte(&mut self, ch: u8) {
        if let Some(r) = self.prepare_byte(ch) {
            let bytes = usize::from(r.w) * usize::from(r.h) * 2;
            self.ctx.target.bulk(r.x, r.y, r.w, r.h, &self.ctx.scratch[..bytes]);
        }
    }
}

impl<D: DisplayTarget> TextSink for TextStream<'_, '_, '_, D> {
    #[inline(always)]
    fn push_byte(&mut self, ch: u8) {
        self.emit_byte(ch);
    }
}

impl<D: DisplayTarget> crate::fmt::Sink for TextStream<'_, '_, '_, D> {
    #[inline(never)]
    fn write(&mut self, bytes: &[u8]) -> Result<(), crate::fmt::Error> {
        self.push_bytes(bytes);
        Ok(())
    }
}

// A printf field may be longer than this slice. The formatter is pure, so
// replaying a prefix allows an arbitrarily long field to reach the LCD while
// the formatter and the physical transfer use the stack at different times.
struct PrintChunk<'a> {
    buf: &'a mut [u8],
    skip: usize,
    used: usize,
    more: bool,
}

impl crate::fmt::Sink for PrintChunk<'_> {
    fn write(&mut self, bytes: &[u8]) -> Result<(), crate::fmt::Error> {
        let skip = self.skip.min(bytes.len());
        self.skip -= skip;
        let remaining = &bytes[skip..];
        let n = remaining.len().min(self.buf.len() - self.used);
        self.buf[self.used..self.used + n].copy_from_slice(&remaining[..n]);
        self.used += n;
        if n == remaining.len() {
            Ok(())
        } else {
            self.more = true;
            Err(crate::fmt::Error::Sink)
        }
    }
}

#[inline(never)]
fn format_chunk(
    buf: &mut [u8],
    skip: usize,
    pattern: &[u8],
    args: &[Arg<'_>],
    decimal: Decimal,
) -> (usize, Option<usize>) {
    let mut chunk = PrintChunk { buf, skip, used: 0, more: false };
    let count = crate::fmt::format(&mut chunk, pattern, args, decimal).unwrap_or(0);
    (chunk.used, if chunk.more { None } else { Some(count) })
}

/// High-level display graphics and text context matching `lcd.c` state.
pub struct Gfx<'a> {
    pub colors: ColorState<'a>,
    pub fonts: &'static FontSet,
    pub active_font: FontKind,
    pub decimal: Decimal,
}

impl<'b> Gfx<'b> {
    pub const fn new(colors: ColorState<'b>, fonts: &'static FontSet) -> Self {
        Self {
            colors,
            fonts,
            active_font: FontKind::Normal,
            decimal: Decimal::Dot,
        }
    }

    #[inline]
    pub fn set_decimal(&mut self, decimal: Decimal) {
        self.decimal = decimal;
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

    pub fn clear_screen<D: DisplayTarget>(&self, ctx: &mut DrawCtx<'_, D>) {
        let w = ctx.target.width();
        let h = ctx.target.height();
        ctx.target.fill(0, 0, w, h, self.colors.background);
    }

    #[inline]
    pub fn fill<D: DisplayTarget>(&self, ctx: &mut DrawCtx<'_, D>, x: u16, y: u16, w: u16, h: u16) {
        ctx.target.fill(x, y, w, h, self.colors.background);
    }

    /// Blit a 1bpp bitmap (`lcd_blitBitmap`).
    ///
    /// Minimum `ctx.scratch.len()`: `width * height * 2` bytes.
    #[inline]
    pub fn blit_bitmap<D: DisplayTarget>(
        &self,
        ctx: &mut DrawCtx<'_, D>,
        x: u16,
        y: u16,
        width: u16,
        height: u16,
        bitmap: &[u8],
    ) {
        self.blit_bitmap_scale(ctx, x, y, width, height, 1, bitmap);
    }

    /// Blit a scaled 1bpp bitmap (`lcd_blitBitmapScale`).
    ///
    /// Minimum `ctx.scratch.len()`: `(width * scale) * (height * scale) * 2` bytes.
    #[inline(never)]
    pub fn blit_bitmap_scale<D: DisplayTarget>(
        &self,
        ctx: &mut DrawCtx<'_, D>,
        x: u16,
        y: u16,
        width: u16,
        height: u16,
        scale: u16,
        bitmap: &[u8],
    ) {
        let byte_count = expand_bitmap_scaled_bytes(
            width,
            height,
            scale,
            bitmap,
            self.colors.foreground,
            self.colors.background,
            ctx.scratch,
        );
        if let Some(buf) = ctx.scratch.get(..byte_count)
            && !buf.is_empty()
        {
            ctx.target.bulk(x, y, width * scale, height * scale, buf);
        }
    }

    /// Expand the glyph before starting either the LCD or its USB mirror.
    /// These calls can block and do not need the font decoder's stack.
    #[inline(never)]
    fn prepare_glyph(
        &self,
        scratch: &mut [u8],
        kind: FontKind,
        ch: u8,
        scale: u8,
    ) -> (u16, u16, usize) {
        let font = self.fonts.get(kind);
        let Some(rows) = font.glyph_rows(ch) else {
            return (0, 0, 0);
        };
        let Some((width, _)) = font.glyph_metrics(rows) else {
            return (0, 0, 0);
        };
        let scale = u16::from(scale.max(1));
        let (w, h) = (u16::from(width), u16::from(font.height));
        let bytes = expand_bitmap_scaled_bytes(
            w,
            h,
            scale,
            rows,
            self.colors.foreground,
            self.colors.background,
            scratch,
        );
        (w * scale, h * scale, bytes)
    }

    #[inline(always)]
    fn draw_glyph_scaled<D: DisplayTarget>(
        &self,
        ctx: &mut DrawCtx<'_, D>,
        kind: FontKind,
        ch: u8,
        x: u16,
        y: u16,
        scale: u8,
    ) -> u16 {
        let (w, h, bytes) = self.prepare_glyph(ctx.scratch, kind, ch, scale);
        if bytes != 0 {
            ctx.target.bulk(x, y, w, h, &ctx.scratch[..bytes]);
        }
        w
    }

    /// Draw one character using the given font variant (`lcd_drawchar` / `lcd_draw_smallchar`).
    #[inline]
    pub fn draw_char_with<D: DisplayTarget>(
        &self,
        ctx: &mut DrawCtx<'_, D>,
        kind: FontKind,
        ch: u8,
        x: u16,
        y: u16,
    ) -> u16 {
        self.draw_glyph_scaled(ctx, kind, ch, x, y, 0)
    }

    /// Draw one character using `self.active_font`.
    #[inline]
    pub fn draw_char<D: DisplayTarget>(&self, ctx: &mut DrawCtx<'_, D>, ch: u8, x: u16, y: u16) -> u16 {
        self.draw_glyph_scaled(ctx, self.active_font, ch, x, y, 0)
    }

    /// Draw a scaled normal-font glyph (`lcd_drawchar_size`).
    #[inline]
    pub fn draw_char_size<D: DisplayTarget>(
        &self,
        ctx: &mut DrawCtx<'_, D>,
        ch: u8,
        x: u16,
        y: u16,
        scale: u8,
    ) -> u16 {
        if scale == 0 {
            return 0;
        }
        self.draw_glyph_scaled(ctx, FontKind::Normal, ch, x, y, scale)
    }

    /// Draw a string using `draw_char_size`.
    pub fn draw_string_size<D: DisplayTarget>(
        &self,
        ctx: &mut DrawCtx<'_, D>,
        bytes: &[u8],
        mut x: u16,
        y: u16,
        scale: u8,
    ) {
        for &ch in bytes {
            let adv = self.draw_char_size(ctx, ch, x, y, scale);
            x = x.saturating_add(adv);
        }
    }

    /// Draw a keypad glyph from `NUMFONT16X22` (`lcd_drawfont`).
    pub fn draw_num_font<D: DisplayTarget>(&self, ctx: &mut DrawCtx<'_, D>, glyph_idx: u8, x: u16, y: u16) {
        if let Some(bitmap) = num_font_glyph(glyph_idx) {
            self.blit_bitmap_scale(ctx, x, y, NUM_FONT_WIDTH, NUM_FONT_HEIGHT, 1, bitmap);
        }
    }

    /// Open a streaming text cursor implementing [`TextSink`].
    #[inline]
    pub fn text_stream<'a, 'c, D: DisplayTarget>(
        &'a mut self,
        ctx: &'a mut DrawCtx<'c, D>,
        x: u16,
        y: u16,
    ) -> TextStream<'a, 'b, 'c, D> {
        TextStream {
            gfx: self,
            ctx,
            start_x: x,
            x,
            y,
            ctrl_state: 0,
        }
    }

    /// Stream pre-formatted bytes with `lcd_put` semantics (`R_BGCOLOR`, `R_FGCOLOR`, `\n`).
    #[inline(never)]
    pub fn draw_text_bytes<D: DisplayTarget>(
        &mut self,
        ctx: &mut DrawCtx<'_, D>,
        start_x: u16,
        start_y: u16,
        bytes: &[u8],
    ) {
        let mut s = self.text_stream(ctx, start_x, start_y);
        s.push_bytes(bytes);
    }

    /// Non-closure streaming printf call formatting `(pattern, args)` directly via
    /// `vna_core::fmt::format` using `self.decimal`.
    ///
    /// Any prefix bytes emitted before a `fmt::Error` stay drawn on the display;
    /// returns `n` on `Ok(n)` or `0` on `fmt::Error`.
    #[inline(never)]
    pub fn draw_printf<D: DisplayTarget>(
        &mut self,
        ctx: &mut DrawCtx<'_, D>,
        x: u16,
        y: u16,
        pattern: &[u8],
        args: &[Arg<'_>],
    ) -> usize {
        let decimal = self.decimal;
        let mut text = self.text_stream(ctx, x, y);
        let mut buf = [0; 32];
        let mut drawn = 0;
        loop {
            let (bytes, done) = format_chunk(&mut buf, drawn, pattern, args, decimal);
            text.push_bytes(&buf[..bytes]);
            if let Some(count) = done {
                return count;
            }
            drawn += bytes;
        }
    }

    /// Vertical non-closure printf call matching `lcd_printfV` (`lcd.c:871-888`).
    #[inline(never)]
    pub fn draw_printf_vertical<D: DisplayTarget>(
        &mut self,
        ctx: &mut DrawCtx<'_, D>,
        x: u16,
        y: u16,
        pattern: &[u8],
        args: &[Arg<'_>],
    ) -> usize {
        self.colors.set_color_ids(ColorId::Fg, ColorId::Bg);
        ctx.target.set_rotation(3);
        let written = self.draw_printf(ctx, x, y, pattern, args);
        ctx.target.set_rotation(0);
        written
    }

    /// Draw a Bresenham line matching `lcd_line` (`lcd.c:732-750`).
    #[inline(never)]
    pub fn draw_line<D: DisplayTarget>(&self, ctx: &mut DrawCtx<'_, D>, mut x0: i32, mut y0: i32, mut x1: i32, mut y1: i32) {
        if x1 < x0 {
            core::mem::swap(&mut x0, &mut x1);
            core::mem::swap(&mut y0, &mut y1);
        }
        let dx = -(x1 - x0);
        let sx = 1;
        let mut dy = y1 - y0;
        let mut sy = 1;
        if dy < 0 {
            dy = -dy;
            sy = -1;
        }
        let mut err = -(if dx + dy < 0 { dx } else { dy }) / 2;
        let fg = self.colors.foreground;
        loop {
            let start_x = x0 as u16;
            let start_y = y0 as u16;
            let mut count = 0u16;
            loop {
                count += 1;
                if x0 == x1 && y0 == y1 {
                    ctx.target.fill_hline(start_x, start_y, count, fg);
                    return;
                }
                let e2 = err;
                if e2 > dx {
                    err -= dy;
                    x0 += sx;
                }
                if e2 < dy {
                    err -= dx;
                    y0 += sy;
                    break;
                }
            }
            ctx.target.fill_hline(start_x, start_y, count, fg);
        }
    }

    pub fn vector_draw<D: DisplayTarget>(&self, ctx: &mut DrawCtx<'_, D>, mut x: i32, mut y: i32, segments: &[VectorSegment]) {
        for seg in segments {
            if (i32::from(seg.shift_x) | i32::from(seg.shift_y)) == 0 {
                break;
            }
            let x1 = x + i32::from(seg.shift_x);
            let y1 = y + i32::from(seg.shift_y);
            if !seg.transparent {
                self.draw_line(ctx, x, y, x1, y1);
            }
            x = x1;
            y = y1;
        }
    }
}
