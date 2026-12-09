//! The plot: trace coordinates, grids, markers, status panels and the cell
//! renderer. A port of plot.c.
//!
//! [`Plot`] holds what plot.c keeps in static variables. The state it draws,
//! including the redraw requests, is [`AppState`]; the plot also serves the
//! state's [`PlotHooks`]. The traits in [`Platform`], [`Screen`], [`System`]
//! and [`Overlay`] are what it calls elsewhere. Every call is synchronous.

mod board;
mod map;
mod markers;
mod panel;
mod render;
mod seam;
mod text;
mod trace;
mod value;

use core::marker::PhantomData;

pub use board::{Board, CELL, CELL_BYTES, H, H4, Stored};
pub use map::DirtyMap;
pub use seam::{
    Arg, CellText, Decimal, Error, Invalidation, Math, NoOverlay, Overlay, Platform, Rect, Screen,
    Sink, System,
};
pub use value::{defaults, kind, sample_value, smith, smith_format_name, symbol, type_name, value};

use crate::app::{AppState, PlotHooks, props_mode, redraw, vna_mode};
use crate::storage::Trace;
use trace::Point;

/// `TRACES_MAX`.
const TRACES: usize = 4;
/// Live traces plus the stored one (`TRACE_INDEX_COUNT`).
const SLOTS: usize = TRACES + 1;

/// `measure_set_flag` reasons.
pub const MEASURE_AFTER_SWEEP: u8 = 1;
pub const MEASURE_AFTER_MARKER: u8 = 2;
/// `MEASURE_END` of the default builds.
const MEASURE_END: u8 = 8;

/// Palette entries (`LCD_*_COLOR`).
mod color {
    pub const BACKGROUND: usize = 0;
    pub const FOREGROUND: usize = 1;
    pub const GRID: usize = 2;
    pub const TRACE_1: usize = 6;
    pub const BATTERY_NORMAL: usize = 12;
    pub const BATTERY_LOW: usize = 13;
    pub const BANDWIDTH_TEXT: usize = 18;
    pub const MEASURE: usize = 21;
    pub const CAL_INTERPOLATED: usize = 23;
    pub const CAL_DISABLED: usize = 24;
    pub const TEXT_SHADOW: usize = 26;

    pub fn of(palette: &[u16; 32], index: usize) -> u16 {
        palette[index % 32]
    }

    /// The color of a trace slot; slot 4 is the stored trace.
    pub fn trace(palette: &[u16; 32], t: usize) -> u16 {
        of(palette, TRACE_1 + t)
    }
}

/// `measure_enable`, for a mode that draws something.
fn measure_shown<const N: usize>(state: &AppState<N>) -> bool {
    state.props.mode & props_mode::DOMAIN_MODE == props_mode::DOMAIN_FREQ
        && state.props.measurement != 0
        && state.props.measurement < MEASURE_END
}

fn decimal<const N: usize>(state: &AppState<N>) -> Decimal {
    if state.vna_mode(vna_mode::SEPARATOR) {
        Decimal::Comma
    } else {
        Decimal::Dot
    }
}

/// The state of plot.c, for a board and its point capacity
/// (`SWEEP_POINTS_MAX`).
pub struct Plot<Bd: Board, P, const N: usize> {
    /// `trace_index`: the screen position of every point of every slot.
    index: [[Bd::Point; N]; SLOTS],
    map: DirtyMap,
    area_width: u16,
    area_height: u16,
    /// Vertical grid lines in pixels with seven fraction bits.
    grid_offset: u16,
    grid_width: u16,
    /// `mark_set_index` history.
    changed: u16,
    last_erased: Point,
    stored: bool,
    stored_points: u16,
    last_battery: i16,
    /// The C `foreground_color` as the plot last left it.
    pen: u16,
    types: PhantomData<(Bd, P)>,
}

impl<Bd: Board, P: Platform, const N: usize> Plot<Bd, P, N> {
    /// Every byte zero, so a static instance needs no flash initializer. Call
    /// [`Self::init`] before use.
    pub const fn zeroed() -> Self {
        Self {
            index: [[Stored::ZERO; N]; SLOTS],
            map: DirtyMap::new(),
            area_width: 0,
            area_height: 0,
            grid_offset: 0,
            grid_width: 0,
            changed: 0,
            last_erased: Point::ZERO,
            stored: false,
            stored_points: 0,
            last_battery: 0,
            pen: 0,
            types: PhantomData,
        }
    }

    /// The C initializers that are not zero: the full plot area.
    pub fn init(&mut self) {
        self.set_area_size(Bd::AREA_WIDTH as u16, Bd::AREA_HEIGHT as u16);
    }

    /// `set_area_size`: the part of the plot not covered by a menu. A zero
    /// width stops all drawing.
    pub fn set_area_size(&mut self, width: u16, height: u16) {
        self.area_width = width;
        self.area_height = height;
    }

    /// `request_to_draw_cells_behind_menu`.
    pub fn request_to_draw_cells_behind_menu(&mut self, state: &mut AppState<N>) {
        let right = Bd::LCD_WIDTH - Bd::OFFSET_X;
        self.map
            .invalidate(right - Bd::MENU_BUTTON_WIDTH, 0, right, Bd::LCD_HEIGHT - 1);
        state.request_to_redraw(redraw::CELLS | redraw::FREQUENCY);
    }

    /// `toogleStoredTrace`: keeps a copy of the current trace on screen, or
    /// drops it.
    pub fn toggle_stored_trace(&mut self, state: &mut AppState<N>) {
        if state.trace_unavailable() {
            return;
        }
        if self.stored {
            self.stored = false;
            state.request_to_redraw(redraw::AREA);
            return;
        }
        // Only a live trace: C trusts `current_trace` not to name a stored slot.
        // Split from the live ones, the stored slot takes a plain copy: a move
        // within `index` links `memmove` on H and builds a stack copy on H4.
        let (live, stored) = self.index.split_at_mut(TRACES);
        let current = usize::try_from(state.props.current_trace)
            .ok()
            .and_then(|t| live.get(t));
        if let (Some(points), Some(slot)) = (current, stored.first_mut()) {
            self.stored_points = state.props.sweep_points;
            slot.copy_from_slice(points);
            self.stored = true;
        }
    }

    /// `getStoredTraces`.
    pub fn stored_traces(&self) -> u8 {
        u8::from(self.stored)
    }

    /// `request_battery_redraw` for a battery reading.
    pub fn request_battery_redraw(&mut self, state: &mut AppState<N>, millivolts: i16) {
        if millivolts <= 0 {
            self.last_battery = 0;
        } else if millivolts != self.last_battery {
            state.request_to_redraw(redraw::BATTERY);
        }
    }

    /// `draw_all`: serves the redraw requests and clears them. If the display
    /// loses part of the cells, they stay requested for the next call.
    pub fn draw_all<E: Screen + System, O: Overlay<N>>(
        &mut self,
        state: &mut AppState<N>,
        env: &mut E,
        overlay: &mut O,
    ) {
        if state.redraw_requests() & redraw::BACKUP != 0 {
            env.update_backup(state);
        }
        if state.redraw_requests() & redraw::PLOT != 0 && !state.trace_unavailable() {
            self.place_traces(state, overlay);
        }
        let requests = state.redraw_requests();
        let mut sent = true;
        if self.area_width != 0 {
            if requests & redraw::CLRSCR != 0 {
                let whole = Rect {
                    x: 0,
                    y: 0,
                    w: Bd::LCD_WIDTH as u16,
                    h: Bd::LCD_HEIGHT as u16,
                };
                env.fill(whole, state.config.palette[color::BACKGROUND]);
            }
            if requests & redraw::AREA != 0 {
                self.map.set_all(u16::MAX);
            } else {
                if requests & redraw::MARKER != 0 {
                    self.mark_all_markers(state);
                }
                if requests & redraw::REFERENCE != 0 {
                    self.map
                        .invalidate(0, 0, board::MARGIN + 1, Bd::AREA_HEIGHT);
                }
                if requests & redraw::GRID_VALUE != 0 && state.vna_mode(vna_mode::SHOW_GRID) {
                    let right = Bd::LCD_WIDTH - Bd::OFFSET_X;
                    self.map
                        .invalidate(Bd::GRID_TEXT_X, 0, right, Bd::LCD_HEIGHT - 1);
                }
            }
            const CELL_REQUESTS: u16 = redraw::CELLS
                | redraw::MARKER
                | redraw::GRID_VALUE
                | redraw::REFERENCE
                | redraw::AREA;
            if requests & CELL_REQUESTS != 0 {
                sent = self.draw_cells(state, env, overlay);
            }
            // C reads the live requests: a measurement may have added some.
            let requests = state.redraw_requests();
            if requests & redraw::FREQUENCY != 0 {
                self.draw_frequencies(state, env);
            }
            if requests & redraw::CAL_STATUS != 0 {
                self.draw_cal_status(state, env);
            }
            if requests & (redraw::BATTERY | redraw::CLRSCR) != 0 {
                self.draw_battery(state, env);
            }
        }
        if sent {
            state.take_redraw_requests();
        } else {
            // Every request stands, and the cells are still marked.
            state.request_to_redraw(redraw::CELLS);
        }
    }

    /// `draw_all_cells`: sends every marked cell, and clears the map once all
    /// of them arrived. C does not see a bus fault; here the display says.
    fn draw_cells<S: Screen, O: Overlay<N>>(
        &mut self,
        state: &mut AppState<N>,
        screen: &mut S,
        overlay: &mut O,
    ) -> bool {
        if !state.trace_unavailable()
            && let Some(area) = overlay.prepare(state, self)
        {
            self.map.invalidate(area.x0, area.y0, area.x1, area.y1);
            if area.markers {
                self.mark_all_markers(state);
            }
        }
        let columns = (i32::from(self.area_width) + CELL - 1) / CELL;
        let rows = (i32::from(self.area_height) + CELL - 1) / CELL;
        // The walk over the map keeps its place between two calls.
        let (mut row, mut column) = (0i32, 0i32);
        let (plot, state) = (&mut *self, &*state);
        let sent = screen.stream_cells(&mut move |cell| {
            while row < rows {
                let marks = plot.map.rows.get(row as usize).copied().unwrap_or(0);
                let marked = u32::from(marks).wrapping_shr(column as u32) & 1 != 0;
                let origin = (column * CELL, row * CELL);
                column += 1;
                if column >= columns {
                    column = 0;
                    row += 1;
                }
                if marked && let Some(rect) = plot.draw_cell(state, overlay, origin, cell) {
                    return Some(rect);
                }
            }
            None
        });
        if sent {
            self.map.set_all(0);
        }
        sent
    }

    /// `redraw_marker`: redraws one marker and the marker text at once, for a
    /// marker being dragged.
    pub fn redraw_marker<E: Screen + System, O: Overlay<N>>(
        &mut self,
        state: &mut AppState<N>,
        env: &mut E,
        overlay: &mut O,
        marker: i8,
    ) {
        let entry = usize::try_from(marker)
            .ok()
            .and_then(|m| state.props.markers.get(m));
        let Some(&entry) = entry.filter(|entry| entry.enabled != 0) else {
            return;
        };
        if marker == state.props.active_marker {
            overlay.set_flag(MEASURE_AFTER_MARKER);
        }
        self.mark_marker(&state.props.traces, entry.index);
        self.mark_marker_area(state);
        state.clear_redraw_requests(redraw::MARKER);
        state.request_to_redraw(redraw::CELLS);
        self.draw_all(state, env, overlay);
    }
}

impl<Bd: Board, P: Platform, const N: usize> PlotHooks for Plot<Bd, P, N> {
    fn update_grid(&mut self, start: u32, stop: u32) {
        self.place_grid(start, stop);
    }

    fn request_to_draw_marker(&mut self, traces: &[Trace; TRACES], index: u16) {
        self.mark_marker(traces, index);
    }

    fn trace_defaults(&self, kind: u8) -> (f32, f32) {
        defaults(kind)
    }
}
