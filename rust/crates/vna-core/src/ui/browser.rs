//! The file browser and the save flow of the SD card: the UI half of
//! vna_modules/vna_browser.c and of `ui_save_file` (ui.c:2170).
//!
//! The file half is `vna_core::files` (T09b), behind `Host`: the directory
//! walk, the selection, the loaders and the savers. This module owns the
//! buttons, the keys, the claims, the message boxes and the viewer loop.

use super::draw::{self, Button, FONT_STR_HEIGHT, border, color};
use super::input::{self, event, touch};
use super::{
    Arg, Board, BrowserFile, FILE_NAME_BYTES, FileSaved, Host, TICKS_PER_MS, mode, mode_normal,
};
use crate::app::{redraw, sweep_mode};

/// The file formats, ui.c:94-106. The menu items and the keypad modes carry
/// one; in the browser `keypad_mode` holds it, as in C.
pub mod format {
    pub const S1P: u8 = 0;
    pub const S2P: u8 = 1;
    pub const BMP: u8 = 2;
    pub const TIF: u8 = 3;
    pub const CAL: u8 = 4;
    /// The last format with a saver in `file_opt`, ui.c:2140.
    pub const BIN: u8 = 5;
    pub const CMD: u8 = 6;
}

/// `browser_mode`, vna_browser.c:25-26, and `save_retry_notice`, ui.c:2168,
/// in [`super::Ui::file_flags`].
pub(crate) mod flag {
    pub const DELETE: u8 = 1;
    pub const IMPORT_RETRY: u8 = 2;
    pub const SAVE_RETRY: u8 = 4;
}

/// The buttons, vna_browser.c:29. A file of the page is `FILE` and above.
mod key {
    pub const LEFT: i32 = 0;
    pub const RIGHT: i32 = 1;
    pub const EXIT: i32 = 2;
    pub const DEL: i32 = 3;
    pub const FILE: i32 = 4;
}

/// `FILES_ROWS`, `FILE_BOTTOM_HEIGHT` and `BROWSER_BUTTON_BORDER`,
/// nanovna.h:665-670.
const FILES_ROWS: i32 = 10;
const FILE_BOTTOM_HEIGHT: i32 = 20;
const BUTTON_BORDER: u8 = 1;

/// The text of both retry notices (ui.c:4063, vna_browser.c:203).
const BUSY: &[u8] = b"Busy. Retry";

/// `FILES_PER_PAGE`, nanovna.h:667-669: ten rows in columns of 160 pixels.
pub const fn files_per_page(board: &Board) -> i32 {
    board.lcd_width as i32 / 160 * FILES_ROWS
}

/// `browser_btn` and `browser_get_button_pos`, vna_browser.c:40-65: x, y,
/// width, height and the text offset of a button.
pub fn button_position(board: &Board, index: i32) -> [i32; 5] {
    let (lcd_width, font) = (board.lcd_width as i32, board.font_width as i32);
    let bottom = board.lcd_height as i32 - FILE_BOTTOM_HEIGHT;
    // `SMALL_BUTTON_SIZE`: six characters.
    let small = 6 * font;
    let wide = lcd_width / 2 - 2 * small;
    match index {
        key::LEFT => [small, bottom, wide, FILE_BOTTOM_HEIGHT, (wide - font) / 2],
        key::RIGHT => [
            lcd_width / 2 + small,
            bottom,
            wide,
            FILE_BOTTOM_HEIGHT,
            (wide - font) / 2,
        ],
        key::EXIT => [
            lcd_width - small,
            bottom,
            small,
            FILE_BOTTOM_HEIGHT,
            (small - font) / 2,
        ],
        key::DEL => [0, bottom, small, FILE_BOTTOM_HEIGHT, (small - 3 * font) / 2],
        _ => {
            let place = index - key::FILE;
            let width = lcd_width / (files_per_page(board) / FILES_ROWS);
            let height = bottom / FILES_ROWS;
            [
                width * (place / FILES_ROWS),
                height * (place % FILES_ROWS),
                width,
                height,
                font / 2 + 3,
            ]
        }
    }
}

/// `page_count`, vna_browser.c:250. C stores it with the file count; here it
/// follows from the count.
fn page_count(board: &Board, files: u16) -> u16 {
    let per_page = files_per_page(board);
    if files == 0 {
        1
    } else {
        ((files as i32 + per_page - 1) / per_page) as u16
    }
}

/// `browser_draw_button`, vna_browser.c:67.
fn draw_button<const POINTS: usize, H: Host<POINTS>>(
    host: &mut H,
    index: i32,
    text: Option<&[u8]>,
) {
    if index < 0 {
        return;
    }
    let [x, y, width, height, offset] = button_position(&H::BOARD, index);
    let ui = host.ui();
    // The DEL button shows the delete mode.
    let marked = index == key::DEL && ui.file_flags & flag::DELETE != 0;
    let edge = if index == ui.selection as i32 {
        border::FALLING
    } else {
        border::RISE
    };
    let mut b = Button::new(
        if marked { color::LOW_BAT } else { color::MENU },
        BUTTON_BORDER | edge,
    );
    if text.is_none() {
        b.border |= border::NO_FILL;
    }
    draw::button(host, x, y, width, height, &b);
    if let Some(text) = text {
        host.lcd_text(
            (x + offset) as i16,
            (y + (height - FONT_STR_HEIGHT) / 2) as i16,
            text,
        );
    }
}

/// `browser_draw_buttons`, vna_browser.c:208.
fn draw_buttons<const POINTS: usize, H: Host<POINTS>>(host: &mut H) {
    draw_button(host, key::DEL, Some(b"DEL"));
    draw_button(host, key::LEFT, Some(b"<"));
    draw_button(host, key::RIGHT, Some(b">"));
    draw_button(host, key::EXIT, Some(b"X"));
}

/// One file of the page, from the directory walk (vna_browser.c:241). C
/// sets the background once the directory is open (vna_browser.c:230); the
/// walk gives the first file after that. Records the page's drawn slot count
/// so the erase loop preserves every button painted here.
fn draw_file<const POINTS: usize, H: Host<POINTS>>(host: &mut H, place: u16, name: &[u8]) {
    if place == 0 {
        host.lcd_background(color::MENU);
    }
    let drawn = (place as u32 + 1).min(u8::MAX as u32) as u8;
    let ui = host.ui();
    if drawn > ui.page_drawn {
        ui.page_drawn = drawn;
    }
    draw_button(host, key::FILE + place as i32, Some(name));
}

/// `browser_draw_page`, vna_browser.c:215.
fn draw_page<const POINTS: usize, H: Host<POINTS>>(host: &mut H, page: u16) {
    let board = &H::BOARD;
    let per_page = files_per_page(board);
    host.ui_claim(sweep_mode::UI_BUSY);
    let ui = host.ui();
    let (kind, known) = (ui.keypad_mode, ui.file_count != 0);
    ui.page_drawn = 0;
    // C: `uint16_t start_file = (page - 1) * FILES_PER_PAGE`. `page` stays in
    // `1..=page_count(board, u16::MAX)` (max 3,277 on H / 2,185 on H4), so
    // `(page - 1) * per_page` is at most 65,520 <= `u16::MAX`.
    let first = ((page as i32 - 1) * per_page) as u16;
    let Some(count) = host.browser_page(kind, first, known, draw_file::<POINTS, H>) else {
        host.ui_release_sd();
        draw::message_box(host, Some(b"ERROR"), Some(b"NO CARD"), 2000);
        mode_normal(host);
        return;
    };
    let drawn = host.ui().page_drawn as i32;
    if drawn == 0 {
        // No file of this page: the background of vna_browser.c:230.
        host.lcd_background(color::MENU);
    }
    // The first walk counts the files (capped at `u16::MAX` by the adapter,
    // COMPAT `compat-browser-count-cap`).
    let ui = host.ui();
    if ui.file_count == 0 {
        ui.file_count = count;
    }
    let pages = page_count(board, ui.file_count);
    // Erase the slots after the buttons drawn on this page (vna_browser.c:253-259).
    // When `drawn > 0`, preserve every button painted on this page (including
    // if an adapter wrapped `count`). When `drawn == 0` and `count < first`, C
    // is defined for 1 to 4 files short (`idx = 0..=3` in `browser_btn[]`) and
    // reads before `browser_btn[]` only from 5 files short; clamping at
    // `-key::FILE` matches pinned C at `-4..=-1` and stays in bounds from `-5`
    // down.
    let mut place = if drawn > 0 {
        drawn
    } else {
        (count as i32 - first as i32).clamp(-key::FILE, 0)
    };
    while place < per_page {
        let [x, y, width, height, _] = button_position(board, key::FILE + place);
        host.lcd_fill(x as i16, y as i16, width as i16, height as i16);
        place += 1;
    }
    let (lcd_width, lcd_height) = (board.lcd_width as i32, board.lcd_height as i32);
    host.lcd_fill(
        0,
        (lcd_height - FILE_BOTTOM_HEIGHT) as i16,
        lcd_width as i16,
        FILE_BOTTOM_HEIGHT as i16,
    );
    draw_buttons(host);
    host.lcd_print(
        ((lcd_width - 6 * board.font_width as i32) / 2) as i16,
        (lcd_height - (FILE_BOTTOM_HEIGHT + FONT_STR_HEIGHT) / 2) as i16,
        b"- %u | %u -",
        &[Arg::Unsigned(page as u32), Arg::Unsigned(pages as u32)],
    );
    host.ui_release_sd();
}

/// `browser_open_file`, vna_browser.c:140: delete the file, or load it, show
/// what the loader reports and, for a picture, go to the next or the
/// previous one with the lever or a touch.
#[inline(never)]
fn open_file<const POINTS: usize, H: Host<POINTS>>(host: &mut H, mut selected: i32) {
    let ui = host.ui();
    let files = ui.file_count as i32;
    // Validate the full-width ordinal before narrowing to `u16`: on a stale
    // last page at `first = 65,520`, slot 16 has ordinal 65,536, which must
    // not wrap to 0 and touch `F0000` (vna_browser.c:103-110, 140-142).
    if selected < 0 || selected >= files {
        return;
    }
    let kind = ui.keypad_mode;
    let importing = matches!(kind, format::CAL | format::S1P | format::S2P);
    if importing && !host.app().try_begin_measurement_io() {
        host.ui().file_flags |= flag::IMPORT_RETRY;
        return;
    }
    host.ui().file_flags &= !flag::IMPORT_RETRY;
    loop {
        host.ui_claim(sweep_mode::UI_BUSY);
        let delete = host.ui().file_flags & flag::DELETE != 0;
        let mut name = [0; super::ENTRY_NAME_BYTES];
        let outcome = host.browser_file(kind, selected as u16, delete, &mut name);
        if matches!(outcome, BrowserFile::MountFailed) {
            // Failed mount: C releases SD while measurement I/O is still held
            // (vna_browser.c:151-154).
            host.ui_release_sd();
            if importing {
                host.app().end_measurement_io();
            }
            return;
        }
        if importing {
            host.app().end_measurement_io();
        }
        host.ui_release_sd();
        let BrowserFile::Loaded(loaded) = outcome else {
            return;
        };
        // `FILE_OPT_CONTINUE`, ui.c:2143-2145: the pictures.
        let pictures = matches!(kind, format::BMP | format::TIF);
        if let Some(error) = loaded.error {
            host.lcd_clear();
            let detail = load_detail(&loaded, &name);
            draw::message_box(
                host,
                Some(error),
                Some(detail),
                if pictures { 100 } else { 2000 },
            );
        }
        if !pictures {
            return;
        }
        let Some(next) = next_picture(host, selected, files) else {
            return;
        };
        selected = next;
    }
}

fn load_detail<'a>(loaded: &super::FileLoaded, name: &'a [u8]) -> &'a [u8] {
    match (loaded.close_failed, loaded.trace_unavailable) {
        (true, true) => b"Close err. No trace",
        (true, false) => b"SD close failed",
        (false, true) => b"Trace unavailable",
        (false, false) => name.get(..loaded.name as usize).unwrap_or(&[]),
    }
}

// Read the touch and lever state between files, after the current picture closes.
#[inline(never)]
fn next_picture<const POINTS: usize, H: Host<POINTS>>(
    host: &mut H,
    mut selected: i32,
    files: i32,
) -> Option<i32> {
    input::until_input(host, |host| {
        loop {
            let status = input::btn_check(host);
            let mut pressed = -1;
            if status & event::DOWN != 0 {
                pressed = 0;
            }
            if status & event::UP != 0 {
                pressed = 1;
            }
            if status & event::CLICK != 0 {
                pressed = 2;
            }
            let status = input::touch_check(host);
            if status == touch::PRESSED || status == touch::DOWN {
                let (x, _) = input::touch_position(host);
                let lcd_width = H::BOARD.lcd_width as i32;
                pressed = if (x as i32) < lcd_width / 3 {
                    0
                } else if (x as i32) < lcd_width * 2 / 3 {
                    2
                } else {
                    1
                };
                input::touch_wait_release(host);
            }
            // C spins in `delayMilliseconds(100)` (`_delay_8t`, vna_browser.c:188)
            // after commenting out `chThdSleepMilliseconds(100)` ("Device hang
            // after ~2min in this place, not switch thread back",
            // vna_browser.c:187). Lead decision (`compat-viewer-wait`): keep
            // `Host::wait` of 100 ms here; hardware gate requires BMP and TIFF
            // viewer idle for at least 10 minutes, with and without console
            // traffic.
            host.wait(100 * TICKS_PER_MS);
            let old = selected;
            match pressed {
                0 => {
                    selected -= 1;
                    if selected < 0 {
                        selected = files - 1;
                    }
                }
                1 => {
                    selected += 1;
                    if selected > files - 1 {
                        selected = 0;
                    }
                }
                2 => return None,
                _ => {}
            }
            if old != selected {
                return Some(selected);
            }
        }
    })
}

/// `browser_key_press`, vna_browser.c:268.
fn key_press<const POINTS: usize, H: Host<POINTS>>(host: &mut H, pressed: i32) {
    let board = &H::BOARD;
    let ui = host.ui();
    match pressed {
        key::LEFT | key::RIGHT => {
            let pages = page_count(board, ui.file_count);
            let old = ui.page;
            if pressed == key::LEFT {
                ui.page = ui.page.wrapping_sub(1);
                if ui.page < 1 {
                    ui.page = pages;
                }
            } else {
                ui.page = ui.page.wrapping_add(1);
                if ui.page > pages {
                    ui.page = 1;
                }
            }
            let page = ui.page;
            if page != old {
                draw_page(host, page);
            }
        }
        key::EXIT => mode_normal(host),
        key::DEL => {
            ui.file_flags ^= flag::DELETE;
            draw_buttons(host);
        }
        _ => {
            let first = (ui.page as i32 - 1) * files_per_page(board);
            open_file(host, pressed - key::FILE + first);
            let ui = host.ui();
            if ui.file_flags & flag::IMPORT_RETRY != 0 {
                return;
            }
            if ui.file_flags & flag::DELETE != 0 {
                // Count the files again and leave the delete mode.
                ui.file_count = 0;
                ui.selection = -1;
                ui.file_flags &= !flag::DELETE;
                let page = ui.page;
                draw_page(host, page);
                return;
            }
            mode_normal(host);
        }
    }
}

/// `browser_get_max`, vna_browser.c:302: the last button of the page.
fn last_button<const POINTS: usize, H: Host<POINTS>>(host: &mut H) -> i32 {
    let board = &H::BOARD;
    let per_page = files_per_page(board);
    let ui = host.ui();
    let files = ui.file_count as i32;
    let mut last = if ui.page == page_count(board, ui.file_count) {
        files % per_page
    } else {
        per_page
    };
    if files > 0 && last == 0 {
        last = per_page;
    }
    last + key::FILE - 1
}

/// `ui_mode_browser`, vna_browser.c:309.
pub fn mode_browser<const POINTS: usize, H: Host<POINTS>>(host: &mut H, kind: u8) {
    if host.ui().mode == mode::BROWSER {
        return;
    }
    host.set_area_size(0, 0);
    let ui = host.ui();
    ui.mode = mode::BROWSER;
    ui.keypad_mode = kind;
    ui.page = 1;
    ui.file_count = 0;
    ui.selection = -1;
    ui.file_flags &= flag::SAVE_RETRY;
    draw_page(host, 1);
}

/// `ui_browser_touch`, vna_browser.c:323.
pub(crate) fn touch<const POINTS: usize, H: Host<POINTS>>(host: &mut H, x: i16, y: i16) {
    let (x, y) = (x as i32, y as i32);
    let old = host.ui().selection as i32;
    let last = last_button(host);
    for index in 0..=last {
        let [left, top, width, height, _] = button_position(&H::BOARD, index);
        if x < left || x >= left + width || y < top || y >= top + height {
            continue;
        }
        host.ui().selection = index as i8;
        draw_button(host, index, None);
        draw_button(host, old, None);
        input::touch_wait_release(host);
        host.ui().selection = -1;
        draw_button(host, index, None);
        key_press(host, index);
        return;
    }
}

/// `ui_browser_lever`, vna_browser.c:342. Calls `input::btn_wait_step`
/// (`compat-lever-rule-long-tick`: ends at a stored-push click from `dt >= 500 ms`).
pub(crate) fn lever<const POINTS: usize, H: Host<POINTS>>(host: &mut H, mut status: u8) {
    if status == event::CLICK {
        let selection = host.ui().selection as i32;
        if selection >= 0 {
            key_press(host, selection);
        }
        return;
    }
    let last = last_button(host);
    loop {
        let ui = host.ui();
        let old = ui.selection as i32;
        let mut selection = old;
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
        ui.selection = selection as i8;
        if old != selection {
            draw_button(host, old, None);
            draw_button(host, selection, None);
        }
        host.wait(100 * TICKS_PER_MS);
        status = input::btn_wait_step(host);
        if status == 0 {
            return;
        }
    }
}

/// The two retry notices at the start of `ui_process`, ui.c:4060-4068: a
/// save and an import that found the measurement in use by a console
/// command say so once it is free.
pub(crate) fn retry_notices<const POINTS: usize, H: Host<POINTS>>(host: &mut H) {
    let flags = host.ui().file_flags;
    if flags & flag::SAVE_RETRY != 0 && host.app().try_begin_measurement_io() {
        host.ui().file_flags &= !flag::SAVE_RETRY;
        host.app().end_measurement_io();
        draw::message_box(host, Some(b"SD CARD SAVE"), Some(BUSY), 2000);
    }
    // `browser_show_import_retry`, vna_browser.c:199.
    let ui = host.ui();
    if ui.file_flags & flag::IMPORT_RETRY == 0
        || ui.mode != mode::BROWSER
        || !host.app().try_begin_measurement_io()
    {
        return;
    }
    let board = &H::BOARD;
    host.lcd_colors(color::MENU_TEXT, color::MENU);
    host.lcd_text(
        ((board.lcd_width as i32 - 11 * board.font_width as i32) / 2) as i16,
        (board.lcd_height as i32 - (FILE_BOTTOM_HEIGHT + FONT_STR_HEIGHT) / 2) as i16,
        BUSY,
    );
    host.ui().file_flags &= !flag::IMPORT_RETRY;
    host.app().end_measurement_io();
}

/// The sweep that a save paused runs again (`keyboard_temp`, ui.c:2248).
fn resume_sweep<const POINTS: usize, H: Host<POINTS>>(host: &mut H) {
    if host.ui().keyboard_temp {
        let (app, plot) = host.app_plot();
        app.toggle_sweep(plot);
    }
}

/// `ui_save_file`, ui.c:2170. With `named` the keypad text names the file;
/// without it the clock does.
pub(crate) fn save_file<const POINTS: usize, H: Host<POINTS>>(host: &mut H, named: bool, kind: u8) {
    // `file_opt[format].save == NULL`, ui.c:2173: the command files. C has
    // no entry above them.
    if kind > format::BIN {
        return;
    }
    let needs_frame = matches!(kind, format::S1P | format::S2P | format::CAL);
    if needs_frame && !host.app().try_begin_measurement_io() {
        // A console command has the measurement. `ui_process` says so
        // later; the file is not touched.
        host.ui().file_flags |= flag::SAVE_RETRY;
        resume_sweep(host);
        mode_normal(host);
        return;
    }
    host.ui_claim(sweep_mode::UI_BUSY);
    // A screenshot shows the plot: leave the menu and draw before the file
    // takes the buffer of the display (`FILE_OPT_REDRAW`).
    if host.ui().mode != mode::NORMAL && matches!(kind, format::BMP | format::TIF) {
        mode_normal(host);
        host.draw_all();
    }
    write_and_finish_save(host, named, kind, needs_frame);
}

// Keep the file name and the completion notice out of the pre-capture plot redraw.
#[inline(never)]
fn write_and_finish_save<const POINTS: usize, H: Host<POINTS>>(
    host: &mut H,
    named: bool,
    kind: u8,
    needs_frame: bool,
) {
    let mut name = [0; FILE_NAME_BYTES];
    let saved = host.save_file(kind, named, &mut name);
    host.ui_release_sd();
    if needs_frame {
        host.app().end_measurement_io();
    }
    resume_sweep(host);
    saved_notice(host, saved, &name);
}

// The message-box drawing state is needed only after FatFs closes the file.
#[inline(never)]
fn saved_notice<const POINTS: usize, H: Host<POINTS>>(host: &mut H, saved: FileSaved, name: &[u8]) {
    let message: &[u8] = match saved {
        FileSaved::Name(length) => name.get(..length as usize).unwrap_or(&[]),
        FileSaved::WriteFailed => b"  Fail write  ",
        FileSaved::MissingChannel => b"Scan lacks channel",
        FileSaved::TraceUnavailable => b"Trace unavailable",
    };
    draw::message_box(host, Some(b"SD CARD SAVE"), Some(message), 2000);
    host.app()
        .request_to_redraw(redraw::AREA | redraw::FREQUENCY);
    mode_normal(host);
}

#[cfg(test)]
mod tests {
    use super::super::FileLoaded;
    use super::load_detail;
    use crate::files::browser::{LoadReport, LoadStatus};

    #[test]
    fn stalled_import_keeps_the_file_outcome_and_reports_both_errors() {
        use LoadStatus::*;

        let cases: [(LoadStatus, &[u8], &[u8]); 5] = [
            (Loaded, b"CAL loaded", b"File loaded"),
            (StaleChecksum, b"Bad CRC! Loaded", b"Bad CRC! Loaded"),
            (Remeasured, b"Read err", b"Read err"),
            (
                SlotRestored,
                b"Read err: slot restored",
                b"Read err: slot restored",
            ),
            (
                Uncalibrated,
                b"Read err: uncalibrated",
                b"Read err: uncalibrated",
            ),
        ];
        for (status, open_notice, close_notice) in cases {
            for (close_failed, header, detail) in [
                (false, open_notice, b"Trace unavailable".as_slice()),
                (true, close_notice, b"Close err. No trace".as_slice()),
            ] {
                let report = LoadReport {
                    status,
                    close_failed,
                    trace_unavailable: true,
                };
                let loaded = FileLoaded {
                    name: 7,
                    error: report.message(),
                    close_failed,
                    trace_unavailable: report.trace_unavailable,
                };
                assert_eq!(loaded.error, Some(header), "{status:?}");
                assert_eq!(load_detail(&loaded, b"NEW.CAL"), detail, "{status:?}");
            }
        }
    }
}
