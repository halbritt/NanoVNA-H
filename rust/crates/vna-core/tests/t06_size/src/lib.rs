//! Exported wrappers around the T06 application-state operations. The plot hooks
//! are external calls, as the C setters call into plot.c.
#![no_std]

use vna_core::app::{AppState, PlotHooks, Stimulus};
use vna_core::storage::Trace;

#[cfg(feature = "h4")]
const POINTS: usize = vna_core::storage::H4_POINTS;
#[cfg(not(feature = "h4"))]
const POINTS: usize = vna_core::storage::H_POINTS;
#[cfg(not(feature = "h4"))]
use vna_core::app::H_DEFAULT_CONFIG as DEFAULT_CONFIG;
#[cfg(feature = "h4")]
use vna_core::app::H4_DEFAULT_CONFIG as DEFAULT_CONFIG;

type App = AppState<POINTS>;

unsafe extern "C" {
    fn update_grid(start: u32, stop: u32);
    fn request_to_draw_marker(traces: *const u8, index: u16);
    fn trace_default_refpos(kind: u8) -> f32;
    fn trace_default_scale(kind: u8) -> f32;
}

struct Plot;

impl PlotHooks for Plot {
    fn update_grid(&mut self, start: u32, stop: u32) {
        unsafe { update_grid(start, stop) }
    }
    fn request_to_draw_marker(&mut self, traces: &[Trace; 4], index: u16) {
        unsafe { request_to_draw_marker(traces.as_ptr().cast(), index) }
    }
    fn trace_defaults(&self, kind: u8) -> (f32, f32) {
        unsafe { (trace_default_refpos(kind), trace_default_scale(kind)) }
    }
}

macro_rules! export {
    ($($name:ident($app:ident $(, $arg:ident: $ty:ty)*) $(-> $ret:ty)? $body:block)+) => {
        $(#[unsafe(no_mangle)]
        pub extern "C" fn $name($app: &mut App $(, $arg: $ty)*) $(-> $ret)? $body)+
    };
}

export! {
    t06_init(app) { app.init(&DEFAULT_CONFIG) }
    t06_load_default_properties(app) { app.load_default_properties() }
    t06_request_to_redraw(app, mask: u16) { app.request_to_redraw(mask) }
    t06_set_sweep_frequency(app, kind: u16, frequency: u32) {
        if let Some(kind) = Stimulus::from_index(kind) {
            app.set_sweep_frequency(&mut Plot, kind, frequency)
        }
    }
    t06_reset_sweep_frequency(app) { app.reset_sweep_frequency(&mut Plot) }
    t06_update_frequencies(app) { app.update_frequencies(&mut Plot) }
    t06_frequency(app, index: u16) -> u32 { app.frequency(index) }
    t06_frequency_step(app) -> u32 { app.frequency_step() }
    t06_set_frequencies(app, start: u32, stop: u32, points: u16) { app.set_frequencies(start, stop, points) }
    t06_need_interpolate(app, start: u32, stop: u32, points: u16) -> bool { app.need_interpolate(start, stop, points) }
    t06_set_sweep_points(app, points: u16) { app.set_sweep_points(&mut Plot, points) }
    t06_set_bandwidth(app, count: u16) { app.set_bandwidth(count) }
    t06_set_power(app, value: u8) -> u16 {
        match app.set_power(value) {
            Some(value) => 0x100 | u16::from(value),
            None => 0,
        }
    }
    t06_set_trace_type(app, trace: usize, kind: u8, channel: u8) { app.set_trace_type(&Plot, trace, kind, channel) }
    t06_set_trace_channel(app, trace: usize, channel: u8) { app.set_trace_channel(trace, channel) }
    t06_set_trace_scale(app, trace: usize, scale: f32) { app.set_trace_scale(trace, scale) }
    t06_set_trace_refpos(app, trace: usize, refpos: f32) { app.set_trace_refpos(trace, refpos) }
    t06_set_trace_enable(app, trace: usize, enable: bool) { app.set_trace_enable(trace, enable) }
    t06_set_active_trace(app, trace: i8) { app.set_active_trace(trace) }
    t06_set_marker_index(app, marker: i8, index: i32) { app.set_marker_index(&mut Plot, marker, index) }
    t06_marker_frequency(app, marker: i32) -> u32 { app.marker_frequency(marker) }
    t06_set_electrical_delay(app, channel: usize, seconds: f32) { app.set_electrical_delay(channel, seconds) }
    t06_electrical_delay(app) -> f32 { app.electrical_delay() }
    t06_set_s21_offset(app, offset: f32) { app.set_s21_offset(offset) }
    t06_set_smooth_factor(app, factor: u8) { app.set_smooth_factor(factor) }
    t06_smooth_factor(app) -> u8 { app.smooth_factor() }
    t06_pause_sweep(app) { app.pause_sweep() }
    t06_restore_sweep_grid(app) -> bool { app.restore_sweep_grid(&mut Plot) }
    t06_toggle_sweep(app) { app.toggle_sweep(&mut Plot) }
    t06_mark_imported_sweep(app) { app.mark_imported_sweep() }
    t06_invalidate_sweep_capture(app) { app.invalidate_sweep_capture() }
    t06_sweep_capture_is_frozen(app) -> bool { app.sweep_capture_is_frozen() }
    t06_try_begin_measurement_io(app) -> bool { app.try_begin_measurement_io() }
    t06_end_measurement_io(app) { app.end_measurement_io() }
}

#[unsafe(no_mangle)]
pub extern "C" fn t06_bandwidth_frequency(count: u16) -> u32 {
    App::bandwidth_frequency(count)
}

#[panic_handler]
fn panic(_: &core::panic::PanicInfo<'_>) -> ! {
    loop {}
}
