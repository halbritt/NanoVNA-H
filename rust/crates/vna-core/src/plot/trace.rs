//! Screen positions of the trace points and the frequency grid step
//! (plot.c:195–213, 394–406, 757–764, 1191–1252).

use core::num::NonZeroU64;

use super::board::{Board, MARGIN, Stored};
use super::seam::{Overlay, Platform};
use super::value::{is_round, kind, value};
use super::{MEASURE_AFTER_SWEEP, Plot, TRACES};
use crate::app::{AppState, props_mode, redraw};

/// A trace point in plot coordinates.
#[derive(Clone, Copy, Eq, PartialEq)]
pub(super) struct Point {
    pub(super) x: u16,
    pub(super) y: u16,
}

impl Point {
    pub(super) const ZERO: Self = Self { x: 0, y: 0 };

    pub(super) fn of<S: Stored>(stored: S) -> Self {
        Self {
            x: stored.x(),
            y: stored.y(),
        }
    }
}

impl<Bd: Board, P: Platform, const N: usize> Plot<Bd, P, N> {
    /// `update_grid`: places the vertical grid lines of a frequency range at a
    /// 1-2-5 step.
    pub(super) fn place_grid(&mut self, start: u32, stop: u32) {
        let span = stop.wrapping_sub(start);
        let Some(divisor) = NonZeroU64::new(u64::from(span)) else {
            self.grid_offset = 0;
            self.grid_width = 0;
            return;
        };
        let mut step: u32 = 1_000_000_000;
        loop {
            let lines = span / step;
            if lines >= 20 {
                step = step.wrapping_mul(5);
                break;
            }
            if lines >= 8 {
                step = step.wrapping_mul(2);
                break;
            }
            if lines >= 4 || step < 10 {
                break;
            }
            step /= 10;
        }
        // Both in pixels with seven fraction bits.
        let width = (Bd::WIDTH as u64) << 7;
        let to_pixels = |hertz: u32| (u64::from(hertz) * width / divisor) as u16;
        self.grid_offset = to_pixels(start.checked_rem(step).unwrap_or(0));
        self.grid_width = to_pixels(step);
    }

    /// `mark_set_index`: stores a point and marks the cells of the old and new
    /// line segments if it or its predecessor moved.
    fn set_point(&mut self, t: usize, i: usize, point: Point) {
        self.changed <<= 1;
        let Some(points) = self.index.get_mut(t) else {
            return;
        };
        let Some(old) = points.get(i).map(|&p| Point::of(p)) else {
            return;
        };
        if old != point {
            self.changed |= 1;
        }
        if self.changed & 3 != 0 && i > 0 {
            let erased = self.last_erased;
            self.map.line(erased.x, erased.y, old.x, old.y);
            if let Some(previous) = points.get(i - 1).map(|&p| Point::of(p)) {
                self.map.line(previous.x, previous.y, point.x, point.y);
            }
        }
        self.last_erased = old;
        if let Some(slot) = points.get_mut(i) {
            *slot = Stored::new(point.x, point.y);
        }
    }

    /// `cartesian_scale`: a sample on the Smith or polar chart. The 16-bit
    /// arithmetic wraps for samples far outside the chart, as in C.
    fn chart_point(sample: [f32; 2], radius: f32) -> Point {
        let round = |v: f32| P::f32_to_i32(v + 0.5);
        let x = i32::from(Bd::CENTER_X.wrapping_add(round(sample[0] * radius)) as i16);
        let y = i32::from(Bd::CENTER_Y.wrapping_sub(round(sample[1] * radius)) as i16);
        let x = if (x - MARGIN) as u16 > Bd::WIDTH as u16 {
            if x < MARGIN {
                MARGIN
            } else {
                MARGIN + Bd::WIDTH
            }
        } else {
            x
        };
        let y = if y as u16 > Bd::HEIGHT as u16 {
            if y < 0 { 0 } else { Bd::HEIGHT }
        } else {
            y
        };
        Point {
            x: x as u16,
            y: y as u16,
        }
    }

    /// `trace_into_index`.
    fn place_trace(&mut self, t: usize, state: &AppState<N>) {
        let points = usize::from(state.props.sweep_points).min(N);
        let Some(trace) = state.props.traces.get(t) else {
            return;
        };
        let measured = &state.measured[usize::from(trace.channel & 1)];
        if trace.kind >= kind::COUNT {
            return;
        }
        if is_round(trace.kind) {
            let radius = Bd::RADIUS as f32 / trace.scale;
            for (i, &sample) in measured.iter().enumerate().take(points) {
                self.set_point(t, i, Self::chart_point(sample, radius));
            }
            return;
        }
        // Half a pixel aligns the truncation below to the nearest row.
        let mut zero = (Bd::HEIGHT as f32 + 0.5) - trace.reference_position * Bd::GRID_Y as f32;
        let per_unit = Bd::GRID_Y as f32 / trace.scale;
        if trace.kind == kind::SWR {
            zero += per_unit; // The SWR reference line stands for 1.
        }
        let step = if points > 1 {
            ((Bd::WIDTH as u32) << 16) / (points as u32 - 1)
        } else {
            0
        };
        let mut x = ((MARGIN as u32) << 16) + 0x8000;
        for i in 0..points {
            let v = value::<P, N>(trace.kind, state, trace.channel, i);
            let y = if v.is_infinite() {
                0
            } else {
                P::f32_to_i32(zero - v * per_unit).clamp(0, Bd::HEIGHT)
            };
            let point = Point {
                x: (x >> 16) as u16,
                y: y as u16,
            };
            self.set_point(t, i, point);
            x = x.wrapping_add(step);
        }
    }

    /// `plot_into_index`: places every enabled trace after new data or a new
    /// scale, and moves a tracking marker.
    #[inline(never)]
    pub(super) fn place_traces<O: Overlay<N>>(&mut self, state: &mut AppState<N>, overlay: &mut O) {
        self.mark_all_markers(state);
        for t in 0..TRACES {
            if state.props.traces[t].enabled != 0 {
                self.place_trace(t, state);
            }
        }
        if state.props.mode & props_mode::TD_MARKER_TRACK != 0 {
            self.marker_search(state);
        }
        overlay.set_flag(MEASURE_AFTER_SWEEP);
        state.request_to_redraw(redraw::MARKER | redraw::CELLS);
    }
}
