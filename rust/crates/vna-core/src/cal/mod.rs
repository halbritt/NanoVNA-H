//! Calibration standards, error terms and interpolation.
//!
//! Both boards use one binary32 operation order. The address references below
//! refer to the pinned F072 H.elf built from C baseline cb6427c9. F303 compares
//! against a higher-precision reference using the campaign's error bounds.

use core::num::NonZeroU64;

use crate::storage::Properties;

pub type Sample = [f32; 2];
pub const TERM_COUNT: usize = 5;
pub type ErrorTerms = [Sample; TERM_COUNT];

pub const LOAD: u16 = 1 << 0;
pub const OPEN: u16 = 1 << 1;
pub const SHORT: u16 = 1 << 2;
pub const THRU: u16 = 1 << 3;
pub const ISOLATION: u16 = 1 << 4;
pub const SOURCE_MATCH: u16 = 1 << 5;
pub const REFLECTION_TRACKING: u16 = 1 << 6;
pub const TRANSMISSION_TRACKING: u16 = 1 << 7;
pub const APPLY: u16 = 1 << 8;
pub const INTERPOLATED: u16 = 1 << 9;
pub const ENHANCED_RESPONSE: u16 = 1 << 10;

const DIRECTIVITY: usize = 0;
const SOURCE: usize = 1;
const REFLECTION: usize = 2;
const TRANSMISSION: usize = 3;
const LEAKAGE: usize = 4;
const ZERO: Sample = [0.0, 0.0];
const ONE: Sample = [1.0, 0.0];
const MIN_DENOMINATOR_SQUARED: f32 = 1e-12;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Grid {
    pub start: u32,
    pub stop: u32,
    pub points: u16,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct InvalidGrid;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(u8)]
pub enum Standard {
    Load,
    Open,
    Short,
    Thru,
    Isolation,
}

/// A raw Open, Short or Thru prevents use of all terms until the solve.
pub const fn can_apply(status: u16) -> bool {
    let raw = OPEN | SHORT | THRU;
    let solved = LOAD | SOURCE_MATCH | REFLECTION_TRACKING | TRANSMISSION_TRACKING | ISOLATION;
    status & raw == 0 && status & solved != 0
}

impl<const POINTS: usize> Properties<POINTS> {
    fn point_count(grid: Grid) -> Result<usize, InvalidGrid> {
        let points = usize::from(grid.points);
        if !(1..=POINTS).contains(&points) || grid.start > grid.stop {
            return Err(InvalidGrid);
        }
        Ok(points)
    }

    /// Record the complete measurement array, including its inactive tail.
    pub fn collect(
        &mut self,
        grid: Grid,
        standard: Standard,
        measured: &[Sample; POINTS],
    ) -> Result<(), InvalidGrid> {
        Self::point_count(grid)?;
        self.calibration_power = self.power;
        if !self.calibration_on(grid) {
            self.set_calibration_grid(grid);
            self.calibration_status = 0;
        }
        let [ed, es, er, et, ex] = &mut self.calibration_data;
        let (target, clear) = match standard {
            Standard::Load => (ed, 0),
            Standard::Open => (es, SOURCE_MATCH | REFLECTION_TRACKING),
            Standard::Short => (er, SOURCE_MATCH | REFLECTION_TRACKING),
            Standard::Thru => (et, TRANSMISSION_TRACKING),
            Standard::Isolation => (ex, 0),
        };
        let set = 1 << standard as u8;
        self.calibration_status = (self.calibration_status & !(clear | APPLY)) | set;
        target.copy_from_slice(measured);
        Ok(())
    }

    pub fn update_interpolation_status(&mut self, sweep: Grid) {
        let interpolated = u16::from(!self.calibration_on(sweep)) * INTERPOLATED;
        self.calibration_status = (self.calibration_status & !INTERPOLATED) | interpolated;
    }

    fn calibration_on(&self, grid: Grid) -> bool {
        let frequency_diff =
            (self.calibration_start ^ grid.start) | (self.calibration_stop ^ grid.stop);
        (frequency_diff | u32::from(self.calibration_points ^ grid.points)) == 0
    }

    fn write_defaults(&mut self, points: usize, present: u16) {
        let masks = [
            LOAD,
            SOURCE_MATCH,
            REFLECTION_TRACKING,
            TRANSMISSION_TRACKING,
            ISOLATION,
        ];
        for (row, mask) in self.calibration_data.iter_mut().zip(masks) {
            if present & mask != 0 {
                continue;
            }
            let value = if mask & (REFLECTION_TRACKING | TRANSMISSION_TRACKING) != 0 {
                ONE
            } else {
                ZERO
            };
            fill(row, points, value);
        }
    }

    /// Supply identity terms for missing standards without setting their flags.
    pub fn defaults(&mut self) -> Result<(), InvalidGrid> {
        self.write_defaults(
            Self::point_count(self.calibration_grid())?,
            self.calibration_status,
        );
        Ok(())
    }

    /// Solve the collected standards in place, following `cal_done`.
    /// After success, the caller must detach the selected flash slot, as C
    /// does by setting `lastsaveid = NO_SAVE_SLOT` in main.c.
    // Collecting a standard services the console. It does not need the finish frame.
    #[inline(never)]
    pub fn finish(&mut self, sweep: Grid) -> Result<(), InvalidGrid> {
        let points = Self::point_count(self.calibration_grid())?;
        let mut status = self.calibration_status;
        // The raw Open, Short and Thru rows alias their solved terms. Preserve
        // those measurements when writing defaults for the missing terms.
        self.write_defaults(points, status | ((status & (OPEN | SHORT | THRU)) << 4));
        let [ed, es, er, et, ex] = &mut self.calibration_data;

        let reflection = status & (OPEN | SHORT);
        if reflection != 0 {
            let open_only = reflection == OPEN;
            if reflection == OPEN | SHORT {
                let active = es.get_mut(..points).ok_or(InvalidGrid)?;
                for ((open, &short), &load) in active.iter_mut().zip(&*er).zip(&*ed) {
                    *open = solve_source_match(*open, short, load);
                }
                status |= SOURCE_MATCH;
            } else {
                if open_only {
                    er.copy_from_slice(es);
                }
                fill(es, points, ZERO);
            }
            // C reuses the Short row for reflection tracking. For Open alone
            // the copied Open row takes its place and the sign is reversed.
            let active = er.get_mut(..points).ok_or(InvalidGrid)?;
            for ((short, &source), &load) in active.iter_mut().zip(&*es).zip(&*ed) {
                *short = solve_reflection(*short, source, load, open_only);
            }
            status = (status & !(OPEN | SHORT)) | REFLECTION_TRACKING;
        }

        if status & THRU != 0 {
            let active = et.get_mut(..points).ok_or(InvalidGrid)?;
            for (thru, &isolation) in active.iter_mut().zip(&*ex) {
                let [real, imag] = subtract(*thru, isolation);
                let squared = real * real + imag * imag;
                *thru = if invalid_denominator(squared) {
                    ONE
                } else {
                    // F072 cal_done (inlined eterm_calc_et), 0x08007ef4..0x08007f70:
                    // round one reciprocal and subtract in reverse for the imaginary part.
                    let inverse = 1.0 / squared;
                    [real * inverse, (isolation[1] - thru[1]) * inverse]
                };
            }
            status = (status & !THRU) | TRANSMISSION_TRACKING;
        }

        if can_apply(status) {
            status |= APPLY;
        }
        self.calibration_status = status;
        self.update_interpolation_status(sweep);
        Ok(())
    }

    fn copy_terms(&self, index: usize, output: &mut ErrorTerms) -> Result<(), InvalidGrid> {
        for (row, dest) in self.calibration_data.iter().zip(output) {
            *dest = *row.get(index).ok_or(InvalidGrid)?;
        }
        Ok(())
    }

    /// Read directly by index when measuring on the calibration grid.
    pub fn terms_at(&self, index: usize, output: &mut ErrorTerms) -> Result<(), InvalidGrid> {
        let points = usize::from(self.calibration_points);
        if index >= points || points > POINTS || self.calibration_start > self.calibration_stop {
            return Err(InvalidGrid);
        }
        self.copy_terms(index, output)
    }

    /// Interpolate to a frequency on a different grid. Across a synthesizer
    /// band boundary, extrapolate using the points on the requested side.
    pub fn interpolate(
        &self,
        frequency: u32,
        harmonic_level: &dyn Fn(u32) -> u32,
        output: &mut ErrorTerms,
    ) -> Result<(), InvalidGrid> {
        let grid = self.calibration_grid();
        let steps = Self::point_count(grid)? - 1;
        let Grid { start, stop, .. } = grid;
        if frequency <= start || steps == 0 {
            return self.copy_terms(0, output);
        }
        if frequency >= stop {
            return self.copy_terms(steps, output);
        }

        let span = NonZeroU64::new(u64::from(stop - start)).ok_or(InvalidGrid)?;
        let divisor = NonZeroU64::new(steps as u64).ok_or(InvalidGrid)?;
        let mut index = (u64::from(frequency - start) * divisor.get() / span) as usize;
        let rounded = span.get() * index as u64 + (steps / 2) as u64;
        let left = start + (rounded / divisor) as u32;
        let right = start + ((rounded + span.get()) / divisor) as u32;
        if frequency == left {
            return self.copy_terms(index, output);
        }
        let delta = right - left;
        let mut weight = if delta == 0 {
            0.0
        } else {
            (frequency - left) as f32 / delta as f32
        };

        let left_band = harmonic_level(left);
        if left_band != harmonic_level(right) {
            if left_band == harmonic_level(frequency) {
                if index == 0 {
                    return self.copy_terms(index, output);
                }
                index -= 1;
                weight += 1.0;
            } else {
                index += 1;
                if index == steps {
                    return self.copy_terms(index, output);
                }
                weight -= 1.0;
            }
        }

        // F072 cal_interpolate, 0x0800550c..0x080056bc: round the
        // subtraction, multiplication and addition in sequence.
        for (row, dest) in self.calibration_data.iter().zip(output) {
            let [left, right, ..] = row.get(index..).ok_or(InvalidGrid)? else {
                return Err(InvalidGrid);
            };
            *dest = [
                left[0] + weight * (right[0] - left[0]),
                left[1] + weight * (right[1] - left[1]),
            ];
        }
        Ok(())
    }
}

fn fill<const POINTS: usize>(row: &mut [Sample; POINTS], points: usize, value: Sample) {
    if let Some(active) = row.get_mut(..points) {
        active.fill(value);
    }
}

fn solve_reflection(measured: Sample, source: Sample, load: Sample, open_only: bool) -> Sample {
    // F072 eterm_calc_er, 0x0800533c..0x080054a8. The positive-sign path
    // forms reverse differences; the negative-sign path reverses a product difference.
    let [re, im] = subtract(measured, load);
    let [es_re, es_im] = source;
    if open_only {
        let [reverse_re, reverse_im] = subtract(load, measured);
        let factor = 1.0 - es_re;
        [
            re * factor - reverse_im * es_im,
            reverse_re * es_im + im * factor,
        ]
    } else {
        let factor = es_re + 1.0;
        [im * es_im - re * factor, -(im * factor + re * es_im)]
    }
}

#[inline(always)]
fn subtract([a_re, a_im]: Sample, [b_re, b_im]: Sample) -> Sample {
    [a_re - b_re, a_im - b_im]
}

fn invalid_denominator(squared: f32) -> bool {
    squared <= MIN_DENOMINATOR_SQUARED || squared.to_bits() & 0x7fff_ffff > 0x7f80_0000
}

fn solve_source_match(open: Sample, short: Sample, load: Sample) -> Sample {
    // F072 cal_done (inlined eterm_calc_es), 0x08007d6c..0x08007e58:
    // cancel Load in the difference, subtract it twice in the sum, and
    // round the reciprocal once before multiplying both components.
    let [denom_re, denom_im] = subtract(open, short);
    let squared = denom_re * denom_re + denom_im * denom_im;
    if invalid_denominator(squared) {
        ZERO
    } else {
        let num_re = (open[0] + short[0] - load[0]) - load[0];
        let num_im = (open[1] + short[1] - load[1]) - load[1];
        let inverse = 1.0 / squared;
        [
            (num_re * denom_re + num_im * denom_im) * inverse,
            (num_im * denom_re - num_re * denom_im) * inverse,
        ]
    }
}

/// Apply the reflection error terms to S11. Call when calibration applies.
pub fn correct_reflection(measured: Sample, terms: &ErrorTerms) -> Sample {
    let [re, im] = subtract(measured, terms[DIRECTIVITY]);
    let [es_re, es_im] = terms[SOURCE];
    let [er_re, er_im] = terms[REFLECTION];
    // F072 sweep (inlined apply_CH0_error_term), 0x08006b62..0x08006c30.
    let denom_re = (re * es_re + er_re) - im * es_im;
    let denom_im = (re * es_im + im * es_re) + er_im;
    let squared = denom_re * denom_re + denom_im * denom_im;
    let inverse = 1.0 / squared;
    [
        (re * denom_re + im * denom_im) * inverse,
        (im * denom_re - re * denom_im) * inverse,
    ]
}

/// Apply the transmission error terms to S21. For enhanced response, pass
/// the S11 value after reflection correction.
pub fn correct_transmission(
    measured: Sample,
    terms: &ErrorTerms,
    enhanced_reflection: Option<Sample>,
) -> Sample {
    let [re, im] = subtract(measured, terms[LEAKAGE]);
    let [et_re, et_im] = terms[TRANSMISSION];
    // F072 sweep (inlined apply_CH1_error_term), 0x08006cc0..0x08006dae.
    let re_product = re * et_re;
    let im_product = im * et_im;
    let corrected = [re_product - im_product, im * et_re + re * et_im];
    if let Some([s11_re, s11_im]) = enhanced_reflection {
        let [es_re, es_im] = terms[SOURCE];
        let factor_re = (es_im * s11_im + 1.0) - es_re * s11_re;
        let cross = es_im * s11_re + es_re * s11_im;
        let [re, im] = corrected;
        [
            re * factor_re + im * cross,
            (im_product - re_product) * cross + im * factor_re,
        ]
    } else {
        corrected
    }
}
