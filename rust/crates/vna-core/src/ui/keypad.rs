//! The keypad: layouts, numeric and text entry and the input callbacks,
//! ui.c:112-187 and 3129-3793.

use super::draw::{self, Button, FONT_STR_HEIGHT, border, color};
use super::input::{self, event};
use super::{Arg, Board, Host, TICKS_PER_MS, browser, mode, mode_normal};
use crate::app::Stimulus;

/// `sizeof(kp_buf)`, ui.c:183: 18 file name characters and the final zero.
pub const BUFFER: usize = 19;
/// `NUMINPUT_LEN` and `TXTINPUT_LEN`, ui.c:173-177.
const NUMINPUT_LEN: usize = 12;
const TXTINPUT_LEN: usize = 18;
/// `NUM_INPUT_HEIGHT`, nanovna.h:677, and the numeric font, nanovna.h:790-791.
const NUM_INPUT_HEIGHT: i32 = 32;
const NUM_FONT_WIDTH: i32 = 16;
const NUM_FONT_HEIGHT: i32 = 22;

/// Glyphs of the numeric font, nanovna.h:795-802. The digits are 0 to 9.
pub mod key {
    pub const NINE: u8 = 9;
    pub const PERIOD: u8 = 10;
    pub const MINUS: u8 = 11;
    pub const BS: u8 = 12;
    pub const KILO: u8 = 13;
    pub const MEGA: u8 = 14;
    pub const GIGA: u8 = 15;
    pub const MILLI: u8 = 16;
    pub const MICRO: u8 = 17;
    pub const NANO: u8 = 18;
    pub const PICO: u8 = 19;
    pub const X1: u8 = 20;
    pub const ENTER: u8 = 21;
    pub const PERCENT: u8 = 22;
    /// `KP_EMPTY`: a button without a key.
    pub const EMPTY: u8 = 255;
    /// `S_ENTER` and `S_LARROW` on the text keypad, nanovna.h:844-848.
    pub const TEXT_ENTER: u8 = 0x16;
    pub const TEXT_BACK: u8 = 0x1a;
}

/// `keypad_type_list`, ui.c:3299: the seven numeric layouts and the text one.
pub mod layout {
    pub const FREQ: u8 = 0;
    pub const UFLOAT: u8 = 1;
    pub const PERCENT: u8 = 2;
    pub const FLOAT: u8 = 3;
    pub const MFLOAT: u8 = 4;
    pub const MKUFLOAT: u8 = 5;
    pub const NFLOAT: u8 = 6;
    pub const TEXT: u8 = 7;
}

/// The keypad modes that the UI names, ui.c:112.
pub mod km {
    pub const START: u8 = 0;
    pub const STOP: u8 = 1;
    pub const CENTER: u8 = 2;
    pub const SPAN: u8 = 3;
    pub const VAR: u8 = 6;
    pub const TOP: u8 = 8;
    pub const BOTTOM: u8 = 10;
    pub const SCALE: u8 = 12;
    pub const EDELAY: u8 = 15;
    pub const VAR_DELAY: u8 = 16;
    pub const RTC_DATE: u8 = 24;
    pub const RTC_TIME: u8 = 25;
    pub const S1P_NAME: u8 = 27;
}

/// The eleven buttons that every numeric layout starts with (ui.c:3141-3151):
/// position (column in the high nibble, row in the low one) and glyph.
#[rustfmt::skip]
pub static DIGITS: [[u8; 2]; 11] = [
    [0x13, key::PERIOD], [0x03, 0], [0x02, 1], [0x12, 2], [0x22, 3], [0x01, 4],
    [0x11, 5], [0x21, 6], [0x00, 7], [0x10, 8], [0x20, 9],
];

/// The last five buttons of each numeric layout, ui.c:3139-3277.
#[rustfmt::skip]
pub static TAILS: [[[u8; 2]; 5]; 7] = [
    [[0x30, key::GIGA], [0x31, key::MEGA], [0x32, key::KILO], [0x33, key::X1], [0x23, key::BS]],
    [[0x33, key::ENTER], [0x23, key::BS], [0x30, key::EMPTY], [0x31, key::EMPTY], [0x32, key::EMPTY]],
    [[0x33, key::PERCENT], [0x23, key::BS], [0x30, key::EMPTY], [0x31, key::EMPTY], [0x32, key::EMPTY]],
    [[0x32, key::MINUS], [0x33, key::ENTER], [0x23, key::BS], [0x30, key::EMPTY], [0x31, key::EMPTY]],
    [[0x30, key::MICRO], [0x31, key::MILLI], [0x32, key::MINUS], [0x33, key::ENTER], [0x23, key::BS]],
    [[0x31, key::MILLI], [0x32, key::KILO], [0x33, key::X1], [0x23, key::BS], [0x30, key::EMPTY]],
    [[0x30, key::MICRO], [0x31, key::NANO], [0x32, key::PICO], [0x33, key::MINUS], [0x23, key::BS]],
];

/// The text layout, ui.c:3290: four rows of ten keys, left to right.
pub static TEXT_KEYS: [u8; 40] = *b"1234567890QWERTYUIOPASDFGHJKL_-ZXCVBNM\x1a\x16";

/// The input callbacks of `keypads_mode_tbl`, in the order of ui.c:3318-3503.
mod cb {
    pub const FREQ: u8 = 0;
    pub const VAR_DELAY: u8 = 1;
    pub const POINTS: u8 = 2;
    pub const AMPLITUDE: u8 = 3;
    pub const SCALE: u8 = 4;
    pub const REF: u8 = 5;
    pub const EDELAY: u8 = 6;
    pub const S21_OFFSET: u8 = 7;
    pub const VELOCITY: u8 = 8;
    pub const CABLE_LEN: u8 = 9;
    pub const XTAL: u8 = 10;
    pub const HARMONIC: u8 = 11;
    pub const VBAT: u8 = 12;
    pub const MEASURE_R: u8 = 13;
    pub const DATE_TIME: u8 = 14;
    pub const RTC_CAL: u8 = 15;
    pub const FILENAME: u8 = 16;
}

/// One row of `keypads_mode_tbl`, ui.c:3505: the layout, the callback, its
/// argument and the number of the name in [`NAMES`]. A row is one aligned
/// word, so that a copy of it is one load on Cortex-M0 and not a call of the
/// unaligned read helper.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
#[repr(C, align(4))]
pub struct Mode {
    pub layout: u8,
    pub data: u8,
    pub callback: u8,
    pub name: u8,
}

const fn row(layout: u8, data: u8, callback: u8, name: u8) -> Mode {
    Mode {
        layout,
        data,
        callback,
        name,
    }
}

/// `keypads_mode_tbl`, ui.c:3505-3556 (`KM_START` to `KM_BIN_NAME`).
#[rustfmt::skip]
pub static MODES: [Mode; 33] = [
    row(layout::FREQ, 0, cb::FREQ, 0),
    row(layout::FREQ, 1, cb::FREQ, 1),
    row(layout::FREQ, 2, cb::FREQ, 2),
    row(layout::FREQ, 4, cb::FREQ, 3),
    row(layout::FREQ, 3, cb::FREQ, 4),
    row(layout::FREQ, 5, cb::FREQ, 5),
    row(layout::FREQ, 6, cb::FREQ, 6),
    row(layout::UFLOAT, 0, cb::POINTS, 7),
    row(layout::MFLOAT, 0, cb::AMPLITUDE, 8),
    row(layout::NFLOAT, 0, cb::AMPLITUDE, 8),
    row(layout::MFLOAT, 1, cb::AMPLITUDE, 9),
    row(layout::NFLOAT, 1, cb::AMPLITUDE, 9),
    row(layout::UFLOAT, 12, cb::SCALE, 10),
    row(layout::NFLOAT, 13, cb::SCALE, 10),
    row(layout::FLOAT, 0, cb::REF, 11),
    row(layout::NFLOAT, 0, cb::EDELAY, 12),
    row(layout::NFLOAT, 0, cb::VAR_DELAY, 6),
    row(layout::FLOAT, 0, cb::S21_OFFSET, 13),
    row(layout::PERCENT, 0, cb::VELOCITY, 14),
    row(layout::MKUFLOAT, 0, cb::CABLE_LEN, 15),
    row(layout::FREQ, 0, cb::XTAL, 16),
    row(layout::FREQ, 0, cb::HARMONIC, 17),
    row(layout::UFLOAT, 0, cb::VBAT, 18),
    row(layout::UFLOAT, 0, cb::MEASURE_R, 19),
    row(layout::UFLOAT, km::RTC_DATE, cb::DATE_TIME, 20),
    row(layout::UFLOAT, km::RTC_TIME, cb::DATE_TIME, 21),
    row(layout::FLOAT, 0, cb::RTC_CAL, 22),
    row(layout::TEXT, 0, cb::FILENAME, 23),
    row(layout::TEXT, 1, cb::FILENAME, 24),
    row(layout::TEXT, 2, cb::FILENAME, 25),
    row(layout::TEXT, 3, cb::FILENAME, 26),
    row(layout::TEXT, 4, cb::FILENAME, 27),
    row(layout::TEXT, 5, cb::FILENAME, 28),
];

/// The texts at the bottom of the keypad, each ended by a zero byte. C prints
/// them as patterns, so "VELOCITY%%" there is "VELOCITY%" here.
pub static NAMES: [u8; 234] = *b"START\0STOP\0CENTER\0SPAN\0CW FREQ\0FREQ STEP\0JOG STEP\0POINTS\0TOP\0BOTTOM\0SCALE\0\
REFPOS\0E-DELAY\0S21 OFFSET\0VELOCITY%\0CABLE LENGTH\0TCXO 26MHz\0THRESHOLD\0BAT OFFSET\0MEASURE Rl\0\
SET DATE\nYY MM DD\0SET TIME\nHH MM SS\0RTC CAL\0S1P\0S2P\0BMP\0TIF\0CAL\0BIN\0";

/// The name of a keypad mode.
pub fn name(mode: Mode) -> &'static [u8] {
    NAMES
        .split(|&byte| byte == 0)
        .nth(mode.name as usize)
        .unwrap_or(&[])
}

// Out of line: its callers are smaller with a call than with the table read
// (36 B on the H).
#[inline(never)]
fn current<const POINTS: usize, H: Host<POINTS>>(host: &mut H) -> Mode {
    let at = host.ui().keypad_mode as usize;
    MODES
        .get(at)
        .copied()
        .unwrap_or(row(layout::FREQ, 0, cb::FREQ, 0))
}

/// The number of buttons of a layout.
pub const fn size(layout: u8) -> i32 {
    if layout == layout::TEXT { 40 } else { 16 }
}

/// The position and the glyph or character of one button. An index outside
/// the layout reads as a button with a key, as the C layout header does for
/// the index -1 (ui.c:3784).
pub fn button(layout: u8, index: i32) -> [u8; 2] {
    let index = index as usize;
    if layout == layout::TEXT {
        return match TEXT_KEYS.get(index) {
            Some(&character) => [(((index % 10) << 4) | (index / 10)) as u8, character],
            None => [0xff, 0],
        };
    }
    let found = match index.checked_sub(DIGITS.len()) {
        None => DIGITS.get(index),
        Some(tail) => TAILS.get(layout as usize).and_then(|keys| keys.get(tail)),
    };
    found.copied().unwrap_or([0xff, 0])
}

/// `key_pos`, ui.c:3134: left, top, width and height of the button grid.
pub const fn grid(board: Board, layout: u8) -> [i32; 4] {
    let width = board.lcd_width as i32;
    let height = board.lcd_height as i32;
    if layout == layout::TEXT {
        let side = width / 10;
        [0, height - NUM_INPUT_HEIGHT - 4 * side, side, side]
    } else {
        [0, 0, width / 4, (height - NUM_INPUT_HEIGHT) / 4]
    }
}

fn at(buffer: &[u8; BUFFER], index: usize) -> u8 {
    buffer.get(index).copied().unwrap_or(0)
}

fn put(buffer: &mut [u8; BUFFER], index: usize, byte: u8) {
    if let Some(slot) = buffer.get_mut(index) {
        *slot = byte;
    }
}

/// `strlen(kp_buf)`.
fn length(buffer: &[u8; BUFFER]) -> usize {
    buffer.iter().position(|&byte| byte == 0).unwrap_or(BUFFER)
}

/// `period_pos`, ui.c:3605.
fn period_pos(buffer: &[u8; BUFFER]) -> usize {
    buffer
        .iter()
        .position(|&byte| byte == 0 || byte == b'.')
        .unwrap_or(BUFFER)
}

fn is_date_time(mode: u8) -> bool {
    mode == km::RTC_DATE || mode == km::RTC_TIME
}

/// `keypad_draw_button`, ui.c:3564.
fn draw_button<const POINTS: usize, H: Host<POINTS>>(host: &mut H, id: i32) {
    if id < 0 {
        return;
    }
    let layout = current(host).layout;
    let b = if id == host.ui().selection as i32 {
        Button::new(color::MENU_ACTIVE, 1 | border::FALLING)
    } else {
        Button::new(color::MENU, 1 | border::RISE)
    };
    let [left, top, width, height] = grid(H::BOARD, layout);
    let [position, glyph] = button(layout, id);
    let x = left + (position >> 4) as i32 * width;
    let y = top + (position & 0x0f) as i32 * height;
    draw::button(host, x, y, width, height, &b);
    if glyph == key::EMPTY {
        return;
    }
    if layout == layout::TEXT {
        host.lcd_char_size(
            glyph,
            (x + width / 2 - H::BOARD.font_width as i32 + 1) as i16,
            (y + height / 2 - H::BOARD.font_height as i32) as i16,
            2,
        );
    } else {
        host.lcd_digit(
            glyph,
            (x + (width - NUM_FONT_WIDTH) / 2) as i16,
            (y + (height - NUM_FONT_HEIGHT) / 2) as i16,
        );
    }
}

/// `draw_numeric_input`, ui.c:3615: the digits in groups of three. Out of
/// line as in C: the probe is 8 B smaller on the H.
#[inline(never)]
fn draw_numeric_input<const POINTS: usize, H: Host<POINTS>>(host: &mut H) {
    let ui = host.ui();
    let buffer = ui.kp_buf;
    let mut spaces: u32 = if is_date_time(ui.keypad_mode) {
        0b0101_0100
    } else {
        (0b0_0100_1001_0010_0100 >> (2 - period_pos(&buffer) % 3)) & !1
    };
    let mut x = 14 + 12 * H::BOARD.font_width as i32;
    let y = (H::BOARD.lcd_height as i32 - (NUM_FONT_HEIGHT + NUM_INPUT_HEIGHT) / 2) as i16;
    host.lcd_colors(color::INPUT_TEXT, color::INPUT_BG);
    for &byte in buffer.iter() {
        let glyph = match byte {
            0 => break,
            b'.' => {
                spaces <<= 4;
                key::PERIOD
            }
            b'-' => {
                spaces &= !3;
                key::MINUS
            }
            b'0'..=b'9' => byte - b'0',
            _ => continue,
        };
        let space = 2 + 10 * (spaces & 1) as i32;
        spaces >>= 1;
        host.lcd_fill(x as i16, y, space as i16, NUM_FONT_HEIGHT as i16);
        x += space;
        host.lcd_digit(glyph, x as i16, y);
        x += NUM_FONT_WIDTH;
    }
    host.lcd_fill(
        x as i16,
        y,
        (NUM_FONT_WIDTH + 2 + 10) as i16,
        NUM_FONT_HEIGHT as i16,
    );
}

/// `draw_text_input`, ui.c:3643: the file name at twice the font size.
fn draw_text_input<const POINTS: usize, H: Host<POINTS>>(host: &mut H) {
    let font_width = H::BOARD.font_width as i32;
    let font_height = H::BOARD.font_height as i32;
    let x = (14 + 5 * font_width) as i16;
    let y = (H::BOARD.lcd_height as i32 - (font_height * 2 + NUM_INPUT_HEIGHT) / 2) as i16;
    host.lcd_colors(color::INPUT_TEXT, color::INPUT_BG);
    host.lcd_fill(x, y, (20 * font_width * 2) as i16, (font_height * 2) as i16);
    let buffer = host.ui().kp_buf;
    let text = buffer.get(..length(&buffer)).unwrap_or(&[]);
    host.lcd_text_size(text, x, y, 2);
}

/// `num_keypad_click` and `txt_keypad_click`: the entry goes on, is complete,
/// or is abandoned (`K_CONTINUE`, `K_DONE`, `K_CANCEL`, ui.c:3662).
#[derive(Clone, Copy, Eq, PartialEq)]
enum Click {
    Continue,
    Done,
    Cancel,
}

/// `num_keypad_click`, ui.c:3663.
fn num_click<const POINTS: usize, H: Host<POINTS>>(host: &mut H, glyph: u8) -> Click {
    let ui = host.ui();
    let buffer = &mut ui.kp_buf;
    let mut index = length(buffer);
    if (key::KILO..=key::PERCENT).contains(&glyph) {
        if index == 0 {
            return Click::Cancel;
        }
        if glyph <= key::GIGA {
            // k, M and G add zeros and move the period to the right.
            let mut scale = (glyph - key::KILO + 1) as usize * 3;
            let mut i = period_pos(buffer);
            if i < NUMINPUT_LEN {
                scale = scale.min(NUMINPUT_LEN - i);
                while scale != 0 {
                    scale -= 1;
                    let mut next = at(buffer, i + 1);
                    if next == 0 || at(buffer, i) == 0 {
                        next = b'0';
                        put(buffer, i + 2, 0);
                    }
                    put(buffer, i + 1, at(buffer, i));
                    put(buffer, i, next);
                    i += 1;
                }
            }
        } else if glyph <= key::PICO {
            // m, u, n and p stay as a suffix for the number parser.
            let suffix = *b"munp";
            put(buffer, index, at_suffix(&suffix, glyph - key::MILLI));
            put(buffer, index + 1, 0);
        }
        return Click::Done;
    }
    let limit = if is_date_time(ui.keypad_mode) {
        6
    } else {
        NUMINPUT_LEN
    };
    if glyph == key::BS {
        if index == 0 {
            return Click::Cancel;
        }
        index -= 1;
    } else if glyph == key::MINUS {
        // The two `memmove` of ui.c:3684 and 3688, by bytes: a slice copy
        // would bring its range checks and their panic path.
        if at(buffer, 0) == b'-' {
            for i in 0..NUMINPUT_LEN {
                put(buffer, i, at(buffer, i + 1));
            }
            index = index.wrapping_sub(1);
        } else {
            for i in (0..NUMINPUT_LEN).rev() {
                put(buffer, i + 1, at(buffer, i));
            }
            put(buffer, 0, b'-');
            if index < limit {
                index += 1;
            }
        }
    } else if index < limit {
        if glyph <= key::NINE {
            put(buffer, index, b'0' + glyph);
            index += 1;
        } else if glyph == key::PERIOD && index == period_pos(buffer) && limit == NUMINPUT_LEN {
            put(buffer, index, b'.');
            index += 1;
        }
    }
    put(buffer, index, 0);
    draw_numeric_input(host);
    Click::Continue
}

fn at_suffix(suffix: &[u8; 4], index: u8) -> u8 {
    suffix.get(index as usize).copied().unwrap_or(0)
}

/// `txt_keypad_click`, ui.c:3708.
fn text_click<const POINTS: usize, H: Host<POINTS>>(host: &mut H, character: u8) -> Click {
    let buffer = &mut host.ui().kp_buf;
    let mut index = length(buffer);
    if character == key::TEXT_ENTER {
        return if index == 0 {
            Click::Cancel
        } else {
            Click::Done
        };
    }
    if character == key::TEXT_BACK {
        if index == 0 {
            return Click::Cancel;
        }
        index -= 1;
    } else if index < TXTINPUT_LEN {
        put(buffer, index, character);
        index += 1;
    }
    put(buffer, index, 0);
    draw_text_input(host);
    Click::Continue
}

/// `ui_mode_keypad`, ui.c:3724.
pub fn mode_keypad<const POINTS: usize, H: Host<POINTS>>(host: &mut H, keypad_mode: u8) {
    let ui = host.ui();
    if ui.mode == mode::KEYPAD {
        return;
    }
    ui.mode = mode::KEYPAD;
    ui.keypad_mode = keypad_mode;
    ui.selection = -1;
    ui.kp_buf[0] = 0;
    host.set_area_size(0, 0);
    let entry = current(host);
    for id in 0..size(entry.layout) {
        draw_button(host, id);
    }
    // `draw_numeric_area_frame`, ui.c:3607.
    let text = name(entry);
    let height = H::BOARD.lcd_height as i32;
    host.lcd_colors(color::INPUT_TEXT, color::INPUT_BG);
    host.lcd_fill(
        0,
        (height - NUM_INPUT_HEIGHT) as i16,
        H::BOARD.lcd_width as i16,
        NUM_INPUT_HEIGHT as i16,
    );
    let y = height - (FONT_STR_HEIGHT * draw::lines(text) + NUM_INPUT_HEIGHT) / 2;
    host.lcd_text(10, y as i16, text);
}

/// `keypad_click`, ui.c:3739.
fn click<const POINTS: usize, H: Host<POINTS>>(host: &mut H, id: i32) {
    let entry = current(host);
    let [_, glyph] = button(entry.layout, id);
    let result = if entry.layout == layout::TEXT {
        text_click(host, glyph)
    } else {
        num_click(host, glyph)
    };
    if result == Click::Done {
        if entry.callback == cb::FILENAME {
            browser::save_file(host, true, entry.data);
        } else {
            let keypad_mode = host.ui().keypad_mode;
            callback(host, keypad_mode, None);
        }
    }
    if result != Click::Continue {
        mode_normal(host);
    }
}

/// `ui_keypad_touch`, ui.c:3749.
pub fn touch<const POINTS: usize, H: Host<POINTS>>(host: &mut H, x: i16, y: i16) {
    let layout = current(host).layout;
    let [left, top, width, height] = grid(H::BOARD, layout);
    let (x, y) = (x as i32, y as i32);
    if x < left || y < top {
        return;
    }
    let column = (x - left).checked_div(width).unwrap_or(0);
    let line = (y - top).checked_div(height).unwrap_or(0);
    let position = ((line & 0x0f) | (column << 4)) as u8;
    for id in 0..size(layout) {
        let [at, glyph] = button(layout, id);
        if at != position {
            continue;
        }
        if glyph == key::EMPTY {
            return;
        }
        let ui = host.ui();
        let old = ui.selection as i32;
        ui.selection = id as i8;
        draw_button(host, id);
        draw_button(host, old);
        input::touch_wait_release(host);
        host.ui().selection = -1;
        draw_button(host, id);
        click(host, id);
        return;
    }
}

/// `ui_keypad_lever`, ui.c:3771. A click enters the focused key; the lever
/// moves the focus over the keys, and repeats while it is held.
pub fn lever<const POINTS: usize, H: Host<POINTS>>(host: &mut H, status: u8) {
    if status == event::CLICK {
        let selection = host.ui().selection as i32;
        if selection >= 0 {
            click(host, selection);
        }
        return;
    }
    let layout = current(host).layout;
    let last = size(layout) - 1;
    let mut status = status;
    loop {
        let old = host.ui().selection as i32;
        let mut selection = old;
        loop {
            if status & event::DOWN != 0 {
                selection -= 1;
                if selection < 0 {
                    selection = last;
                }
            }
            if status & event::UP != 0 {
                selection += 1;
                if selection > last {
                    selection = 0;
                }
            }
            if selection < 0 || button(layout, selection)[1] != key::EMPTY {
                break;
            }
        }
        host.ui().selection = selection as i8;
        draw_button(host, old);
        draw_button(host, selection);
        host.wait(100 * TICKS_PER_MS);
        status = input::btn_wait_step(host);
        if status == 0 {
            return;
        }
    }
}

/// `HARMONIC_THRESHOLD_MIN` and `HARMONIC_THRESHOLD_MAX`, nanovna.h.
const HARMONIC_THRESHOLD: (u32, u32) = (260_000_000, 300_000_110);
/// `TRC_SWR`, nanovna.h: the trace type whose values are shown one higher.
const TRC_SWR: u8 = 6;
/// `NGRIDY`, nanovna.h.
const NGRIDY: f32 = 8.0;
/// Two bits a month, from bit 2 for January, by the BCD month number: the
/// days above 28 (ui.c:3468). The low word serves the months 1 to 9 and the
/// high word the months 0x10 to 0x12.
const MONTH_DAYS: (u32, u32) = (0x000b_eecc, 0x3b);

/// `ui_keyboard_cb`, ui.c:3559, with the input callbacks of ui.c:3318-3503.
/// With a button the callback gives the value that the menu button shows;
/// without one it applies the keypad text.
pub(crate) fn callback<const POINTS: usize, H: Host<POINTS>>(
    host: &mut H,
    keypad_mode: u8,
    button: Option<&mut Button>,
) {
    let Some(&entry) = MODES.get(keypad_mode as usize) else {
        return;
    };
    let data = entry.data;
    let buffer = host.ui().kp_buf;
    let text = buffer.get(..length(&buffer)).unwrap_or(&[]);
    match entry.callback {
        cb::FREQ => {
            let Some(b) = button else {
                let frequency = host.parse_uint(text);
                if let Some(kind) = Stimulus::from_index(data as u16) {
                    let (app, plot) = host.app_plot();
                    app.set_sweep_frequency(plot, kind, frequency);
                }
                return;
            };
            let app = host.app();
            let step = app.props.frequency_step;
            let points = app.props.sweep_points;
            let span = app.sweep_frequency(Stimulus::Span);
            if data == Stimulus::Var as u8 && step != 0 {
                b.print(host, b"JOG STEP\n \x02\x19%.3qHz", &[Arg::Unsigned(step)]);
            }
            if data == Stimulus::Step as u8 {
                let value = if points > 1 {
                    span as f32 / (points as i32 - 1) as f32
                } else {
                    0.0
                };
                b.value = value.to_bits();
            }
        }
        cb::VAR_DELAY => {
            let Some(b) = button else {
                let value = host.parse_float(text);
                host.app().props.delay_step = value;
                return;
            };
            let step = host.app().props.delay_step;
            if step != 0.0 {
                b.print(host, b"JOG STEP\n \x02\x19%Fs", &[Arg::Float(step)]);
            }
        }
        cb::POINTS => {
            let Some(b) = button else {
                let points = host.parse_uint(text);
                let (app, plot) = host.app_plot();
                app.set_sweep_points(plot, points as u16);
                return;
            };
            b.value = host.app().props.sweep_points as u32;
        }
        cb::AMPLITUDE => amplitude(host, data, text, button),
        cb::SCALE | cb::REF => {
            if button.is_some() {
                return;
            }
            let value = host.parse_float(text);
            let app = host.app();
            let trace = app.props.current_trace as usize;
            if entry.callback == cb::SCALE {
                app.set_trace_scale(trace, value);
            } else {
                app.set_trace_refpos(trace, value);
            }
        }
        cb::EDELAY => {
            let app = host.app();
            let Some(trace) = app.props.traces.get(app.props.current_trace as usize) else {
                return;
            };
            let channel = trace.channel as usize;
            let Some(b) = button else {
                let value = host.parse_float(text);
                host.app().set_electrical_delay(channel, value);
                return;
            };
            let delay = app
                .props
                .electrical_delay
                .get(channel)
                .copied()
                .unwrap_or(0.0);
            b.print(
                host,
                b"E-DELAY S%d1\n \x02\x19%.7Fs",
                &[Arg::Signed(channel as i32 + 1), Arg::Float(delay)],
            );
        }
        cb::S21_OFFSET => {
            let Some(b) = button else {
                let value = host.parse_float(text);
                host.app().set_s21_offset(value);
                return;
            };
            b.value = host.app().props.transmission_offset.to_bits();
        }
        cb::VELOCITY => {
            let Some(b) = button else {
                let value = host.parse_uint(text);
                host.app().props.velocity_factor = value as u8;
                return;
            };
            b.value = host.app().props.velocity_factor as u32;
        }
        cb::CABLE_LEN => {
            let Some(b) = button else {
                let value = host.parse_float(text);
                host.set_cable_length(value);
                return;
            };
            let metres = host.cable_length();
            if metres != 0.0 {
                b.print(
                    host,
                    b"%s\n \x02\x19%.4F%s",
                    &[
                        Arg::Str(b"CABLE LENGTH"),
                        Arg::Float(metres),
                        Arg::Str(b"m"),
                    ],
                );
            }
        }
        cb::XTAL => {
            let Some(b) = button else {
                let frequency = host.parse_uint(text);
                host.set_tcxo(frequency);
                return;
            };
            b.value = host.app().config.crystal_frequency;
        }
        cb::HARMONIC => {
            let Some(b) = button else {
                let (low, high) = HARMONIC_THRESHOLD;
                let value = host.parse_uint(text);
                host.app().config.harmonic_threshold = value.clamp(low, high);
                return;
            };
            b.value = host.app().config.harmonic_threshold;
        }
        cb::VBAT => {
            let Some(b) = button else {
                let value = host.parse_uint(text);
                host.app().config.battery_offset = value as u16;
                return;
            };
            b.value = host.app().config.battery_offset as u32;
        }
        cb::MEASURE_R => {
            let Some(b) = button else {
                let value = host.parse_float(text);
                host.app().config.measurement_resistance = value;
                return;
            };
            b.value = host.app().config.measurement_resistance.to_bits();
        }
        cb::DATE_TIME => {
            if button.is_none() {
                date_time(host, data);
            }
        }
        cb::RTC_CAL => {
            let Some(b) = button else {
                let ppm = host.parse_float(text);
                host.set_rtc_trim(ppm);
                return;
            };
            b.value = host.rtc_trim().to_bits();
        }
        // Filename editing has no menu-button value. The completed text keypad saves the file.
        _ => {}
    }
}

/// `input_amplitude`, ui.c:3345: the value at the top or the bottom of the
/// grid of the current trace.
fn amplitude<const POINTS: usize, H: Host<POINTS>>(
    host: &mut H,
    data: u8,
    text: &[u8],
    button: Option<&mut Button>,
) {
    let app = host.app();
    let current = app.props.current_trace as usize;
    let Some(&trace) = app.props.traces.get(current) else {
        return;
    };
    let swr = trace.kind == TRC_SWR;
    let mut scale = trace.scale;
    let reference = trace.reference_position;
    let mut bottom = (0.0 - reference) * scale;
    let mut top = (NGRIDY - reference) * scale;
    if let Some(b) = button {
        let mut value = if data == 0 { top } else { bottom };
        if swr {
            value += 1.0;
        }
        let name: &[u8] = if data == 0 { b"TOP" } else { b"BOTTOM" };
        let symbol = host.trace_symbol(trace.kind);
        b.print(
            host,
            b"%s\n \x02\x19%.4F%s",
            &[Arg::Str(name), Arg::Float(value), Arg::Str(symbol)],
        );
        return;
    }
    let mut value = host.parse_float(text);
    if swr {
        // SWR values are stored one lower than they are shown.
        value -= 1.0;
    }
    if data == 0 {
        top = value;
    } else {
        bottom = value;
    }
    scale = (top - bottom) / NGRIDY;
    let reference = if top == bottom {
        -value
    } else {
        -bottom / scale
    };
    let app = host.app();
    app.set_trace_scale(current, scale);
    app.set_trace_refpos(current, reference);
}

/// `input_date_time`, ui.c:3451: six digits to three BCD bytes, limited to a
/// valid date or time, then into the RTC registers. C converts in the keypad
/// buffer, and so does this.
fn date_time<const POINTS: usize, H: Host<POINTS>>(host: &mut H, data: u8) {
    let (mut date, mut time) = host.rtc_bcd();
    let buffer = &mut host.ui().kp_buf;
    let mut i = 0;
    while i < 6 && at(buffer, i) != 0 {
        put(buffer, i, at(buffer, i).wrapping_sub(b'0'));
        i += 1;
    }
    while i < 6 {
        put(buffer, i, 0);
        i += 1;
    }
    for i in 0..3 {
        put(buffer, i, (at(buffer, 2 * i) << 4) | at(buffer, 2 * i + 1));
    }
    let [mut first, mut second, mut third] = [at(buffer, 0), at(buffer, 1), at(buffer, 2)];
    if data == km::RTC_DATE {
        // Year, month from 1 to 12, and a day that the month has.
        second = second.clamp(1, 0x12);
        let shift = (second as u32) << 1;
        let bits = match shift.checked_sub(32) {
            None => MONTH_DAYS.0 >> shift,
            Some(shift) => MONTH_DAYS.1 >> shift,
        };
        let days = 28 + (bits & 3) as u8;
        third = third.clamp(1, ((days / 10) << 4) | (days % 10));
        date = (date & 0xff00_0000) | (first as u32) << 16 | (second as u32) << 8 | third as u32;
    } else {
        first = first.min(0x23);
        second = second.min(0x59);
        third = third.min(0x59);
        time = (time & 0xff00_0000) | (first as u32) << 16 | (second as u32) << 8 | third as u32;
    }
    put(buffer, 0, first);
    put(buffer, 1, second);
    put(buffer, 2, third);
    host.set_rtc_bcd(date, time);
}
