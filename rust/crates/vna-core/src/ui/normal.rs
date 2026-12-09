//! The lever and the touch panel over the plot: ui.c:3811-4028.

#[cfg(any(feature = "screenshot-bmp", feature = "screenshot-tiff"))]
use super::browser;
use super::callbacks::select_lever_mode;
#[cfg(any(feature = "screenshot-bmp", feature = "screenshot-tiff"))]
use super::callbacks::{self};
use super::input::{self, event, touch};
use super::keypad::{self, km};
use super::menu;
#[cfg(any(feature = "screenshot-bmp", feature = "screenshot-tiff"))]
use super::menu_data::cb;
use super::{Host, IDLE_WAIT, TICKS_PER_MS};
use crate::app::{
    FREQUENCY_MAX, FREQUENCY_MIN, LM_EDELAY, LM_FREQ_0, LM_FREQ_1, LM_MARKER, Stimulus, props_mode,
};

/// `MARKER_SPEEDUP`, ui.c:3811: a held lever moves one point for eight passes,
/// then two, and so on.
const MARKER_SPEEDUP: u32 = 3;
/// `STEPRATIO`, ui.c:3883.
const STEP_RATIO: f32 = 0.2;
/// `UI_MARKER_Y0`, nanovna.h:654: the marker text is above this line.
pub const MARKER_TEXT_BOTTOM: i16 = 30;

/// `lever_move_marker`, ui.c:3812. C reads the active marker on each pass.
fn lever_move_marker<const POINTS: usize, H: Host<POINTS>>(host: &mut H, mut status: u8) {
    let props = &host.app().props;
    match props.markers.get(props.active_marker as usize) {
        Some(marker) if marker.enabled != 0 => {}
        _ => return,
    }
    let mut step: u16 = 1 << MARKER_SPEEDUP;
    loop {
        let (app, plot) = host.app_plot();
        let props = &app.props;
        let marker = props.active_marker;
        let last = props.sweep_points as i32 - 1;
        let by = (step >> MARKER_SPEEDUP) as i32;
        let mut index = props
            .markers
            .get(marker as usize)
            .map_or(0, |marker| marker.index as i32);
        if status & event::DOWN != 0 {
            index -= by;
            if index < 0 {
                index = 0;
            }
        }
        if status & event::UP != 0 {
            index += by;
            if index > last {
                index = last;
            }
        }
        app.set_marker_index(plot, marker, index);
        host.redraw_marker(marker);
        step = step.wrapping_add(1);
        status = input::btn_wait_step(host);
        if status == 0 {
            return;
        }
    }
}

/// `step_round`, ui.c:3838: the largest of 1, 2 and 5 times a power of ten
/// that is below `v` (10942 gives 10000, 6791 gives 5000, 341 gives 200).
fn step_round(v: u32) -> u32 {
    let mut x: u32 = 1;
    while x <= 400_000_000 {
        let next = x * 10;
        if next >= v {
            break;
        }
        x = next;
    }
    if x * 2 > v {
        return x;
    }
    if x <= 400_000_000 && x * 5 <= v {
        return x * 5;
    }
    x * 2
}

/// The frequency that `lever_frequency` (ui.c:3851) sets for a lever event,
/// or `None` where C releases the lever and changes nothing.
fn lever_frequency_target(
    frequency: u32,
    span: u32,
    jog: u32,
    kind: Stimulus,
    status: u8,
) -> Option<u32> {
    let mut frequency = frequency;
    if kind == Stimulus::Span && jog == 0 {
        if status & event::UP != 0 {
            frequency = if frequency >= FREQUENCY_MAX / 4 {
                FREQUENCY_MAX
            } else {
                step_round(frequency * 4 + 1)
            };
        }
        if status & event::DOWN != 0 {
            if frequency == 0 {
                return None;
            }
            frequency = step_round(frequency - 1);
        }
    } else {
        let step = if jog != 0 { jog } else { step_round(span / 4) };
        if status & event::UP != 0 {
            if step > FREQUENCY_MAX || frequency > FREQUENCY_MAX - step {
                return None;
            }
            frequency += step;
        }
        if status & event::DOWN != 0 {
            if frequency < step || frequency - step < FREQUENCY_MIN {
                return None;
            }
            frequency -= step;
        }
    }
    (FREQUENCY_MIN..=FREQUENCY_MAX)
        .contains(&frequency)
        .then_some(frequency)
}

/// `lever_frequency`, ui.c:3851: one step of the start or centre frequency
/// (`LM_FREQ_0`) or of the stop frequency or span (`LM_FREQ_1`). The lever is
/// released before the frequency changes.
fn lever_frequency<const POINTS: usize, H: Host<POINTS>>(host: &mut H, status: u8) {
    let app = host.app();
    let first = app.config.lever_mode == LM_FREQ_0;
    let span = app.sweep_frequency(Stimulus::Span);
    let (kind, frequency) = match (first, app.props.mode & props_mode::TD_CENTER_SPAN == 0) {
        (true, true) => (Stimulus::Start, app.sweep_frequency(Stimulus::Start)),
        (true, false) => (Stimulus::Center, app.sweep_frequency(Stimulus::Center)),
        (false, true) => (Stimulus::Stop, app.sweep_frequency(Stimulus::Stop)),
        (false, false) => (Stimulus::Span, span),
    };
    let target = lever_frequency_target(frequency, span, app.props.frequency_step, kind, status);
    while input::btn_wait_step(host) != 0 {}
    if let Some(frequency) = target {
        let (app, plot) = host.app_plot();
        app.set_sweep_frequency(plot, kind, frequency);
    }
}

/// `lever_edelay`, ui.c:3884: a fifth of the delay a step, or the jog step.
fn lever_edelay<const POINTS: usize, H: Host<POINTS>>(host: &mut H, status: u8) {
    let app = host.app();
    let props = &app.props;
    let channel = props
        .traces
        .get(props.current_trace as usize)
        .map_or(0, |trace| trace.channel as usize);
    // A channel above 1 has no delay and `set_electrical_delay` ignores it,
    // so which delay is read for it changes nothing.
    let mut value = props.electrical_delay[channel & 1];
    let jog = props.delay_step;
    if jog == 0.0 {
        // C multiplies by `1.0f + ratio` and `1.0f - ratio`, where the ratio
        // is `STEPRATIO` for a delay above zero and `-STEPRATIO` otherwise.
        // Those are two factors, and they change places with the sign of
        // the delay. The sign bit decides here: where it and `value > 0`
        // differ the delay is zero or not a number, and both products of
        // such a delay are the same.
        let (up, down) = if value.is_sign_negative() {
            (1.0 - STEP_RATIO, 1.0 + STEP_RATIO)
        } else {
            (1.0 + STEP_RATIO, 1.0 - STEP_RATIO)
        };
        if status & event::UP != 0 {
            value *= up;
        }
        if status & event::DOWN != 0 {
            value *= down;
        }
    } else {
        if status & event::UP != 0 {
            value += jog;
        }
        if status & event::DOWN != 0 {
            value -= jog;
        }
    }
    app.set_electrical_delay(channel, value);
    while input::btn_wait_step(host) != 0 {}
}

/// `ui_normal_lever`, ui.c:3969.
#[inline(never)]
pub fn lever<const POINTS: usize, H: Host<POINTS>>(host: &mut H, status: u8) {
    if status & event::CLICK != 0 {
        menu::mode_menu(host);
        return;
    }
    match host.app().config.lever_mode {
        LM_MARKER => lever_move_marker(host, status),
        LM_FREQ_0 | LM_FREQ_1 => lever_frequency(host, status),
        LM_EDELAY => lever_edelay(host, status),
        _ => {}
    }
}

/// `touch_pickup_marker`, ui.c:3900: take the marker nearest to the touch,
/// on any enabled trace, and drag it along that trace until the release.
// Keep the marker drag loop out of the file and screenshot activation paths.
#[inline(never)]
fn touch_pickup_marker<const POINTS: usize, H: Host<POINTS>>(host: &mut H, x: i16, y: i16) -> bool {
    // C subtracts `OFFSETX` in `int` (ui.c:3901, 3938). `distance_to_index`
    // takes the result as `int16_t`; `search_nearest_index` takes it as `int`.
    let offset = H::BOARD.offset_x as i32;
    let pickup = H::BOARD.marker_pickup as u32;
    let plot_x = (x as i32 - offset) as i16;
    // Each marker of each trace, the traces in the outer loop as in C. One
    // word holds the least distance so far above the number of its pair, so
    // an equal distance later does not replace it.
    let markers = host.app().props.markers.len() as u32;
    let pairs = host.app().props.traces.len() as u32 * markers;
    let none = pickup * pickup * pairs;
    let mut best = none;
    for pair in 0..pairs {
        let (trace, marker) = (pair / markers, pair % markers);
        let props = &host.app().props;
        let (Some(t), Some(m)) = (
            props.traces.get(trace as usize),
            props.markers.get(marker as usize),
        ) else {
            continue;
        };
        let (enabled, index) = (t.enabled != 0 && m.enabled != 0, m.index);
        if !enabled {
            continue;
        }
        let distance = host.distance_to_index(trace as u8, index, plot_x, y) as u32;
        if distance < best / pairs {
            best = distance * pairs + pair;
        }
    }
    if best == none {
        return false;
    }
    let pair = best % pairs;
    let (marker, trace) = ((pair % markers) as i8, (pair / markers) as i8);
    let props = &mut host.app().props;
    if props.active_marker != marker {
        props.previous_marker = props.active_marker;
        props.active_marker = marker;
    }
    props.mode &= !props_mode::TD_MARKER_TRACK;
    select_lever_mode(host, LM_MARKER);
    host.app().set_active_trace(trace);
    input::until_input(host, |host| {
        loop {
            let (x, y) = input::touch_position(host);
            let trace = host.app().props.current_trace;
            let index = host.search_nearest_index(x as i32 - offset, y as i32, trace);
            let (app, plot) = host.app_plot();
            let marker = app.props.active_marker;
            let slot = app.props.markers.get(marker as usize);
            if index >= 0 && slot.is_none_or(|m| m.index as i32 != index) {
                app.set_marker_index(plot, marker, index);
                host.redraw_marker(marker);
                // C spins while the marker moves.
                host.wait(IDLE_WAIT);
            } else {
                host.wait(50 * TICKS_PER_MS);
            }
            if input::touch_check(host) == touch::RELEASED {
                return true;
            }
        }
    })
}

/// `touch_made_screenshot`, ui.c:4008: a touch on the frequency line between
/// its two texts saves a screenshot.
fn touch_made_screenshot<const POINTS: usize, H: Host<POINTS>>(
    host: &mut H,
    x: i16,
    y: i16,
) -> bool {
    #[cfg(not(any(feature = "screenshot-bmp", feature = "screenshot-tiff")))]
    {
        let _ = (host, x, y);
        return false;
    }
    #[cfg(any(feature = "screenshot-bmp", feature = "screenshot-tiff"))]
    {
        let board = H::BOARD;
        if y < board.grid_height as i16
            || x < board.frequencies_x3 as i16
            || x > board.frequencies_x2 as i16
        {
            return false;
        }
        input::touch_wait_release(host);
        callbacks::activate(host, cb::SDCARD_CB, browser::format::BMP);
        true
    }
}

/// `touch_lever_mode_select`, ui.c:3947: a touch on a frequency or on the
/// marker text gives the lever to it; a second touch opens its keypad.
fn touch_lever_mode_select<const POINTS: usize, H: Host<POINTS>>(
    host: &mut H,
    x: i16,
    y: i16,
) -> bool {
    let board = H::BOARD;
    let app = host.app();
    let mut lever_mode = None;
    if y > board.grid_height as i16
        && app.props.mode & props_mode::DOMAIN_MODE == props_mode::DOMAIN_FREQ
    {
        lever_mode = Some(if x < board.frequencies_x2 as i16 {
            LM_FREQ_0
        } else {
            LM_FREQ_1
        });
    }
    if y < MARKER_TEXT_BOTTOM {
        let delay = x < (board.lcd_width / 2) as i16 && app.electrical_delay() != 0.0;
        lever_mode = Some(if delay { LM_EDELAY } else { LM_MARKER });
    }
    let Some(lever_mode) = lever_mode else {
        return false;
    };
    input::touch_wait_release(host);
    if select_lever_mode(host, lever_mode) {
        return true;
    }
    // The lever has this mode already: open the keypad of its value. Start
    // and stop, and centre and span, are neighbours as the two lever modes are.
    const _: () = assert!(
        LM_FREQ_1 == LM_FREQ_0 + 1 && km::STOP == km::START + 1 && km::SPAN == km::CENTER + 1
    );
    let centre_span = host.app().props.mode & props_mode::TD_CENTER_SPAN != 0;
    let keypad_mode = match lever_mode {
        LM_FREQ_0 | LM_FREQ_1 => {
            lever_mode - LM_FREQ_0 + if centre_span { km::CENTER } else { km::START }
        }
        LM_EDELAY => km::EDELAY,
        _ => return true,
    };
    keypad::mode_keypad(host, keypad_mode);
    true
}

/// `ui_normal_touch`, ui.c:4018.
#[inline(never)]
pub fn touch<const POINTS: usize, H: Host<POINTS>>(host: &mut H, x: i16, y: i16) {
    if touch_pickup_marker(host, x, y)
        || touch_made_screenshot(host, x, y)
        || touch_lever_mode_select(host, x, y)
    {
        return;
    }
    input::touch_wait_release(host);
    menu::mode_menu(host);
}
