//! What a measured point gets besides calibration: the electrical delay and the
//! S21 offset in [`super::sweep`] (main.c:1266–1278 and 1344–1359), and the
//! smoothing of a completed sweep (main.c:196–249).
//!
//! The float operations are in the order that the F072 firmware compiles, and
//! the F303 build without fused multiply-add has the same order. The shipped
//! F303 code fuses products in the delay rotation and in `sincosf`, so its
//! delayed values differ from these. In the test vectors 79 of 1,568 sweep
//! words differ: 65 by one unit in the last place and 14 by 2 to 36 units; the
//! largest relative difference is 3.6e-6. The smoothed words do not differ
//! (0 of 2,256). `t06_process_oracle/run vectors` prints these counts.

use crate::app::{AppState, sweep_mask, vna_mode};
use crate::cal::Sample;
use crate::math;

/// `logf(10.0f) / 20.0f`, main.c:1297: nepers per decibel. The firmware folds
/// it to the bits 0x3DEBC8E3.
const NEPERS_PER_DB: f32 = core::f32::consts::LN_10 / 20.0;

/// The factor of an S21 offset given in decibels, main.c:1297.
pub(super) fn offset_factor(decibels: f32) -> f32 {
    math::expf(decibels * NEPERS_PER_DB)
}

/// `applyEDelay`, main.c:1266. `turns` is the delay in seconds times the
/// frequency in hertz.
pub(super) fn delay(turns: f32, sample: &mut Sample) {
    let (sin, cos) = math::sincosf(turns);
    let [re, im] = *sample;
    *sample = [re * cos - im * sin, im * cos + re * sin];
}

/// `measurementDataSmooth`, main.c:219: `1 << (factor - 1)` passes of a mean of
/// three points over each channel of `mask`. The mean is arithmetic when
/// [`vna_mode::SMOOTH`] is set and geometric when it is not. A factor of 0
/// changes nothing (main.c:318), nor do fewer than three points.
///
/// Not inlined: its locals would otherwise join the stack frame of the loop
/// that calls it, which the firmware's main thread holds under every path.
#[inline(never)]
pub(super) fn smooth<const POINTS: usize>(app: &mut AppState<POINTS>, mask: u16) {
    let factor = app.smooth_factor();
    let points = usize::from(app.props.sweep_points);
    if factor == 0 || points < 3 || points > POINTS {
        return;
    }
    let mean: fn(f32, f32, f32) -> f32 = if app.vna_mode(vna_mode::SMOOTH) {
        arithmetic_mean
    } else {
        geometric_mean
    };
    for (channel, data) in app.measured.iter_mut().enumerate() {
        if mask & (sweep_mask::CH0_MEASURE << channel) != 0
            && let Some(data) = data.get_mut(..points)
        {
            // The setter keeps the factor at 8 or less: at most 128 passes.
            for _ in 0..1u16 << (factor - 1) {
                pass(data, mean);
            }
        }
    }
}

/// One pass. Each point but the first and the last takes the mean of the value
/// that the point before it had, its own value and that of the point after it.
fn pass(data: &mut [Sample], mean: fn(f32, f32, f32) -> f32) {
    let Some((first, mut rest)) = data.split_first_mut() else {
        return;
    };
    let mut before = *first;
    while let Some((here, after)) = core::mem::take(&mut rest).split_first_mut() {
        let Some(next) = after.first() else {
            return;
        };
        let old = *here;
        *here = [
            mean(before[0], old[0], next[0]),
            mean(before[1], old[1], next[1]),
        ];
        before = old;
        rest = after;
    }
}

/// `arifmetic_mean`, main.c:196. The firmware compiles `(v0 + 2·v1 + v2) / 4`
/// as `(2·v1 + (v0 + v2)) · 0.25`.
fn arithmetic_mean(v0: f32, v1: f32, v2: f32) -> f32 {
    (v1 + v1 + (v0 + v2)) * 0.25
}

/// `geometry_mean`, main.c:200: the cube root of the magnitude of the product,
/// with the sign of the sum. The firmware starts both at `v1`; for the sum the
/// order can decide the sign.
fn geometric_mean(v0: f32, v1: f32, v2: f32) -> f32 {
    let root = math::cbrtf((v1 * v2 * v0).abs());
    if v1 + v2 + v0 < 0.0 { -root } else { root }
}
