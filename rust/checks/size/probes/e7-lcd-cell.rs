//! E7 cell rendering (`vna_core::gfx::cell` at 3e42c24) as the F072 plot code
//! would use it: a `CellSurface` over one 2 KiB half of the H workspace (the
//! `&mut [u8; 2048]` that `Lcd::stream_cells` hands to the renderer), with
//! shadowed text because the F072 defines `_USE_SHADOW_TEXT_`. One export per
//! public operation that replaces cell-drawing code of plot.c.
//!
//! The font is an argument (`&FontSpec`), as C selects it at run time through
//! put_char; the font data is counted once, in probe e7-lcd-text.
//!
//! Not exported: `put_pixel`, `get_pixel`, `as_bytes`, `width`, `height` and
//! `with_size`, accessors whose C counterparts are single expressions on
//! cell_buffer inside plot.c's callers.
#![no_std]

use vna_core::gfx::{CELL_BYTES, CellSurface, FontSpec, Pixel};

/// The background fill at the top of draw_cell (inline in C, no symbol).
#[unsafe(no_mangle)]
pub extern "C" fn e7_cell_clear(buf: &mut [u8; CELL_BYTES], color: u16) {
    let Some(mut cell) = CellSurface::new(buf) else { return };
    cell.clear(Pixel(color));
}

/// cell_drawline (`static inline` in C, inlined into draw_cell: no symbol).
#[unsafe(no_mangle)]
pub extern "C" fn e7_cell_draw_line(buf: &mut [u8; CELL_BYTES], x0: i32, y0: i32, x1: i32, y1: i32, color: u16) {
    let Some(mut cell) = CellSurface::new(buf) else { return };
    cell.draw_line(x0, y0, x1, y1, Pixel(color));
}

/// cell_blit_bitmap (markers, reference mark).
///
/// # Safety
/// `bitmap` must be valid for `len` bytes.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn e7_cell_blit_bitmap(
    buf: &mut [u8; CELL_BYTES],
    x: i32,
    y: i32,
    w: u32,
    h: u32,
    bitmap: *const u8,
    len: usize,
    fg: u16,
) {
    let Some(mut cell) = CellSurface::new(buf) else { return };
    cell.blit_bitmap(x, y, w, h, unsafe { core::slice::from_raw_parts(bitmap, len) }, Pixel(fg));
}

/// cell_blit_bitmap_shadow.
///
/// # Safety
/// `bitmap` must be valid for `len` bytes.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn e7_cell_blit_bitmap_shadow(
    buf: &mut [u8; CELL_BYTES],
    x: i32,
    y: i32,
    w: u32,
    h: u32,
    bitmap: *const u8,
    len: usize,
    fg: u16,
    shadow: u16,
) {
    let Some(mut cell) = CellSurface::new(buf) else { return };
    let bitmap = unsafe { core::slice::from_raw_parts(bitmap, len) };
    cell.blit_bitmap_shadow(x, y, w, h, bitmap, Pixel(fg), Pixel(shadow));
}

/// put_normal and put_small of plot.c (one shadowed glyph), with cellPut's advance.
#[unsafe(no_mangle)]
pub extern "C" fn e7_cell_draw_char(
    buf: &mut [u8; CELL_BYTES],
    font: &FontSpec,
    ch: u8,
    x: i32,
    y: i32,
    fg: u16,
    shadow: u16,
) -> i32 {
    let Some(mut cell) = CellSurface::new(buf) else { return 0 };
    cell.draw_char(font, ch, x, y, Pixel(fg), Some(Pixel(shadow)))
}

/// cell_printf with cellPut (the text arrives formatted; chvprintf_lcd is shared).
///
/// # Safety
/// `text` must be valid for `len` bytes.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn e7_cell_draw_text(
    buf: &mut [u8; CELL_BYTES],
    font: &FontSpec,
    x: i32,
    y: i32,
    text: *const u8,
    len: usize,
    fg: u16,
    shadow: u16,
) -> i32 {
    let Some(mut cell) = CellSurface::new(buf) else { return 0 };
    let text = unsafe { core::slice::from_raw_parts(text, len) };
    cell.draw_text(font, x, y, text, Pixel(fg), Some(Pixel(shadow)))
}

#[panic_handler]
fn panic(_: &core::panic::PanicInfo<'_>) -> ! {
    loop {}
}
