//! Marker placement, search and the cells that markers cover
//! (plot.c:952–1069).

use super::board::{Board, MARKER_TIP_X, MARKER_WIDTH, Stored};
use super::seam::Platform;
use super::trace::Point;
use super::{Plot, TRACES};
use crate::app::{AppState, vna_mode};
use crate::storage::Trace;

impl<Bd: Board, P: Platform, const N: usize> Plot<Bd, P, N> {
    /// `request_to_draw_marker`: marks the cells of the marker icons at a point
    /// of every enabled trace.
    pub(super) fn mark_marker(&mut self, traces: &[Trace; TRACES], index: u16) {
        for (trace, points) in traces.iter().zip(&self.index) {
            if trace.enabled == 0 {
                continue;
            }
            let Some(point) = points.get(usize::from(index)).map(|&p| Point::of(p)) else {
                continue;
            };
            let x = i32::from(point.x) - MARKER_TIP_X;
            let mut y = i32::from(point.y);
            y += if y < Bd::MARKER_HEIGHT * 2 {
                1
            } else {
                -Bd::MARKER_HEIGHT
            };
            self.map
                .invalidate(x, y, x + MARKER_WIDTH - 1, y + Bd::MARKER_HEIGHT - 1);
        }
    }

    /// `marker_area_max`: the height of the text block at the top of the plot.
    pub(super) fn marker_area(state: &AppState<N>) -> i32 {
        let props = &state.props;
        let traces = props.traces.iter().filter(|t| t.enabled != 0).count();
        let markers = props.markers.iter().filter(|m| m.enabled != 0).count();
        let mut extra = 0;
        if state.electrical_delay() != 0.0 {
            extra += 2;
        }
        if props.transmission_offset != 0.0 {
            extra += 2;
        }
        let lines = (traces.max(markers) as i32 + extra.max(2) + 1) >> 1;
        lines * Bd::FONT_LINE
    }

    /// `markmap_marker_area`.
    pub(super) fn mark_marker_area(&mut self, state: &AppState<N>) {
        let bottom = Self::marker_area(state);
        self.map.invalidate(0, 0, Bd::AREA_WIDTH, bottom);
    }

    /// `markmap_all_markers`.
    pub(super) fn mark_all_markers(&mut self, state: &AppState<N>) {
        for marker in &state.props.markers {
            if marker.enabled != 0 {
                self.mark_marker(&state.props.traces, marker.index);
            }
        }
        self.mark_marker_area(state);
    }

    /// The points of the current trace and the active marker, for a search.
    fn search_target(&self, state: &AppState<N>) -> Option<(i8, &[Bd::Point; N])> {
        let t = usize::try_from(state.props.current_trace)
            .ok()
            .filter(|&t| t < TRACES)?;
        let marker = state.props.active_marker;
        (marker >= 0).then_some(())?;
        Some((marker, self.index.get(t)?))
    }

    /// `marker_search`: moves the active marker to the point of the current
    /// trace that is highest on screen, or lowest with the search mode bit.
    pub fn marker_search(&mut self, state: &mut AppState<N>) {
        if state.trace_unavailable() {
            return;
        }
        let Some((marker, points)) = self.search_target(state) else {
            return;
        };
        let lower = state.vna_mode(vna_mode::SEARCH);
        let beats = |best: u16, y: u16| if lower { best < y } else { best > y };
        let mut found = 0;
        let mut best = points.first().map_or(0, |p| p.y());
        let count = usize::from(state.props.sweep_points);
        for (i, point) in points.iter().enumerate().take(count).skip(1) {
            if beats(best, point.y()) {
                best = point.y();
                found = i;
            }
        }
        state.set_marker_index(self, marker, found as i32);
    }

    /// `marker_search_dir`: moves the active marker to the next extreme to the
    /// left (`step` -1) or right (`step` 1) of `from`.
    pub fn marker_search_dir(&mut self, state: &mut AppState<N>, from: i16, step: i16) {
        if state.trace_unavailable() {
            return;
        }
        let Some((marker, points)) = self.search_target(state) else {
            return;
        };
        let lower = state.vna_mode(vna_mode::SEARCH);
        let beats = |best: u16, y: u16| if lower { best < y } else { best > y };
        let count = usize::from(state.props.sweep_points);
        let at = |i: i32| {
            let i = usize::try_from(i).ok().filter(|&i| i < count)?;
            points.get(i).map(|p| p.y())
        };
        let Some(start) = usize::try_from(from).ok().and_then(|i| points.get(i)) else {
            return;
        };
        let mut value = start.y();
        let step = i32::from(step);
        let mut i = i32::from(from) + step;
        // Leave the extreme the marker is on, then climb to the next one.
        while let Some(y) = at(i) {
            if beats(value, y) {
                break;
            }
            value = y;
            i += step;
        }
        let mut found = None;
        while let Some(y) = at(i) {
            if beats(y, value) {
                break;
            }
            value = y;
            found = Some(i);
            i += step;
        }
        if let Some(found) = found {
            state.set_marker_index(self, marker, found);
        }
    }

    /// `distance_to_index`: the squared pixel distance from a trace point.
    pub fn distance_to_index(&self, t: usize, index: u16, x: i16, y: i16) -> i32 {
        let point = self
            .index
            .get(t)
            .and_then(|points| points.get(usize::from(index)))
            .map_or(Point::ZERO, |&p| Point::of(p));
        let dx = i32::from((i32::from(x) - i32::from(point.x)) as i16);
        let dy = i32::from((i32::from(y) - i32::from(point.y)) as i16);
        dx * dx + dy * dy
    }

    /// `search_nearest_index`: the point of a trace within the touch radius of
    /// a plot position.
    pub fn search_nearest_index(&self, points: u16, x: i32, y: i32, t: usize) -> Option<u16> {
        let mut best = Bd::PICKUP * Bd::PICKUP;
        let mut found = None;
        for i in 0..points {
            let distance = self.distance_to_index(t, i, x as i16, y as i16);
            if distance < best {
                best = distance;
                found = Some(i);
            }
        }
        found
    }
}
