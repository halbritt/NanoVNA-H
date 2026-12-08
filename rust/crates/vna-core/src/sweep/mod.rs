//! The measurement sweep and the sweep/UI loop (main.c:286–332, 1187–1383,
//! 1534–1574, 1606–1643 and 2077–2149).
//!
//! All of this runs on the one firmware thread, as the C sweep thread does.
//! Calls block. [`AppState`] has one owner, which lends it to each function.
//!
//! Ownership rules of the C baseline, as this module keeps them:
//!
//! * A sweep that the loop starts stops at the next point when an operation is
//!   requested (`operation_requested`, main.c:1360) and continues from that
//!   point later. A sweep for a host scan, an export or a calibration standard
//!   runs to its end (`break_on_operation` false).
//! * `capture_flags` say what `measured` holds: the channels of the last
//!   complete sweep, and `FROZEN` for a host scan grid or an imported file.
//!   Starting a sweep clears them. A frozen capture is exported as it is and is
//!   never measured again without the user's request (main.c:1547–1574).
//! * Every sleep goes through [`wait`], which is where console input is read.
//!   A command that needs the sweep thread in C (`CMD_WAIT_MUTEX`) runs in
//!   [`loop_step`] after the sweep returned, never inside it.
//! * The sweep itself does not use the display/SD workspace. Its progress line
//!   is a display fill, so a caller that holds the SD card selected must not
//!   start a sweep; C has the same rule through `SWEEP_UI_BUSY` (main.c:3482).

mod acquire;

pub use acquire::{Accumulator, Acquisition};

use crate::app::{
    AppState, BANDWIDTH_100, PlotHooks, capture, props_mode, redraw, sweep_mask, sweep_mode,
};
use crate::cal::{self, ErrorTerms, Sample, Standard, TERM_COUNT};

const MEASURE: u16 = sweep_mask::CH0_MEASURE | sweep_mask::CH1_MEASURE;

/// What the sweep needs outside the application state: the synthesizer and
/// codec drivers (T10), the board and the console input. One implementation per
/// image; times and delays are system ticks (10 us, `CH_CFG_ST_FREQUENCY`).
pub trait Instrument<const POINTS: usize> {
    type Accumulator: Accumulator;
    /// `DELAY_SWEEP_START`, nanovna.h:440 and 450: 200 ticks on F303, 50 on F072.
    const SWEEP_START_DELAY: u32;
    /// `DELAY_CHANNEL_CHANGE`, nanovna.h:439 and 449: 20 ticks.
    const CHANNEL_CHANGE_DELAY: u32;
    /// `WIDTH`, nanovna.h:558 and 613: 300 or 455 pixels.
    const PLOT_WIDTH: u16;

    /// The gate that the audio interrupt feeds.
    fn acquisition(&self) -> &Acquisition<Self::Accumulator>;
    /// `chVTGetSystemTimeX`.
    fn now(&self) -> u32;
    /// `operation_requested != 0`, ui.c:66: the lever, the touch panel or a
    /// console command asks the sweep to stop. The test consumes nothing.
    fn operation_requested(&mut self) -> bool;
    /// `si5351_set_frequency(hz, power)`, si5351.c:532: the settle delay.
    fn set_frequency(&mut self, hz: u32, power: u8) -> u32;
    /// `si5351_get_harmonic_lvl`, si5351.c:505.
    fn harmonic_level(&self, hz: u32) -> u32;
    /// `tlv320aic3204_select`: 0 is the reflection input, 1 the transmission input.
    fn select_channel(&mut self, channel: u8);
    /// The LED is on while scanning (`palClearPad(GPIOC, GPIOC_LED)`, main.c:1296
    /// and 1378). Turning it on also selects `LCD_SWEEP_LINE_COLOR` as the
    /// display background (main.c:1300), whether a line is drawn or not.
    fn scanning(&mut self, active: bool);
    /// `lcd_fill(OFFSETX + CELLOFFSETX + from, OFFSETY, width, 1)`, main.c:1366.
    fn draw_progress(&mut self, from: u16, width: u16);
    /// Select `LCD_GRID_COLOR` as the background, then
    /// `lcd_fill(OFFSETX + CELLOFFSETX, OFFSETY, width, 1)`, main.c:1371.
    fn erase_progress(&mut self, width: u16);
    /// Service the console without blocking: line assembly and echo. It does
    /// nothing while a console command is stored or executing. See [`wait`].
    fn poll_console(&mut self, app: &mut AppState<POINTS>);
    /// `__WFI`: sleep until the next interrupt.
    fn wait_for_interrupt(&mut self);
}

/// The one wait of the core. C sleeps in `__WFI` and its console thread reads
/// the input meanwhile; here the same thread reads the input first.
///
/// The console gets the state. It may run a command that C runs in the console
/// thread at once (one without `CMD_WAIT_MUTEX`, main.c:3497), so a caller must
/// read again whatever it took from the state before the wait. A command that
/// C queues for the sweep thread must wait for [`Frontend::run_console_commands`].
pub fn wait<const POINTS: usize, P: Instrument<POINTS>>(app: &mut AppState<POINTS>, port: &mut P) {
    port.poll_console(app);
    port.wait_for_interrupt();
}

impl<const POINTS: usize> AppState<POINTS> {
    /// `get_sweep_mask`, main.c:1234. `plot_get_measure_channels` (plot.c:1165)
    /// only names the two channels, which are always measured, so it adds nothing.
    /// Renormalization (`__VNA_Z_RENORMALIZATION__`) is in neither build.
    pub fn sweep_mask(&self) -> u16 {
        let props = &self.props;
        let mut mask = MEASURE;
        if props.calibration_status & cal::APPLY != 0 {
            mask |= sweep_mask::APPLY_CALIBRATION;
        }
        if props.calibration_status & cal::INTERPOLATED != 0 {
            mask |= sweep_mask::USE_INTERPOLATION;
        }
        if props.electrical_delay[0] != 0.0 {
            mask |= sweep_mask::APPLY_EDELAY_S11;
        }
        if props.electrical_delay[1] != 0.0 {
            mask |= sweep_mask::APPLY_EDELAY_S21;
        }
        if props.transmission_offset != 0.0 {
            mask |= sweep_mask::APPLY_S21_OFFSET;
        }
        mask
    }

    /// The mask of `reacquire_sweep`, main.c:1536–1543. `CALSTAT_INTERPOLATED`
    /// describes the configured grid; a host scan grid is compared directly.
    pub fn reacquire_mask(&self) -> u16 {
        let mut mask = self.sweep_mask();
        if self.sweep_mode() & sweep_mode::SCAN_GRID != 0 {
            mask &= !sweep_mask::USE_INTERPOLATION;
            let points = self.props.sweep_points;
            let last = self.frequency(points.wrapping_sub(1));
            if self.need_interpolate(self.frequency(0), last, points) {
                mask |= sweep_mask::USE_INTERPOLATION;
            }
        }
        mask
    }

    /// The sweep mask of `cmd_scan`, main.c:1620–1632. `channels` is
    /// `(outmask >> 1) & 3`, or both channels when the command has no outmask;
    /// `outmask` is then 0.
    pub fn scan_mask(
        &self,
        start: u32,
        stop: u32,
        points: u16,
        channels: u16,
        outmask: u16,
    ) -> u16 {
        let props = &self.props;
        let mut mask = channels & MEASURE;
        if props.calibration_status & cal::APPLY != 0 && outmask & scan::NO_CALIBRATION == 0 {
            mask |= sweep_mask::APPLY_CALIBRATION;
            // The enhanced-response correction of S21 needs the corrected S11.
            if mask & sweep_mask::CH1_MEASURE != 0
                && props.calibration_status & cal::ENHANCED_RESPONSE != 0
            {
                mask |= sweep_mask::CH0_MEASURE;
            }
        }
        if outmask & scan::NO_EDELAY == 0 {
            if props.electrical_delay[0] != 0.0 {
                mask |= sweep_mask::APPLY_EDELAY_S11;
            }
            if props.electrical_delay[1] != 0.0 {
                mask |= sweep_mask::APPLY_EDELAY_S21;
            }
        }
        if props.transmission_offset != 0.0 && outmask & scan::NO_S21OFFS == 0 {
            mask |= sweep_mask::APPLY_S21_OFFSET;
        }
        if self.need_interpolate(start, stop, points) {
            mask |= sweep_mask::USE_INTERPOLATION;
        }
        mask
    }
}

/// The `outmask` argument of the `scan` command, main.c:1576–1582.
pub mod scan {
    pub const OUT_FREQ: u16 = 1 << 0;
    pub const OUT_DATA0: u16 = 1 << 1;
    pub const OUT_DATA1: u16 = 1 << 2;
    pub const NO_CALIBRATION: u16 = 1 << 3;
    pub const NO_EDELAY: u16 = 1 << 4;
    pub const NO_S21OFFS: u16 = 1 << 5;
    pub const BINARY: u16 = 1 << 7;
}

/// `sweep`, main.c:1285. Measures from the resume point to the last point and
/// returns true when the sweep is complete. With `break_on_operation` it stops
/// after the current point when an operation is requested and keeps the point
/// for the next call.
///
/// Electrical delay and the S21 offset (the `APPLY_EDELAY_*` and
/// `APPLY_S21_OFFSET` bits) are not applied yet: they need `vna_core::math`.
pub fn sweep<const POINTS: usize, P: Instrument<POINTS>>(
    app: &mut AppState<POINTS>,
    port: &mut P,
    break_on_operation: bool,
    mask: u16,
) -> bool {
    app.set_capture_flags(0);
    if app.sweep_point() >= app.props.sweep_points || !break_on_operation {
        app.set_sweep_point(0);
    }
    if break_on_operation && mask == 0 {
        return false;
    }
    // A channel that is not measured stays zero, also as the S11 input of the
    // enhanced-response correction.
    let mut data: [Sample; 2] = [[0.0; 2]; 2];
    let mut terms: ErrorTerms = [[0.0; 2]; TERM_COUNT];
    let calibrate = mask & sweep_mask::APPLY_CALIBRATION != 0;
    port.scanning(true);
    // The first acquisition waits longer, for stable power.
    let mut start_delay = P::SWEEP_START_DELAY;
    let mut delay = 0;
    let mut bar_start = 0;
    while app.sweep_point() < app.props.sweep_points {
        let point = app.sweep_point();
        let frequency = app.frequency(point);
        if mask & MEASURE != 0 {
            delay = port.set_frequency(frequency, app.props.power);
        }
        for channel in 0..2 {
            if mask & (sweep_mask::CH0_MEASURE << channel) == 0 {
                continue;
            }
            port.select_channel(channel as u8);
            let bandwidth = app.config.bandwidth;
            port.acquisition()
                .start(port.now(), delay.wrapping_add(start_delay), bandwidth);
            delay = P::CHANNEL_CHANGE_DELAY;
            // The error terms are fetched while the input settles, once per point.
            if calibrate && (channel == 0 || mask & sweep_mask::CH0_MEASURE == 0) {
                if mask & sweep_mask::USE_INTERPOLATION != 0 {
                    // C has no grid check here. With an invalid calibration
                    // grid it reads outside the arrays; here the terms of the
                    // point before stay.
                    let level = |hz| port.harmonic_level(hz);
                    let _ = app.props.interpolate(frequency, &level, &mut terms);
                } else {
                    // `cal_interpolate` with an index, main.c:2209: the point
                    // of the arrays, also past the calibration points.
                    for (term, row) in terms.iter_mut().zip(&app.props.calibration_data) {
                        if let Some(value) = row.get(usize::from(point)) {
                            *term = *value;
                        }
                    }
                }
            }
            while port.acquisition().pending() != 0 {
                wait(app, port);
            }
            let mut sample = port.acquisition().gamma();
            if calibrate {
                sample = if channel == 0 {
                    cal::correct_reflection(sample, &terms)
                } else {
                    let enhanced = app.props.calibration_status & cal::ENHANCED_RESPONSE != 0;
                    cal::correct_transmission(sample, &terms, enhanced.then_some(data[0]))
                };
            }
            data[channel] = sample;
        }
        // C reads `p_sweep` again here (main.c:1340): a console command may have
        // reset it during a wait. A point past the arrays is measured but not stored.
        let index = usize::from(app.sweep_point());
        // The index form is 20 to 32 bytes smaller on thumbv6m than iterators;
        // both arrays have two rows, so there is no bounds check.
        #[allow(clippy::needless_range_loop)]
        for channel in 0..2 {
            if mask & (sweep_mask::CH0_MEASURE << channel) != 0
                && let Some(slot) = app.measured[channel].get_mut(index)
            {
                *slot = data[channel];
            }
        }
        if break_on_operation && port.operation_requested() {
            break;
        }
        start_delay = 0;
        // Display traffic disturbs the measurement, so the line is drawn only for slow sweeps.
        let points = app.props.sweep_points;
        if app.config.bandwidth >= BANDWIDTH_100 && points > 1 {
            let bar =
                u32::from(app.sweep_point()) * u32::from(P::PLOT_WIDTH) / u32::from(points - 1);
            if bar > bar_start {
                port.draw_progress(bar_start as u16, (bar - bar_start) as u16);
                bar_start = bar;
            }
        }
        app.set_sweep_point(app.sweep_point().wrapping_add(1));
    }
    if bar_start != 0 {
        port.erase_progress(bar_start as u16);
    }
    port.scanning(false);
    if app.sweep_point() != app.props.sweep_points {
        return false;
    }
    app.set_capture_flags((mask & MEASURE) as u8);
    true
}

/// `reacquire_sweep`, main.c:1534: measure both channels on the active grid
/// from the first point, without interruption.
pub fn reacquire_sweep<const POINTS: usize, P: Instrument<POINTS>>(
    app: &mut AppState<POINTS>,
    port: &mut P,
) {
    let mask = app.reacquire_mask();
    sweep(app, port, false, mask);
}

/// `touchstone_capture_t`, nanovna.h:1487.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
#[repr(u8)]
pub enum TouchstoneCapture {
    /// `measured` holds the required channels in the frequency domain.
    Ready,
    /// As `Ready`; the caller restores the time-domain display after the export.
    RestoreTime,
    /// A frozen capture lacks a required channel. Nothing was measured.
    MissingChannel,
}

/// `prepare_touchstone_export`, main.c:1547. `required_channels` are
/// [`capture::CH0`] and [`capture::CH1`] bits.
pub fn prepare_touchstone_export<const POINTS: usize, P: Instrument<POINTS>>(
    app: &mut AppState<POINTS>,
    port: &mut P,
    required_channels: u8,
) -> TouchstoneCapture {
    let flags = app.capture_flags();
    let has_channels = flags & required_channels == required_channels;
    if flags & capture::FROZEN != 0 {
        return if has_channels {
            TouchstoneCapture::Ready
        } else {
            TouchstoneCapture::MissingChannel
        };
    }
    let time_domain = app.props.mode & props_mode::DOMAIN_MODE == props_mode::DOMAIN_TIME;
    if time_domain || !has_channels {
        reacquire_sweep(app, port);
    }
    if time_domain {
        TouchstoneCapture::RestoreTime
    } else {
        TouchstoneCapture::Ready
    }
}

/// The measurement of `cmd_scan`, main.c:1620–1643: install the temporary
/// grid, measure it without interruption, freeze the capture and pause.
/// `channels` and `outmask` are as in [`AppState::scan_mask`]. The caller has
/// checked the range and the point count (main.c:1594–1604).
pub fn scan<const POINTS: usize, P: Instrument<POINTS>>(
    app: &mut AppState<POINTS>,
    port: &mut P,
    grid: cal::Grid,
    channels: u16,
    outmask: u16,
) {
    let mask = app.scan_mask(grid.start, grid.stop, grid.points, channels, outmask);
    app.enter_scan_grid(grid.start, grid.stop, grid.points);
    if mask & MEASURE != 0 {
        sweep(app, port, false, mask);
    }
    app.freeze_sweep_capture();
    app.pause_sweep();
}

/// `cal_collect`, main.c:2077: measure one calibration standard on the
/// configured grid with a bandwidth of 100 Hz or less and store it.
///
/// C writes the calibration grid, the status flags and the power before its
/// sweep and the data after it. Here `Properties::collect` writes them all
/// after the sweep; the power is the one from before the sweep, as in C. The
/// sweep does not read the grid or the status. Only a console command that
/// runs during this sweep and reads the calibration status could see the
/// difference.
pub fn cal_collect<const POINTS: usize, P: Instrument<POINTS> + PlotHooks>(
    app: &mut AppState<POINTS>,
    port: &mut P,
    standard: Standard,
) {
    app.restore_sweep_grid(port);
    let bandwidth = app.config.bandwidth;
    if bandwidth < BANDWIDTH_100 {
        app.config.bandwidth = BANDWIDTH_100;
    }
    // Load, open and short are reflection standards; thru and isolation use the transmission input.
    let channel = usize::from(standard as u8 >= Standard::Thru as u8);
    let power = app.props.power;
    sweep(app, port, false, sweep_mask::CH0_MEASURE << channel);
    // The setters keep the sweep grid valid, so the collection cannot fail.
    let _ = app
        .props
        .collect(app.props.sweep(), standard, &app.measured[channel]);
    // A `power` command may have run during the sweep (main.c:2104).
    app.props.calibration_power = power;
    // A calibration standard is not a measurement of the device under test.
    app.invalidate_sweep_capture();
    app.config.bandwidth = bandwidth;
    app.request_to_redraw(redraw::CAL_STATUS);
}

/// What the loop calls outside the sweep: the console (T07), the UI (T09) and
/// the plot (T08b).
pub trait Frontend<const POINTS: usize>: Instrument<POINTS> {
    /// The safe point of the loop, main.c:300–307: run each command that the
    /// console queued for the sweep thread, and answer the console.
    fn run_console_commands(&mut self, app: &mut AppState<POINTS>);
    /// `ui_process`, ui.c. `SWEEP_UI_MODE` is set around the call.
    fn ui_process(&mut self, app: &mut AppState<POINTS>);
    /// `request_battery_redraw`, plot.c:1814.
    fn request_battery_redraw(&mut self, app: &mut AppState<POINTS>);
    /// `draw_all`, plot.c:1783.
    fn draw_all(&mut self, app: &mut AppState<POINTS>);
}

/// `thread1_loop_step`, main.c:286: one sweep or one wait, the queued console
/// commands, the UI, then the display of a completed sweep.
///
/// A single sweep is `sweep_mode::ONCE`: it runs while the sweep is paused and
/// the bit is cleared after one call. Smoothing and the time-domain transform
/// of a completed sweep (main.c:316–323) are not here yet: they need
/// `vna_core::math`.
pub fn loop_step<const POINTS: usize, P: Frontend<POINTS>>(
    app: &mut AppState<POINTS>,
    port: &mut P,
) {
    let mask = app.sweep_mask();
    if app.sweep_mode() & (sweep_mode::ENABLE | sweep_mode::ONCE) != 0 {
        if sweep(app, port, true, mask) {
            app.set_capture_flags(app.capture_flags() | capture::PENDING_DISPLAY);
        }
        app.clear_sweep_mode(sweep_mode::ONCE);
    } else {
        wait(app, port);
    }
    port.run_console_commands(app);
    app.set_sweep_mode(sweep_mode::UI_MODE);
    port.ui_process(app);
    app.clear_sweep_mode(sweep_mode::UI_MODE | sweep_mode::REMOTE_MODAL);
    if app.capture_flags() & capture::PENDING_DISPLAY != 0 {
        app.set_capture_flags(app.capture_flags() & !capture::PENDING_DISPLAY);
        app.request_to_redraw(redraw::PLOT);
    }
    port.request_battery_redraw(app);
    port.draw_all(app);
}
