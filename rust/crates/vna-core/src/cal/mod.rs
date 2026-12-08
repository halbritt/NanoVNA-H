//! Calibration standards, error terms and interpolation.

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
pub enum Standard {
    Load,
    Open,
    Short,
    Thru,
    Isolation,
}

impl Standard {
    fn collection(self) -> (usize, u16, u16) {
        match self {
            Self::Load => (DIRECTIVITY, LOAD, 0),
            Self::Open => (SOURCE, OPEN, SOURCE_MATCH | REFLECTION_TRACKING),
            Self::Short => (REFLECTION, SHORT, SOURCE_MATCH | REFLECTION_TRACKING),
            Self::Thru => (TRANSMISSION, THRU, TRANSMISSION_TRACKING),
            Self::Isolation => (LEAKAGE, ISOLATION, 0),
        }
    }
}

/// The five arrays contain either collected standards or solved terms,
/// using the same shared positions as the C flash image.
pub struct Calibration<const POINTS: usize> {
    pub grid: Grid,
    pub status: u16,
    pub data: [[Sample; POINTS]; TERM_COUNT],
}

impl<const POINTS: usize> Default for Calibration<POINTS> {
    fn default() -> Self {
        Self {
            grid: Grid::default(),
            status: 0,
            data: [[ZERO; POINTS]; TERM_COUNT],
        }
    }
}

/// A raw Open, Short or Thru prevents use of all terms until the solve.
pub const fn can_apply(status: u16) -> bool {
    let raw = OPEN | SHORT | THRU;
    let solved = LOAD | SOURCE_MATCH | REFLECTION_TRACKING | TRANSMISSION_TRACKING | ISOLATION;
    status & raw == 0 && status & solved != 0
}

impl<const POINTS: usize> Calibration<POINTS> {
    fn point_count(grid: Grid) -> Result<usize, InvalidGrid> {
        let points = usize::from(grid.points);
        if points == 0 || points > POINTS || grid.start > grid.stop {
            return Err(InvalidGrid);
        }
        Ok(points)
    }

    /// Record the measurement for one input standard. The entire measurement
    /// array is retained, including its inactive tail, as in `cal_collect`.
    pub fn collect(
        &mut self,
        grid: Grid,
        standard: Standard,
        measured: &[Sample; POINTS],
    ) -> Result<(), InvalidGrid> {
        Self::point_count(grid)?;
        if grid != self.grid {
            self.grid = grid;
            self.status = 0;
        }
        let (term, set, clear) = standard.collection();
        self.status = (self.status & !(clear | APPLY)) | set;
        self.data[term].copy_from_slice(measured);
        Ok(())
    }

    pub fn update_interpolation_status(&mut self, sweep: Grid) {
        self.status &= !INTERPOLATED;
        if self.grid != sweep {
            self.status |= INTERPOLATED;
        }
    }

    fn set_default(&mut self, points: usize, term: usize, mask: u16, value: Sample) {
        if self.status & mask == 0 {
            self.data[term][..points].fill(value);
        }
    }

    fn write_defaults(&mut self, points: usize) {
        self.set_default(points, DIRECTIVITY, LOAD, ZERO);
        self.set_default(points, LEAKAGE, ISOLATION, ZERO);
        self.set_default(points, TRANSMISSION, TRANSMISSION_TRACKING, ONE);
        self.set_default(points, REFLECTION, REFLECTION_TRACKING, ONE);
        self.set_default(points, SOURCE, SOURCE_MATCH, ZERO);
    }

    /// Supply identity terms for missing standards without setting their flags.
    pub fn defaults(&mut self) -> Result<(), InvalidGrid> {
        let points = Self::point_count(self.grid)?;
        self.write_defaults(points);
        Ok(())
    }

    /// Solve the collected standards in place, following `cal_done`.
    pub fn finish(&mut self, sweep: Grid) -> Result<(), InvalidGrid> {
        let points = Self::point_count(self.grid)?;
        self.set_default(points, DIRECTIVITY, LOAD, ZERO);
        self.set_default(points, LEAKAGE, ISOLATION, ZERO);

        match self.status & (OPEN | SHORT) {
            flags if flags == OPEN | SHORT => {
                for i in 0..points {
                    self.data[SOURCE][i] = solve_source_match(
                        self.data[SOURCE][i],
                        self.data[REFLECTION][i],
                        self.data[DIRECTIVITY][i],
                    );
                }
                self.status = (self.status & !OPEN) | SOURCE_MATCH;
                self.solve_reflection(points, false);
            }
            OPEN => {
                self.data.copy_within(SOURCE..SOURCE + 1, REFLECTION);
                self.data[SOURCE][..points].fill(ZERO);
                self.status &= !OPEN;
                self.solve_reflection(points, true);
            }
            SHORT => {
                self.data[SOURCE][..points].fill(ZERO);
                self.solve_reflection(points, false);
            }
            _ => {}
        }

        if self.status & THRU != 0 {
            for i in 0..points {
                let thru = self.data[TRANSMISSION][i];
                let isolation = self.data[LEAKAGE][i];
                let [real, imag] = subtract(thru, isolation);
                let squared = real * real + imag * imag;
                self.data[TRANSMISSION][i] = if invalid_denominator(squared) {
                    ONE
                } else {
                    let inverse = 1.0 / squared;
                    [real * inverse, (isolation[1] - thru[1]) * inverse]
                };
            }
            self.status = (self.status & !THRU) | TRANSMISSION_TRACKING;
        }

        self.write_defaults(points);
        if can_apply(self.status) {
            self.status |= APPLY;
        }
        self.update_interpolation_status(sweep);
        Ok(())
    }

    fn solve_reflection(&mut self, points: usize, open_only: bool) {
        for i in 0..points {
            let reflection = self.data[REFLECTION][i];
            let load = self.data[DIRECTIVITY][i];
            let [re, im] = subtract(reflection, load);
            let [es_re, es_im] = self.data[SOURCE][i];
            self.data[REFLECTION][i] = if open_only {
                let [reverse_re, reverse_im] = subtract(load, reflection);
                let factor = 1.0 - es_re;
                [
                    re * factor - reverse_im * es_im,
                    reverse_re * es_im + im * factor,
                ]
            } else {
                let factor = es_re + 1.0;
                [im * es_im - re * factor, -(im * factor + re * es_im)]
            };
        }
        self.status = (self.status & !SHORT) | REFLECTION_TRACKING;
    }

    fn copy_terms(&self, index: usize) -> ErrorTerms {
        core::array::from_fn(|term| self.data[term][index])
    }

    /// Read directly by index when measuring on the calibration grid.
    pub fn terms_at(&self, index: usize) -> Option<ErrorTerms> {
        let points = Self::point_count(self.grid).ok()?;
        (index < points).then(|| self.copy_terms(index))
    }

    /// Interpolate to a frequency on a different grid. Across a synthesizer
    /// band boundary, extrapolate using the points on the requested side.
    pub fn interpolate(
        &self,
        frequency: u32,
        harmonic_level: impl Fn(u32) -> u32,
    ) -> Result<ErrorTerms, InvalidGrid> {
        let steps = Self::point_count(self.grid)? - 1;
        let Grid { start, stop, .. } = self.grid;
        if frequency <= start || steps == 0 {
            return Ok(self.copy_terms(0));
        }
        if frequency >= stop {
            return Ok(self.copy_terms(steps));
        }

        let span = u64::from(stop - start);
        let mut index = (u64::from(frequency - start) * steps as u64 / span) as usize;
        let rounded = span * index as u64 + (steps / 2) as u64;
        let left = start + (rounded / steps as u64) as u32;
        let right = start + ((rounded + span) / steps as u64) as u32;
        if frequency == left {
            return Ok(self.copy_terms(index));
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
                    return Ok(self.copy_terms(index));
                }
                index -= 1;
                weight += 1.0;
            } else {
                index += 1;
                if index == steps {
                    return Ok(self.copy_terms(index));
                }
                weight -= 1.0;
            }
        }

        Ok(core::array::from_fn(|term| {
            core::array::from_fn(|component| {
                let left = self.data[term][index][component];
                let right = self.data[term][index + 1][component];
                left + weight * (right - left)
            })
        }))
    }
}

fn subtract([a_re, a_im]: Sample, [b_re, b_im]: Sample) -> Sample {
    [a_re - b_re, a_im - b_im]
}

fn invalid_denominator(squared: f32) -> bool {
    squared <= MIN_DENOMINATOR_SQUARED || squared.is_nan()
}

fn solve_source_match(open: Sample, short: Sample, load: Sample) -> Sample {
    // The pinned F072 GCC build cancels the common Load in the difference,
    // subtracts it twice in the sum, and uses one rounded reciprocal.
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
    // Preserve the operation order emitted by the pinned F072 compiler.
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
