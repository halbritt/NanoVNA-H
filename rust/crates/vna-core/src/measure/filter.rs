//! S21 filter analysis (measure.c:598–690).

use super::cell::Cell;
use super::search::{LEFT, RIGHT, search_peak, search_value};
use super::{Board, CellText, Instrument, Redraw, values};
use crate::fmt::Arg;
use crate::math;

/// The attenuations below the maximum that are searched for: `filter_att`.
const ATTENUATION: [f32; 4] = [3.0, 6.0, 10.0, 20.0];
/// Below this maximum there is no filter.
const THRESHOLD: f32 = -50.0;

/// One side of a response (`s21_pass`).
#[derive(Clone, Copy, Default)]
pub struct Pass {
    /// Frequencies at -3, -6, -10 and -20 dB; 0 when not reached.
    pub f: [f32; 4],
    /// Roll-off in dB per decade and per octave; 0 when unknown.
    pub decade: f32,
    pub octave: f32,
}

/// `s21_filter_measure_t`.
#[derive(Clone, Copy, Default)]
pub struct Filter {
    pub fmax: f32,
    pub vmax: f32,
    /// Above the maximum: the low-pass edge.
    pub lo_pass: Pass,
    /// Below the maximum: the high-pass edge.
    pub hi_pass: Pass,
    /// Band-pass centre, 0 unless both -3 dB points exist.
    pub f_center: f32,
    pub bw_3db: f32,
    pub bw_6db: f32,
    pub q: f32,
}

/// `s21logmag`.
fn magnitude<I: Instrument>(instrument: &I, i: u16) -> f32 {
    values::logmag(instrument.sample(1, i))
}

/// `find_filter_pass`: markers 1 and 2 go to the -3 dB points.
fn find_pass<I: Instrument>(
    instrument: &mut I,
    board: &Board,
    max: f32,
    pass: &mut Pass,
    mut index: u16,
    step: i16,
) {
    let mut marker = if step == LEFT { 1 } else { 2 };
    for (f, attenuation) in pass.f.iter_mut().zip(ATTENUATION) {
        *f = search_value(
            instrument,
            board,
            &mut index,
            max - attenuation,
            magnitude,
            step,
            marker,
        );
        marker = -1;
    }
    pass.decade = 0.0;
    pass.octave = 0.0;
    if pass.f[2] != 0.0 && pass.f[3] != 0.0 {
        let k = (math::logf(pass.f[3]) - math::logf(pass.f[2])).abs();
        // The 10 dB between the two points over their frequency ratio.
        pass.decade = 10.0 * core::f32::consts::LN_10 / k;
        pass.octave = 10.0 * core::f32::consts::LN_2 / k;
    }
}

impl Filter {
    /// `prepare_filter`.
    pub(super) fn prepare<I: Instrument>(&mut self, instrument: &mut I, board: &Board) -> Redraw {
        let (peak, vmax) = search_peak(instrument, magnitude, true);
        self.vmax = vmax;
        if vmax >= THRESHOLD {
            instrument.set_marker_index(0, peak);
            self.fmax = instrument.frequency(peak) as f32;
            find_pass(instrument, board, vmax, &mut self.hi_pass, peak, LEFT);
            find_pass(instrument, board, vmax, &mut self.lo_pass, peak, RIGHT);
            self.f_center = self.lo_pass.f[0] * self.hi_pass.f[0];
            if self.f_center != 0.0 {
                self.bw_3db = self.lo_pass.f[0] - self.hi_pass.f[0];
                self.bw_6db = self.lo_pass.f[1] - self.hi_pass.f[1];
                self.f_center = (board.sqrtf)(self.f_center);
                self.q = self.f_center / self.bw_3db;
            }
        }
        Redraw::rows(10)
    }

    /// `draw_filter_result`. `width` is a third of the text area.
    pub(super) fn draw<T: CellText + ?Sized>(&self, cell: &mut Cell<'_, T>, width: i32) {
        cell.text(b"S21 FILTER");
        if self.vmax < THRESHOLD {
            return;
        }
        let band_pass = self.f_center != 0.0;
        let peak = if band_pass { self.f_center } else { self.fmax };
        cell.floats(b"f: %.6FHz (%FdB)", peak, self.vmax);
        if band_pass {
            for &(db, bandwidth) in &[(3, self.bw_3db), (6, self.bw_6db)] {
                cell.print(
                    b"Bw (-%ddB): %.6FHz",
                    &[Arg::Signed(db), Arg::Float(bandwidth)],
                );
            }
            cell.float(b"Q: %F", self.q);
        }
        let lower_edge = self.hi_pass.f[0] != 0.0;
        let upper_edge = self.lo_pass.f[0] != 0.0;
        if !(lower_edge || upper_edge) {
            return;
        }
        // Columns: 20 % labels, 40 % lower edge, 40 % upper edge.
        let top = cell.y;
        cell.down();
        cell.print(b"f(-%d):", &[Arg::Signed(3)]);
        cell.print(b"f(-%d):", &[Arg::Signed(6)]);
        cell.text(b"Roll:");
        cell.x += 3 * width * 2 / 10;
        if lower_edge {
            cell.y = top;
            let name: &[u8] = if band_pass { b"Low-side" } else { b"High-pass" };
            draw_pass(cell, &self.hi_pass, name);
            cell.x += 3 * width * 4 / 10;
        }
        if upper_edge {
            cell.y = top;
            let name: &[u8] = if band_pass { b"High-side" } else { b"Low-pass" };
            draw_pass(cell, &self.lo_pass, name);
        }
    }
}

/// `draw_s21_pass`: one column of the edge table.
fn draw_pass<T: CellText + ?Sized>(cell: &mut Cell<'_, T>, pass: &Pass, name: &[u8]) {
    cell.text(name);
    for &f in &[pass.f[0], pass.f[1]] {
        if f != 0.0 {
            cell.float(b"%.6FHz", f);
        } else {
            cell.down();
        }
    }
    if pass.decade != 0.0 {
        cell.float(b"%FdB/dec", pass.decade);
        cell.float(b"%FdB/oct", pass.octave);
    }
}
