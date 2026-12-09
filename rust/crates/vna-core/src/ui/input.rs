//! Lever and touch panel input: ui.c:250-320 and 345-520, with `touch_position`
//! (ui.c:600) and `remote_touch_set` (ui.c:401).

use super::{Host, IDLE_WAIT, PinMode, TICKS_PER_MS, TouchAxis, TouchLine, claim_remote_modal};
use crate::app::{op, vna_mode};

/// Lever events, ui.c:31-37.
pub mod event {
    pub const CLICK: u8 = 0x01;
    pub const DOWN_LONG: u8 = 0x04;
    pub const UP: u8 = 0x10;
    pub const DOWN: u8 = 0x20;
    pub const REPEAT: u8 = 0x40;
}

/// The lever contacts as [`Host::buttons`] reports them (ui.c:45-48).
pub mod button {
    /// `BUTTON_DOWN`: `GPIOA_LEVER1`.
    pub const DOWN: u8 = 1 << 0;
    /// `BUTTON_PUSH`: `GPIOA_PUSH`.
    pub const PUSH: u8 = 1 << 1;
    /// `BUTTON_UP`: `GPIOA_LEVER2`.
    pub const UP: u8 = 1 << 2;
}

/// Touch events, ui.c:56-59.
pub mod touch {
    pub const NONE: u8 = 0;
    pub const DOWN: u8 = 1;
    pub const PRESSED: u8 = 2;
    pub const RELEASED: u8 = 3;
}

/// Remote touch states, nanovna.h:399-402.
pub mod remote {
    pub const NONE: u8 = 0;
    pub const PRESS: u8 = 1;
    pub const RELEASE: u8 = 2;
    pub const TAP: u8 = 3;
}

/// ui.c:39-42.
const DOWN_LONG_TICKS: u32 = 500 * TICKS_PER_MS;
const REPEAT_TICKS: u32 = 30 * TICKS_PER_MS;
const DEBOUNCE_TICKS: u32 = 20 * TICKS_PER_MS;

/// `TOUCH_THRESHOLD`, nanovna.h:1476.
const TOUCH_THRESHOLD: u16 = 2000;
/// `CALIBRATION_OFFSET`, icons_menu.c:27 and 44.
pub const CALIBRATION_OFFSET: i32 = 16;

/// `get_buttons`, ui.c:250. A flipped display swaps the two lever directions.
fn get_buttons<const POINTS: usize, H: Host<POINTS>>(host: &mut H) -> u8 {
    let mut buttons = host.buttons();
    let both = button::DOWN | button::UP;
    let levers = buttons & both;
    if levers != 0 && levers != both && host.app().vna_mode(vna_mode::FLIP_DISPLAY) {
        buttons ^= both;
    }
    buttons
}

/// `btn_check`, ui.c:259: the lever events of newly closed contacts.
pub fn btn_check<const POINTS: usize, H: Host<POINTS>>(host: &mut H) -> u8 {
    let ticks = loop {
        let ticks = host.now();
        if ticks.wrapping_sub(host.ui().button_down_ticks) > DEBOUNCE_TICKS {
            break ticks;
        }
        host.wait(2 * TICKS_PER_MS);
    };
    let buttons = get_buttons(host);
    let ui = host.ui();
    let set = (ui.buttons ^ buttons) & buttons;
    ui.button_down_ticks = ticks;
    ui.button_repeat_ticks = ticks;
    ui.buttons = buttons;
    let mut status = 0;
    if set & button::PUSH != 0 {
        status |= event::CLICK;
    }
    if set & button::UP != 0 {
        status |= event::UP;
    }
    if set & button::DOWN != 0 {
        status |= event::DOWN;
    }
    status
}

/// `btn_wait_release` (ui.c:285) for a step loop, which runs until the result
/// is zero (`while ((status = btn_wait_release()) != 0)`). Every caller in C
/// is a step loop.
///
/// One change against C (lead, 2026-12-08, COMPAT `compat-lever-rule-long-tick`):
/// the click event gives zero when the stored lever state has the push and
/// that call's `dt`, counted from the lever sample that began the loop
/// (`btn_check`, ui.c:272), is at least `DOWN_LONG_TICKS` (500 ms). With the
/// push stored, C can return zero only while `dt < 500 ms` (push down, kept
/// or pressed again, with a changed direction); once `dt >= 500 ms`, every
/// sample gives either `DOWN_LONG` (push down) or `CLICK` (push released),
/// stores nothing (ui.c:297-300), and the step loop never ends. Checking
/// `held >= DOWN_LONG_TICKS` preserves every path that ends in C while ending
/// every loop that C never ends at the first click event whose `dt`, counted
/// from the lever sample that began the loop, is 500 ms or more.
pub fn btn_wait_step<const POINTS: usize, H: Host<POINTS>>(host: &mut H) -> u8 {
    loop {
        let ticks = host.now();
        let held = ticks.wrapping_sub(host.ui().button_down_ticks);
        host.wait(10 * TICKS_PER_MS);
        let buttons = get_buttons(host);
        let ui = host.ui();
        let changed = ui.buttons ^ buttons;
        if held >= DOWN_LONG_TICKS && buttons & button::PUSH != 0 {
            return event::DOWN_LONG;
        }
        if changed & button::PUSH != 0 {
            if ui.buttons & button::PUSH != 0 && held >= DOWN_LONG_TICKS {
                return 0;
            }
            return event::CLICK;
        }
        if changed != 0 {
            ui.buttons = buttons;
            ui.button_down_ticks = ticks;
            return 0;
        }
        if held > DOWN_LONG_TICKS && (ticks.wrapping_sub(ui.button_repeat_ticks) as i32) > 0 {
            let mut status = 0;
            if buttons & button::DOWN != 0 {
                status |= event::DOWN | event::REPEAT;
            }
            if buttons & button::UP != 0 {
                status |= event::UP | event::REPEAT;
            }
            ui.button_repeat_ticks = ticks.wrapping_add(REPEAT_TICKS);
            return status;
        }
    }
}

/// `touch_status`, ui.c:379.
fn touch_status<const POINTS: usize, H: Host<POINTS>>(host: &mut H) -> bool {
    host.touch_sample(TouchAxis::Y) > TOUCH_THRESHOLD
}

/// `touch_prepare_sense`, ui.c:386: Y floats with a pull-down, X is driven high.
pub fn touch_prepare_sense<const POINTS: usize, H: Host<POINTS>>(host: &mut H) {
    host.touch_mode(TouchLine::YN, PinMode::Input);
    host.touch_mode(TouchLine::YP, PinMode::InputPullDown);
    host.touch_drive(TouchLine::XN, true);
    host.touch_drive(TouchLine::XP, true);
    host.touch_mode(TouchLine::XN, PinMode::OutputHigh);
    host.touch_mode(TouchLine::XP, PinMode::OutputHigh);
}

/// `touch_start_watchdog`, ui.c:417.
pub fn touch_start_watchdog<const POINTS: usize, H: Host<POINTS>>(host: &mut H) {
    let ui = host.ui();
    if ui.touch_watchdog {
        return;
    }
    ui.touch_watchdog = true;
    if ui.touch_remote == remote::RELEASE {
        ui.touch_remote = remote::NONE;
    }
    host.touch_watchdog(true);
}

/// `touch_stop_watchdog`, ui.c:429.
pub fn touch_stop_watchdog<const POINTS: usize, H: Host<POINTS>>(host: &mut H) {
    let ui = host.ui();
    if !ui.touch_watchdog {
        return;
    }
    ui.touch_watchdog = false;
    host.touch_watchdog(false);
}

/// `touch_check`, ui.c:469: sample the panel, or take the remote state when
/// the panel is not pressed, and report the change as one of [`touch`].
pub fn touch_check<const POINTS: usize, H: Host<POINTS>>(host: &mut H) -> u8 {
    touch_stop_watchdog(host);
    let mut down = touch_status(host);
    if down {
        // `touch_measure_y`, ui.c:350: X drives, Y is read.
        host.touch_drive(TouchLine::XN, false);
        host.touch_mode(TouchLine::YP, PinMode::Analog);
        let y = host.touch_sample(TouchAxis::Y);
        // `touch_measure_x`, ui.c:363: Y drives, X is read.
        host.touch_drive(TouchLine::YN, true);
        host.touch_drive(TouchLine::YP, false);
        host.touch_mode(TouchLine::YN, PinMode::OutputHigh);
        host.touch_mode(TouchLine::YP, PinMode::OutputLow);
        host.touch_mode(TouchLine::XN, PinMode::Input);
        host.touch_mode(TouchLine::XP, PinMode::Analog);
        let x = host.touch_sample(TouchAxis::X);
        touch_prepare_sense(host);
        let still = touch_status(host);
        let ui = host.ui();
        if still {
            ui.touch_x = x as i16;
            ui.touch_y = y as i16;
        }
        ui.touch_remote = remote::NONE;
    } else {
        let ui = host.ui();
        let state = ui.touch_remote;
        if state == remote::TAP {
            ui.touch_remote = remote::RELEASE;
            down = true;
        } else {
            down = state == remote::PRESS;
        }
        if state != remote::NONE {
            claim_remote_modal(host);
        }
    }
    let ui = host.ui();
    if down != ui.touch_down {
        ui.touch_down = down;
        return if down {
            touch::PRESSED
        } else {
            touch::RELEASED
        };
    }
    if down { touch::DOWN } else { touch::NONE }
}

/// Keep remote input serviceable across the entire wait, including lever debounce.
/// The picture viewer can enter a second wait for the release of its touch.
#[inline]
pub(super) fn until_input<const POINTS: usize, H: Host<POINTS>, T>(
    host: &mut H,
    wait: impl FnOnce(&mut H) -> T,
) -> T {
    host.ui().input_wait_depth += 1;
    let result = wait(host);
    host.ui().input_wait_depth -= 1;
    result
}

/// `touch_wait_release`, ui.c:517. C spins here; each pass is a service point.
pub fn touch_wait_release<const POINTS: usize, H: Host<POINTS>>(host: &mut H) {
    until_input(host, |host| {
        while touch_check(host) != touch::RELEASED {
            host.wait(IDLE_WAIT);
        }
    });
}

/// One axis of `touch_position`, ui.c:609-612: the calibrated pixel, clamped.
///
/// C divides by the calibration span without a test, so equal calibration
/// corners divide by zero. Both firmware images give zero then, for every
/// dividend. The H image calls `__divsi3` of libgcc, whose path for a zero
/// divisor loads zero and returns through `__aeabi_idiv0` (H.elf,
/// 0x080004da). The H4 image has the `sdiv` instruction (H4.elf, 0x0800d9da
/// and 0x0800d9f8) with the divide trap off.
fn calibrated(raw: i16, low: i16, high: i16, size: u16) -> i32 {
    let span = size as i32 - 1 - 2 * CALIBRATION_OFFSET;
    let scaled = (span * (raw as i32 - low as i32))
        .checked_div(high as i32 - low as i32)
        .unwrap_or(0);
    (scaled + CALIBRATION_OFFSET).clamp(0, size as i32 - 1)
}

/// `touch_position`, ui.c:600: the touched LCD pixel. A remote touch gives
/// pixels directly; the panel goes through the calibration and the flip.
pub fn touch_position<const POINTS: usize, H: Host<POINTS>>(host: &mut H) -> (i16, i16) {
    let ui = host.ui();
    let (x, y) = (ui.touch_x, ui.touch_y);
    if ui.touch_remote != remote::NONE {
        return (x, y);
    }
    let app = host.app();
    let cal = app.config.touch_calibration;
    let mut x = calibrated(x, cal[0], cal[2], H::BOARD.lcd_width);
    let mut y = calibrated(y, cal[1], cal[3], H::BOARD.lcd_height);
    if app.vna_mode(vna_mode::FLIP_DISPLAY) {
        x = H::BOARD.lcd_width as i32 - 1 - x;
        y = H::BOARD.lcd_height as i32 - 1 - y;
    }
    (x as i16, y as i16)
}

/// `remote_touch_set`, ui.c:401: the console commands `touch` and `release`
/// (main.c:3036-3049). `x` and `y` are LCD pixels, or -1 to keep the last one.
/// The caller then raises [`op::TOUCH`], as C calls `handle_touch_interrupt`.
pub fn remote_touch_set<const POINTS: usize, H: Host<POINTS>>(
    host: &mut H,
    state: u8,
    x: i16,
    y: i16,
) -> u8 {
    let ui = host.ui();
    let pending = ui.touch_remote == remote::PRESS || ui.touch_remote == remote::TAP;
    if state == remote::RELEASE && pending && !ui.touch_down {
        // Pressed and released before the UI saw the press: deliver both.
        ui.touch_remote = remote::TAP;
    } else {
        ui.touch_remote = state;
        if x != -1 {
            ui.touch_x = x;
        }
        if y != -1 {
            ui.touch_y = y;
        }
    }
    op::TOUCH
}
