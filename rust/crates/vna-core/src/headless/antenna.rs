//! Reflection measurements on the F072. No heap, sorting workspace or resampling.
use crate::{math::sqrtf_f072, storage::H_POINTS};

type Sample = [f32; 2];

fn power([r, x]: Sample) -> f32 {
    r * r + x * x
}

/// SWR in hundredths. Never present a clipped, active or invalid sample as a match.
pub fn swr(sample: Sample) -> Option<u32> {
    let p = power(sample);
    if p >= 1.0 || !p.is_finite() {
        return None;
    }
    let rho = sqrtf_f072(p);
    (rho < 1.0).then(|| (100.0 * (1.0 + rho) / (1.0 - rho) + 0.5) as u32)
}

/// 50 ohm reference plane, signed R and X. Leave poles undefined.
pub fn impedance([r, x]: Sample) -> Option<Sample> {
    let d = power([1.0 - r, x]);
    let z = [50.0 * (1.0 - power([r, x])) / d, 100.0 * x / d];
    (d > 1e-12 && z[0].is_finite() && z[1].is_finite()).then_some(z)
}

pub const STEPS: usize = H_POINTS - 1;

/// Rounded grid used by set_frequencies with 101 samples.
pub fn frequency(start: u32, stop: u32, index: usize) -> u32 {
    let n = STEPS as u32;
    let span = stop - start;
    let i = index as u32;
    start + span / n * i + (span % n * i + n / 2) / n
}

pub struct Summary {
    pub marker: usize,
    pub flat: bool,
    /// Inclusive sampled interval around the minimum, without extrapolated crossings.
    pub pass: Option<(usize, usize)>,
}

/// Height in pixels, from 1:1 through 4:1. Values above 4 hit the ceiling.
pub fn height(swr: Option<u32>) -> u8 {
    ((swr.unwrap_or(400).min(400) - 100 + 2) / 5) as u8
}

pub fn analyze(samples: &[Sample; H_POINTS], plot: &mut [u8; H_POINTS]) -> Option<Summary> {
    let mut low = f32::INFINITY;
    let mut high = 0.0_f32;
    let mut best = 0;
    for (i, &sample) in samples.iter().enumerate() {
        let p = power(sample);
        if !p.is_finite() {
            return None;
        }
        plot[i] = height(swr(sample));
        if p < low {
            low = p;
            best = i;
        }
        if p > high {
            high = p;
        }
    }
    // Suppress spurious minima when the magnitude varies by < 0.03 across the span.
    let flat = sqrtf_f072(high) - sqrtf_f072(low) < 0.03 || low >= 1.0;
    let passes = |i| power(samples[i]) <= 1.0 / 9.0;
    let pass = passes(best).then(|| {
        let (mut left, mut right) = (best, best);
        while left > 0 && passes(left - 1) {
            left -= 1;
        }
        while right < STEPS && passes(right + 1) {
            right += 1;
        }
        (left, right)
    });
    Some(Summary {
        marker: if flat { STEPS / 2 } else { best },
        flat,
        pass,
    })
}

/// Estimate |Z0| from an open and a short on the far end of the same line.
/// The product Zopen * Zshort equals Z0². Reject poles, barely distinguishable
/// terminations and strongly complex products. Use the median of the remaining
/// points and require agreement to within 10% on a majority of the whole sweep.
/// The open buffer is disposable once both measurements are complete.
pub fn coax(open: &mut [Sample; H_POINTS], short: &[Sample; H_POINTS]) -> Option<u32> {
    let mut n = 0;
    for (i, &s) in short.iter().enumerate() {
        let o = open[i];
        if power([o[0] - s[0], o[1] - s[1]]) < 0.04 {
            continue;
        }
        let (Some(a), Some(b)) = (impedance(o), impedance(s)) else {
            continue;
        };
        let real = a[0] * b[0] - a[1] * b[1];
        let imag = a[0] * b[1] + a[1] * b[0];
        let (pa, pb) = (power(a), power(b));
        if !(25.0..=1e6).contains(&pa)
            || !(25.0..=1e6).contains(&pb)
            || real <= 0.0
            || imag.abs() > real * 0.25
        {
            continue;
        }
        let z = sqrtf_f072(sqrtf_f072(pa * pb));
        // Insertion sort into the already-consumed prefix.
        let mut j = n;
        while j != 0 && open[j - 1][0] > z {
            open[j][0] = open[j - 1][0];
            j -= 1;
        }
        open[j][0] = z;
        n += 1;
    }
    if n <= H_POINTS / 2 {
        return None;
    }
    let z = open[n / 2][0];
    let agree = open[..n]
        .iter()
        .filter(|v| (v[0] - z).abs() <= z * 0.1)
        .count();
    (agree > H_POINTS / 2).then(|| (z * 10.0 + 0.5) as u32)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reflection() {
        assert_eq!(swr([0., 0.]), Some(100));
        assert_eq!(swr([0.5, 0.]), Some(300));
        assert_eq!(swr([1., 0.]), None);
        assert_eq!(swr([f32::NAN, 0.]), None);
        assert_eq!(impedance([1., 0.]), None);
        assert_eq!(impedance([0., 0.]), Some([50., 0.]));
        assert_eq!(impedance([0., -0.5]), Some([30., -40.]));
        assert_eq!(impedance([0., 0.5]), Some([30., 40.]));
        assert_eq!(frequency(600, 2_000_000_000, STEPS), 2_000_000_000);
        assert_eq!(frequency(1_000_000, 2_000_001, 50), 1_500_001);
    }

    #[test]
    fn separate_passbands_and_flat_load() {
        let mut a = [[0.01, 0.]; H_POINTS];
        let mut plot = [0; H_POINTS];
        a[6] = [0., 0.];
        let flat = analyze(&a, &mut plot).unwrap();
        assert!(flat.flat && flat.marker == 50);
        assert_eq!(flat.pass, Some((0, 100)));
        a[10] = [0.5, 0.];
        let edge = analyze(&a, &mut plot).unwrap();
        assert!(!edge.flat && edge.marker == 6);
        assert_eq!(edge.pass, Some((0, 9)));
        a[4] = [0.6, 0.];
        assert_eq!(analyze(&a, &mut plot).unwrap().pass, Some((5, 9)));
        a.fill([1., 0.]);
        assert!(analyze(&a, &mut plot).unwrap().pass.is_none());
        a[98] = [f32::NAN, 0.];
        assert!(analyze(&a, &mut plot).is_none());
    }

    #[test]
    fn coax_requires_consistent_open_and_short() {
        // Pure reactances -j75 and +j75 for an eighth-wave 75 ohm line.
        let o = [5. / 13., -12. / 13.];
        let s = [5. / 13., 12. / 13.];
        let mut a = [o; H_POINTS];
        a[..30].fill([1., 0.]);
        assert_eq!(coax(&mut a, &[s; H_POINTS]), Some(750));
        assert_eq!(coax(&mut [o; H_POINTS], &[o; H_POINTS]), None);
        assert_eq!(
            coax(&mut [[1., 0.]; H_POINTS], &[[-1., 0.]; H_POINTS]),
            None
        );
        assert_eq!(
            coax(&mut [[0., -1.]; H_POINTS], &[[0., 1.]; H_POINTS]),
            Some(500)
        );
        let mut a = [o; H_POINTS];
        a[..51].fill([0., 0.]);
        assert_eq!(coax(&mut a, &[s; H_POINTS]), None);
    }
}
