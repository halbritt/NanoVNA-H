//! S21 shunt LC, series LC and series crystal (measure.c:449–596), after the
//! phase-shift method for crystal motional parameters.

use core::f32::consts::TAU;

use super::cell::Cell;
use super::search::{LEFT, RIGHT, search_peak, search_value};
use super::{Board, CellText, Instrument, Mode, Redraw};
use crate::fmt::Arg;

/// `s21_analysis_t`.
#[derive(Clone, Copy, Default)]
pub struct Series {
    /// The analysis that ran, which names the result (C keeps the string).
    pub analysis: Mode,
    /// Series resonance in Hz, 0 when not found.
    pub freq: u32,
    /// Parallel resonance of a crystal in Hz, 0 when not found.
    pub freq1: u32,
    pub df: u32,
    pub l: f32,
    pub c: f32,
    /// Parallel capacitance of a crystal.
    pub c1: f32,
    pub r: f32,
    pub q: f32,
}

/// `s21pow2`: |S21|².
fn power<I: Instrument>(instrument: &I, i: u16) -> f32 {
    let [re, im] = instrument.sample(1, i);
    re * re + im * im
}

/// `s21tan`: tan of the S21 phase.
fn tangent<I: Instrument>(instrument: &I, i: u16) -> f32 {
    let [re, im] = instrument.sample(1, i);
    im / re
}

impl Series {
    /// The first line of the annotation; empty before any analysis.
    pub fn header(&self) -> &'static [u8] {
        match self.analysis {
            Mode::ShuntLc => b"LC-SHUNT",
            Mode::SeriesLc => b"LC-SERIES",
            Mode::SeriesXtal => b"XTAL-SERIES",
            _ => b"",
        }
    }

    /// `prepare_series`.
    pub(super) fn prepare<I: Instrument>(
        &mut self,
        mode: Mode,
        instrument: &mut I,
        board: &Board,
    ) -> Redraw {
        // The draw step reads these two to tell whether anything was found.
        self.freq = 0;
        self.freq1 = 0;
        self.analysis = mode;
        let rows: u8 = match mode {
            Mode::ShuntLc => {
                self.shunt(instrument, board);
                4
            }
            Mode::SeriesLc => {
                self.series(instrument, board);
                4
            }
            _ => {
                self.crystal(instrument, board);
                6
            }
        };
        Redraw {
            rows,
            markers: true,
        }
    }

    /// `analysis_lcshunt`.
    fn shunt<I: Instrument>(&mut self, instrument: &mut I, board: &Board) {
        let (peak, minimum) = search_peak(instrument, power, false);
        let attenuation = (board.sqrtf)(minimum);
        let load = instrument.measure_resistance();
        self.r = load * attenuation / (2.0 * (1.0 - attenuation));
        if self.r < 0.0 {
            return;
        }
        instrument.set_marker_index(0, peak);
        let tan45 = load / (load + 4.0 * self.r);
        let mut x = peak;
        let f1 = search_value(instrument, board, &mut x, -tan45, tangent, LEFT, 1);
        if f1 == 0.0 {
            return;
        }
        let mut x = peak;
        let f2 = search_value(instrument, board, &mut x, tan45, tangent, RIGHT, 2);
        if f2 == 0.0 {
            return;
        }
        let bandwidth = f2 - f1;
        let fpeak = (board.sqrtf)(f2 * f1);
        self.freq = (board.to_u32)(fpeak);
        self.q = fpeak / bandwidth;
        self.l = self.r / (TAU * bandwidth);
        self.c = bandwidth / (TAU * fpeak * fpeak * self.r);
    }

    /// `analysis_lcseries`.
    fn series<I: Instrument>(&mut self, instrument: &mut I, board: &Board) {
        let (peak, maximum) = search_peak(instrument, power, true);
        if peak == 0 || peak >= instrument.sweep_points() - 1 {
            return;
        }
        let load = instrument.measure_resistance();
        // Motional resistance.
        self.r = 2.0 * load * (1.0 / (board.sqrtf)(maximum) - 1.0);
        if self.r < 0.0 {
            return;
        }
        instrument.set_marker_index(0, peak);
        let mut x = peak;
        let f1 = search_value(instrument, board, &mut x, 1.0, tangent, LEFT, 1);
        if f1 == 0.0 {
            return;
        }
        let mut x = peak;
        let f2 = search_value(instrument, board, &mut x, -1.0, tangent, RIGHT, 2);
        if f2 == 0.0 {
            return;
        }
        let bandwidth = f2 - f1;
        let fpeak = (board.sqrtf)(f2 * f1);
        // The device sees the source and load resistance besides its own.
        let total = 2.0 * load + self.r;
        self.freq = (board.to_u32)(fpeak);
        self.l = total / (TAU * bandwidth);
        self.c = bandwidth / (TAU * fpeak * fpeak * total);
        self.q = TAU * fpeak * self.l / self.r;
    }

    /// `analysis_xtalseries`: the series analysis, then the |S21| minimum.
    fn crystal<I: Instrument>(&mut self, instrument: &mut I, board: &Board) {
        self.series(instrument, board);
        let (peak, _) = search_peak(instrument, power, false);
        if peak == 0 || peak >= instrument.sweep_points() - 1 {
            return;
        }
        instrument.set_marker_index(3, peak);
        let freq1 = instrument.frequency(peak);
        if freq1 < self.freq {
            return;
        }
        self.freq1 = freq1;
        self.df = freq1 - self.freq;
        self.c1 = self.c * self.freq as f32 / (2.0 * self.df as f32);
    }

    /// `draw_serial_result`.
    pub(super) fn draw<T: CellText + ?Sized>(&self, cell: &mut Cell<'_, T>) {
        cell.text(self.header());
        if self.freq == 0 && self.freq1 == 0 {
            cell.text(b"Not found");
            return;
        }
        if self.freq != 0 {
            cell.print(b"Fs=%qHz", &[Arg::Unsigned(self.freq)]);
            cell.print(
                b"Lm=%FH  Cm=%FF  Rm=%F\x1E",
                &[Arg::Float(self.l), Arg::Float(self.c), Arg::Float(self.r)],
            );
            cell.float(b"Q=%.3f", self.q);
        } else {
            // C moves down before the parallel resonance either way.
            cell.down();
        }
        if self.freq1 != 0 {
            cell.print(
                b"Fp=%qHz  \x17F=%d",
                &[Arg::Unsigned(self.freq1), Arg::Signed(self.df as i32)],
            );
            cell.float(b"Cp=%FF", self.c1);
        }
    }
}
