//! S11 resonance search (measure.c:768–831).

use super::cell::Cell;
use super::search::{RIGHT, sample_at, search_peak, search_value};
use super::{Board, CellText, Instrument, Redraw, UPDATE_SWEEP, values};
use crate::fmt::Arg;

/// `MEASURE_RESONANCE_COUNT`.
const COUNT: usize = 6;

/// A frequency with X = 0 and the impedance there.
#[derive(Clone, Copy, Default)]
pub struct Resonance {
    pub f: u32,
    pub r: f32,
    pub x: f32,
}

/// `s11_resonance_measure_t`.
#[derive(Clone, Copy, Default)]
pub struct Resonances {
    pub data: [Resonance; COUNT],
    pub count: u8,
}

/// `s11_resonance_value`.
fn reactive<I: Instrument>(instrument: &I, i: u16) -> f32 {
    instrument.sample(0, i)[1]
}

/// `s11_resonance_min`: |X|.
fn reactance_size<I: Instrument>(instrument: &I, i: u16) -> f32 {
    values::reactance(instrument.sample(0, i)).abs()
}

impl Resonances {
    /// `prepare_s11_resonance`.
    pub(super) fn prepare<I: Instrument>(
        &mut self,
        flags: u8,
        instrument: &mut I,
        board: &Board,
    ) -> Redraw {
        if flags & UPDATE_SWEEP != 0 {
            self.sweep(instrument, board);
        }
        Redraw::rows(COUNT as u8 + 1)
    }

    fn sweep<I: Instrument>(&mut self, instrument: &mut I, board: &Board) {
        let mut found = 0;
        let mut x = 0;
        while found < COUNT {
            let zero = search_value(instrument, board, &mut x, 0.0, reactive, RIGHT, -1);
            let f = (board.to_u32)(zero);
            if f == 0 {
                break;
            }
            if self.add(instrument, found, f) {
                found += 1;
            }
            x = x.wrapping_add(1);
        }
        // With no crossing, report the point of smallest |X|.
        if found == 0 {
            let (x, _) = search_peak(instrument, reactance_size, false);
            if x != 0 && self.add(instrument, 0, instrument.frequency(x)) {
                found = 1;
            }
        }
        self.count = found as u8;
    }

    /// `add_resonance_value`.
    fn add<I: Instrument>(&mut self, instrument: &I, slot: usize, f: u32) -> bool {
        let (Some(data), Some(entry)) = (sample_at(instrument, 0, f), self.data.get_mut(slot))
        else {
            return false;
        };
        *entry = Resonance {
            f,
            r: values::resistance(data),
            x: values::reactance(data),
        };
        true
    }

    /// `draw_s11_resonance`.
    pub(super) fn draw<T: CellText + ?Sized>(&self, cell: &mut Cell<'_, T>) {
        cell.text(b"S11 RESONANCE");
        if self.count == 0 {
            cell.text(b"Not found");
            return;
        }
        for entry in self.data.iter().take(usize::from(self.count)) {
            cell.print(
                b"%qHz, %F%+jF\x1E",
                &[
                    Arg::Unsigned(entry.f),
                    Arg::Float(entry.r),
                    Arg::Float(entry.x),
                ],
            );
        }
    }
}
