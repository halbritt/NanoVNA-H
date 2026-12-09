//! Buttons, the menu column and the message box: ui.c:78-90, 202-221, 523-575
//! and 2923-3060.

use super::input::{self, event, touch};
use super::menu::{self, ADV, BUTTON_MAX, BUTTON_Y_OFFSET};
use super::{Arg, Host, TICKS_PER_MS, callbacks, mode};
use crate::app::{redraw, sweep_mode};

/// Palette indices, nanovna.h (`LCD_*_COLOR`).
pub(crate) mod color {
    pub const BG: u8 = 0;
    pub const FG: u8 = 1;
    pub const MENU: u8 = 3;
    pub const MENU_TEXT: u8 = 4;
    pub const MENU_ACTIVE: u8 = 5;
    pub const TRACE_1: u8 = 6;
    pub const TRACE_2: u8 = 7;
    pub const LOW_BAT: u8 = 13;
    pub const RISE_EDGE: u8 = 15;
    pub const FALLEN_EDGE: u8 = 16;
    pub const INPUT_TEXT: u8 = 19;
    pub const INPUT_BG: u8 = 20;
    pub const INTERP_CAL: u8 = 23;
}

/// `BUTTON_BORDER_*`, ui.c:210-221. The low three bits are the width.
pub(crate) mod border {
    pub const WIDTH_MASK: u8 = 0x07;
    pub const NO_FILL: u8 = 0x08;
    pub const TOP: u8 = 0x10;
    pub const BOTTOM: u8 = 0x20;
    pub const LEFT: u8 = 0x40;
    pub const RIGHT: u8 = 0x80;
    pub const FLAT: u8 = 0x00;
    pub const RISE: u8 = TOP | RIGHT;
    pub const FALLING: u8 = BOTTOM | LEFT;
}

/// `BUTTON_ICON_*`, ui.c:202-208.
pub(crate) mod icon {
    pub const NONE: i8 = -1;
    pub const NOCHECK: i8 = 0;
    pub const CHECK: i8 = 1;
    pub const GROUP: i8 = 2;
    pub const GROUP_CHECKED: i8 = 3;
    pub const CHECK_AUTO: i8 = 4;
}

/// `ICON_WIDTH`, `ICON_HEIGHT` and `ICON_SIZE`, icons_menu.c:70-72: both boards.
const ICON_WIDTH: i32 = 11;
const ICON_HEIGHT: i32 = 11;
const ICON_SIZE: i32 = 14;
/// The bytes of one icon: two a row.
const ICON_BYTES: usize = 2 * ICON_HEIGHT as usize;

/// `button_icons`, icons_menu.c:74: the icons of [`icon`], 11 rows each. A
/// row is 16 bits, the left pixel in the high bit and the high byte first
/// (`_BMP16`).
pub static ICONS: [u8; 6 * ICON_BYTES] = icon_rows([
    // `BUTTON_ICON_NOCHECK`
    0b1111111111000000,
    0b1000000001000000,
    0b1000000001000000,
    0b1000000001000000,
    0b1000000001000000,
    0b1000000001000000,
    0b1000000001000000,
    0b1000000001000000,
    0b1000000001000000,
    0b1000000001000000,
    0b1111111111000000,
    // `BUTTON_ICON_CHECK`
    0b1111111111000000,
    0b1000000000100000,
    0b1000000001100000,
    0b1000000011000000,
    0b1000000110000000,
    0b1010001101000000,
    0b1011011001000000,
    0b1001110001000000,
    0b1000100001000000,
    0b1000000001000000,
    0b1111111111000000,
    // `BUTTON_ICON_GROUP`
    0b0000000000000000,
    0b0001111000000000,
    0b0010000100000000,
    0b0100000010000000,
    0b1000000001000000,
    0b1000000001000000,
    0b1000000001000000,
    0b1000000001000000,
    0b0100000010000000,
    0b0010000100000000,
    0b0001111000000000,
    // `BUTTON_ICON_GROUP_CHECKED`
    0b0000000000000000,
    0b0001111000000000,
    0b0010000100000000,
    0b0100110010000000,
    0b1001111001000000,
    0b1011111101000000,
    0b1011111101000000,
    0b1001111001000000,
    0b0100110010000000,
    0b0010000100000000,
    0b0001111000000000,
    // `BUTTON_ICON_CHECK_AUTO`
    0b1111111111100000,
    0b1000000000100000,
    0b1000111110100000,
    0b1001100110100000,
    0b1011000110100000,
    0b1011000110100000,
    0b1011111110100000,
    0b1011000110100000,
    0b1011000110100000,
    0b1000000000100000,
    0b1111111111100000,
    // `BUTTON_ICON_CHECK_MANUAL`
    0b1111111111100000,
    0b1000000000100000,
    0b1011000110100000,
    0b1011000110100000,
    0b1011101110100000,
    0b1011111110100000,
    0b1011010110100000,
    0b1011010110100000,
    0b1011000110100000,
    0b1000000000100000,
    0b1111111111100000,
]);

const fn icon_rows(rows: [u16; 66]) -> [u8; 6 * ICON_BYTES] {
    let mut bytes = [0; 6 * ICON_BYTES];
    let mut row = 0;
    while row < rows.len() {
        bytes[2 * row] = (rows[row] >> 8) as u8;
        bytes[2 * row + 1] = rows[row] as u8;
        row += 1;
    }
    bytes
}
/// `MENU_BUTTON_BORDER`, `MENU_TEXT_OFFSET` and `MENU_ICON_OFFSET`, nanovna.h:648-663.
const MENU_BORDER: i32 = 1;
const MENU_TEXT_OFFSET: i32 = 6;
const MENU_ICON_OFFSET: i32 = 4;
/// `FONT_STR_HEIGHT` of the normal font and of the small font of the H image.
pub const FONT_STR_HEIGHT: i32 = 11;
const SMALL_FONT_STR_HEIGHT: i32 = 8;
/// `MESSAGE_BOX_WIDTH`, nanovna.h.
const MESSAGE_BOX_WIDTH: i32 = 180;

/// `button_t`, ui.c:78. The C union `p1` holds a number or a text pointer for
/// the one conversion of the item label: `value` is the number as 32 bits and
/// `text` the pointer. `length` counts the label bytes that a callback wrote.
pub struct Button {
    pub(crate) bg: u8,
    pub(crate) fg: u8,
    pub(crate) border: u8,
    pub(crate) icon: i8,
    pub(crate) length: u8,
    pub(crate) value: u32,
    pub(crate) text: Option<&'static [u8]>,
    pub(crate) label: [u8; 32],
}

impl Button {
    // Out of line: five callers, each smaller with a call than with the
    // clearing of the label (40 B on the H, `tests/t08c_size/measure`).
    #[inline(never)]
    pub(crate) const fn new(bg: u8, border: u8) -> Self {
        Self {
            bg,
            fg: color::MENU_TEXT,
            border,
            icon: icon::NONE,
            length: 0,
            value: 0,
            text: None,
            label: [0; 32],
        }
    }

    /// `plot_printf(b->label, sizeof(b->label), ...)`.
    pub(crate) fn print<const POINTS: usize, H: Host<POINTS>>(
        &mut self,
        host: &mut H,
        pattern: &[u8],
        args: &[Arg<'_>],
    ) {
        self.length = host.format(&mut self.label, pattern, args) as u8;
    }

    fn label(&self) -> &[u8] {
        self.label.get(..self.length as usize).unwrap_or(&[])
    }
}

/// `ui_draw_button`, ui.c:523.
pub(crate) fn button<const POINTS: usize, H: Host<POINTS>>(
    host: &mut H,
    x: i32,
    y: i32,
    width: i32,
    height: i32,
    b: &Button,
) {
    let kind = b.border;
    let bw = (kind & border::WIDTH_MASK) as i32;
    if bw != 0 {
        // The four bars in the order of C: top, left, right, bottom. The top
        // and the bottom bar have the width of the button, the left and the
        // right bar its height.
        for side in [border::TOP, border::LEFT, border::RIGHT, border::BOTTOM] {
            host.lcd_background(if kind & side != 0 {
                color::RISE_EDGE
            } else {
                color::FALLEN_EDGE
            });
            let (bar_width, bar_height) = if side & (border::TOP | border::BOTTOM) != 0 {
                (width, bw)
            } else {
                (bw, height)
            };
            let bar_x = if side == border::RIGHT {
                x + width - bw
            } else {
                x
            };
            let bar_y = if side == border::BOTTOM {
                y + height - bw
            } else {
                y
            };
            host.lcd_fill(
                bar_x as i16,
                bar_y as i16,
                bar_width as i16,
                bar_height as i16,
            );
        }
    }
    host.lcd_colors(b.fg, b.bg);
    if kind & border::NO_FILL != 0 {
        return;
    }
    host.lcd_fill(
        (x + bw) as i16,
        (y + bw) as i16,
        (width - bw * 2) as i16,
        (height - bw * 2) as i16,
    );
}

/// `ui_message_box`, ui.c:542. With a zero `delay_ms` the box stays until the
/// lever is clicked or the panel is pressed; each 50 ms pass is a service
/// point. With a delay the box completes on its timer.
pub fn message_box<const POINTS: usize, H: Host<POINTS>>(
    host: &mut H,
    header: Option<&[u8]>,
    text: Option<&[u8]>,
    delay_ms: u32,
) {
    let left = (H::BOARD.lcd_width as i32 - MESSAGE_BOX_WIDTH) / 2;
    let top = H::BOARD.lcd_height as i32 / 2 - 40;
    if let Some(header) = header {
        draw_message_frame(host, left, top);
        host.lcd_text((left + 10) as i16, (top + 5) as i16, header);
        host.app().request_to_redraw(redraw::AREA);
    }
    if let Some(text) = text {
        let y = top + FONT_STR_HEIGHT + 8;
        host.lcd_colors(color::MENU_TEXT, color::FG);
        host.lcd_fill(
            (left + 3) as i16,
            y as i16,
            (MESSAGE_BOX_WIDTH - 6) as i16,
            (60 - FONT_STR_HEIGHT - 8 - 3) as i16,
        );
        host.lcd_text((left + 20) as i16, (y + 14) as i16, text);
        host.app().request_to_redraw(redraw::AREA);
    }
    if delay_ms != 0 {
        // The console accepts any delay. Saturate at the largest tick interval.
        host.app().clear_sweep_mode(sweep_mode::REMOTE_MODAL);
        host.wait(delay_ms.min(u32::MAX / TICKS_PER_MS) * TICKS_PER_MS);
    } else {
        wait_for_dialog_input(host);
    }
}

// The border has its own button descriptor. Release it before printing the
// title, whose display mirror can block on a full transport queue.
#[inline(never)]
fn draw_message_frame<const POINTS: usize, H: Host<POINTS>>(host: &mut H, left: i32, top: i32) {
    let border = Button::new(color::MENU, border::FLAT);
    button(host, left, top, MESSAGE_BOX_WIDTH, 60, &border);
}

// Keep input-wait bookkeeping off the LCD drawing and mirror writer stacks.
#[inline(never)]
fn wait_for_dialog_input<const POINTS: usize, H: Host<POINTS>>(host: &mut H) {
    input::until_input(host, |host| loop {
        host.wait(50 * TICKS_PER_MS);
        if input::btn_check(host) == event::CLICK || input::touch_check(host) == touch::PRESSED {
            break;
        }
    });
}

/// `get_lines_count`, ui.c:2923.
pub(crate) fn lines(text: &[u8]) -> i32 {
    let mut count = 1;
    for &byte in text {
        if byte == b'\n' {
            count += 1;
        }
    }
    count
}

/// The argument that the one conversion of an item label takes from the
/// button, as C reads the union `p1` through `plot_printf` (ui.c:3020): a
/// signed or unsigned number, the bits of a float, or the text pointer.
fn label_argument(pattern: &[u8], b: &Button) -> Arg<'static> {
    let mut bytes = pattern.iter();
    while let Some(&byte) = bytes.next() {
        if byte != b'%' {
            continue;
        }
        for &byte in bytes.by_ref() {
            match byte {
                // Flags, width and precision come before the conversion letter.
                b'-' | b'+' | b' ' | b'.' | b'0'..=b'9' | b'b' | b'j' | b'l' => {}
                b'd' | b'i' => return Arg::Signed(b.value as i32),
                b'f' | b'F' => return Arg::Float(f32::from_bits(b.value)),
                // "%%" prints one percent sign and takes no argument.
                b'%' => break,
                b's' => return text_argument(b),
                _ => return Arg::Unsigned(b.value),
            }
        }
    }
    text_argument(b)
}

fn text_argument(b: &Button) -> Arg<'static> {
    match b.text {
        Some(text) => Arg::Str(text),
        None => Arg::NullStr,
    }
}

/// `menu_draw_buttons`, ui.c:2997: draw the buttons of the current menu whose
/// bit is set in `mask`, and erase the column below the last one.
pub fn menu<const POINTS: usize, H: Host<POINTS>>(host: &mut H, mask: u32) {
    let board = H::BOARD;
    let width = board.menu_button_width as i32;
    let left = board.lcd_width as i32 - width;
    let height = host.ui().menu_button_height as i32;
    let mut y = BUTTON_Y_OFFSET as i32;
    let mut index = menu::first_item(board.h4, host.ui().current_menu());
    let mut position = 0;
    while position < BUTTON_MAX as u32
        && let Some(at) = index
    {
        if mask & (1 << position) != 0 {
            let item = menu::item_at(at);
            let ui = host.ui();
            // The focus shows in menu mode only, not behind the keypad.
            let mut b = if ui.mode == mode::MENU && position as i32 == ui.selection as i32 {
                Button::new(color::MENU_ACTIVE, MENU_BORDER as u8 | border::FALLING)
            } else {
                Button::new(color::MENU, MENU_BORDER as u8 | border::RISE)
            };
            let pattern = item.label().unwrap_or(&[]);
            let mut text = pattern;
            if item.kind() == ADV {
                if let Some(callback) = item.reference() {
                    callbacks::call(host, callback, item.data(), Some(&mut b));
                }
                if b.length == 0 {
                    let argument = label_argument(pattern, &b);
                    b.print(host, pattern, &[argument]);
                }
                text = b.label();
            }
            button(host, left, y, width, height, &b);
            let mut text_x = left + MENU_BORDER + MENU_TEXT_OFFSET;
            if b.icon >= 0 {
                // `ICON_GET_DATA`, icons_menu.c:73.
                let start = b.icon as usize * ICON_BYTES;
                host.lcd_bitmap(
                    (left + MENU_BORDER + MENU_ICON_OFFSET) as i16,
                    (y + (height - ICON_HEIGHT) / 2) as i16,
                    ICON_WIDTH as u8,
                    ICON_HEIGHT as u8,
                    ICONS.get(start..start + ICON_BYTES).unwrap_or(&[]),
                );
                text_x = left + MENU_BORDER + MENU_ICON_OFFSET + ICON_SIZE;
            }
            let count = lines(text);
            let font_height = board.font_height as i32;
            let mut text_y =
                y + (height - count * FONT_STR_HEIGHT + (FONT_STR_HEIGHT - font_height)) / 2;
            if board.small_font {
                let small = height < count * font_height + 2;
                if small {
                    text_y = y + (height - count * SMALL_FONT_STR_HEIGHT - 1) / 2;
                }
                host.lcd_font(small);
            }
            host.lcd_text(text_x as i16, text_y as i16, text);
        }
        position += 1;
        index = menu::next_item(board.h4, at);
        y += height;
    }
    let bottom = board.area_height as i32;
    if bottom > y {
        host.lcd_background(color::BG);
        host.lcd_fill(left as i16, y as i16, width as i16, (bottom - y) as i16);
    }
    if board.small_font {
        host.lcd_font(false);
    }
}
