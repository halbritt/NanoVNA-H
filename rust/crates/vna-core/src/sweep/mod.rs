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
//! * Console input is read at the service points only: each pass of the audio
//!   wait of [`sweep`], [`wait`] and the paused branch of [`loop_step`]. A
//!   command that needs the sweep thread in C (`CMD_WAIT_MUTEX`) runs in
//!   [`loop_step`] after the sweep returned, never inside it.
//! * No wait can lose an input. The audio wait sleeps only while blocks are
//!   pending; it ends at the next interrupt and after 1 ms at the latest, and a
//!   poll follows it. Every other wait is a thread sleep that ends on the
//!   kernel timer, followed by a poll (docs/rust-port/DECISION.md, "Waits" and
//!   "Idle wait").
//! * The sweep itself does not use the display/SD workspace. Its progress line
//!   is a display fill, so a caller that holds the SD card selected must not
//!   start a sweep; C has the same rule through `SWEEP_UI_BUSY` (main.c:3482).
//!   The time-domain transform does use the workspace, as its FFT scratch
//!   (main.c:478–482): [`Frontend::transform_domain`].

mod acquire;
mod domain;
mod process;

pub use acquire::{Accumulator, Acquisition};
pub use domain::{remeasure_import_grid, restore_domain_mode, transform_domain};

use crate::app::{
    AppState, BANDWIDTH_100, DmaRecovery, PlotHooks, capture, props_mode, redraw, sweep_mask,
    sweep_mode,
};
use crate::cal::{self, ErrorTerms, Sample, Standard, TERM_COUNT};

const MEASURE: u16 = sweep_mask::CH0_MEASURE | sweep_mask::CH1_MEASURE;
/// 48 sample frames at 192 kHz, measured by the 100 kHz board clock.
pub const H4_DMA_BUFFER_TICKS: u32 = 25;

/// Later C starts the deadline after settling, with time for every requested
/// buffer and another 20 ms for scheduling and delivery.
pub fn dma_deadline(now: u32, delay: u32, blocks: u16) -> u32 {
    now.wrapping_add(delay)
        .wrapping_add(u32::from(blocks) * H4_DMA_BUFFER_TICKS + 2000)
}

pub fn deadline_reached(now: u32, deadline: u32) -> bool {
    now.wrapping_sub(deadline) as i32 >= 0
}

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
    /// Only the H4 instrument adopts the later bounded acquisition path.
    const BOUND_DMA: bool = false;

    /// The gate that the audio interrupt feeds.
    fn acquisition(&self) -> &Acquisition<Self::Accumulator>;
    /// `chVTGetSystemTimeX`.
    fn now(&self) -> u32;
    /// `operation_requested != 0`, ui.c:66: the lever, the touch panel or a
    /// console command asks the sweep to stop. The test consumes nothing.
    fn operation_requested(&mut self) -> bool;
    /// A query waiting for a complete point does not repeat or discard that point.
    fn yield_after_point(&self) -> bool {
        false
    }

    /// `si5351_set_frequency(hz, power)`, si5351.c:532: the settle delay.
    fn set_frequency(&mut self, hz: u32, power: u8) -> u32;
    /// The synth or codec needs reinitialization before taking samples.
    fn rf_failed(&self) -> bool {
        false
    }
    /// `si5351_get_harmonic_lvl`, si5351.c:505.
    fn harmonic_level(&self, hz: u32) -> u32;
    /// `tlv320aic3204_select`: 0 is the reflection input, 1 the transmission input.
    fn select_channel(&mut self, channel: u8);
    /// The LED is on while scanning (`palClearPad(GPIOC, GPIOC_LED)`, main.c:1296
    /// and 1378). Turning it on also selects `LCD_SWEEP_LINE_COLOR` as the
    /// display background (main.c:1300), whether a line is drawn or not.
    fn scanning(&mut self, active: bool);
    /// `lcd_fill(OFFSETX + CELLOFFSETX + from, OFFSETY, width, 1)`, main.c:1366.
    fn draw_progress(&mut self, _: &mut AppState<POINTS>, from: u16, width: u16);
    /// Select `LCD_GRID_COLOR` as the background, then
    /// `lcd_fill(OFFSETX + CELLOFFSETX, OFFSETY, width, 1)`, main.c:1371.
    fn erase_progress(&mut self, _: &mut AppState<POINTS>, width: u16);
    /// Read and echo input at a sweep service point. The instrument adapter
    /// handles admitted touch and release here. Other recognized commands
    /// wait for the outer dispatcher or receive the current owner's busy reply.
    /// Implementations can also expose a concurrent console (the C oracle).
    ///
    /// Returns true while a command is stored.
    fn poll_console(&mut self, app: &mut AppState<POINTS>) -> bool;
    /// `__WFI` of `DSP_WAIT`, main.c:1223: stop until the next interrupt, and
    /// for 1 ms at the latest, with interrupts enabled
    /// (`SystemControl::wait_for_interrupt`). Only the audio wait calls it,
    /// after it found blocks pending. An implementation must return at every
    /// interrupt, and after 1 ms without one.
    ///
    /// The test and this call are not one masked step, as in C. A last block
    /// that completes between them does not end this wait; the next audio
    /// interrupt does. That interrupt comes once per block (250 us), whether
    /// or not an acquisition is pending (main.c:1194–1198), so an acquisition
    /// is seen complete at most one block late, as in C.
    ///
    /// The board must therefore keep the audio capture and its interrupt
    /// running from start-up on, as C does (`initI2S`, main.c:3680, with no
    /// stop). It must not stop them when [`Acquisition::pending`] reaches 0:
    /// not in the interrupt handler, not between the points of a sweep and
    /// not between sweeps. With the capture stopped there, the wait above
    /// would end only on its bound, up to 1 ms late.
    ///
    /// The F072 path retains C's original `DSP_WAIT` and services the console
    /// between waits. The bounded H4 path sleeps on a scheduler alarm.
    fn wait_for_interrupt(&mut self);
    fn sleep_dma_ticks(&mut self, _ticks: u32) {
        self.wait_for_interrupt();
    }
    /// The idle wait, `SystemControl::idle`: a thread sleep of `IDLE_WAIT`
    /// (1 ms). It ends on the kernel timer and never on an event, so it needs
    /// no interrupt and cannot lose one.
    fn idle(&mut self);
}

/// The wait of the core for everything but the audio wait: a thread sleep of
/// `IDLE_WAIT`, then the console service point. An input that arrives during
/// the sleep is latched in its queue and found by the poll.
///
/// Returns true while a console command is stored.
pub fn wait<const POINTS: usize, P: Instrument<POINTS>>(
    app: &mut AppState<POINTS>,
    port: &mut P,
) -> bool {
    port.idle();
    port.poll_console(app)
}

fn wait_acquisition<const POINTS: usize, P: Instrument<POINTS>>(
    app: &mut AppState<POINTS>,
    port: &mut P,
    deadline: u32,
    recovery_poll: bool,
) -> bool {
    loop {
        port.poll_console(app);
        if port.rf_failed() {
            port.acquisition().cancel_pending();
            return false;
        }
        if port.acquisition().pending() == 0 {
            return true;
        }
        if P::BOUND_DMA {
            let now = port.now();
            if deadline_reached(now, deadline) {
                return !port.acquisition().cancel_pending();
            }
            let remaining = deadline.wrapping_sub(now);
            if recovery_poll || remaining <= 100 {
                port.sleep_dma_ticks(remaining.min(H4_DMA_BUFFER_TICKS));
            } else {
                port.wait_for_interrupt();
            }
        } else {
            port.wait_for_interrupt();
        }
    }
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
/// Each stored value is the calibrated sample with the electrical delay of its
/// channel and, for S21, the offset, as the `APPLY_EDELAY_*` and
/// `APPLY_S21_OFFSET` bits of `mask` say.
pub fn sweep<const POINTS: usize, P: Instrument<POINTS>>(
    app: &mut AppState<POINTS>,
    port: &mut P,
    break_on_operation: bool,
    mask: u16,
) -> bool {
    sweep_with_wait(app, port, break_on_operation, mask, false)
}

fn sweep_with_wait<const POINTS: usize, P: Instrument<POINTS>>(
    app: &mut AppState<POINTS>,
    port: &mut P,
    break_on_operation: bool,
    mask: u16,
    recovery_poll: bool,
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
    // The error terms of an ideal instrument: reflection and transmission
    // tracking (`ETERM_ER` and `ETERM_ET`, nanovna.h:308–309) are 1. They are
    // replaced at each point, unless the calibration grid is invalid.
    let mut terms: ErrorTerms = [[0.0; 2]; TERM_COUNT];
    terms[2][0] = 1.0;
    terms[3][0] = 1.0;
    let calibrate = mask & sweep_mask::APPLY_CALIBRATION != 0;
    // Computed once (main.c:1297): an offset that a command changes during the
    // sweep takes effect at the next one. The delays are read at each point.
    let offset = process::offset_factor(app.props.transmission_offset);
    port.scanning(true);
    // The first acquisition waits longer, for stable power.
    let mut start_delay = P::SWEEP_START_DELAY;
    let mut delay = 0;
    let mut bar_start = 0;
    let mut acquisition_failed = false;
    'points: while app.sweep_point() < app.props.sweep_points {
        let point = app.sweep_point();
        let frequency = app.frequency(point);
        if mask & MEASURE != 0 {
            delay = port.set_frequency(frequency, app.props.power);
        }
        if port.rf_failed() {
            break;
        }
        for channel in 0..2 {
            if mask & (sweep_mask::CH0_MEASURE << channel) == 0 {
                continue;
            }
            port.select_channel(channel as u8);
            if port.rf_failed() {
                break 'points;
            }
            let bandwidth = app.config.bandwidth;
            let now = port.now();
            let settling = delay.wrapping_add(start_delay);
            port.acquisition().start(now, settling, bandwidth);
            delay = P::CHANNEL_CHANGE_DELAY;
            // The error terms are fetched while the input settles, once per point.
            if calibrate && (channel == 0 || mask & sweep_mask::CH0_MEASURE == 0) {
                if mask & sweep_mask::USE_INTERPOLATION != 0 {
                    // C has no grid check here (main.c:2206). With a point
                    // count that the arrays do not have it reads outside
                    // them; with reversed endpoints it takes the terms of
                    // the first or the last point for every frequency. Here
                    // an invalid grid reads nothing and the terms stay: the
                    // sweep is stored without correction. Returning the
                    // failure instead costs 80 bytes on thumbv6m.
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
            // `DSP_WAIT`, main.c:1223, with the console service point in each
            // pass. The order is poll, test, sleep. A command that runs in
            // the poll while the last block arrives is not followed by a
            // sleep. The last step before the loop ends is a poll, so the
            // request test below sees a command that came with the last block.
            let deadline = if P::BOUND_DMA {
                dma_deadline(now, settling, bandwidth.wrapping_add(2))
            } else {
                0
            };
            if !wait_acquisition(app, port, deadline, recovery_poll) {
                acquisition_failed = true;
                break 'points;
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
                // After both channels: the enhanced-response correction of S21
                // takes S11 without its delay (main.c:1344–1359).
                if mask & (sweep_mask::APPLY_EDELAY_S11 << channel) != 0 {
                    let turns = app.props.electrical_delay[channel] * frequency as f32;
                    process::delay(turns, &mut data[channel]);
                }
                if channel == 1 && mask & sweep_mask::APPLY_S21_OFFSET != 0 {
                    data[1] = [data[1][0] * offset, data[1][1] * offset];
                }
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
                port.draw_progress(app, bar_start as u16, (bar - bar_start) as u16);
                bar_start = bar;
            }
        }
        app.set_sweep_point(app.sweep_point().wrapping_add(1));
        if break_on_operation && port.yield_after_point() {
            break;
        }
    }
    if bar_start != 0 {
        port.erase_progress(app, bar_start as u16);
    }
    port.scanning(false);
    if acquisition_failed || port.rf_failed() {
        app.defer_grid(app.sweep_mode() & sweep_mode::SCAN_GRID != 0);
        return false;
    }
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
    /// As `Ready`. After the export, whatever its file calls returned, the
    /// caller restores the time-domain display with [`restore_domain_mode`] and
    /// asks for the plot redraw itself; the file-scope rule is on that function.
    RestoreTime,
    /// A frozen capture lacks a required channel. Nothing was measured.
    MissingChannel,
    /// The requested data is unavailable while the audio clock is being recovered.
    Unavailable,
}

/// `prepare_touchstone_export`, main.c:1547. `required_channels` are
/// [`capture::CH0`] and [`capture::CH1`] bits.
pub fn prepare_touchstone_export<const POINTS: usize, P: Instrument<POINTS>>(
    app: &mut AppState<POINTS>,
    port: &mut P,
    required_channels: u8,
) -> TouchstoneCapture {
    if app.trace_unavailable() {
        return TouchstoneCapture::Unavailable;
    }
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
        if app.acquisition_unavailable() {
            return TouchstoneCapture::Unavailable;
        }
        reacquire_sweep(app, port);
        if app.trace_unavailable() {
            return TouchstoneCapture::Unavailable;
        }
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
/// checked the range and the point count (main.c:1594–1604). Returns the mask
/// used for a completed scan, or zero if acquisition failed.
pub fn scan<const POINTS: usize, P: Instrument<POINTS>>(
    app: &mut AppState<POINTS>,
    port: &mut P,
    grid: cal::Grid,
    channels: u16,
    outmask: u16,
) -> u16 {
    if app.acquisition_unavailable() {
        return 0;
    }
    let mask = app.scan_mask(grid.start, grid.stop, grid.points, channels, outmask);
    app.enter_scan_grid(grid.start, grid.stop, grid.points);
    let complete = mask & MEASURE == 0 || sweep(app, port, false, mask);
    if complete {
        app.freeze_sweep_capture();
    }
    app.pause_sweep();
    if complete { mask } else { 0 }
}

/// `cal_collect`, main.c:2077: measure one calibration standard on the
/// configured grid with a bandwidth of 100 Hz or less and store it.
///
/// C writes the calibration grid, the status flags and the power before its
/// sweep and the data after it. Here `Properties::collect` writes them all
/// after the sweep; the power is the one from before the sweep, as in C. The
/// sweep does not read the grid or the status. Only a console command that
/// runs during this sweep and reads or saves the calibration state could see
/// the difference.
pub fn cal_collect<const POINTS: usize, P: Instrument<POINTS> + PlotHooks>(
    app: &mut AppState<POINTS>,
    port: &mut P,
    standard: Standard,
) {
    if app.acquisition_unavailable() {
        return;
    }
    app.restore_sweep_grid(port);
    let power = app.props.power;
    if !acquire_standard(app, port, standard) {
        return;
    }
    let channel = usize::from(standard as u8 >= Standard::Thru as u8);
    // The setters keep the sweep grid valid. With an invalid grid nothing of
    // the calibration changes.
    let grid = app.props.sweep();
    if app
        .props
        .collect(grid, standard, &app.measured[channel])
        .is_ok()
    {
        // A `power` command may have run during the sweep (main.c:2104).
        app.props.calibration_power = power;
    }
    // A calibration standard is not a measurement of the device under test.
    app.invalidate_sweep_capture();
    app.request_to_redraw(redraw::CAL_STATUS);
}

/// Acquire one uncorrected standard on the currently installed frequency grid.
pub fn acquire_standard<const POINTS: usize, P: Instrument<POINTS>>(
    app: &mut AppState<POINTS>,
    port: &mut P,
    standard: Standard,
) -> bool {
    let bandwidth = app.config.bandwidth;
    app.config.bandwidth = bandwidth.max(BANDWIDTH_100);
    let channel = usize::from(standard as u8 >= Standard::Thru as u8);
    let complete = sweep(app, port, false, sweep_mask::CH0_MEASURE << channel);
    app.config.bandwidth = bandwidth;
    complete
}

/// What the loop calls outside the sweep: the console (T07), the UI (T09) and
/// the plot (T08b).
pub trait Frontend<const POINTS: usize>: Instrument<POINTS> {
    /// A BREAK command already admitted by the console takes priority over DMA recovery.
    fn console_break_pending(&self) -> bool {
        false
    }

    /// A queued WAIT command that requested BREAK takes priority over a healthy sweep.
    fn console_wait_break_pending(&self) -> bool {
        false
    }

    fn recover_rf(&mut self, _app: &mut AppState<POINTS>) {}

    /// The safe point of the loop, main.c:300–307: run each command that the
    /// console queued for the sweep thread, and answer the console.
    fn run_console_commands(&mut self, app: &mut AppState<POINTS>);
    /// `ui_process`, ui.c. `SWEEP_UI_MODE` is set around the call.
    fn ui_process(&mut self, app: &mut AppState<POINTS>);
    /// `request_battery_redraw`, plot.c:1814.
    fn request_battery_redraw(&mut self, app: &mut AppState<POINTS>);
    /// `draw_all`, plot.c:1783.
    fn draw_all(&mut self, app: &mut AppState<POINTS>);
    /// Transform the channels of `mask` to the time domain: call
    /// [`transform_domain`] with the board's FFT scratch, `FFT_SIZE` values
    /// (256 on the H, 512 on the H4), lent from the display workspace for this
    /// call. [`loop_step`] and [`restore_domain_mode`] call it, on the main
    /// thread, when neither a display transfer nor a file holds the workspace.
    /// It must not skip the transform.
    fn transform_domain(&mut self, app: &mut AppState<POINTS>, mask: u16);
}

/// `thread1_loop_step`, main.c:286: one sweep or one wait, the queued console
/// commands, the UI, then the display of a completed sweep.
///
/// With no sweep due, C waits for one interrupt (main.c:293–295) and relies on
/// the audio interrupt to end the wait. Here the paused pass polls the
/// console. With no command stored and no operation requested it sleeps for
/// `IDLE_WAIT` and polls again. An input is therefore dispatched no later
/// than `IDLE_WAIT` plus one pass after it arrives, and the pass needs no
/// interrupt.
///
/// A single sweep is `sweep_mode::ONCE`: it runs while the sweep is paused and
/// a query that yields at a complete point retains the bit for the next pass.
/// A completed sweep is smoothed with the
/// smooth factor and, when the time domain is selected, transformed, before the
/// plot is redrawn (main.c:314–326).
pub fn loop_step<const POINTS: usize, P: Frontend<POINTS>>(
    app: &mut AppState<POINTS>,
    port: &mut P,
) {
    let mask = app.sweep_mask();
    if port.rf_failed() {
        port.poll_console(app);
        if !port.console_break_pending() {
            port.recover_rf(app);
        }
    } else if P::BOUND_DMA && app.acquisition_unavailable() {
        if !port.console_break_pending() {
            recover_dma(app, port);
        }
    } else if app.sweep_mode() & (sweep_mode::ENABLE | sweep_mode::ONCE) != 0 {
        if !port.console_wait_break_pending() {
            let complete = sweep(app, port, true, mask);
            if complete {
                app.set_capture_flags(app.capture_flags() | capture::PENDING_DISPLAY);
            }
            // A shell query temporarily yields a complete point even in a single
            // sweep. Preserve the remaining points until the next loop pass.
            if complete || !port.yield_after_point() {
                app.clear_sweep_mode(sweep_mode::ONCE);
            }
        }
    } else if !(port.poll_console(app) || port.operation_requested()) {
        wait(app, port);
    }
    port.run_console_commands(app);
    app.set_sweep_mode(sweep_mode::UI_MODE);
    port.ui_process(app);
    app.clear_sweep_mode(sweep_mode::UI_MODE | sweep_mode::REMOTE_MODAL);
    if app.capture_flags() & capture::PENDING_DISPLAY != 0 {
        app.set_capture_flags(app.capture_flags() & !capture::PENDING_DISPLAY);
        process::smooth(app, mask);
        if app.props.mode & props_mode::DOMAIN_MODE == props_mode::DOMAIN_TIME {
            port.transform_domain(app, mask);
        }
        app.request_to_redraw(redraw::PLOT);
    }
    port.request_battery_redraw(app);
    port.draw_all(app);
}

fn recover_dma<const POINTS: usize, P: Frontend<POINTS>>(app: &mut AppState<POINTS>, port: &mut P) {
    if !app.try_begin_measurement_io() {
        wait(app, port);
        return;
    }
    if !port.acquisition().take_idle_callback() {
        app.end_measurement_io();
        if !(port.poll_console(app) || port.operation_requested()) {
            wait(app, port);
        }
        return;
    }
    if app.dma_recovery() == DmaRecovery::Verify {
        let now = port.now();
        let bandwidth = app.config.bandwidth;
        port.acquisition().start(now, 0, bandwidth);
        if wait_acquisition(
            app,
            port,
            dma_deadline(now, 0, bandwidth.wrapping_add(2)),
            true,
        ) {
            app.dma_recovered();
        }
    } else {
        remeasure_import_grid(app, port, app.dma_recovery() == DmaRecovery::FrozenGrid);
    }
    app.end_measurement_io();
}
