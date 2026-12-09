//! E7 display text, fonts and primitives (`vna_core::gfx::{text, font,
//! primitives, color, generated}` at 3e42c24) as the F072 board would use them:
//! one `Gfx` with the H palette and the H font pair (6x10 normal, 5x7 small),
//! drawing through a `DisplayTarget` with the H panel size (320x240) and the
//! 4 KiB workspace as pixel scratch. One export per public operation that
//! replaces an F072 function of lcd.c's text and drawing part.
//!
//! The display target is `unsafe extern "C"` hooks that the size tool stubs
//! outside the image, so that no driver code is counted here (the driver is
//! probe e7-lcd-driver). `fill_hline_spans` calls one hook per span; in the
//! board the loop over the spans is the driver's `Lcd::fill_hline_spans`.
//!
//! The exported `E7_GFX` static is the board's graphics state with its
//! constant initializer; it links the two H fonts (FontSet::H refers to them).
//! As an unmangled object it is probe glue, not module total.
//!
//! Not exported, because the F072 C image has no counterpart:
//! `blit_bitmap_scale` (lcd_blitBitmapScale), `vector_draw` (lcd_vector_draw),
//! `draw_printf_vertical` (lcd_printfV); they are compiled out for the H.
#![no_std]

use core::convert::Infallible;
use core::slice;

use vna_core::gfx::{ColorState, DEFAULT_PALETTE, DisplayTarget, FontKind, FontSet, Gfx, HLineSpan, Pixel, TextSink};
use vna_hal::board;
use vna_hal::workspace::HWorkspace;

unsafe extern "C" {
    fn gfx_target_fill(x: u16, y: u16, w: u16, h: u16, color: u16);
    fn gfx_target_bulk(x: u16, y: u16, w: u16, h: u16, pixels: *const u8, len: usize);
    fn gfx_target_hline(x: u16, y: u16, window_w: u16, count: u16, color: u16);
    fn gfx_target_set_rotation(rotation: u8);
}

/// The display as the F072 board hands it to `Gfx` (H panel, infallible bus).
pub struct Target;

impl DisplayTarget for Target {
    type Error = Infallible;

    #[inline(always)]
    fn width(&self) -> u16 {
        board::H.lcd_size.0
    }
    #[inline(always)]
    fn height(&self) -> u16 {
        board::H.lcd_size.1
    }
    #[inline(always)]
    fn fill(&mut self, x: u16, y: u16, w: u16, h: u16, color: Pixel) -> Result<(), Infallible> {
        unsafe { gfx_target_fill(x, y, w, h, color.0) };
        Ok(())
    }
    #[inline(always)]
    fn bulk(&mut self, x: u16, y: u16, w: u16, h: u16, pixels: &[u8]) -> Result<(), Infallible> {
        unsafe { gfx_target_bulk(x, y, w, h, pixels.as_ptr(), pixels.len()) };
        Ok(())
    }
    #[inline(always)]
    fn fill_hline_spans<I>(&mut self, color: Pixel, spans: I) -> Result<(), Infallible>
    where
        I: IntoIterator<Item = HLineSpan>,
    {
        for s in spans {
            unsafe { gfx_target_hline(s.x, s.y, s.window_w, s.count, color.0) };
        }
        Ok(())
    }
    #[inline(always)]
    fn set_rotation(&mut self, rotation: u8) -> Result<(), Infallible> {
        unsafe { gfx_target_set_rotation(rotation) };
        Ok(())
    }
}

/// The F072 graphics state: H palette, H fonts, normal font active.
#[unsafe(no_mangle)]
pub static mut E7_GFX: Gfx = Gfx::new(ColorState::new(DEFAULT_PALETTE), FontSet::H);

/// lcd_set_font.
#[unsafe(no_mangle)]
#[allow(improper_ctypes_definitions)]
pub extern "C" fn e7_gfx_set_font(gfx: &mut Gfx, kind: FontKind) {
    gfx.set_font(kind);
}

/// lcd_set_foreground.
#[unsafe(no_mangle)]
pub extern "C" fn e7_gfx_set_foreground(gfx: &mut Gfx, idx: u8) {
    gfx.set_foreground(idx);
}

/// lcd_set_background.
#[unsafe(no_mangle)]
pub extern "C" fn e7_gfx_set_background(gfx: &mut Gfx, idx: u8) {
    gfx.set_background(idx);
}

/// lcd_set_colors.
#[unsafe(no_mangle)]
pub extern "C" fn e7_gfx_set_colors(gfx: &mut Gfx, fg: u8, bg: u8) {
    gfx.set_colors(fg, bg);
}

/// lcd_clear_screen.
#[unsafe(no_mangle)]
pub extern "C" fn e7_gfx_clear_screen(gfx: &Gfx) {
    let _ = gfx.clear_screen(&mut Target);
}

/// The background-colour half of lcd_fill (the window fill is the driver's `Lcd::fill`).
#[unsafe(no_mangle)]
pub extern "C" fn e7_gfx_fill(gfx: &Gfx, x: u16, y: u16, w: u16, h: u16) {
    let _ = gfx.fill(&mut Target, x, y, w, h);
}

/// lcd_blitBitmap.
///
/// # Safety
/// `bitmap` must be valid for `len` bytes.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn e7_gfx_blit_bitmap(
    gfx: &Gfx,
    ws: &mut HWorkspace,
    x: u16,
    y: u16,
    w: u16,
    h: u16,
    bitmap: *const u8,
    len: usize,
) {
    let bitmap = unsafe { slice::from_raw_parts(bitmap, len) };
    let _ = gfx.blit_bitmap(&mut Target, ws.display(), x, y, w, h, bitmap);
}

/// lcd_drawchar and lcd_draw_smallchar (the font is an argument).
#[unsafe(no_mangle)]
#[allow(improper_ctypes_definitions)]
pub extern "C" fn e7_gfx_draw_char(gfx: &Gfx, ws: &mut HWorkspace, kind: FontKind, ch: u8, x: u16, y: u16) -> u16 {
    gfx.draw_char_with(&mut Target, ws.display(), kind, ch, x, y).unwrap_or(0)
}

/// lcd_drawchar_size.
#[unsafe(no_mangle)]
pub extern "C" fn e7_gfx_draw_char_size(gfx: &Gfx, ws: &mut HWorkspace, ch: u8, x: u16, y: u16, scale: u8) -> u16 {
    gfx.draw_char_size(&mut Target, ws.display(), ch, x, y, scale).unwrap_or(0)
}

/// lcd_drawstring_size.
///
/// # Safety
/// `text` must be valid for `len` bytes.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn e7_gfx_draw_string_size(
    gfx: &Gfx,
    ws: &mut HWorkspace,
    text: *const u8,
    len: usize,
    x: u16,
    y: u16,
    scale: u8,
) {
    let text = unsafe { slice::from_raw_parts(text, len) };
    let _ = gfx.draw_string_size(&mut Target, ws.display(), text, x, y, scale);
}

/// lcd_drawfont.
#[unsafe(no_mangle)]
pub extern "C" fn e7_gfx_draw_num_font(gfx: &Gfx, ws: &mut HWorkspace, glyph: u8, x: u16, y: u16) {
    let _ = gfx.draw_num_font(&mut Target, ws.display(), glyph, x, y);
}

/// lcd_drawstring (a macro for lcd_printf in C) with lcd_put, put_normal and put_small.
///
/// # Safety
/// `text` must be valid for `len` bytes.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn e7_gfx_draw_text(
    gfx: &mut Gfx,
    ws: &mut HWorkspace,
    x: u16,
    y: u16,
    text: *const u8,
    len: usize,
) -> usize {
    let text = unsafe { slice::from_raw_parts(text, len) };
    gfx.draw_text_bytes(&mut Target, ws.display(), x, y, text).unwrap_or(0)
}

/// lcd_printf: the formatter writes into the bounded sink (here it copies the
/// caller's bytes; number formatting is outside this module), then the text is drawn.
///
/// # Safety
/// `text` must be valid for `len` bytes.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn e7_gfx_printf(
    gfx: &mut Gfx,
    ws: &mut HWorkspace,
    x: u16,
    y: u16,
    text: *const u8,
    len: usize,
) -> usize {
    let text = unsafe { slice::from_raw_parts(text, len) };
    gfx.draw_printf::<128, _, _>(&mut Target, ws.display(), x, y, |sink| sink.push_bytes(text))
        .unwrap_or(0)
}

/// lcd_line.
#[unsafe(no_mangle)]
pub extern "C" fn e7_gfx_draw_line(gfx: &Gfx, x0: i32, y0: i32, x1: i32, y1: i32) {
    let _ = gfx.draw_line(&mut Target, x0, y0, x1, y1);
}

#[panic_handler]
fn panic(_: &core::panic::PanicInfo<'_>) -> ! {
    loop {}
}
