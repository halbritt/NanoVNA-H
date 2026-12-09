//! S11 cable measurement of an open cable (measure.c:693–766).

use super::cell::Cell;
use super::search::{RIGHT, parabolic_regression, sample_at, search_value};
use super::{
    Board, CellText, Instrument, MARKERS, Redraw, UPDATE_FREQUENCY, UPDATE_SWEEP, marker_point,
    values,
};
use crate::fmt::Arg;

/// `SPEED_OF_LIGHT` in m/s.
const SPEED_OF_LIGHT: f32 = 299_792_458.0;

/// `s11_cable_measure_t`, without its two unused fields.
#[derive(Clone, Copy, Default)]
pub struct Cable {
    /// Active marker frequency in Hz.
    pub freq: f32,
    /// Characteristic impedance in ohms, 0 when unknown.
    pub r: f32,
    /// Length in metres, 0 when no resonance was found.
    pub len: f32,
    /// Loss in dB at `freq`, from the fitted curve.
    pub mloss: f32,
    /// Velocity factor in percent, computed when a length was entered.
    pub vf: f32,
    /// Loss fit `a + b √f + c f`, `f` in GHz.
    pub a: f32,
    pub b: f32,
    pub c: f32,
}

/// `s11imag`.
fn reactive<I: Instrument>(instrument: &I, i: u16) -> f32 {
    instrument.sample(0, i)[1]
}

impl Cable {
    /// `prepare_s11_cable`.
    pub(super) fn prepare<I: Instrument>(
        &mut self,
        flags: u8,
        instrument: &mut I,
        board: &Board,
        cable_length: f32,
    ) -> Redraw {
        if flags & UPDATE_SWEEP != 0 {
            self.sweep(instrument, board, cable_length);
        }
        let marker = instrument.active_marker();
        // C tests for -1 only, and reads past its markers for other numbers.
        if flags & (UPDATE_SWEEP | UPDATE_FREQUENCY) != 0 && (marker as u8) < MARKERS {
            self.freq = instrument.frequency(marker_point(instrument, marker)) as f32;
            let ghz = self.freq * 1e-9;
            self.mloss = self.a + self.b * (board.sqrtf)(ghz) + self.c * ghz;
        }
        Redraw::rows(6)
    }

    fn sweep<I: Instrument>(&mut self, instrument: &mut I, board: &Board, cable_length: f32) {
        self.r = 0.0;
        self.len = 0.0;
        self.vf = 0.0;
        let mut x = 0;
        let first_zero = search_value(instrument, board, &mut x, 0.0, reactive, RIGHT, -1);
        let f1 = (board.to_u32)(first_zero);
        if f1 != 0 {
            // The first X = 0 is at a quarter wave. Metres per percent of VF.
            let electric_length = (SPEED_OF_LIGHT / 400.0) / f1 as f32;
            if cable_length != 0.0 {
                self.len = cable_length;
                self.vf = cable_length / electric_length;
            } else {
                self.len = f32::from(instrument.velocity_factor()) * electric_length;
            }
            // Z0 is |X| an eighth of a wave in.
            if let Some(data) = sample_at(instrument, 0, f1 / 2) {
                self.r = values::reactance(data).abs();
            }
        }
        let (points, sqrtf) = (instrument.sweep_points(), board.sqrtf);
        let view: &I = instrument;
        [self.a, self.b, self.c] = parabolic_regression(
            points,
            |i| sqrtf(view.frequency(i) as f32 * 1e-9),
            // Half the return loss: the loss of one pass.
            |i| -0.5 * values::logmag(view.sample(0, i)),
        );
    }

    /// `draw_s11_cable`.
    pub(super) fn draw<T: CellText + ?Sized>(
        &self,
        cell: &mut Cell<'_, T>,
        cable_length: f32,
        velocity_factor: u8,
    ) {
        cell.text(b"S11 CABLE");
        if self.r != 0.0 {
            cell.float(b"Z0 = %F\x1E", self.r);
        }
        if self.vf != 0.0 {
            cell.floats(b"VF=%.2f%% (Length = %Fm)", self.vf, cable_length);
        } else if self.len != 0.0 {
            let velocity_factor = Arg::Signed(i32::from(velocity_factor));
            cell.print(
                b"Length = %Fm (VF=%d%%)",
                &[Arg::Float(self.len), velocity_factor],
            );
        }
        cell.floats(b"Loss = %FdB at %.4FHz", self.mloss, self.freq);
        if self.len != 0.0 {
            let per_100m = self.mloss * 100.0 / self.len;
            cell.floats(b"Att = %FdB/100m at %.4FHz", per_100m, self.freq);
        }
    }
}
