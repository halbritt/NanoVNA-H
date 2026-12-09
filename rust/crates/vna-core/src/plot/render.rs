//! One cell of the plot (plot.c:73–193, 215–225, 830–877, 935–950,
//! 1079–1092, 1257–1592).

use core::marker::PhantomData;

use super::board::{
    Board, CELL, CELL_BYTES, DIVISIONS, MARGIN, MARKER_TIP_X, MARKER_WIDTH, Stored,
};
use super::seam::{Arg, Overlay, Platform, Rect};
use super::text::Painter;
use super::trace::Point;
use super::value::{
    distance_of_index, is_admittance, is_inductance_capacitance, is_rectangular, is_round, kind,
    omega, smith, smith_parts, symbol, time_of_index, type_name, value, value_format,
};
use super::{Plot, SLOTS, color, decimal, measure_shown};
use crate::app::{AppState, LM_EDELAY, LM_MARKER, props_mode, vna_mode};
use crate::storage::Trace;

const REFERENCE_WIDTH: i32 = 6;
const REFERENCE_HEIGHT: i32 = 5;
const REFERENCE_TIP_Y: i32 = 2;

/// Which round chart grid a cell carries.
#[derive(Clone, Copy)]
enum Chart {
    Smith,
    Admittance,
    Polar,
}

/// `smith_grid`: whether a pixel at `(x, y)` from the chart center is on a line.
fn smith_line(r: i32, x: i32, mut y: i32) -> bool {
    let square = x * x + y * y;
    if square > r * r + r {
        return false;
    }
    if square > r * r - r {
        return true; // Outer circle.
    }
    if y == 0 {
        return true; // Horizontal axis.
    }
    if y < 0 {
        y = -y;
    }
    let ry = r * y;
    // C compares these as unsigned: true for 0 <= d <= limit.
    let on = |d: i32, limit: i32| d as u32 <= limit as u32;
    if x >= 0 {
        if x >= r / 2 {
            // Reactance 2j, then resistance 3.
            if on(square - 2 * r * x - ry + r * r + r / 2, r) {
                return true;
            }
            let d = square - (3 * r / 2) * x + r * r / 2 + r / 4;
            if d < 0 {
                return false;
            }
            if d <= r / 2 {
                return true;
            }
        }
        // Reactance 1j, then resistance 1.
        if on(square - 2 * r * x - 2 * ry + r * r + r, 2 * r) {
            return true;
        }
        let d = square - r * x + r / 2;
        if d < 0 {
            return false;
        }
        if d <= r {
            return true;
        }
    }
    // Reactance 1/2j, then resistance 1/3.
    on(square - 2 * r * x - 4 * ry + r * r + r * 2, r * 4)
        || on(square - x * (r / 2) - r * r / 2 + r * 3 / 4, r * 3 / 2)
}

/// `polar_grid`.
fn polar_line(r: i32, x: i32, y: i32) -> bool {
    let d = x * x + y * y;
    // Rings from the outside: the circle, then 1/5 to 4/5 of the radius with
    // the axes and diagonals between them.
    if d > r * r + r {
        return false;
    }
    if d > r * r - r || x == 0 || y == 0 {
        return true;
    }
    for n in 1..=4 {
        if n == 3 && (x == y || x == -y) {
            return true;
        }
        let ring = r * r * (n * n) / 25;
        let width = r * n / 5;
        if d < ring - width {
            return false;
        }
        if d < ring + width {
            return true;
        }
    }
    false
}

/// `search_index_range_x`: narrows a rectangular trace to the points around the
/// columns `x1..x2`.
fn visible_range<S: Stored>(points: &[S], x1: i32, x2: i32, first: &mut usize, last: &mut usize) {
    let x = |i: usize| points.get(i).map_or(0, |p| i32::from(p.x()));
    let (mut low, mut high) = (*first, *last);
    loop {
        let middle = (low + high) >> 1;
        if x(middle) >= x2 {
            high = middle;
        } else {
            low = middle;
        }
        if low + 1 >= high {
            break;
        }
    }
    *last = high;
    low = *first;
    loop {
        let middle = (low + high) >> 1;
        if x(middle) < x1 {
            low = middle;
        } else {
            high = middle;
        }
        if low + 1 >= high {
            break;
        }
    }
    *first = low;
}

/// Packs the rows of a narrow cell for the transfer. The destination never
/// passes the source, so a forward copy of pixels is enough.
fn pack_rows(cell: &mut [u8; CELL_BYTES], w: usize, h: usize) {
    let (pixels, _) = cell.as_chunks_mut::<2>();
    let mut to = w;
    for row in 1..h {
        for from in row * CELL as usize..row * CELL as usize + w {
            if let Some(&pixel) = pixels.get(from)
                && let Some(slot) = pixels.get_mut(to)
            {
                *slot = pixel;
            }
            to += 1;
        }
    }
}

impl<Bd: Board, P: Platform, const N: usize> Plot<Bd, P, N> {
    /// `rectangular_grid_x`.
    fn grid_column(&self, x: i32) -> bool {
        let x = (x - MARGIN) as u32;
        if x > Bd::WIDTH as u32 {
            return false;
        }
        if x == 0 || x == Bd::WIDTH as u32 {
            return true;
        }
        let position = (x << 7) + u32::from(self.grid_offset);
        // A zero step (CW) leaves the position, as the division routines do.
        position
            .checked_rem(u32::from(self.grid_width))
            .unwrap_or(position)
            < 128
    }

    #[inline(never)]
    fn draw_grid(
        &self,
        cell: &mut [u8; CELL_BYTES],
        state: &AppState<N>,
        (x0, y0, w, h): (i32, i32, i32, i32),
    ) {
        let grid = state.config.palette[color::GRID];
        let (mut rectangular, mut polar) = (false, false);
        let mut chart = None;
        for trace in &state.props.traces {
            if trace.enabled == 0 {
                continue;
            }
            if is_rectangular(trace.kind) {
                rectangular = true;
            } else if trace.kind == kind::POLAR {
                polar = true;
            } else if trace.kind == kind::SMITH {
                // Any impedance Smith trace wins over admittance ones.
                if !is_admittance(trace.smith_format) {
                    chart = Some(Chart::Smith);
                } else if chart.is_none() {
                    chart = Some(Chart::Admittance);
                }
            }
        }
        if rectangular {
            let step = if state.vna_mode(vna_mode::DOT_GRID) {
                2
            } else {
                1
            };
            for x in 0..w {
                if self.grid_column(x + x0) {
                    let mut y = 0;
                    while y < h {
                        P::pixel(cell, x as usize, y as usize, grid);
                        y += step;
                    }
                }
            }
            for y in 0..h {
                let row = (y + y0) as u32;
                if row <= Bd::HEIGHT as u32 && row.is_multiple_of(Bd::GRID_Y as u32) {
                    let mut x = 0;
                    while x < w {
                        if (x + x0 - MARGIN) as u32 <= Bd::WIDTH as u32 {
                            P::pixel(cell, x as usize, y as usize, grid);
                        }
                        x += step;
                    }
                }
            }
        }
        let Some(chart) = chart.or(polar.then_some(Chart::Polar)) else {
            return;
        };
        for y in 0..h {
            let dy = y + y0 - Bd::CENTER_Y;
            for x in 0..w {
                let dx = x + x0 - Bd::CENTER_X;
                let on = match chart {
                    Chart::Smith => smith_line(Bd::RADIUS, dx, dy),
                    // The admittance chart mirrors the Smith chart.
                    Chart::Admittance => smith_line(Bd::RADIUS, -dx, dy),
                    Chart::Polar => polar_line(Bd::RADIUS, dx, dy),
                };
                if on {
                    P::pixel(cell, x as usize, y as usize, grid);
                }
            }
        }
    }

    #[inline(never)]
    fn draw_traces(
        &self,
        cell: &mut [u8; CELL_BYTES],
        state: &AppState<N>,
        (x0, y0, w): (i32, i32, i32),
    ) {
        // Later traces first, so trace 1 ends up on top. The last slot is the
        // stored trace.
        for t in (0..SLOTS).rev() {
            let live = state.props.traces.get(t);
            let points = match live {
                Some(trace) if trace.enabled != 0 => state.props.sweep_points,
                None if self.stored => self.stored_points,
                _ => 0,
            };
            let mut last = usize::from(points.saturating_sub(1));
            let Some(index) = self.index.get(t) else {
                continue;
            };
            if last == 0 {
                continue;
            }
            let mut first = 0;
            if live.is_some_and(|trace| is_rectangular(trace.kind)) {
                visible_range(index, x0, x0 + w, &mut first, &mut last);
            }
            let ink = color::trace(&state.config.palette, t);
            for i in first..last {
                let (Some(&a), Some(&b)) = (index.get(i), index.get(i + 1)) else {
                    break;
                };
                let (a, b) = (Point::of(a), Point::of(b));
                P::line(
                    cell,
                    i32::from(a.x) - x0,
                    i32::from(a.y) - y0,
                    i32::from(b.x) - x0,
                    i32::from(b.y) - y0,
                    ink,
                );
            }
        }
    }

    /// `cell_draw_grid_values`: the values of the grid lines of the current
    /// trace, at the right edge.
    #[inline(never)]
    fn draw_grid_values(painter: &mut Painter<'_, P>, state: &AppState<N>, (x0, y0): (i32, i32)) {
        let Ok(t) = usize::try_from(state.props.current_trace) else {
            return;
        };
        let Some(trace) = state.props.traces.get(t) else {
            return;
        };
        if is_round(trace.kind) {
            return;
        }
        painter.small = true;
        let x = i32::from((Bd::GRID_TEXT_X - x0) as i16);
        let mut y = 2 - y0;
        let scale = trace.scale;
        let mut line = DIVISIONS as f32 - trace.reference_position;
        if trace.kind == kind::SWR {
            line += 1.0 / scale;
        }
        painter.color = color::trace(&state.config.palette, t);
        loop {
            painter.print(x, y, b"% 6.3F", &[Arg::Float(line * scale)]);
            line -= 1.0;
            y += Bd::GRID_Y;
            if y >= CELL {
                break;
            }
        }
        painter.small = false;
    }

    #[inline(never)]
    fn draw_marker_icons(
        &self,
        painter: &mut Painter<'_, P>,
        state: &AppState<N>,
        (x0, y0): (i32, i32),
    ) {
        let height = Bd::MARKER_HEIGHT;
        // One image is two bytes per row; each number has an upright and a
        // reversed image.
        let size = (2 * height) as usize;
        for (number, marker) in state.props.markers.iter().enumerate() {
            if marker.enabled == 0 {
                continue;
            }
            for (t, trace) in state.props.traces.iter().enumerate() {
                if trace.enabled == 0 {
                    continue;
                }
                let at = usize::from(marker.index);
                let Some(point) = self
                    .index
                    .get(t)
                    .and_then(|points| points.get(at))
                    .map(|&p| Point::of(p))
                else {
                    continue;
                };
                let x = i32::from(point.x) - x0 - MARKER_TIP_X;
                let y = i32::from(point.y);
                // Near the top edge the icon hangs below its point.
                let (y, reversed) = if y < height * 2 {
                    (y - y0 + 1, size)
                } else {
                    (y - y0 - height, 0)
                };
                if (x + MARKER_WIDTH) as u32 >= (CELL + MARKER_WIDTH) as u32
                    || (y + height) as u32 >= (CELL + height) as u32
                {
                    continue;
                }
                let plate = color::trace(&state.config.palette, t);
                // The plate (image 0) in the trace color, then the number.
                for (image, ink) in [(0, plate), (number + 1, painter.shadow)] {
                    let start = image * 2 * size + reversed;
                    let bits = P::markers().get(start..start + size).unwrap_or(&[]);
                    painter.color = ink;
                    P::bitmap(
                        painter.cell,
                        x,
                        y,
                        MARKER_WIDTH as u32,
                        height as u32,
                        bits,
                        ink,
                    );
                }
            }
        }
    }

    /// `trace_print_value_string`: the value of a trace at a point, or its
    /// difference from the point `reference`.
    fn print_value(
        painter: &mut Painter<'_, P>,
        state: &AppState<N>,
        (x, y): (i32, i32),
        trace: &Trace,
        index: usize,
        reference: Option<usize>,
    ) {
        if trace.kind >= kind::COUNT {
            return;
        }
        let read = |kind, at| value::<P, N>(kind, state, trace.channel, at);
        if !is_round(trace.kind) {
            let mut v = read(trace.kind, index);
            if let Some(reference) = reference
                && !v.is_infinite()
            {
                v -= read(trace.kind, reference);
            }
            let mut buffer = [0; 8];
            let pattern = value_format(trace.kind, reference.is_some(), &mut buffer);
            let args = [Arg::Float(v), Arg::Str(symbol(trace.kind))];
            painter.print(x, y, pattern, &args);
            return;
        }
        // Smith and polar traces print a complex value.
        let format = if trace.kind == kind::SMITH {
            trace.smith_format
        } else {
            smith::REIM
        };
        let Some((real, imaginary, pattern)) = smith_parts(format) else {
            return;
        };
        let zr = read(real, index);
        let mut zi = read(imaginary, index);
        let mut unit = 0;
        if is_inductance_capacitance(format) {
            let w = omega(state, index);
            if zi < 0.0 {
                zi = -1.0 / (w * zi);
                unit = b'F';
            } else {
                zi /= w;
                unit = b'H';
            }
        }
        let args = [Arg::Float(zr), Arg::Float(zi), Arg::Char(unit)];
        painter.print(x, y, pattern, &args);
    }

    /// `trace_print_info`: type and scale of a trace. Returns the text length.
    fn print_info(painter: &mut Painter<'_, P>, trace: &Trace, x: i32, y: i32) -> usize {
        let pattern: &[u8] = if !is_round(trace.kind) {
            b"%s %F%s/"
        } else if trace.scale != 1.0 {
            b"%s %0.1fFS"
        } else {
            b"%s "
        };
        let args = [
            Arg::Str(type_name(trace.kind, trace.smith_format)),
            Arg::Float(trace.scale),
            Arg::Str(symbol(trace.kind)),
        ];
        painter.print(x, y, pattern, &args)
    }

    /// `"%Fs (%Fm)"` of the time and distance of a point, less those of the
    /// point `from`.
    fn print_time(
        painter: &mut Painter<'_, P>,
        state: &AppState<N>,
        (x, y): (i32, i32),
        index: i32,
        from: Option<i32>,
    ) {
        let sweep = &state.props.sweep();
        let velocity = state.props.velocity_factor;
        let mut time = time_of_index::<Bd>(index, sweep);
        let mut distance = distance_of_index::<Bd>(index, sweep, velocity);
        if let Some(from) = from {
            time -= time_of_index::<Bd>(from, sweep);
            distance -= distance_of_index::<Bd>(from, sweep, velocity);
        }
        let args = [Arg::Float(time), Arg::Float(distance)];
        painter.print(x, y, b"%Fs (%Fm)", &args);
    }

    /// `cell_draw_marker_info`: the text block at the top of the plot. With a
    /// previous marker it lists the markers on the current trace, otherwise
    /// the traces at the active marker.
    // Marker label temporaries end before the measurement overlay is formatted.
    #[inline(never)]
    fn draw_marker_info(painter: &mut Painter<'_, P>, state: &AppState<N>, (x0, y0): (i32, i32)) {
        let props = &state.props;
        let (Ok(active), Ok(current)) = (
            usize::try_from(props.active_marker),
            usize::try_from(props.current_trace),
        ) else {
            return;
        };
        let (Some(active_marker), Some(current_trace)) =
            (props.markers.get(active), props.traces.get(current))
        else {
            return;
        };
        let active_index = i32::from(active_marker.index);
        let palette = &state.config.palette;
        let frequency_domain = props.mode & props_mode::DOMAIN_MODE == props_mode::DOMAIN_FREQ;
        // Two columns of lines (`marker_pos`).
        let position = |n: i32| {
            let x = 1 + MARGIN + (n & 1) * (Bd::WIDTH / 2);
            let y = 1 + (n >> 1) * Bd::FONT_LINE;
            (x - x0, y - y0)
        };
        let below = |lines: i32| 1 + ((lines + 1) / 2) * Bd::FONT_LINE - y0;
        let second_column = 21 + Bd::WIDTH / 2 + MARGIN - x0;
        let lever = state.config.lever_mode;
        let mut lines = 0;
        let previous = usize::try_from(props.previous_marker)
            .ok()
            .and_then(|m| Some((m, props.markers.get(m)?)));
        if let Some((previous, previous_marker)) = previous {
            let delta_mode = props.mode & props_mode::TD_MARKER_DELTA != 0;
            for (n, marker) in props.markers.iter().enumerate() {
                if marker.enabled == 0 {
                    continue;
                }
                let (mut x, y) = position(lines);
                lines += 1;
                painter.color = color::trace(palette, current);
                if n == active && lever == LM_MARKER {
                    painter.print(x, y, b"\x18", &[]);
                }
                x += Bd::FONT_WIDTH;
                painter.print(x, y, b"M%d", &[Arg::Signed(n as i32 + 1)]);
                x += 3 * Bd::FONT_WIDTH - 2;
                let mut frequency = marker.frequency;
                let mut reference = None;
                let mut pattern = Bd::MARKER_FREQUENCY.get(1..).unwrap_or(b"");
                if delta_mode && n != active {
                    frequency = frequency.abs_diff(active_marker.frequency);
                    reference = Some(active_index as usize);
                    pattern = Bd::MARKER_FREQUENCY;
                }
                painter.print(x, y, pattern, &[Arg::Unsigned(frequency)]);
                x += Bd::MARKER_FREQUENCY_WIDTH;
                painter.color = palette[color::FOREGROUND];
                let at = usize::from(marker.index);
                Self::print_value(painter, state, (x, y), current_trace, at, reference);
            }
            if !delta_mode && active != previous {
                let mut x = second_column;
                let y = below(lines);
                let args = [
                    Arg::Signed(active as i32 + 1),
                    Arg::Signed(previous as i32 + 1),
                ];
                painter.print(x, y, b"\x17%d-%d:", &args);
                x += 5 * Bd::FONT_WIDTH + 2;
                if frequency_domain {
                    let (f, g) = (active_marker.frequency, previous_marker.frequency);
                    let sign = if f >= g { b'+' } else { b'-' };
                    let args = [Arg::Char(sign), Arg::Unsigned(f.abs_diff(g))];
                    painter.print(x, y, b"%c%qHz", &args);
                } else {
                    let other = i32::from(previous_marker.index);
                    Self::print_time(painter, state, (x, y), active_index, Some(other));
                }
            }
        } else {
            for (t, trace) in props.traces.iter().enumerate() {
                if trace.enabled == 0 {
                    continue;
                }
                let (mut x, y) = position(lines);
                lines += 1;
                painter.color = color::trace(palette, t);
                if t == current {
                    painter.print(x, y, b"\x18", &[]);
                }
                x += Bd::FONT_WIDTH;
                let channel: &[u8] = if trace.channel & 1 != 0 {
                    b"S21"
                } else {
                    b"S11"
                };
                painter.print(x, y, channel, &[]);
                x += 4 * Bd::FONT_WIDTH - 2;
                let length = Self::print_info(painter, trace, x, y) as i32 + 1;
                x += length * Bd::FONT_WIDTH - 5;
                painter.color = palette[color::FOREGROUND];
                let at = active_index as usize;
                Self::print_value(painter, state, (x, y), trace, at, None);
            }
            let mut x = second_column;
            let y = below(lines);
            if lever == LM_MARKER {
                painter.print(x, y, b"\x18", &[]);
            }
            x += Bd::FONT_WIDTH;
            painter.print(x, y, b"M%d:", &[Arg::Signed(active as i32 + 1)]);
            x += 3 * Bd::FONT_WIDTH + 4;
            if frequency_domain {
                painter.print(x, y, b"%qHz", &[Arg::Unsigned(active_marker.frequency)]);
            } else {
                Self::print_time(painter, state, (x, y), active_index, None);
            }
        }
        let x = 1 + 18 + MARGIN - x0;
        let mut y = below(lines);
        let delay = state.electrical_delay();
        if delay != 0.0 {
            let selected = if lever == LM_EDELAY { 0x18 } else { b' ' };
            const SPEED: f32 = 299_792_458.0 / 100.0;
            let length = f32::from(props.velocity_factor) * SPEED * delay;
            let args = [Arg::Char(selected), Arg::Float(delay), Arg::Float(length)];
            painter.print(x, y, b"%cEdelay: %Fs (%Fm)", &args);
            y += Bd::FONT_LINE;
        }
        if props.transmission_offset != 0.0 {
            let args = [Arg::Float(props.transmission_offset)];
            painter.print(x, y, b"S21 offset: %.3FdB", &args);
        }
    }

    /// `cell_draw_all_refpos`: the reference position marks at the left edge.
    #[inline(never)]
    fn draw_reference_marks(
        painter: &mut Painter<'_, P>,
        state: &AppState<N>,
        (x0, y0): (i32, i32),
    ) {
        // The mark's tip is at the grid's left edge.
        let x = -x0;
        if (x + REFERENCE_WIDTH) as u32 >= (CELL + REFERENCE_WIDTH) as u32 {
            return;
        }
        for (t, trace) in state.props.traces.iter().enumerate() {
            if trace.enabled == 0 || is_round(trace.kind) {
                continue;
            }
            let rows = P::f32_to_i32(trace.reference_position * Bd::GRID_Y as f32 + 0.5);
            let y = Bd::HEIGHT
                .wrapping_sub(rows)
                .wrapping_sub(y0 + REFERENCE_TIP_Y);
            if (y.wrapping_add(REFERENCE_HEIGHT) as u32) < (CELL + REFERENCE_HEIGHT) as u32 {
                painter.color = color::trace(&state.config.palette, t);
                P::bitmap(
                    painter.cell,
                    x,
                    y,
                    REFERENCE_WIDTH as u32,
                    REFERENCE_HEIGHT as u32,
                    P::reference(),
                    painter.color,
                );
            }
        }
    }

    /// `draw_cell`: renders the cell at plot position `(x0, y0)` and returns the
    /// screen rectangle to send, or `None` outside the plot area.
    pub(super) fn draw_cell<O: Overlay<N>>(
        &mut self,
        state: &AppState<N>,
        overlay: &mut O,
        origin @ (x0, y0): (i32, i32),
        cell: &mut [u8; CELL_BYTES],
    ) -> Option<Rect> {
        let w = CELL.min(i32::from(self.area_width) - x0);
        let h = CELL.min(i32::from(self.area_height) - y0);
        if w <= 0 || h <= 0 {
            return None;
        }
        let palette = &state.config.palette;
        let unavailable = state.trace_unavailable();
        P::clear(cell, palette[color::BACKGROUND]);
        self.draw_grid(cell, state, (x0, y0, w, h));
        if !unavailable {
            self.draw_traces(cell, state, (x0, y0, w));
        }
        let mut painter = Painter::<P> {
            cell,
            small: false,
            color: self.pen,
            shadow: palette[color::TEXT_SHADOW],
            decimal: decimal(state),
            height: Bd::FONT_HEIGHT,
            platform: PhantomData,
        };
        if state.vna_mode(vna_mode::SHOW_GRID) && x0 > Bd::GRID_TEXT_X - CELL {
            Self::draw_grid_values(&mut painter, state, origin);
        }
        if unavailable {
            if y0 < Bd::FONT_LINE {
                painter.color = palette[color::FOREGROUND];
                painter.print(MARGIN + 1 - x0, 1 - y0, b"Trace unavailable", &[]);
            }
        } else {
            self.draw_marker_icons(&mut painter, state, origin);
            if y0 <= Self::marker_area(state) {
                Self::draw_marker_info(&mut painter, state, origin);
            }
            if measure_shown(state) {
                painter.color = palette[color::MEASURE];
                overlay.draw(state, &mut painter, x0, y0);
            }
            Self::draw_reference_marks(&mut painter, state, origin);
        }
        self.pen = painter.color;
        if w < CELL {
            pack_rows(painter.cell, w as usize, h as usize);
        }
        Some(Rect {
            x: (Bd::OFFSET_X + x0) as u16,
            y: y0 as u16,
            w: w as u16,
            h: h as u16,
        })
    }
}
