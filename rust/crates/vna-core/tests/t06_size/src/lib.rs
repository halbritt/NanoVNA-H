//! Exported wrappers around the T06 application-state and sweep operations. The
//! plot hooks, the drivers, the DSP and the front end are external calls, as the
//! C functions call into plot.c, si5351.c, tlv320aic3204.c, dsp.c and ui.c.
#![no_std]

use vna_core::app::{AppState, BACKUP_WORDS, PlotHooks, SettingsHooks, Stimulus};
use vna_core::cal::{Grid, Sample, Standard};
use vna_core::storage::{Flash, Storage, Trace};
use vna_core::sweep::{self, Accumulator, Acquisition, Frontend, Instrument};
use vna_hal::AudioBlock;

#[cfg(feature = "h4")]
const POINTS: usize = vna_core::storage::H4_POINTS;
#[cfg(not(feature = "h4"))]
const POINTS: usize = vna_core::storage::H_POINTS;
#[cfg(not(feature = "h4"))]
use vna_core::app::H_DEFAULT_CONFIG as DEFAULT_CONFIG;
#[cfg(feature = "h4")]
use vna_core::app::H4_DEFAULT_CONFIG as DEFAULT_CONFIG;

/// `FFT_SIZE`, nanovna.h:335–337.
#[cfg(feature = "h4")]
const FFT: usize = 512;
#[cfg(not(feature = "h4"))]
const FFT: usize = 256;

type App = AppState<POINTS>;

unsafe extern "C" {
    /// The board's view of the display workspace as the FFT scratch.
    fn fft_scratch() -> *mut [Sample; FFT];
}

/// A state as the board crate will hold it. ./measure checks that the linker
/// places it in .bss, which proves that `zeroed()` has no nonzero byte.
#[unsafe(no_mangle)]
pub static mut T06_ZERO_STATE: App = App::zeroed();

unsafe extern "C" {
    fn update_grid(start: u32, stop: u32);
    fn request_to_draw_marker(traces: *const u8, index: u16);
    fn trace_default_refpos(kind: u8) -> f32;
    fn trace_default_scale(kind: u8) -> f32;
}

/// One type stands for the board, as in the firmware, so that each generic
/// function of vna-core has one instance.
struct Board;

impl PlotHooks for Board {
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
            app.set_sweep_frequency(&mut Board, kind, frequency)
        }
    }
    t06_reset_sweep_frequency(app) { app.reset_sweep_frequency(&mut Board) }
    t06_update_frequencies(app) { app.update_frequencies(&mut Board) }
    t06_frequency(app, index: u16) -> u32 { app.frequency(index) }
    t06_frequency_step(app) -> u32 { app.frequency_step() }
    t06_set_frequencies(app, start: u32, stop: u32, points: u16) { app.set_frequencies(start, stop, points) }
    t06_need_interpolate(app, start: u32, stop: u32, points: u16) -> bool { app.need_interpolate(start, stop, points) }
    t06_set_sweep_points(app, points: u16) { app.set_sweep_points(&mut Board, points) }
    t06_set_bandwidth(app, count: u16) { app.set_bandwidth(count) }
    t06_set_power(app, value: u8) -> u16 {
        match app.set_power(value) {
            Some(value) => 0x100 | u16::from(value),
            None => 0,
        }
    }
    t06_set_trace_type(app, trace: usize, kind: u8, channel: u8) { app.set_trace_type(&Board, trace, kind, channel) }
    t06_set_trace_channel(app, trace: usize, channel: u8) { app.set_trace_channel(trace, channel) }
    t06_set_trace_scale(app, trace: usize, scale: f32) { app.set_trace_scale(trace, scale) }
    t06_set_trace_refpos(app, trace: usize, refpos: f32) { app.set_trace_refpos(trace, refpos) }
    t06_set_trace_enable(app, trace: usize, enable: bool) { app.set_trace_enable(trace, enable) }
    t06_set_active_trace(app, trace: i8) { app.set_active_trace(trace) }
    t06_set_marker_index(app, marker: i8, index: i32) { app.set_marker_index(&mut Board, marker, index) }
    t06_marker_frequency(app, marker: i32) -> u32 { app.marker_frequency(marker) }
    t06_set_electrical_delay(app, channel: usize, seconds: f32) { app.set_electrical_delay(channel, seconds) }
    t06_electrical_delay(app) -> f32 { app.electrical_delay() }
    t06_set_s21_offset(app, offset: f32) { app.set_s21_offset(offset) }
    t06_set_smooth_factor(app, factor: u8) { app.set_smooth_factor(factor) }
    t06_smooth_factor(app) -> u8 { app.smooth_factor() }
    t06_pause_sweep(app) { app.pause_sweep() }
    t06_restore_sweep_grid(app) -> bool { app.restore_sweep_grid(&mut Board) }
    t06_toggle_sweep(app) { app.toggle_sweep(&mut Board) }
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

// The sweep. C counterparts: sweep, i2s_lld_serve_rx_interrupt, get_sweep_mask,
// reacquire_sweep, prepare_touchstone_export, cal_collect, the measurement part
// of cmd_scan and thread1_loop_step (main.c).

/// The four accumulators of dsp.c: `float` on F072 (dsp.c:137), `int64_t` with
/// the DSP instructions on F303 (dsp.c:170, nanovna.h:87–89).
#[cfg(not(feature = "h4"))]
type Sum = f32;
#[cfg(feature = "h4")]
type Sum = i64;
#[cfg(not(feature = "h4"))]
const NO_SUM: Sum = 0.0;
#[cfg(feature = "h4")]
const NO_SUM: Sum = 0;

#[derive(Clone, Copy)]
#[repr(C)]
pub struct Sums([Sum; 4]);

unsafe extern "C" {
    fn reset_dsp_accumerator(sums: *mut Sums);
    fn dsp_process(sums: *mut Sums, block: *const AudioBlock);
    fn calculate_gamma(sums: *const Sums, gamma: *mut Sample);
    fn si5351_set_frequency(hz: u32, power: u8) -> u32;
    fn si5351_get_harmonic_lvl(hz: u32) -> u32;
    fn tlv320aic3204_select(channel: u8);
    fn system_time() -> u32;
    fn operation_requested() -> bool;
    fn sweep_led(active: bool);
    fn lcd_progress(from: u16, width: u16);
    fn lcd_progress_erase(width: u16);
    fn console_poll(app: *mut core::ffi::c_void) -> bool;
    fn wait_for_interrupt();
    fn system_idle();
    fn console_run(app: *mut core::ffi::c_void);
    fn ui_process(app: *mut core::ffi::c_void);
    fn request_battery_redraw(app: *mut core::ffi::c_void);
    fn draw_all(app: *mut core::ffi::c_void);
}

impl Accumulator for Sums {
    fn reset(&mut self) {
        unsafe { reset_dsp_accumerator(self) }
    }
    fn process(&mut self, block: &AudioBlock) {
        unsafe { dsp_process(self, block) }
    }
    fn gamma(&self) -> Sample {
        let mut gamma = [0.0; 2];
        unsafe { calculate_gamma(self, &mut gamma) };
        gamma
    }
}

static GATE: Acquisition<Sums> = Acquisition::new(Sums([NO_SUM; 4]));

impl Instrument<POINTS> for Board {
    type Accumulator = Sums;
    #[cfg(not(feature = "h4"))]
    const SWEEP_START_DELAY: u32 = 50;
    #[cfg(feature = "h4")]
    const SWEEP_START_DELAY: u32 = 200;
    const CHANNEL_CHANGE_DELAY: u32 = 20;
    #[cfg(not(feature = "h4"))]
    const PLOT_WIDTH: u16 = 300;
    #[cfg(feature = "h4")]
    const PLOT_WIDTH: u16 = 455;

    fn acquisition(&self) -> &Acquisition<Sums> {
        &GATE
    }
    fn now(&self) -> u32 {
        unsafe { system_time() }
    }
    fn operation_requested(&mut self) -> bool {
        unsafe { operation_requested() }
    }
    fn set_frequency(&mut self, hz: u32, power: u8) -> u32 {
        unsafe { si5351_set_frequency(hz, power) }
    }
    fn harmonic_level(&self, hz: u32) -> u32 {
        unsafe { si5351_get_harmonic_lvl(hz) }
    }
    fn select_channel(&mut self, channel: u8) {
        unsafe { tlv320aic3204_select(channel) }
    }
    fn scanning(&mut self, active: bool) {
        unsafe { sweep_led(active) }
    }
    fn draw_progress(&mut self, _: &mut AppState<POINTS>, from: u16, width: u16) {
        unsafe { lcd_progress(from, width) }
    }
    fn erase_progress(&mut self, _: &mut AppState<POINTS>, width: u16) {
        unsafe { lcd_progress_erase(width) }
    }
    fn poll_console(&mut self, app: &mut App) -> bool {
        unsafe { console_poll(core::ptr::from_mut(app).cast()) }
    }
    fn wait_for_interrupt(&mut self) {
        unsafe { wait_for_interrupt() }
    }
    fn idle(&mut self) {
        unsafe { system_idle() }
    }
}

impl Frontend<POINTS> for Board {
    fn run_console_commands(&mut self, app: &mut App) {
        unsafe { console_run(core::ptr::from_mut(app).cast()) }
    }
    fn ui_process(&mut self, app: &mut App) {
        unsafe { ui_process(core::ptr::from_mut(app).cast()) }
    }
    fn request_battery_redraw(&mut self, app: &mut App) {
        unsafe { request_battery_redraw(core::ptr::from_mut(app).cast()) }
    }
    fn draw_all(&mut self, app: &mut App) {
        unsafe { draw_all(core::ptr::from_mut(app).cast()) }
    }
    fn transform_domain(&mut self, app: &mut App, mask: u16) {
        // Safety: a probe; it is linked, never run.
        sweep::transform_domain(app, mask, unsafe { &mut *fft_scratch() })
    }
}

/// The body of the audio interrupt handler.
#[unsafe(no_mangle)]
pub extern "C" fn t06_audio_block(sums: &mut Sums, now: u32, block: &AudioBlock) -> bool {
    GATE.block(sums, now, block)
}

/// The start of `cmd_dump`, main.c:1396–1398.
#[unsafe(no_mangle)]
pub extern "C" fn t06_dump_start(now: u32, delay: u32, reset_at: u16, blocks: u16) {
    GATE.start_blocks(now, delay, reset_at, blocks)
}

export! {
    t06_sweep_mask(app) -> u16 { app.sweep_mask() }
    t06_sweep(app, break_on_operation: bool, mask: u16) -> bool {
        sweep::sweep(app, &mut Board, break_on_operation, mask)
    }
    t06_reacquire_sweep(app) { sweep::reacquire_sweep(app, &mut Board) }
    t06_prepare_touchstone_export(app, required: u8) -> u8 {
        sweep::prepare_touchstone_export(app, &mut Board, required) as u8
    }
    t06_scan(app, start: u32, stop: u32, points: u16, channels: u16, outmask: u16) {
        sweep::scan(app, &mut Board, Grid { start, stop, points }, channels, outmask);
    }
    t06_cal_collect(app, standard: Standard) { sweep::cal_collect(app, &mut Board, standard) }
    t06_loop_step(app) { sweep::loop_step(app, &mut Board) }
    t06_restore_domain_mode(app) { sweep::restore_domain_mode(app, &mut Board) }
    t06_remeasure_import_grid(app, frozen: bool) {
        sweep::remeasure_import_grid(app, &mut Board, frozen)
    }
}

// The settings. C counterparts: load_settings (inline in main), load_properties,
// restore_after_cal_read_error and update_backup_data of main.c, with
// config_recall, caldata_recall and get_properties of data_storage.c, which
// the Rust functions contain as vna_core::storage code.

unsafe extern "C" {
    fn flash_view(address: u32, len: usize) -> *const u8;
    fn plot_set_measure_mode(app: *mut core::ffi::c_void, mode: u8);
    fn board_start();
    fn rtc_set_backup(index: usize, word: u32);
}

impl SettingsHooks<POINTS> for Board {
    fn set_measure_mode(&mut self, app: &mut App, mode: u8) {
        unsafe { plot_set_measure_mode(core::ptr::from_mut(app).cast(), mode) }
    }
}

/// The board maps the saved-data region and checks the range.
impl Flash for Board {
    type Error = ();
    fn view(&self, address: u32, len: usize) -> Result<&[u8], ()> {
        let bytes = unsafe { flash_view(address, len) };
        if bytes.is_null() {
            return Err(());
        }
        Ok(unsafe { core::slice::from_raw_parts(bytes, len) })
    }
    fn erase_page(&mut self, _page_address: u32) -> Result<(), ()> {
        Err(())
    }
    fn program(&mut self, _address: u32, _halfwords: &[u16]) -> Result<(), ()> {
        Err(())
    }
}

type Slots = Storage<POINTS>;

export! {
    // The two parts as a board calls them, with its start-up work between.
    t06_load_settings(app, storage: &mut Slots, backup: &[u32; BACKUP_WORDS]) {
        let startup = app.load_config(storage, &Board, backup);
        unsafe { board_start() };
        app.load_slot(storage, &Board, startup, &mut Board)
    }
    t06_load_properties(app, storage: &mut Slots, slot: u16) -> bool {
        app.load_properties(storage, &Board, slot, &mut Board)
    }
    t06_restore_after_cal_read_error(app, storage: &mut Slots, display_domain: u8) -> bool {
        app.restore_after_cal_read_error(storage, &Board, display_domain, &mut Board)
    }
    // update_backup_data with its five register writes.
    t06_update_backup(app, last_slot: u16) {
        for (index, word) in app.backup_words(last_slot).iter().enumerate() {
            unsafe { rtc_set_backup(index, *word) }
        }
    }
}

#[panic_handler]
fn panic(_: &core::panic::PanicInfo<'_>) -> ! {
    loop {}
}
