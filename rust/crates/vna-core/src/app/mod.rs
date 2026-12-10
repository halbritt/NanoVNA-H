//! Application state shared by the sweep, the UI and the console.
//!
//! [`AppState`] owns what C keeps in `config`, `current_props`, `measured` and the
//! file-scope flags of main.c. Its methods mirror the C setters and getters and
//! name the C locator at the baseline `cb6427c`. Every method is synchronous: a
//! task holds `&mut AppState` only between two await points, so a setter is never
//! interleaved with the sweep in the middle of an update.
//!
//! State that an interrupt handler writes is not in `AppState`: see
//! [`OperationRequests`].

mod consts;
mod defaults;
mod settings;
mod stimulus;

pub use consts::*;
pub use defaults::{
    H_DEFAULT_CONFIG, H_TOUCH_CALIBRATION, H4_DEFAULT_CONFIG, H4_TOUCH_CALIBRATION, default_config,
};
pub use settings::{BACKUP_WORDS, SettingsHooks, StartupSlot};

use core::cell::Cell;

use critical_section::Mutex;

use crate::cal::Sample;
use crate::storage::{Config, H4_POINTS, Properties, Trace};

/// Which capture can be presented while H4 waits for the audio clock to recover.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
#[repr(u8)]
pub enum DmaRecovery {
    Idle,
    DisplayGrid,
    FrozenGrid,
    Verify,
}

/// Plot effects of a state change. The plot (T08b) implements this trait; the
/// methods are the C functions that the setters in main.c call directly.
pub trait PlotHooks {
    /// `update_grid`, plot.c:199: the frequency grid lines of the configured range.
    fn update_grid(&mut self, start: u32, stop: u32);
    /// `request_to_draw_marker`, plot.c:958: invalidate the marker cells at a
    /// point index on every enabled trace. Called before the marker moves.
    fn request_to_draw_marker(&mut self, traces: &[Trace; 4], index: u16);
    /// `trace_info_list[kind].refpos` and `.scale_unit`, plot.c:770, for a
    /// kind below [`TRACE_TYPE_COUNT`].
    fn trace_defaults(&self, kind: u8) -> (f32, f32);
}

/// `operation_requested`, ui.c:66. The button and touch interrupts, the console
/// and the UI raise bits of [`op`]; a running sweep that may be interrupted
/// stops at the next point while any bit is set (main.c:1360), and the UI takes
/// the bits when it serves them (ui.c:4070–4076).
pub struct OperationRequests(Mutex<Cell<u8>>);

impl OperationRequests {
    pub const fn new() -> Self {
        Self(Mutex::new(Cell::new(op::NONE)))
    }

    /// Callable from an interrupt handler.
    pub fn raise(&self, operations: u8) {
        critical_section::with(|cs| {
            let cell = self.0.borrow(cs);
            cell.set(cell.get() | operations);
        });
    }

    pub fn pending(&self) -> u8 {
        critical_section::with(|cs| self.0.borrow(cs).get())
    }

    /// Read and clear in one step, so a request raised by an interrupt during
    /// the read is not lost.
    pub fn take(&self) -> u8 {
        critical_section::with(|cs| self.0.borrow(cs).replace(op::NONE))
    }
}

impl Default for OperationRequests {
    fn default() -> Self {
        Self::new()
    }
}

/// One instance per instrument. `POINTS` is the board's `SWEEP_POINTS_MAX`
/// (101 or 401), as in [`crate::storage::Properties`].
#[repr(C)]
pub struct AppState<const POINTS: usize> {
    // The small state comes first and the properties header next: a Thumb load
    // reaches a byte within 31, a half word within 62 and a word within 124 bytes
    // of the state pointer without a literal.
    /// `sweep_mode`, main.c:124.
    sweep_mode: u8,
    /// `capture_flags`, main.c:152.
    capture: u8,
    /// `smooth_factor`, main.c:206.
    smooth_factor: u8,
    /// `measurement_io_active`, main.c:128.
    measurement_io: bool,
    /// `direct_command_active`, main.c:129.
    direct_command: bool,
    dma_recovery: DmaRecovery,
    /// `redraw_request`, plot.c:27.
    redraw: u16,
    /// `p_sweep`, main.c:147: the point at which an interrupted sweep continues.
    sweep_point: u16,
    /// `pre_scan_sweep_points`, main.c:145.
    pre_scan_points: u16,
    grid: stimulus::SweepGrid,
    /// The C `current_props` object, main.c:1001.
    pub props: Properties<POINTS>,
    /// The C `config` object, main.c:976.
    pub config: Config,
    /// The C `measured` array, main.c:154: S11 then S21.
    pub measured: [[Sample; POINTS]; 2],
}

// The retained C board support reads `config._vna_mode` (usbcfg.c:255) and
// `config._vbat_offset` (the ADC drivers) through the C symbol `config`. The
// board crate must place that symbol at `AppState::CONFIG_OFFSET`, so the
// field must have the layout of `config_t` (nanovna.h:1039–1057).
const _: () = {
    assert!(core::mem::size_of::<Config>() == 116);
    assert!(core::mem::offset_of!(Config, magic) == 0);
    assert!(core::mem::offset_of!(Config, mode) == 20);
    assert!(core::mem::offset_of!(Config, battery_offset) == 24);
    assert!(core::mem::offset_of!(Config, checksum) == 112);
};

impl<const POINTS: usize> AppState<POINTS> {
    /// Where the C symbol `config` lies in a state instance.
    pub const CONFIG_OFFSET: usize = core::mem::offset_of!(Self, config);

    /// Every byte zero, so a static instance needs no flash initializer. Call
    /// [`Self::init`] before use.
    pub const fn zeroed() -> Self {
        Self {
            config: Config::zeroed(),
            props: Properties::zeroed(),
            measured: [[[0.0; 2]; POINTS]; 2],
            grid: stimulus::SweepGrid::ZERO,
            redraw: 0,
            sweep_point: 0,
            pre_scan_points: 0,
            sweep_mode: 0,
            capture: 0,
            smooth_factor: 0,
            measurement_io: false,
            direct_command: false,
            dma_recovery: DmaRecovery::Idle,
        }
    }

    /// The C initializers that are not zero: `config` (main.c:976), `sweep_mode`
    /// (main.c:124) and `pre_scan_sweep_points` (main.c:145).
    pub fn init(&mut self, config: &Config) {
        self.config = *config;
        self.sweep_mode = sweep_mode::ENABLE;
        self.dma_recovery = DmaRecovery::Idle;
        self.pre_scan_points = POINTS_COUNT_DEFAULT;
    }

    /// `load_default_properties`, main.c:1037.
    pub fn load_default_properties(&mut self) {
        defaults::load_default_properties(&mut self.props);
    }

    /// `VNA_MODE(idx)`, nanovna.h:1421, with a bit number from [`vna_mode`].
    /// The word has 16 bits; a higher number reads as not set.
    pub fn vna_mode(&self, bit: u16) -> bool {
        bit < 16 && self.config.mode & (1 << bit) != 0
    }

    // Redraw requests.

    /// `request_to_redraw`, plot.c:1825.
    pub fn request_to_redraw(&mut self, mask: u16) {
        self.redraw |= mask;
    }

    pub fn redraw_requests(&self) -> u16 {
        self.redraw
    }

    /// `redraw_request &= ~mask`, plot.c:1651.
    pub fn clear_redraw_requests(&mut self, mask: u16) {
        self.redraw &= !mask;
    }

    /// Read the requests and reset them, as the end of `draw_all` does (plot.c:1811).
    pub fn take_redraw_requests(&mut self) -> u16 {
        core::mem::take(&mut self.redraw)
    }

    // Sweep mode and capture state.

    pub fn sweep_mode(&self) -> u8 {
        self.sweep_mode
    }

    /// `sweep_mode |= flags` for the bits of [`sweep_mode`].
    pub fn set_sweep_mode(&mut self, flags: u8) {
        self.sweep_mode |= flags;
    }

    /// `sweep_mode &= ~flags`.
    pub fn clear_sweep_mode(&mut self, flags: u8) {
        self.sweep_mode &= !flags;
    }

    /// `capture_flags`, main.c:152, with the bits of [`capture`].
    pub fn capture_flags(&self) -> u8 {
        self.capture
    }

    /// Only the sweep and the loop write the flags directly (main.c:1287, 1381 and 291).
    pub(crate) fn set_capture_flags(&mut self, flags: u8) {
        self.capture = flags;
    }

    /// `p_sweep`, main.c:147: the point that the sweep measures next. It stays
    /// when a sweep is interrupted, so the next call continues there.
    pub fn sweep_point(&self) -> u16 {
        self.sweep_point
    }

    pub(crate) fn set_sweep_point(&mut self, point: u16) {
        self.sweep_point = point;
    }

    /// `mark_imported_sweep`, main.c:394: an installed Touchstone file defines
    /// both channels on the active grid and is frozen.
    pub fn mark_imported_sweep(&mut self) {
        if self.dma_recovery() != DmaRecovery::Idle {
            self.dma_recovery = DmaRecovery::Verify;
        }
        self.capture = capture::FROZEN | capture::CH0 | capture::CH1;
        self.sweep_point = self.props.sweep_points;
    }

    /// `invalidate_sweep_capture`, main.c:402.
    pub fn invalidate_sweep_capture(&mut self) {
        if self.dma_recovery() != DmaRecovery::Idle {
            self.dma_recovery = DmaRecovery::DisplayGrid;
        }
        self.capture = 0;
        self.sweep_point = 0;
    }

    /// `capture_flags |= CAPTURE_FROZEN`, main.c:1570 and 1642: keep a host scan
    /// or an imported file for export. A frequency-only scan freezes a grid with
    /// no defined channel.
    pub fn freeze_sweep_capture(&mut self) {
        self.capture |= capture::FROZEN;
    }

    /// `sweep_capture_is_frozen`, main.c:1561.
    pub fn sweep_capture_is_frozen(&self) -> bool {
        self.capture & capture::FROZEN != 0 || self.dma_recovery() == DmaRecovery::FrozenGrid
    }

    pub fn dma_recovery(&self) -> DmaRecovery {
        if POINTS == H4_POINTS {
            self.dma_recovery
        } else {
            DmaRecovery::Idle
        }
    }

    pub fn trace_unavailable(&self) -> bool {
        matches!(
            self.dma_recovery(),
            DmaRecovery::DisplayGrid | DmaRecovery::FrozenGrid
        )
    }

    pub fn acquisition_unavailable(&self) -> bool {
        self.dma_recovery() != DmaRecovery::Idle
    }

    pub(crate) fn defer_grid(&mut self, frozen: bool) {
        self.capture = 0;
        self.sweep_point = 0;
        self.dma_recovery = if frozen {
            DmaRecovery::FrozenGrid
        } else {
            DmaRecovery::DisplayGrid
        };
        self.request_to_redraw(redraw::AREA | redraw::PLOT);
    }

    /// Block measurements until the RF devices and their DMA clock have recovered.
    pub fn prepare_rf_recovery(&mut self) {
        if self.dma_recovery() == DmaRecovery::Idle {
            if self.sweep_mode & sweep_mode::ENABLE == 0 || self.sweep_capture_is_frozen() {
                self.dma_recovery = DmaRecovery::Verify;
                self.request_to_redraw(redraw::AREA | redraw::PLOT);
            } else {
                self.defer_grid(false);
            }
        }
    }

    /// A failed auxiliary acquisition leaves a previously complete frame intact.
    pub fn dma_capture_timed_out(&mut self) {
        if POINTS == H4_POINTS {
            if self.capture & (capture::CH0 | capture::CH1) != 0 {
                self.dma_recovery = DmaRecovery::Verify;
            } else {
                self.defer_grid(self.sweep_mode & sweep_mode::SCAN_GRID != 0);
            }
        }
    }

    pub(crate) fn dma_recovered(&mut self) {
        self.dma_recovery = DmaRecovery::Idle;
    }

    pub(crate) fn resume_dma_grid(&mut self) {
        if self.dma_recovery() == DmaRecovery::Verify {
            self.defer_grid(false);
        }
    }

    // The measurement-IO guard (WI-12, main.c:126–143 and 3478–3501).

    /// `try_begin_measurement_io`, main.c:131. An SD reader or writer of the
    /// measurement takes the guard; it is refused while a console command runs
    /// directly.
    #[must_use]
    pub fn try_begin_measurement_io(&mut self) -> bool {
        let available = !self.measurement_io && !self.direct_command;
        if available {
            self.measurement_io = true;
        }
        available
    }

    /// `end_measurement_io`, main.c:139.
    pub fn end_measurement_io(&mut self) {
        self.measurement_io = false;
    }

    /// The console answers busy to every command while this is true (main.c:3482).
    pub fn measurement_io_active(&self) -> bool {
        self.measurement_io
    }

    /// `direct_command_active`, main.c:3492 and 3500: set around a command that
    /// the console runs itself, without the sweep/UI owner.
    pub fn set_direct_command_active(&mut self, active: bool) {
        self.direct_command = active;
    }

    pub fn direct_command_active(&self) -> bool {
        self.direct_command
    }

    // Acquisition settings.

    /// `set_bandwidth`, main.c:1431.
    pub fn set_bandwidth(&mut self, count: u16) {
        self.config.bandwidth = count & 0x1ff;
        self.request_to_redraw(redraw::BACKUP | redraw::FREQUENCY);
    }

    /// `set_power`, main.c:757. Returns the drive strength that the caller must
    /// give to the synthesizer now (`si5351_set_power`): C does this only while
    /// the sweep is paused, for generation in CW mode.
    #[must_use]
    pub fn set_power(&mut self, value: u8) -> Option<u8> {
        self.request_to_redraw(redraw::CAL_STATUS);
        let value = if value > DRIVE_STRENGTH_8MA {
            DRIVE_STRENGTH_AUTO
        } else {
            value
        };
        if self.props.power == value {
            return None;
        }
        self.props.power = value;
        (self.sweep_mode & sweep_mode::ENABLE == 0).then_some(value)
    }

    /// `set_smooth_factor`, main.c:207.
    pub fn set_smooth_factor(&mut self, factor: u8) {
        self.smooth_factor = factor.min(8);
        self.request_to_redraw(redraw::CAL_STATUS);
    }

    /// `get_smooth_factor`, main.c:213.
    pub fn smooth_factor(&self) -> u8 {
        self.smooth_factor
    }

    // Traces. A trace number outside 0..4 is out of bounds in C; it is ignored here.

    /// `set_trace_type`, main.c:2347. C indexes `trace_info_list` with the type
    /// and has no check; a type of [`TRACE_TYPE_COUNT`] or more is ignored here.
    pub fn set_trace_type(&mut self, plot: &impl PlotHooks, trace: usize, kind: u8, channel: u8) {
        let Some(slot) = self.props.traces.get(trace) else {
            return;
        };
        if kind >= TRACE_TYPE_COUNT {
            return;
        }
        if slot.kind != kind {
            self.props.traces[trace].kind = kind;
            let (refpos, scale) = plot.trace_defaults(kind);
            self.set_trace_refpos(trace, refpos);
            self.set_trace_scale(trace, scale);
            self.request_to_redraw(redraw::AREA | redraw::PLOT | redraw::BACKUP);
        }
        self.set_trace_channel(trace, channel);
    }

    /// `set_trace_channel`, main.c:2363.
    pub fn set_trace_channel(&mut self, trace: usize, channel: u8) {
        let channel = channel & 1;
        if let Some(slot) = self.props.traces.get_mut(trace)
            && slot.channel != channel
        {
            slot.channel = channel;
            self.request_to_redraw(redraw::MARKER | redraw::PLOT);
        }
    }

    /// `set_active_trace`, main.c:2372.
    pub fn set_active_trace(&mut self, trace: i8) {
        if self.props.current_trace != trace {
            self.props.current_trace = trace;
            self.request_to_redraw(redraw::MARKER | redraw::GRID_VALUE);
        }
    }

    /// `set_trace_scale`, main.c:2378.
    pub fn set_trace_scale(&mut self, trace: usize, scale: f32) {
        if let Some(slot) = self.props.traces.get_mut(trace)
            && slot.scale != scale
        {
            slot.scale = scale;
            self.request_to_redraw(redraw::MARKER | redraw::GRID_VALUE | redraw::PLOT);
        }
    }

    /// `set_trace_refpos`, main.c:2386.
    pub fn set_trace_refpos(&mut self, trace: usize, refpos: f32) {
        if let Some(slot) = self.props.traces.get_mut(trace)
            && slot.reference_position != refpos
        {
            slot.reference_position = refpos;
            self.request_to_redraw(redraw::REFERENCE | redraw::GRID_VALUE | redraw::PLOT);
        }
    }

    /// `set_trace_enable`, main.c:2394.
    pub fn set_trace_enable(&mut self, trace: usize, enable: bool) {
        let Some(slot) = self.props.traces.get_mut(trace) else {
            return;
        };
        slot.enabled = enable as u8;
        self.props.current_trace = if enable { trace as i8 } else { TRACE_INVALID };
        if !enable && let Some(first) = self.props.traces.iter().position(|t| t.enabled != 0) {
            self.set_active_trace(first as i8);
        }
        self.request_to_redraw(redraw::AREA);
    }

    /// `set_electrical_delay`, main.c:2405. Channel 0 is S11, channel 1 is S21.
    pub fn set_electrical_delay(&mut self, channel: usize, seconds: f32) {
        if let Some(delay) = self.props.electrical_delay.get_mut(channel)
            && *delay != seconds
        {
            *delay = seconds;
            self.request_to_redraw(redraw::MARKER);
        }
    }

    /// `get_electrical_delay`, main.c:2412: the delay of the active trace's channel.
    pub fn electrical_delay(&self) -> f32 {
        let props = &self.props;
        props
            .traces
            .get(props.current_trace as usize)
            .and_then(|trace| props.electrical_delay.get(usize::from(trace.channel)))
            .copied()
            .unwrap_or(0.0)
    }

    /// `set_s21_offset`, main.c:2419.
    pub fn set_s21_offset(&mut self, offset: f32) {
        if self.props.transmission_offset != offset {
            self.props.transmission_offset = offset;
            self.request_to_redraw(redraw::MARKER);
        }
    }

    /// `get_bandwidth_frequency`, main.c:1436.
    pub const fn bandwidth_frequency(count: u16) -> u32 {
        MEASURES_PER_SECOND / (count as u32 + 1)
    }
}
