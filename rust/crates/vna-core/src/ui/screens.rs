//! The screens that take the whole display or the lever until they end: touch
//! calibration and test (ui.c:574-643), version (ui.c:683-728), DFU
//! (ui.c:732) and brightness (ui.c:1426-1460).

use super::draw::{FONT_STR_HEIGHT, color};
use super::input::{self, CALIBRATION_OFFSET, button, event, touch};
use super::{Arg, Host, IDLE_WAIT, TICKS_PER_MS, mode_normal};
use crate::app::{redraw, vna_mode};

/// `TOUCH_MARK_W`, `TOUCH_MARK_H`, `TOUCH_MARK_X` and `TOUCH_MARK_Y`,
/// icons_menu.c:28-31: the mark is square and its centre is the target.
pub const TOUCH_MARK: u8 = 9;
pub const TOUCH_MARK_CENTRE: i32 = 4;

/// `touch_bitmap`, icons_menu.c:32: nine rows of 16 bits, the left pixel in
/// the high bit and the high byte first.
pub static TOUCH_BITMAP: [u8; 18] = [
    0b0000_1000,
    0, //
    0b0100_1001,
    0, //
    0b0010_1010,
    0, //
    0b0000_1000,
    0, //
    0b1111_0111,
    0b1000_0000, //
    0b0000_1000,
    0, //
    0b0010_1010,
    0, //
    0b0100_1001,
    0, //
    0b0000_1000,
    0, //
];

/// The start of every screen here: `lcd_set_colors(LCD_FG_COLOR, LCD_BG_COLOR)`
/// and `lcd_clear_screen`.
fn clear<const POINTS: usize, H: Host<POINTS>>(host: &mut H) {
    host.lcd_colors(color::FG, color::BG);
    host.lcd_clear();
}

/// `getTouchPoint`, ui.c:574, with the arguments of one of its two calls:
/// show the mark of a corner, wait for a touch of it to end and store the
/// raw position in the first or the second pair of the touch calibration.
/// C formats the name of the corner into `"TOUCH %s *"`; the two texts are
/// whole here.
fn touch_point<const POINTS: usize, H: Host<POINTS>>(
    host: &mut H,
    lower_right: bool,
    second_pair: bool,
) {
    let board = H::BOARD;
    // The centre of a mark is `CALIBRATION_OFFSET` from two edges.
    let near = (CALIBRATION_OFFSET - TOUCH_MARK_CENTRE) as i16;
    let far = (-1 - CALIBRATION_OFFSET - TOUCH_MARK_CENTRE) as i16;
    let (x, y, text): (i16, i16, &[u8]) = if lower_right {
        (
            board.lcd_width as i16 + far,
            board.lcd_height as i16 + far,
            b"TOUCH LOWER RIGHT *",
        )
    } else {
        (near, near, b"TOUCH UPPER LEFT *")
    };
    clear(host);
    host.lcd_bitmap(x, y, TOUCH_MARK, TOUCH_MARK, &TOUCH_BITMAP);
    host.lcd_text(
        ((board.lcd_width as i32 - board.font_width as i32 * 18) / 2) as i16,
        ((board.lcd_height as i32 - board.font_height as i32) / 2) as i16,
        text,
    );
    input::touch_wait_release(host);
    let ui = host.ui();
    let (x, y) = (ui.touch_x, ui.touch_y);
    let [x0, y0, x1, y1] = &mut host.app().config.touch_calibration;
    if second_pair {
        (*x1, *y1) = (x, y);
    } else {
        (*x0, *y0) = (x, y);
    }
}

/// `ui_touch_cal_exec`, ui.c:587: the menu item and the console command
/// `touchcal`. The result is `config.touch_calibration`.
pub fn touch_cal_exec<const POINTS: usize, H: Host<POINTS>>(host: &mut H) {
    // A flipped display has its upper left corner at the other end of the
    // panel. C reads the setting once, before the first touch.
    let flip = host.app().vna_mode(vna_mode::FLIP_DISPLAY);
    touch_point(host, false, flip);
    touch_point(host, true, !flip);
}

/// `ui_touch_draw_test`, ui.c:623: the menu item and the console command
/// `touchtest`. A drag draws a line; a click of the lever ends the test.
pub fn touch_draw_test<const POINTS: usize, H: Host<POINTS>>(host: &mut H) {
    let board = H::BOARD;
    clear(host);
    host.lcd_text(
        board.offset_x as i16,
        (board.lcd_height - board.font_height as u16) as i16,
        b"TOUCH TEST: DRAG PANEL, PRESS BUTTON TO FINISH",
    );
    while input::btn_check(host) & event::CLICK == 0 {
        if input::touch_check(host) == touch::PRESSED {
            let (mut x0, mut y0) = input::touch_position(host);
            loop {
                host.lcd_print(
                    10,
                    30,
                    b"%3d %3d ",
                    &[Arg::Signed(x0 as i32), Arg::Signed(y0 as i32)],
                );
                host.wait(50 * TICKS_PER_MS);
                let (x1, y1) = input::touch_position(host);
                host.lcd_line(x0, y0, x1, y1);
                (x0, y0) = (x1, y1);
                if input::touch_check(host) == touch::RELEASED {
                    break;
                }
            }
        }
        // C spins here.
        host.wait(IDLE_WAIT);
    }
}

/// `ui_show_version`, ui.c:683: the lines of `info_about`, the TCXO
/// frequency, and the clock and battery voltage about three times a second,
/// until a touch or a click. Out of line, the arguments of its texts stay
/// out of the stack frame of the menu callbacks.
#[inline(never)]
pub fn show_version<const POINTS: usize, H: Host<POINTS>>(host: &mut H) {
    let board = H::BOARD;
    let x = 5;
    let line_height = FONT_STR_HEIGHT + 2;
    clear(host);
    host.lcd_colors(color::TRACE_2, color::BG);
    host.lcd_text_size(board.name, x, 5, 3);
    let mut y = 5 + board.font_height as i32 * 3 + 3 - 5;
    host.lcd_colors(color::FG, color::BG);
    // A set bit puts another 5 pixels above a line: the lines are in groups.
    let mut gaps: u16 = 0b000_1001_0000;
    let mut index = 1;
    while let Some(line) = host.info_line(index) {
        loop {
            gaps >>= 1;
            y += 5;
            if gaps & 1 == 0 {
                break;
            }
        }
        y += line_height - 5;
        host.lcd_text(x, y as i16, line);
        index += 1;
    }
    y += line_height;
    let crystal = host.app().config.crystal_frequency;
    host.lcd_print(x, y as i16, b"TCXO = %qHz", &[Arg::Unsigned(crystal)]);
    y += line_height * 2;
    let mut pass: u8 = 0;
    loop {
        if input::touch_check(host) == touch::PRESSED || input::btn_check(host) & event::CLICK != 0
        {
            return;
        }
        host.wait(40 * TICKS_PER_MS);
        let update = pass & 7 == 0;
        pass = pass.wrapping_add(1);
        if !update {
            continue;
        }
        let (date, time) = host.rtc_binary();
        let source = if host.rtc_on_crystal() { b'E' } else { b'I' };
        // Year, month and day, then hour, minute and second: the three low
        // bytes of each word, the highest first. The source is the last.
        let mut args = [Arg::Char(source); 7];
        let mut word = date << 8;
        for (index, arg) in args.iter_mut().take(6).enumerate() {
            if index == 3 {
                word = time << 8;
            }
            *arg = Arg::Signed((word >> 24) as i32);
            word <<= 8;
        }
        host.lcd_print(
            x,
            y as i16,
            b"Time: 20%02d/%02d/%02d %02d:%02d:%02d (LS%c)",
            &args,
        );
        // C widens the signed reading to 32 bits without a sign.
        let battery = host.battery_millivolts() as u32;
        host.lcd_print(
            x,
            (y + line_height) as i16,
            b"Batt: %d.%03dV",
            &[
                Arg::Signed((battery / 1000) as i32),
                Arg::Signed((battery % 1000) as i32),
            ],
        );
    }
}

/// `ui_enter_dfu`, ui.c:732: the menu item. The last text stays on the screen.
pub fn enter_dfu<const POINTS: usize, H: Host<POINTS>>(host: &mut H) {
    input::touch_stop_watchdog(host);
    clear(host);
    host.lcd_text(
        5,
        20,
        b"DFU: Device Firmware Update Mode\nTo exit DFU mode, please reset device yourself.",
    );
    host.enter_dfu();
}

/// `lcd_setBrightness`, ui.c:1426: the backlight in percent.
pub fn set_brightness<const POINTS: usize, H: Host<POINTS>>(host: &mut H, percent: u8) {
    host.backlight((700 + percent as u32 * (4090 - 700) / 100) as u16);
}

fn print_brightness<const POINTS: usize, H: Host<POINTS>>(host: &mut H, value: i32) {
    let board = H::BOARD;
    host.lcd_print(
        (board.lcd_width as i32 / 2 - board.font_width as i32 * 8) as i16,
        (board.lcd_height as i32 / 2 - 13) as i16,
        b"BRIGHTNESS %3d%% ",
        &[Arg::Signed(value)],
    );
}

/// The action of `menu_brightness_acb`, ui.c:1437 (H4): the lever changes
/// the backlight in steps of five percent until a click.
///
/// One change against C (lead, 2026-12-08, README "Decisions of M2"): the
/// step loop also ends on the click event of `btn_wait_release` when the
/// stored lever state has the push, and the item then closes with the value
/// last shown. In C the loop ends only on zero, and from that state C stays
/// in the loop until a reset. Every other path is as in C.
pub(crate) fn brightness<const POINTS: usize, H: Host<POINTS>>(host: &mut H) {
    let board = H::BOARD;
    let centre = board.lcd_width as i32 / 2;
    let middle = board.lcd_height as i32 / 2;
    let font_width = board.font_width as i32;
    let mut value = host.app().config.brightness as i32;
    host.lcd_colors(color::MENU_TEXT, color::MENU);
    host.lcd_fill(
        (centre - font_width * 12) as i16,
        (middle - 20) as i16,
        (font_width * 23) as i16,
        40,
    );
    print_brightness(host, value);
    host.lcd_text(
        (centre - font_width * 11) as i16,
        (middle + 2) as i16,
        b"\x1a USE LEVELER BUTTON \x1b",
    );
    loop {
        let mut status = input::btn_check(host);
        if status & (event::UP | event::DOWN) != 0 {
            loop {
                if status & event::UP != 0 {
                    value += 5;
                }
                if status & event::DOWN != 0 {
                    value -= 5;
                }
                value = value.clamp(0, 100);
                print_brightness(host, value);
                set_brightness(host, value as u8);
                host.wait(200 * TICKS_PER_MS);
                status = input::btn_wait_release(host);
                // C: `while ((status = btn_wait_release()) != 0)`. With the
                // push in the stored state, the click event is the release
                // of the push, and C gives it at every sample from here on.
                if status == 0 || (status == event::CLICK && host.ui().buttons & button::PUSH != 0)
                {
                    break;
                }
            }
        }
        if status == event::CLICK {
            break;
        }
        // C spins here.
        host.wait(IDLE_WAIT);
    }
    let app = host.app();
    app.config.brightness = value as u8;
    app.request_to_redraw(redraw::BACKUP | redraw::AREA);
    mode_normal(host);
}
