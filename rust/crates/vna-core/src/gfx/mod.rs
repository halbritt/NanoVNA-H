//! Portable display graphics primitives, palette, fonts, and cell rendering.

pub mod cell;
pub mod color;
pub mod font;
pub mod generated;
pub mod primitives;
pub mod text;

pub use cell::{CELL_BYTES, CELL_HEIGHT, CELL_WIDTH, CellPos, CellSurface};
pub use color::{
    CTRL_BG_COLOR, CTRL_FG_COLOR, ColorId, ColorState, DEFINED_PALETTE_COLORS, MAX_PALETTE, Pixel,
};
pub use font::{
    FONT_5X7, FONT_6X10, FONT_7X11B, FontKind, FontSet, FontSpec, Glyph, KpGlyph, MarkerSet,
    NUM_FONT_GLYPH_BYTES, NUM_FONT_GLYPH_COUNT, button_icon, num_font_glyph,
};
pub use generated::{
    BUTTON_ICONS, DEFAULT_PALETTE, NUM_FONT_HEIGHT, NUM_FONT_WIDTH, REFERENCE_BITMAP,
    REFERENCE_HEIGHT, REFERENCE_WIDTH, REFERENCE_X_OFFSET, REFERENCE_Y_OFFSET, TOUCH_BITMAP,
    TOUCH_MARK_H, TOUCH_MARK_W, TOUCH_MARK_X, TOUCH_MARK_Y,
};
pub use primitives::{
    VectorSegment, expand_bitmap_1bpp, expand_bitmap_scaled, expand_bitmap_scaled_bytes,
    expand_char_scaled,
};
pub use text::{
    BoundedText, Decimal, DisplayTarget, DrawCtx, FormatterFn, Gfx, PrintfArg, Rect, Screen,
    TextSink, TextStream,
};
