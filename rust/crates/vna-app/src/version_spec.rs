//! Build-time `VERSION` override grammar shared between `build.rs` and tests.
//!
//! Grammar (matching C `4837afc` default while keeping LCD and wire consistent):
//! - Unset `VERSION` resolves to [`DEFAULT_VERSION`] (`"1.2.50-h1"`).
//! - Present `VERSION` must be valid UTF-8 whose raw bytes are strictly
//!   displayable ASCII (`0x20..=0x7e`, `' '..='~'`) **before** normalization:
//!   control bytes (`\r`, `\n`, `\t`, `\0`, `0x01..=0x08` color controls,
//!   `0x16..=0x1f` bitmap/separator symbols), `0x7f` (DEL), and non-ASCII
//!   bytes (`>= 0x80`) are rejected before trimming.
//! - Normalization strips only leading and trailing ordinary ASCII spaces
//!   (`0x20`). Empty or ordinary-space-only strings resolve to
//!   [`DEFAULT_VERSION`]; non-empty overrides (including 1-byte printable ASCII)
//!   are preserved verbatim.
//! - Display width on `Config->Version` (`screens::show_version`, unclipped from
//!   `x = 5`): H4 `FONT_7X11B` (`480 px`) uses `290 px` for fixed text, leaving
//!   `185 px` (~26 chars at `7 px`/char before `CASET >= 480`; `"1.2.50-h1"` takes
//!   `57 px`, ending at `352/480 px`); H `FONT_6X10` (`320 px`) uses `257 px`,
//!   leaving `58 px` (~9 chars at `6 px`/char before `320 px`; `"1.2.50-h1"`
//!   takes `52 px`, ending at `314/320 px`). Console wire replies have no
//!   short length cap beyond `instrument_stack.py`'s `4096 B` non-modal chunk.

pub const DEFAULT_VERSION: &str = "1.2.50-h1";

pub fn normalize_version(raw: Option<&str>) -> Result<&str, &'static str> {
    let Some(raw) = raw else {
        return Ok(DEFAULT_VERSION);
    };
    if !raw.bytes().all(|b| (0x20..=0x7e).contains(&b)) {
        return Err("VERSION must contain only displayable ASCII (0x20..=0x7e) before trimming");
    }
    let trimmed = raw.trim_matches(' ');
    if trimmed.is_empty() {
        Ok(DEFAULT_VERSION)
    } else {
        Ok(trimmed)
    }
}
