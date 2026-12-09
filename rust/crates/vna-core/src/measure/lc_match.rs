//! L/C matching of the load at the active marker (measure.c:296–446).

use super::cell::Cell;
use super::search::quadratic;
use super::{Board, CellText, Instrument, Layout, Redraw, marker_point, values};
use crate::fmt::Arg;

/// One L network, as reactances in ohms (`t_lc_match`).
#[derive(Clone, Copy, Default)]
pub struct LcSolution {
    /// Across the source.
    pub xps: f32,
    /// In series.
    pub xs: f32,
    /// Across the load.
    pub xpl: f32,
}

/// `lc_match_array_t`.
#[derive(Clone, Copy, Default)]
pub struct LcMatch {
    pub hz: u32,
    pub r0: f32,
    pub solutions: [LcSolution; 4],
    /// Solutions found: -1 when none is possible, 0 when none is needed.
    pub count: i16,
}

impl LcMatch {
    /// `prepare_lc_match`.
    pub(super) fn prepare<I: Instrument>(&mut self, instrument: &I, board: &Board) -> Redraw {
        let marker = instrument.active_marker();
        let hz = instrument.marker_frequency(marker);
        if hz == 0 {
            return Redraw::NOTHING;
        }
        self.r0 = values::PORT_Z;
        self.hz = hz;
        let load = instrument.sample(0, marker_point(instrument, marker));
        self.count = self.solve(load, board.sqrtf);
        Redraw::rows(6)
    }

    /// `lc_match_calc`.
    fn solve(&mut self, load: [f32; 2], sqrtf: fn(f32) -> f32) -> i16 {
        let r0 = self.r0;
        let rl = values::resistance(load);
        let xl = values::reactance(load);
        if rl <= 0.5 {
            return -1;
        }
        let q = xl / rl;
        let vswr = values::swr(load, sqrtf);
        if vswr <= 1.1 || q >= 100.0 {
            return 0;
        }
        // With R within 0.91..1.1 of R0 a series reactance alone gives SWR < 1.1.
        if (rl * 1.1) > r0 && rl < (r0 * 1.1) {
            self.solutions[0] = LcSolution {
                xps: 0.0,
                xs: -xl,
                xpl: 0.0,
            };
            return 1;
        }
        let (pairs, _) = self.solutions.as_chunks_mut::<2>();
        let [first, second] = pairs else { return -1 };
        let mut count = 0;
        let mut low = first;
        if rl >= r0 || rl * rl + xl * xl > r0 * rl {
            high_impedance(r0, rl, xl, sqrtf, low);
            if rl >= r0 {
                return 2;
            }
            count = 2;
            low = second;
        }
        low_impedance(r0, rl, xl, sqrtf, low);
        count + 2
    }

    /// `draw_lc_match`.
    pub(super) fn draw<T: CellText + ?Sized>(&self, cell: &mut Cell<'_, T>, layout: &Layout) {
        let (width, bottom) = (layout.width, layout.cell_height);
        let left = cell.x;
        cell.float(b"L/C match for source Z0 = %0.1f\x1E", self.r0);
        if cell.y >= bottom {
            return;
        }
        if self.count < 0 {
            cell.text(b"No LC match for this");
        } else if self.count == 0 {
            cell.text(b"No need for LC match");
        } else {
            // Three calls as in C: a list of strings would cost a table.
            let heading = cell.y;
            cell.text(b"Src shunt");
            (cell.x, cell.y) = (left + width, heading);
            cell.text(b"Series");
            (cell.x, cell.y) = (left + 2 * width, heading);
            cell.text(b"Load shunt");
            for solution in self.solutions.iter().take(self.count as usize) {
                let row = cell.y;
                if row >= bottom {
                    return;
                }
                cell.x = left;
                for &x in &[solution.xps, solution.xs, solution.xpl] {
                    cell.y = row;
                    component(cell, self.hz, x);
                    cell.x += width;
                }
                cell.y = row + cell.height;
            }
        }
    }
}

/// `lc_match_calc_hi`: the two solutions when R + X²/R is above R0.
fn high_impedance(r0: f32, rl: f32, xl: f32, sqrtf: fn(f32) -> f32, out: &mut [LcSolution; 2]) {
    let a = r0 - rl;
    let b = 2.0 * xl * r0;
    let c = r0 * (xl * xl + rl * rl);
    for (solution, &xp) in out.iter_mut().zip(&quadratic(a, b, c, sqrtf)) {
        let x1 = xl + xp;
        solution.xs = xp * xp * x1 / (rl * rl + x1 * x1) - xp;
        solution.xps = 0.0;
        solution.xpl = xp;
    }
}

/// `lc_match_calc_lo`: the two solutions when R is below R0.
fn low_impedance(r0: f32, rl: f32, xl: f32, sqrtf: fn(f32) -> f32, out: &mut [LcSolution; 2]) {
    let b = 2.0 * xl;
    let c = rl * rl + xl * xl - r0 * rl;
    let roots = quadratic(1.0, b, c, sqrtf);
    let rl1 = rl - r0;
    for (solution, &xs) in out.iter_mut().zip(&roots) {
        let x1 = xl + xs;
        solution.xs = xs;
        solution.xps = -r0 * r0 * x1 / (rl1 * rl1 + x1 * x1);
        solution.xpl = 0.0;
    }
}

/// `lc_match_x_str`: the capacitor or inductor with reactance `x` at `hz`.
fn component<T: CellText + ?Sized>(cell: &mut Cell<'_, T>, hz: u32, mut x: f32) {
    if x.is_nan() || x == 0.0 {
        return;
    }
    let unit = if x < 0.0 {
        x = -1.0 / x;
        b'F'
    } else {
        b'H'
    };
    let value = x / (core::f32::consts::TAU * hz as f32);
    cell.print(b"%4.2F%c", &[Arg::Float(value), Arg::Char(unit)]);
}
