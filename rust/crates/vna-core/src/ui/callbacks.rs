//! The menu callbacks, ui.c:744-1460, 2231-2290 and 2818-2833.
//!
//! [`activate`] runs the action of a selected menu item. For an advanced
//! item, [`call`] also handles the C `b != NULL` call that fills in its icon,
//! colour and label value.

use super::draw::{Button, color, icon, message_box};
use super::keypad::{self, km};
use super::menu::{move_back, push_submenu, set_submenu};
use super::menu_data::{cb, menu as menus};
use super::{Arg, Host, browser, mode_normal, screens};
use crate::app::{
    AppState, DRIVE_STRENGTH_AUTO, LM_EDELAY, LM_MARKER, MARKER_INVALID, Stimulus, props_mode,
    redraw, sweep_mode, vna_mode,
};
use crate::cal;

/// `TRC_SMITH` and `TRC_SWR`, nanovna.h.
const TRC_SMITH: u8 = 3;
const TRC_SWR: u8 = 6;
/// `S11_AND_S21_TYPE_MASK`, `ROUND_GRID_MASK` and `NANO_TYPE_MASK`, nanovna.h:
/// bits by trace type.
const S11_AND_S21_TYPE_MASK: u32 = 0x1bf;
const ROUND_GRID_MASK: u32 = 0x18;
const NANO_TYPE_MASK: u32 = 0x3c_0004;
/// `S11_SMITH_VALUE` and `S21_SMITH_VALUE`, nanovna.h:919-920: bits by Smith
/// marker format.
const SMITH_FORMATS: [u32; 2] = [0x01ff, 0x1e07];
/// `NGRIDY`, nanovna.h.
const NGRIDY: f32 = 8.0;
/// `FREQUENCY_OFFSET_STEP`, nanovna.h.
const FREQUENCY_OFFSET_STEP: i32 = 4000;
/// `UI_MARKER_EDELAY`, ui.c:1246.
const UI_MARKER_EDELAY: u8 = 6;
/// `MK_SEARCH_RIGHT`, nanovna.h.
const MK_SEARCH_RIGHT: u8 = 1;
/// `POINTS_SET`, nanovna.h. The H image offers the first two.
static POINTS_SET: [u16; 5] = [51, 101, 201, 301, 401];
/// `usart_speed`, ui.c:1381.
static USART_SPEED: [u32; 10] = [
    19_200, 38_400, 57_600, 115_200, 230_400, 460_800, 921_600, 1_843_200, 2_000_000, 3_000_000,
];
/// The selection after each calibration step, ui.c:752.
static CALOP_NEXT: [i8; 5] = [3, 1, 2, 5, 4];
/// `menu_measure_list`, ui.c:2721, by measure mode.
static MEASURE_MENUS: [u16; 8] = [
    menus::MEASURE,
    menus::MEASURE_LC,
    menus::MEASURE_S21,
    menus::MEASURE_S21,
    menus::MEASURE_S21,
    menus::MEASURE_FILTER,
    menus::MEASURE_CABLE,
    menus::MEASURE_RESONANCE,
];

/// `vna_mode_ops`, nanovna.h:992.
pub mod mode_op {
    pub const CLEAR: u8 = 0;
    pub const SET: u8 = 1;
    pub const TOGGLE: u8 = 2;
}

fn check(b: &mut Button, on: bool) {
    b.icon = if on { icon::CHECK } else { icon::NOCHECK };
}

fn group(b: &mut Button, on: bool) {
    b.icon = if on { icon::GROUP_CHECKED } else { icon::GROUP };
}

fn bit(index: u8) -> u32 {
    1u32.checked_shl(index as u32).unwrap_or(0)
}

/// `select_lever_mode`, ui.c:744. Out of line as in C: three callers.
#[inline(never)]
pub(crate) fn select_lever_mode<const POINTS: usize, H: Host<POINTS>>(
    host: &mut H,
    lever_mode: u8,
) -> bool {
    let app = host.app();
    if app.config.lever_mode == lever_mode {
        return false;
    }
    app.config.lever_mode = lever_mode;
    app.request_to_redraw(redraw::BACKUP | redraw::FREQUENCY | redraw::MARKER);
    true
}

/// `apply_VNA_mode`, ui.c:1083: clear, set or toggle one bit of the stored
/// mode word, then do what the change needs. The console command `vna_mode`
/// calls it too.
pub fn apply_vna_mode<const POINTS: usize, H: Host<POINTS>>(
    host: &mut H,
    index: u16,
    operation: u8,
) {
    let app = host.app();
    let mask = 1u32.checked_shl(index as u32).unwrap_or(0) as u16;
    let old = app.config.mode;
    let new = match operation {
        mode_op::CLEAR => old & !mask,
        mode_op::SET => old | mask,
        _ => old ^ mask,
    };
    if new == old {
        return;
    }
    app.config.mode = new;
    // `vna_mode_data[idx].update_flag`, ui.c:1054.
    app.request_to_redraw(
        redraw::BACKUP
            | match index {
                vna_mode::SHOW_GRID | vna_mode::DOT_GRID => redraw::AREA,
                vna_mode::FLIP_DISPLAY => redraw::ALL,
                vna_mode::SEPARATOR => redraw::MARKER | redraw::FREQUENCY,
                _ => 0,
            },
    );
    match index {
        vna_mode::CONNECTION => host.reset_console(),
        vna_mode::SEARCH => host.marker_search(),
        vna_mode::FLIP_DISPLAY => {
            let flip = new & mask != 0;
            host.lcd_set_flip(flip);
            host.redraw_after_flip();
        }
        _ => {}
    }
}

/// The two texts of a mode bit that shows a word and not a check box
/// (`vna_mode_data[idx].text`, ui.c:1054): bit clear, bit set.
fn vna_mode_text(index: u8) -> Option<[&'static [u8]; 2]> {
    Some(match index as u16 {
        vna_mode::SMOOTH => [b"Geom", b"Arith"],
        vna_mode::CONNECTION => [b"USB", b"SERIAL"],
        vna_mode::SEARCH => [b"MAXIMUM", b"MINIMUM"],
        vna_mode::SEPARATOR => [b"DOT '.'", b"COMMA ','"],
        vna_mode::TIFF => [b"BMP", b"TIFF"],
        _ => return None,
    })
}

/// `set_power`, main.c:757, with the synthesizer call that C makes inside it.
fn set_power<const POINTS: usize, H: Host<POINTS>>(host: &mut H, value: u8) {
    if let Some(drive) = host.app().set_power(value) {
        host.synth_power(drive);
    }
}

/// `ui_save_failed`, ui.c:855.
fn save_failed<const POINTS: usize, H: Host<POINTS>>(host: &mut H) {
    message_box(host, Some(b"Error"), Some(b"Save failed"), 2000);
}

/// `ui_set_slot_label`, ui.c:829: the frequency range of a valid slot, or the
/// slot number for the item label.
fn slot_label<const POINTS: usize, H: Host<POINTS>>(host: &mut H, b: &mut Button, slot: u8) {
    match host.slot_range(slot) {
        Some((start, stop)) => b.print(
            host,
            b"%.6FHz\n%.6FHz",
            &[Arg::Float(start as f32), Arg::Float(stop as f32)],
        ),
        None => b.value = slot as u32,
    }
}

/// `active_marker_check`, ui.c:1320.
fn active_marker_check<const POINTS: usize>(app: &mut AppState<POINTS>) {
    let props = &mut app.props;
    if props.active_marker == MARKER_INVALID {
        for (i, marker) in props.markers.iter().enumerate() {
            if marker.enabled != 0 {
                props.active_marker = i as i8;
            }
        }
    }
    if props.previous_marker == props.active_marker {
        props.previous_marker = MARKER_INVALID;
    }
    if props.previous_marker == MARKER_INVALID {
        for (i, marker) in props.markers.iter().enumerate() {
            if marker.enabled != 0 && i as i8 != props.active_marker {
                props.previous_marker = i as i8;
            }
        }
    }
}

/// `menu_marker_sel_acb`, ui.c:1334.
fn marker_select<const POINTS: usize, H: Host<POINTS>>(
    host: &mut H,
    data: u8,
    button: Option<&mut Button>,
) {
    let app = host.app();
    let mut marker = data as i8;
    let active = app.props.active_marker;
    let Some(slot) = app.props.markers.get_mut(data as usize) else {
        return;
    };
    if let Some(b) = button {
        if marker == active {
            b.icon = icon::CHECK_AUTO;
        } else if slot.enabled != 0 {
            b.icon = icon::CHECK;
        }
        b.value = data as u32 + 1;
        return;
    }
    let mut new_active = active;
    if slot.enabled == 0 {
        slot.enabled = 1;
    } else if marker == active {
        // The active marker goes off and the previous one takes over.
        slot.enabled = 0;
        marker = app.props.previous_marker;
        new_active = MARKER_INVALID;
        app.request_to_redraw(redraw::AREA);
    }
    app.props.previous_marker = new_active;
    app.props.active_marker = marker;
    active_marker_check(app);
    app.request_to_redraw(redraw::MARKER);
}

/// `menu_marker_op_cb`, ui.c:1247: move the sweep or the electrical delay to
/// the active marker.
fn marker_op<const POINTS: usize, H: Host<POINTS>>(host: &mut H, data: u8) {
    let (app, plot) = host.app_plot();
    if app.trace_unavailable() {
        return;
    }
    let active = app.props.active_marker;
    let previous = app.props.previous_marker;
    let mut frequency = app.marker_frequency(active as i32);
    if frequency == 0 {
        return;
    }
    match Stimulus::from_index(data as u16) {
        Some(kind @ (Stimulus::Start | Stimulus::Stop | Stimulus::Center)) => {
            app.set_sweep_frequency(plot, kind, frequency);
        }
        Some(Stimulus::Span) => {
            if previous == MARKER_INVALID || active == previous {
                // One marker: keep the centre and bring the marker to the edge.
                let center = app.sweep_frequency(Stimulus::Center);
                let span = center.abs_diff(frequency);
                app.set_sweep_frequency(plot, Stimulus::Span, span.wrapping_mul(2));
            } else {
                // Two markers: they become the start and the stop.
                let mut other = app.marker_frequency(previous as i32);
                if other == 0 {
                    return;
                }
                if frequency > other {
                    core::mem::swap(&mut frequency, &mut other);
                }
                app.set_sweep_frequency(plot, Stimulus::Start, frequency);
                app.set_sweep_frequency(plot, Stimulus::Stop, other);
            }
        }
        _ if data == UI_MARKER_EDELAY => {
            let props = &app.props;
            if let Some(trace) = props.traces.get(props.current_trace as usize) {
                let channel = trace.channel;
                let index = props.markers.get(active as usize).map_or(0, |m| m.index);
                let delay = host.group_delay(channel, index);
                let app = host.app();
                let old = app.props.electrical_delay.get(channel as usize).copied();
                app.set_electrical_delay(channel as usize, old.unwrap_or(0.0) + delay);
            }
        }
        _ => {}
    }
    mode_normal(host);
}

/// `menu_auto_scale_cb`, ui.c:1203: choose the scale and the reference
/// position of the current trace from its lowest and highest value.
fn auto_scale<const POINTS: usize, H: Host<POINTS>>(host: &mut H) {
    let app = host.app();
    let current = app.props.current_trace as usize;
    let Some(&trace) = app.props.traces.get(current) else {
        return;
    };
    let points = app.props.sweep_points;
    let (mut low, mut high) = (0.0f32, 0.0f32);
    let mut i = 0;
    loop {
        let Some(value) = host.trace_value(trace.kind, trace.channel, i) else {
            return;
        };
        if value.is_infinite() {
            return;
        }
        if i == 0 {
            low = value;
            high = value;
        } else {
            if high < value {
                high = value;
            }
            if low > value {
                low = value;
            }
        }
        i += 1;
        if i >= points {
            break;
        }
    }
    let mut delta = high - low;
    let mut middle = (high + low) * 0.5;
    if low != high {
        delta *= 1.1;
    } else if low == 0.0 {
        delta = 2.0;
    } else {
        delta = low.abs() * 1.2;
    }
    let mut step = 1.0f32;
    let mut scaled = delta;
    while scaled < 1.0 {
        scaled *= 10.0;
        step *= 0.1;
    }
    while scaled >= 10.0 {
        scaled *= 0.1;
        step *= 10.0;
    }
    delta *= 2.0 / NGRIDY;
    while delta < step {
        step /= 2.0;
    }
    if trace.kind == TRC_SWR {
        middle -= 1.0;
    }
    let app = host.app();
    app.set_trace_scale(current, step);
    app.set_trace_refpos(
        current,
        NGRIDY / 2.0 - ((middle / step + 0.5) as i32) as f32,
    );
    mode_normal(host);
}

/// `menu_format_acb`, ui.c:959. The high bit of `data` selects S21.
fn format<const POINTS: usize, H: Host<POINTS>>(
    host: &mut H,
    data: u8,
    button: Option<&mut Button>,
) {
    let app = host.app();
    let current = app.props.current_trace as usize;
    let Some(&trace) = app.props.traces.get(current) else {
        return;
    };
    let kind = data & 0x7f;
    let channel = data >> 7;
    let Some(b) = button else {
        if kind == TRC_SMITH && trace.kind == TRC_SMITH && trace.channel == channel {
            let submenu = if channel == 0 {
                menus::MARKER_S11SMITH
            } else {
                menus::MARKER_S21SMITH
            };
            push_submenu(host, submenu);
        } else {
            let (app, plot) = host.app_plot();
            app.set_trace_type(&*plot, current, kind, channel);
        }
        return;
    };
    if trace.kind == kind && trace.channel == channel {
        b.icon = icon::CHECK;
    }
    if kind != TRC_SMITH {
        b.text = Some(host.trace_type_name(kind, -1));
        return;
    }
    let smith = trace.smith_format;
    let formats = SMITH_FORMATS.get(channel as usize).copied().unwrap_or(0);
    if formats & bit(smith) == 0 {
        return;
    }
    let name = host.trace_type_name(TRC_SMITH, smith as i8);
    let format = host.smith_format_name(smith);
    b.print(host, b"%s\n\x02\x19%s", &[Arg::Str(name), Arg::Str(format)]);
}

/// `menu_keyboard_acb`, ui.c:1177.
fn keyboard<const POINTS: usize, H: Host<POINTS>>(
    host: &mut H,
    mut data: u8,
    button: Option<&mut Button>,
) {
    if data == km::VAR && host.app().config.lever_mode == LM_EDELAY {
        // The jog step is a delay while the lever moves the electrical delay.
        data = km::VAR_DELAY;
    }
    match button {
        Some(b) => keypad::callback(host, data, Some(b)),
        None => keypad::mode_keypad(host, data),
    }
}

/// `fixScreenshotFormat`, ui.c:2231.
fn fix_screenshot_format<const POINTS: usize, H: Host<POINTS>>(host: &mut H, format: u8) -> u8 {
    if format == browser::format::BMP && host.app().vna_mode(vna_mode::TIFF) {
        browser::format::TIF
    } else {
        format
    }
}

/// Activate a menu item. The SD actions have fixed labels and can also open
/// a second screen, so they run outside the button-formatting callback.
pub(crate) fn activate<const POINTS: usize, H: Host<POINTS>>(
    host: &mut H,
    callback: u16,
    data: u8,
) {
    match callback {
        cb::SDCARD_BROWSE_CB => {
            let format = fix_screenshot_format(host, data);
            browser::mode_browser(host, format);
        }
        cb::SDCARD_CB => {
            let (app, plot) = host.app_plot();
            let running = app.sweep_mode() & sweep_mode::ENABLE != 0;
            if running {
                app.toggle_sweep(plot);
            }
            let auto_name = app.vna_mode(vna_mode::AUTO_NAME);
            host.ui().keyboard_temp = running;
            let format = fix_screenshot_format(host, data);
            if auto_name {
                browser::save_file(host, false, format);
            } else {
                // Without automatic names the text keypad asks for one.
                keypad::mode_keypad(host, format + km::S1P_NAME);
            }
        }
        _ => call(host, callback, data, None),
    }
}

/// Run one callback of [`cb`] with the `data` byte of its menu item.
pub(crate) fn call<const POINTS: usize, H: Host<POINTS>>(
    host: &mut H,
    callback: u16,
    data: u8,
    button: Option<&mut Button>,
) {
    let app = host.app();
    match callback {
        cb::BACK_CB => move_back(host, false),
        cb::VNA_MODE_ACB => {
            let Some(b) = button else {
                apply_vna_mode(host, data as u16, mode_op::TOGGLE);
                return;
            };
            let set = app.vna_mode(data as u16);
            match vna_mode_text(data) {
                Some([clear, set_text]) => b.text = Some(if set { set_text } else { clear }),
                None => check(b, set),
            }
        }
        cb::CALOP_ACB => {
            let Some(b) = button else {
                if app.acquisition_unavailable() {
                    let text = if app.trace_unavailable() {
                        b"Trace unavailable".as_slice()
                    } else {
                        b"Acquisition unavailable"
                    };
                    message_box(host, Some(b"Error"), Some(text), 1000);
                    return;
                }
                // Forget the lever state, as C does before the long sweep.
                host.ui().buttons = 0;
                host.cal_collect(data);
                if host.app().trace_unavailable() {
                    message_box(host, Some(b"Error"), Some(b"Trace unavailable"), 1000);
                    return;
                }
                host.ui().selection = CALOP_NEXT.get(data as usize).copied().unwrap_or(0);
                return;
            };
            if app.props.calibration_status as u32 & bit(data) & 0x1f != 0 {
                b.icon = icon::CHECK;
            }
        }
        cb::CALDONE_CB => {
            host.cal_done();
            move_back(host, false);
            if data == 0 {
                push_submenu(host, menus::SAVE);
            }
        }
        cb::SAVE_ACB => {
            let Some(b) = button else {
                if host.save_slot(data) {
                    move_back(host, true);
                } else {
                    save_failed(host);
                }
                host.app()
                    .request_to_redraw(redraw::BACKUP | redraw::CAL_STATUS);
                return;
            };
            slot_label(host, b, data);
        }
        cb::RECALL_ACB => {
            let Some(b) = button else {
                host.load_properties(data);
                return;
            };
            slot_label(host, b, data);
            if host.last_save_slot() == data as u16 {
                b.icon = icon::CHECK;
            }
        }
        cb::POWER_ACB => {
            let Some(b) = button else {
                set_power(host, data);
                return;
            };
            group(b, app.props.power == data);
            b.value = 2 + data as u32 * 2;
        }
        cb::POWER_SEL_ACB => {
            let Some(b) = button else {
                push_submenu(host, menus::POWER);
                return;
            };
            let power = app.props.power;
            if power != DRIVE_STRENGTH_AUTO {
                b.print(
                    host,
                    b"POWER\x02\x19  %umA",
                    &[Arg::Unsigned(2 + power as u32 * 2)],
                );
            }
        }
        cb::CAL_RANGE_ACB => {
            let status = app.props.calibration_status;
            let grid = app.props.calibration_grid();
            if status & 0xff == 0 {
                // Nothing is measured or computed: the item has no range.
                return;
            }
            let Some(b) = button else {
                if status & cal::INTERPOLATED != 0 {
                    // Go back to the sweep that the calibration was made for.
                    let power = app.props.calibration_power;
                    let (app, plot) = host.app_plot();
                    app.reset_sweep_frequency(plot);
                    set_power(host, power);
                }
                return;
            };
            b.bg = if status & cal::INTERPOLATED != 0 {
                color::INTERP_CAL
            } else {
                color::MENU
            };
            b.print(
                host,
                b"CAL: %dp\n %.6FHz\n %.6FHz",
                &[
                    Arg::Signed(grid.points as i32),
                    Arg::Float(grid.start as f32),
                    Arg::Float(grid.stop as f32),
                ],
            );
        }
        cb::CAL_RESET_CB => {
            // The enhanced-response choice stays.
            app.props.calibration_status &= cal::ENHANCED_RESPONSE;
            app.request_to_redraw(redraw::CAL_STATUS);
            host.detach_save_slot();
        }
        cb::CAL_APPLY_ACB => {
            let status = app.props.calibration_status;
            let Some(b) = button else {
                // Off is always allowed; on needs a completed calibration.
                if status & cal::APPLY != 0 {
                    app.props.calibration_status = status & !cal::APPLY;
                } else if cal::can_apply(status) {
                    host.cal_eterm_defaults();
                    host.app().props.calibration_status |= cal::APPLY;
                }
                host.app().request_to_redraw(redraw::CAL_STATUS);
                return;
            };
            check(b, status & cal::APPLY != 0);
        }
        cb::CAL_ENH_ACB => {
            let Some(b) = button else {
                app.props.calibration_status ^= cal::ENHANCED_RESPONSE;
                app.request_to_redraw(redraw::CAL_STATUS);
                return;
            };
            check(
                b,
                app.props.calibration_status & cal::ENHANCED_RESPONSE != 0,
            );
        }
        cb::TRACE_ACB => {
            let current = app.props.current_trace;
            let enabled = app
                .props
                .traces
                .get(data as usize)
                .is_some_and(|t| t.enabled != 0);
            let Some(b) = button else {
                if enabled && data as i8 != current {
                    app.set_active_trace(data as i8);
                } else {
                    app.set_trace_enable(data as usize, !enabled);
                }
                return;
            };
            if enabled {
                b.bg = color::TRACE_1 + data;
                if current == data as i8 {
                    b.icon = icon::CHECK;
                }
                if host.ui().selection == data as i8 {
                    b.bg = color::MENU_ACTIVE;
                }
            }
            b.value = data as u32;
        }
        cb::STORED_TRACE_ACB => {
            let Some(b) = button else {
                host.toggle_stored_trace(data);
                return;
            };
            let stored = host.stored_traces() as u32 & bit(data) != 0;
            b.text = Some(if stored { b"CLEAR" } else { b"STORE" });
        }
        cb::FORMAT_ACB => format(host, data, button),
        cb::AUTO_SCALE_CB => auto_scale(host),
        cb::SCALE_KEYBOARD_ACB => {
            // No top, bottom or reference for the polar and Smith charts.
            let Some(trace) = app.props.traces.get(app.props.current_trace as usize) else {
                return;
            };
            let kind = bit(trace.kind);
            if kind & ROUND_GRID_MASK != 0 && data != km::SCALE {
                return;
            }
            let nano = bit(km::TOP) | bit(km::BOTTOM) | bit(km::SCALE);
            let mut data = data;
            if kind & NANO_TYPE_MASK != 0 && bit(data) & nano != 0 {
                // The types in farad and henry take the keypad with n and p.
                data += 1;
            }
            keyboard(host, data, button);
        }
        cb::KEYBOARD_ACB => keyboard(host, data, button),
        cb::TRANSFORM_ACB => {
            let Some(b) = button else {
                app.props.mode ^= props_mode::DOMAIN_TIME;
                select_lever_mode(host, LM_MARKER);
                host.app()
                    .request_to_redraw(redraw::FREQUENCY | redraw::AREA);
                return;
            };
            let time = app.props.mode & props_mode::DOMAIN_TIME != 0;
            if time {
                b.icon = icon::CHECK;
            }
            b.text = Some(if time { b"ON" } else { b"OFF" });
        }
        cb::TRANSFORM_FILTER_ACB => {
            let Some(b) = button else {
                app.props.mode = (app.props.mode & !props_mode::TD_FUNC) | data as u16;
                return;
            };
            group(b, app.props.mode & props_mode::TD_FUNC == data as u16);
        }
        cb::TRANSFORM_WINDOW_ACB => {
            let mode = app.props.mode;
            let (text, next): (&'static [u8], u16) = match mode & props_mode::TD_WINDOW {
                props_mode::TD_WINDOW_MINIMUM => (b"MINIMUM", props_mode::TD_WINDOW_NORMAL),
                props_mode::TD_WINDOW_NORMAL => (b"NORMAL", props_mode::TD_WINDOW_MAXIMUM),
                props_mode::TD_WINDOW_MAXIMUM => (b"MAXIMUM", props_mode::TD_WINDOW_MINIMUM),
                _ => (b"", data as u16),
            };
            let Some(b) = button else {
                app.props.mode = (mode & !props_mode::TD_WINDOW) | next;
                return;
            };
            b.text = Some(text);
        }
        cb::BANDWIDTH_ACB => {
            let Some(b) = button else {
                app.set_bandwidth(data as u16);
                return;
            };
            group(b, app.config.bandwidth == data as u16);
            b.value = AppState::<POINTS>::bandwidth_frequency(data as u16);
        }
        cb::SMOOTH_ACB => {
            let Some(b) = button else {
                app.set_smooth_factor(data);
                return;
            };
            group(b, app.smooth_factor() == data);
            b.value = data as u32;
        }
        cb::TRACES_ACB => {
            let Some(b) = button else {
                push_submenu(host, menus::TRACE);
                return;
            };
            let current = app.props.current_trace;
            if current >= 0 {
                b.bg = color::TRACE_1 + current as u8;
            }
        }
        cb::CHANNEL_ACB => {
            let current = app.props.current_trace as usize;
            let Some(&trace) = app.props.traces.get(current) else {
                if let Some(b) = button {
                    b.text = Some(b"");
                }
                return;
            };
            let Some(b) = button else {
                // Only where the trace type exists for both channels.
                if bit(trace.kind) & S11_AND_S21_TYPE_MASK != 0 {
                    app.set_trace_channel(current, trace.channel ^ 1);
                }
                return;
            };
            b.text = Some(if trace.channel == 0 {
                b"S11 (REFL)"
            } else {
                b"S21 (THRU)"
            });
        }
        cb::BANDWIDTH_SEL_ACB => {
            let Some(b) = button else {
                push_submenu(host, menus::BANDWIDTH);
                return;
            };
            b.value = AppState::<POINTS>::bandwidth_frequency(app.config.bandwidth);
        }
        cb::POINTS_ACB => {
            let points = POINTS_SET.get(data as usize).copied().unwrap_or(0);
            let Some(b) = button else {
                let (app, plot) = host.app_plot();
                app.set_sweep_points(plot, points);
                return;
            };
            group(b, app.props.sweep_points == points);
            b.value = points as u32;
        }
        cb::POINTS_SEL_ACB => {
            let Some(b) = button else {
                push_submenu(host, menus::SWEEP_POINTS);
                return;
            };
            b.value = app.props.sweep_points as u32;
        }
        cb::MARKER_SEL_ACB => marker_select(host, data, button),
        cb::MARKER_DISABLE_ALL_CB => {
            for marker in app.props.markers.iter_mut() {
                marker.enabled = 0;
            }
            app.props.previous_marker = MARKER_INVALID;
            app.props.active_marker = MARKER_INVALID;
            app.request_to_redraw(redraw::AREA);
        }
        cb::MARKER_DELTA_ACB => {
            let Some(b) = button else {
                app.props.mode ^= props_mode::TD_MARKER_DELTA;
                app.request_to_redraw(redraw::MARKER);
                return;
            };
            check(b, app.props.mode & props_mode::TD_MARKER_DELTA != 0);
        }
        cb::MARKER_OP_CB => marker_op(host, data),
        cb::MARKER_SMITH_ACB => {
            let current = app.props.current_trace as usize;
            let Some(b) = button else {
                if let Some(trace) = app.props.traces.get_mut(current) {
                    trace.smith_format = data;
                    app.request_to_redraw(redraw::AREA | redraw::MARKER);
                }
                return;
            };
            let smith = app.props.traces.get(current).map_or(0, |t| t.smith_format);
            group(b, smith == data);
            b.text = Some(host.smith_format_name(data));
        }
        cb::MEASURE_ACB => {
            let Some(b) = button else {
                host.set_measure_mode(data);
                let mode = host.app().props.measurement as usize;
                set_submenu(
                    host,
                    MEASURE_MENUS.get(mode).copied().unwrap_or(menus::MEASURE),
                );
                return;
            };
            group(b, app.props.measurement == data);
        }
        cb::MARKER_SEARCH_DIR_CB => {
            let props = &app.props;
            let from = props
                .markers
                .get(props.active_marker as usize)
                .map_or(0, |m| m.index);
            host.marker_search_dir(from, if data == MK_SEARCH_RIGHT { 1 } else { -1 });
            host.app().props.mode &= !props_mode::TD_MARKER_TRACK;
        }
        cb::MARKER_TRACKING_ACB => {
            let Some(b) = button else {
                app.props.mode ^= props_mode::TD_MARKER_TRACK;
                return;
            };
            check(b, app.props.mode & props_mode::TD_MARKER_TRACK != 0);
        }
        cb::DFU_CB => screens::enter_dfu(host),
        cb::SERIAL_SPEED_ACB => {
            let speed = USART_SPEED.get(data as usize).copied().unwrap_or(0);
            let Some(b) = button else {
                host.update_serial_speed(speed);
                return;
            };
            group(b, app.config.serial_speed == speed);
            b.value = speed;
        }
        cb::SERIAL_SPEED_SEL_ACB => {
            let Some(b) = button else {
                push_submenu(host, menus::SERIAL_SPEED);
                return;
            };
            b.value = app.config.serial_speed;
        }
        cb::CONFIG_CB => {
            // `MENU_CONFIG_*`, ui.c:846.
            match data {
                0 => screens::touch_cal_exec(host),
                1 => screens::touch_draw_test(host),
                2 => screens::show_version(host),
                3 => {
                    if host.save_config() {
                        move_back(host, true);
                        return;
                    }
                    save_failed(host);
                }
                4 => {
                    host.clear_config_and_slots();
                    host.system_reset();
                }
                _ => {}
            }
            mode_normal(host);
            host.app().request_to_redraw(redraw::ALL);
        }
        cb::OFFSET_ACB => {
            let offset = (data as i32 + 1) * FREQUENCY_OFFSET_STEP;
            let Some(b) = button else {
                host.set_frequency_offset(offset);
                return;
            };
            group(b, app.config.if_frequency == offset);
            b.value = offset as u32;
        }
        cb::BAND_SEL_ACB => {
            let Some(b) = button else {
                let mut band = app.config.band_mode.wrapping_add(1);
                if band >= 3 {
                    band = 0;
                }
                app.config.band_mode = band;
                host.set_band_mode(band);
                return;
            };
            let names: [&'static [u8]; 3] = [b"Si5351", b"MS5351", b"ZEETK"];
            b.text = names.get(app.config.band_mode as usize).copied();
        }
        cb::RTC_OUT_ACB => {
            let Some(b) = button else {
                host.toggle_rtc_output();
                return;
            };
            let on = host.rtc_output();
            if on {
                b.icon = icon::CHECK;
            }
            b.text = Some(if on { b"ON" } else { b"OFF" });
        }
        cb::OFFSET_SEL_ACB => {
            let Some(b) = button else {
                push_submenu(host, menus::OFFSET);
                return;
            };
            b.value = app.config.if_frequency as u32;
        }
        cb::BRIGHTNESS_ACB => {
            let Some(b) = button else {
                // The item is in the menu of the H4 only; the H image does
                // not link the screen.
                if H::BOARD.h4 {
                    screens::brightness(host);
                }
                return;
            };
            b.value = app.config.brightness as u32;
        }
        cb::MEASURE_CB => {
            let mode = app.props.measurement as usize;
            push_submenu(
                host,
                MEASURE_MENUS.get(mode).copied().unwrap_or(menus::MEASURE),
            );
        }
        cb::PAUSE_ACB => {
            let Some(b) = button else {
                let (app, plot) = host.app_plot();
                app.toggle_sweep(plot);
                return;
            };
            let running = app.sweep_mode() & sweep_mode::ENABLE != 0;
            b.text = Some(if running { b"PAUSE" } else { b"RESUME" });
            check(b, !running);
        }
        _ => {}
    }
}
