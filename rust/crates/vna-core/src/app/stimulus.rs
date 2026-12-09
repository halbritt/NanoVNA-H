//! Sweep range, the active frequency grid and marker positions (main.c:355–406, 1461–1821).

use super::consts::*;
use super::{AppState, PlotHooks};
use crate::cal::Grid;

/// The active linear grid: `_f_start`, `_f_delta`, `_f_error` and `_f_points`
/// (main.c:1505–1508). `steps` is the C `_f_points`: one less than the point
/// count, or 1 for a single point.
#[derive(Clone, Copy)]
pub(super) struct SweepGrid {
    start: u32,
    delta: u32,
    error: u32,
    steps: u16,
}

impl SweepGrid {
    pub(super) const ZERO: Self = Self {
        start: 0,
        delta: 0,
        error: 0,
        steps: 0,
    };
}

impl<const POINTS: usize> AppState<POINTS> {
    /// `set_frequencies`, main.c:1510. Installs a grid without touching the
    /// configured range; the host scan uses it directly (main.c:1639).
    pub fn set_frequencies(&mut self, start: u32, stop: u32, points: u16) {
        self.invalidate_sweep_capture();
        let (steps, delta, error) = match points.checked_sub(1) {
            Some(steps @ 1..) => {
                let span = stop.wrapping_sub(start);
                let steps32 = u32::from(steps);
                (steps, span / steps32, span % steps32)
            }
            _ => (1, 0, 0),
        };
        self.grid = SweepGrid {
            start,
            delta,
            error,
            steps,
        };
    }

    /// `getFrequency`, main.c:1526, in the C unsigned arithmetic. Before the
    /// first `set_frequencies` C divides by zero; this returns 0.
    pub fn frequency(&self, index: u16) -> u32 {
        let grid = &self.grid;
        let index = u32::from(index);
        let steps = u32::from(grid.steps);
        let rounding = (steps / 2).wrapping_add(grid.error.wrapping_mul(index));
        grid.start
            .wrapping_add(grid.delta.wrapping_mul(index))
            .wrapping_add(rounding.checked_div(steps).unwrap_or(0))
    }

    /// `getFrequencyStep`, main.c:1527.
    pub fn frequency_step(&self) -> u32 {
        self.grid.delta
    }

    /// `get_sweep_frequency`, nanovna.h:1431. `Step` and `Var` have no case in C and return 0.
    pub fn sweep_frequency(&self, kind: Stimulus) -> u32 {
        let Grid { start, stop, .. } = self.props.sweep();
        match kind {
            Stimulus::Start | Stimulus::Cw => start,
            Stimulus::Stop => stop,
            Stimulus::Center => (start >> 1) + (stop >> 1) + (start & 1),
            Stimulus::Span => stop.wrapping_sub(start),
            Stimulus::Step | Stimulus::Var => 0,
        }
    }

    /// `set_marker_index`, main.c:1683. C accepts `MARKER_INVALID`; any other
    /// marker outside 0..8 is out of bounds in C and ignored here.
    pub fn set_marker_index(&mut self, plot: &mut impl PlotHooks, marker: i8, index: i32) {
        if index < 0 || index >= i32::from(self.props.sweep_points) {
            return;
        }
        let index = index as u16;
        let frequency = self.frequency(index);
        let Some(slot) = self.props.markers.get_mut(marker as usize) else {
            return;
        };
        slot.frequency = frequency;
        if slot.index == index {
            return;
        }
        let old = core::mem::replace(&mut slot.index, index);
        plot.request_to_draw_marker(&self.props.traces, old);
        self.request_to_redraw(redraw::MARKER);
    }

    /// `get_marker_frequency`, main.c:1693.
    pub fn marker_frequency(&self, marker: i32) -> u32 {
        self.props
            .markers
            .get(marker as usize)
            .map_or(0, |marker| marker.frequency)
    }

    /// `update_marker_index`, main.c:1700. The pinned compilers evaluate
    /// `(points - 1) * (1 / span) * (f - start) + 0.5` in that order on both
    /// targets (`update_frequencies` in H.elf at 0x0800760c–0x08007678 and in
    /// H4.elf at 0x080077fc–0x08007852). The H4 build fuses the final multiply
    /// and add; this code does not.
    fn update_marker_index(
        &mut self,
        plot: &mut impl PlotHooks,
        start: u32,
        stop: u32,
        points: u16,
    ) {
        let last = i32::from(points) - 1;
        let scale = last as f32 * (1.0 / stop.wrapping_sub(start) as f32);
        for marker in 0..self.props.markers.len() {
            let slot = &self.props.markers[marker];
            let frequency = slot.frequency;
            let index = if frequency == 0 {
                i32::from(slot.index)
            } else if frequency <= start {
                0
            } else if frequency >= stop {
                last
            } else {
                let index = (scale * (frequency - start) as f32 + 0.5) as i32;
                if index < 0 {
                    0
                } else if index >= i32::from(points) {
                    last
                } else {
                    index
                }
            };
            self.set_marker_index(plot, marker as i8, index);
        }
    }

    /// `update_frequencies`, main.c:1729.
    pub fn update_frequencies(&mut self, plot: &mut impl PlotHooks) {
        let sweep = self.props.sweep();
        self.set_frequencies(sweep.start, sweep.stop, sweep.points);
        self.update_marker_index(plot, sweep.start, sweep.stop, sweep.points);
        plot.update_grid(sweep.start, sweep.stop);
        self.props.update_interpolation_status(sweep);
        self.request_to_redraw(
            redraw::BACKUP | redraw::PLOT | redraw::CAL_STATUS | redraw::FREQUENCY | redraw::AREA,
        );
    }

    /// `needInterpolate`, main.c:1530.
    pub fn need_interpolate(&self, start: u32, stop: u32, points: u16) -> bool {
        self.props.calibration_grid()
            != Grid {
                start,
                stop,
                points,
            }
    }

    /// `set_sweep_frequency`, main.c:1749.
    pub fn set_sweep_frequency(
        &mut self,
        plot: &mut impl PlotHooks,
        kind: Stimulus,
        frequency: u32,
    ) {
        self.restore_sweep_grid(plot);
        let mut kind = kind;
        let mut freq = frequency;
        // Start, stop, centre and CW are the types below `ST_SPAN`.
        if (kind as u8) < Stimulus::Span as u8 && freq < FREQUENCY_MIN {
            freq = FREQUENCY_MIN;
        }
        let center_span = self.props.mode & props_mode::TD_CENTER_SPAN != 0;
        let Grid {
            start,
            stop,
            points,
        } = self.props.sweep();
        if kind == Stimulus::Step {
            let mut total = u64::from(freq) * u64::from(points.saturating_sub(1));
            kind = if center_span {
                Stimulus::Span
            } else {
                total += u64::from(start);
                Stimulus::Stop
            };
            freq = if total > u64::from(FREQUENCY_MAX) {
                FREQUENCY_MAX
            } else {
                total as u32
            };
        }
        if freq > FREQUENCY_MAX {
            freq = FREQUENCY_MAX;
        }
        let (start, stop, as_center_span) = match kind {
            Stimulus::Start => (freq, stop.max(freq), false),
            Stimulus::Stop => (start.min(freq), freq, false),
            Stimulus::Center => {
                let mut span = if stop > start {
                    ((u64::from(stop) - u64::from(start) + 1) >> 1) as u32
                } else {
                    0
                };
                span = span.min(freq - FREQUENCY_MIN).min(FREQUENCY_MAX - freq);
                (freq - span, freq + span, true)
            }
            Stimulus::Span => {
                let span = (freq >> 1).min((FREQUENCY_MAX - FREQUENCY_MIN) >> 1);
                let center = self
                    .sweep_frequency(Stimulus::Center)
                    .max(FREQUENCY_MIN + span)
                    .min(FREQUENCY_MAX - span);
                (center - span, center + span, true)
            }
            Stimulus::Cw => (freq, freq, true),
            Stimulus::Var => {
                self.props.frequency_step = freq;
                self.request_to_redraw(redraw::BACKUP);
                return;
            }
            // Unreachable: the step input was converted to span or stop above.
            Stimulus::Step => (start, stop, center_span),
        };
        self.props.sweep_start = start;
        self.props.sweep_stop = stop;
        if as_center_span {
            self.props.mode |= props_mode::TD_CENTER_SPAN;
        } else {
            self.props.mode &= !props_mode::TD_CENTER_SPAN;
        }
        self.update_frequencies(plot);
    }

    /// `reset_sweep_frequency`, main.c:1815.
    pub fn reset_sweep_frequency(&mut self, plot: &mut impl PlotHooks) {
        self.sweep_mode &= !sweep_mode::SCAN_GRID;
        self.props.set_sweep(self.props.calibration_grid());
        self.update_frequencies(plot);
    }

    /// `set_sweep_points`, main.c:1461.
    pub fn set_sweep_points(&mut self, plot: &mut impl PlotHooks, points: u16) {
        self.restore_sweep_grid(plot);
        let points = points.min(POINTS as u16).max(SWEEP_POINTS_MIN);
        if points == self.props.sweep_points {
            return;
        }
        self.props.sweep_points = points;
        self.update_frequencies(plot);
    }

    /// `pause_sweep`, main.c:355.
    pub fn pause_sweep(&mut self) {
        self.sweep_mode &= !sweep_mode::ENABLE;
    }

    /// `restore_sweep_grid`, main.c:361: leave a host scan grid and return to the
    /// configured sweep. True when a scan grid was active.
    pub fn restore_sweep_grid(&mut self, plot: &mut impl PlotHooks) -> bool {
        if self.sweep_mode & sweep_mode::SCAN_GRID == 0 {
            return false;
        }
        self.props.sweep_points = self.pre_scan_points;
        self.sweep_mode &= !sweep_mode::SCAN_GRID;
        self.update_frequencies(plot);
        true
    }

    /// `resume_sweep`, main.c:372.
    pub fn resume_sweep(&mut self, plot: &mut impl PlotHooks) {
        self.restore_sweep_grid(plot);
        self.resume_dma_grid();
        self.sweep_mode |= sweep_mode::ENABLE;
    }

    /// `toggle_sweep`, main.c:379.
    pub fn toggle_sweep(&mut self, plot: &mut impl PlotHooks) {
        self.sweep_mode ^= sweep_mode::ENABLE;
        if self.sweep_mode & sweep_mode::ENABLE != 0 {
            self.restore_sweep_grid(plot);
            self.resume_dma_grid();
        }
    }

    /// The scan entry of `cmd_scan`, main.c:1634–1639: remember the configured
    /// point count once, then install the temporary grid.
    pub fn enter_scan_grid(&mut self, start: u32, stop: u32, points: u16) {
        if self.sweep_mode & sweep_mode::SCAN_GRID == 0 {
            self.pre_scan_points = self.props.sweep_points;
            self.sweep_mode |= sweep_mode::SCAN_GRID;
        }
        self.props.sweep_points = points;
        self.set_frequencies(start, stop, points);
    }

    /// The configured point count while a scan grid is active (main.c:1095).
    pub fn configured_sweep_points(&self) -> u16 {
        if self.sweep_mode & sweep_mode::SCAN_GRID != 0 {
            self.pre_scan_points
        } else {
            self.props.sweep_points
        }
    }
}
