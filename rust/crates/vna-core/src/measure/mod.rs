//! The measurement modules of `measure.c`: L/C matching, S21 shunt, series,
//! crystal and filter analysis, and S11 cable and resonance measurement.
//!
//! The plot drives them as `plot.c` does: [`Measure::set_flag`] when data or
//! the active marker change, [`Measure::prepare`] once before a redraw and
//! [`Measure::draw`] for each cell. Instrument state is reached through
//! [`Instrument`] and text goes out through [`CellText`].
//!
//! The arithmetic is in C source order. The F072 build compiles `measure.c` that
//! way too (its `-Os` pragma keeps IEEE order), so on that board the results and
//! the text are those of the C firmware. The exceptions are the zeroed start
//! described at [`Results`] and which payload a NaN result carries.

mod cable;
mod cell;
mod filter;
mod lc_match;
mod resonance;
mod search;
mod series;
mod values;

pub use cable::Cable;
pub use filter::{Filter, Pass};
pub use lc_match::{LcMatch, LcSolution};
pub use resonance::{Resonance, Resonances};
pub use search::{
    linear_interpolation, linear_regression, parabolic_interpolation, parabolic_regression,
};
pub use series::Series;

use crate::math;
use cell::Cell;

/// `MEASURE_UPD_SWEEP`: a sweep finished.
pub const UPDATE_SWEEP: u8 = 1 << 0;
/// `MEASURE_UPD_FREQ`: the active marker moved.
pub const UPDATE_FREQUENCY: u8 = 1 << 1;
/// `MARKERS_MAX`.
const MARKERS: u8 = 8;

/// What the modules read from the instrument state and move in it. Each method
/// names the C object or function it stands for.
pub trait Instrument {
    /// `current_props._measure`.
    fn measure_mode(&self) -> u8;
    /// Assigns `current_props._measure`.
    fn set_measure_mode(&mut self, mode: u8);
    /// `(props_mode & DOMAIN_MODE) == DOMAIN_TIME`.
    fn time_domain(&self) -> bool;
    /// `sweep_points`.
    fn sweep_points(&self) -> u16;
    /// `frequency0` and `frequency1`, the configured ends of the sweep.
    fn sweep_range(&self) -> (u32, u32);
    /// `getFrequency`. The modules ask only for indexes below `sweep_points`.
    fn frequency(&self, index: u16) -> u32;
    /// `getFrequencyStep`.
    fn frequency_step(&self) -> u32;
    /// `measured[channel][index]`: channel 0 is S11, 1 is S21. The modules ask
    /// only for indexes below `sweep_points`.
    fn sample(&self, channel: usize, index: u16) -> [f32; 2];
    /// `active_marker`; -1 when there is none.
    fn active_marker(&self) -> i8;
    /// `markers[marker].index`, asked only for a marker from 0 to 7. Any
    /// stored value will do: the modules bound it.
    fn marker_index(&self, marker: i8) -> u16;
    /// `get_marker_frequency`: 0 when `marker` is out of range.
    fn marker_frequency(&self, marker: i8) -> u32;
    /// `set_marker_index`: ignores marker -1 and an index outside the sweep.
    fn set_marker_index(&mut self, marker: i8, index: u16);
    /// `config._measure_r`, the S21 fixture's load resistance in ohms.
    fn measure_resistance(&self) -> f32;
    /// `velocity_factor`, percent.
    fn velocity_factor(&self) -> u8;
}

/// The arguments `measure.c` passes to `cell_printf`. The variant names are
/// those of the formatter's argument type (`vna_core::fmt::Arg`, T07), which
/// replaces this type once it lands.
#[derive(Clone, Copy)]
pub enum Arg {
    Signed(i32),
    Unsigned(u32),
    Float(f32),
    Char(u8),
}

/// `cell_printf` (plot.c:359), implemented by the plot.
pub trait CellText {
    /// Format `pattern` with the firmware formatter and draw it at (`x`, `y`)
    /// in the current cell, with `cell_printf`'s clip test. `pattern` can hold
    /// firmware glyph bytes.
    fn print(&mut self, x: i32, y: i32, pattern: &[u8], args: &[Arg]);
}

/// The point of the sweep that `marker` is on. The stored index is saved device
/// state, which C uses unchecked: it can lie past the sweep.
fn marker_point<I: Instrument>(instrument: &I, marker: i8) -> u16 {
    let last = instrument.sweep_points().saturating_sub(1);
    instrument.marker_index(marker).min(last)
}

/// `STR_MEASURE_X`, `_Y`, `_WIDTH`, `_HEIGHT` and `CELLHEIGHT` of one board.
#[derive(Clone, Copy)]
pub struct Layout {
    pub x: i32,
    pub y: i32,
    /// A third of the text area.
    pub width: i32,
    /// Line pitch.
    pub height: i32,
    pub cell_height: i32,
}

/// What differs between the boards.
#[derive(Clone, Copy)]
pub struct Board {
    pub layout: Layout,
    /// `vna_sqrtf`.
    pub sqrtf: fn(f32) -> f32,
    /// The C conversion `(freq_t)x`. The two targets disagree on NaN.
    pub to_u32: fn(f32) -> u32,
}

impl Board {
    /// NanoVNA-H: 320×240 display, no FPU.
    pub const H: Self = Self {
        layout: Layout {
            x: 10,
            y: 80,
            width: 60,
            height: 12,
            cell_height: 32,
        },
        sqrtf: math::sqrtf_f072,
        to_u32: math::f32_to_u32,
    };
    /// NanoVNA-H4: 480×320 display; `vsqrt` and `vcvt`.
    pub const H4: Self = Self {
        layout: Layout {
            x: 15,
            y: 80,
            width: 70,
            height: 12,
            cell_height: 32,
        },
        sqrtf: math::sqrtf_f303,
        to_u32: |x| x as u32,
    };
}

/// The measurement modes, numbered as the saved `_measure` property.
#[derive(Clone, Copy, Default, PartialEq, Eq)]
pub enum Mode {
    #[default]
    None,
    LcMatch,
    ShuntLc,
    SeriesLc,
    SeriesXtal,
    Filter,
    Cable,
    Resonance,
}

impl Mode {
    /// `None` for a value at or past `MEASURE_END`.
    pub const fn from_u8(value: u8) -> Option<Self> {
        Some(match value {
            0 => Self::None,
            1 => Self::LcMatch,
            2 => Self::ShuntLc,
            3 => Self::SeriesLc,
            4 => Self::SeriesXtal,
            5 => Self::Filter,
            6 => Self::Cable,
            7 => Self::Resonance,
            _ => return None,
        })
    }

    /// `measure[].option` (`plot_get_measure_channels`): the channels a sweep
    /// must measure for this module, bit 0 for S11 and bit 1 for S21.
    pub const fn channels(self) -> u8 {
        MODULES[self as usize][0]
    }

    /// `measure[].update`: the flags that make `prepare` run.
    const fn updates(self) -> u8 {
        MODULES[self as usize][1]
    }

    /// Which result type the module keeps, as [`Results::family`] numbers them.
    const fn family(self) -> u8 {
        MODULES[self as usize][2]
    }
}

const BOTH: u8 = UPDATE_SWEEP | UPDATE_FREQUENCY;

/// `measure[]` (plot.c:1129) by mode number: `option`, `update` and, where C
/// keeps its two function pointers, the result type. [`Results`] holds that
/// value with its type, so the call itself is a match on it.
#[rustfmt::skip]
const MODULES: [[u8; 3]; 8] = [
    [0, 0, 0],                                                       // none
    [0, BOTH, 1],                                                    // L/C match
    [2, UPDATE_SWEEP, 2], [2, UPDATE_SWEEP, 2], [2, UPDATE_SWEEP, 2], // shunt, series, crystal
    [2, UPDATE_SWEEP, 3],                                            // filter
    [1, BOTH, 4],                                                    // cable
    [1, BOTH, 5],                                                    // resonance
];

/// `measure_enable`: the mode whose annotation is on the screen. The plot
/// selects the measure colour before drawing when this is not [`Mode::None`].
pub fn active_mode<I: Instrument>(instrument: &I) -> Option<Mode> {
    if instrument.time_domain() {
        return None;
    }
    Mode::from_u8(instrument.measure_mode())
}

/// What [`Measure::prepare`] asks the plot to redraw.
#[derive(Clone, Copy)]
pub struct Redraw {
    /// Text lines of the annotation to invalidate, 0 for none.
    pub rows: u8,
    /// `markmap_all_markers`.
    pub markers: bool,
}

impl Redraw {
    const NOTHING: Self = Self::rows(0);

    const fn rows(rows: u8) -> Self {
        Self {
            rows,
            markers: false,
        }
    }

    /// The `invalidate_rect` arguments in pixels: x0, y0, x1, y1.
    pub fn area(self, layout: &Layout) -> Option<[i32; 4]> {
        (self.rows != 0).then(|| {
            [
                layout.x,
                layout.y,
                layout.x + 3 * layout.width,
                layout.y + i32::from(self.rows) * layout.height,
            ]
        })
    }
}

/// The result of the last module run: C's `measure_memory` union.
///
/// C keeps the previous module's bytes after a mode change; here a module
/// starts from zeros, as C does after power-up. The difference shows only if C
/// draws before the new module has written its result.
#[derive(Clone, Copy)]
pub enum Results {
    Empty,
    LcMatch(LcMatch),
    Series(Series),
    Filter(Filter),
    Cable(Cable),
    Resonances(Resonances),
}

impl Results {
    fn family(&self) -> u8 {
        match self {
            Self::Empty => 0,
            Self::LcMatch(_) => 1,
            Self::Series(_) => 2,
            Self::Filter(_) => 3,
            Self::Cable(_) => 4,
            Self::Resonances(_) => 5,
        }
    }

    /// Make this the zeroed result of `mode`'s module. In place: a returned
    /// value is built elsewhere and copied, which links `__aeabi_memcpy4`.
    #[inline(never)]
    fn reset(&mut self, mode: Mode) {
        match mode {
            Mode::None => *self = Self::Empty,
            Mode::LcMatch => *self = Self::LcMatch(LcMatch::default()),
            Mode::ShuntLc | Mode::SeriesLc | Mode::SeriesXtal => {
                *self = Self::Series(Series::default());
            }
            Mode::Filter => *self = Self::Filter(Filter::default()),
            Mode::Cable => *self = Self::Cable(Cable::default()),
            Mode::Resonance => *self = Self::Resonances(Resonances::default()),
        }
    }
}

/// The measurement state of one instrument.
pub struct Measure {
    /// `data_update` (plot.c:1110).
    flags: u8,
    /// `real_cable_len` (measure.c:698) in metres, 0 when none was entered.
    pub cable_length: f32,
    results: Results,
}

impl Default for Measure {
    fn default() -> Self {
        Self::new()
    }
}

impl Measure {
    pub const fn new() -> Self {
        Self {
            flags: 0,
            cable_length: 0.0,
            results: Results::Empty,
        }
    }

    pub fn results(&self) -> &Results {
        &self.results
    }

    /// `plot_set_measure_mode`. False for a mode outside the list, which is
    /// ignored; after true the plot redraws its area.
    pub fn set_mode<I: Instrument>(&mut self, instrument: &mut I, mode: u8) -> bool {
        if Mode::from_u8(mode).is_none() {
            return false;
        }
        instrument.set_measure_mode(mode);
        self.flags = u8::MAX;
        true
    }

    /// `measure_set_flag`.
    pub fn set_flag(&mut self, flag: u8) {
        self.flags |= flag;
    }

    /// `measure_prepare`: compute the active module's result if its flags ask.
    pub fn prepare<I: Instrument>(&mut self, instrument: &mut I, board: &Board) -> Redraw {
        // Without a module on screen the flags are kept for later.
        let Some(mode) = active_mode(instrument) else {
            return Redraw::NOTHING;
        };
        let flags = core::mem::take(&mut self.flags);
        if flags & mode.updates() == 0 {
            return Redraw::NOTHING;
        }
        if self.results.family() != mode.family() {
            self.results.reset(mode);
        }
        match &mut self.results {
            Results::Empty => Redraw::NOTHING,
            Results::LcMatch(result) => result.prepare(instrument, board),
            Results::Series(result) => result.prepare(mode, instrument, board),
            Results::Filter(result) => result.prepare(instrument, board),
            Results::Cable(result) => result.prepare(flags, instrument, board, self.cable_length),
            Results::Resonances(result) => result.prepare(flags, instrument, board),
        }
    }

    /// `cell_draw_measure`: print the active module's annotation into the cell
    /// whose origin is (`x0`, `y0`).
    pub fn draw<I: Instrument, T: CellText>(
        &self,
        instrument: &I,
        text: &mut T,
        board: &Board,
        x0: i32,
        y0: i32,
    ) {
        let Some(mode) = active_mode(instrument) else {
            return;
        };
        let mut zeroed = Results::Empty;
        let results = if self.results.family() == mode.family() {
            &self.results
        } else {
            zeroed.reset(mode);
            &zeroed
        };
        let mut cell = Cell {
            text,
            x: board.layout.x - x0,
            y: board.layout.y - y0,
            height: board.layout.height,
        };
        let velocity_factor = instrument.velocity_factor();
        annotate(
            results,
            &mut cell,
            &board.layout,
            self.cable_length,
            velocity_factor,
        );
    }
}

/// The `draw_*` function of the result at hand. Not inlined, so that choosing the
/// result does not copy it into every arm.
#[inline(never)]
fn annotate<T: CellText>(
    results: &Results,
    cell: &mut Cell<'_, T>,
    layout: &Layout,
    cable_length: f32,
    velocity_factor: u8,
) {
    match results {
        Results::Empty => {}
        Results::LcMatch(result) => result.draw(cell, layout),
        Results::Series(result) => result.draw(cell),
        Results::Filter(result) => result.draw(cell, layout.width),
        Results::Cable(result) => result.draw(cell, cable_length, velocity_factor),
        Results::Resonances(result) => result.draw(cell),
    }
}
