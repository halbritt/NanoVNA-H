//! Search, interpolation and regression (measure.c:121–294).

use super::{Board, Instrument};

pub(super) const LEFT: i16 = -1;
pub(super) const RIGHT: i16 = 1;

/// A value at a sweep point: C `get_value_t`.
pub(super) type Get<I> = fn(&I, u16) -> f32;

/// `match_quadratic_equation`: the roots of `a x² + b x + c`, both 0 when the
/// discriminant is negative. A NaN discriminant takes the root, as in C.
pub(super) fn quadratic(a: f32, b: f32, c: f32, sqrtf: fn(f32) -> f32) -> [f32; 2] {
    let a_x_2 = 2.0 * a;
    let d = (b * b) - (2.0 * a_x_2 * c);
    if d < 0.0 {
        return [0.0, 0.0];
    }
    let sd = sqrtf(d);
    [(-b + sd) / a_x_2, (-b - sd) / a_x_2]
}

/// `measure_search_value`: step from `*index` until the value crosses `y`, move
/// `marker` to the last point before the crossing and return the interpolated
/// frequency there. 0 when the sweep ends first; `*index` and the marker are
/// then unchanged.
pub(super) fn search_value<I: Instrument>(
    instrument: &mut I,
    board: &Board,
    index: &mut u16,
    y: f32,
    get: Get<I>,
    step: i16,
    marker: i8,
) -> f32 {
    let points = instrument.sweep_points();
    let mut x = *index;
    let mut y3 = get(instrument, x);
    let (mut y1, mut y2) = (y3, y3);
    let above = y3 > y;
    while x < points {
        y3 = get(instrument, x);
        if above != (y3 > y) {
            break;
        }
        y1 = y2;
        y2 = y3;
        x = x.wrapping_add_signed(step);
    }
    if x >= points {
        return 0.0;
    }
    x = x.wrapping_sub(step as u16);
    *index = x;
    instrument.set_marker_index(marker, x);
    // y1 and y2 are on the starting side of y, y3 is across it.
    let a = 0.5 * (y1 + y3) - y2;
    let b = 0.5 * (y3 - y1);
    let c = y2 - y;
    let [first, second] = quadratic(a, b, c, board.sqrtf);
    let mut offset = if first > 0.0 && first < 1.0 {
        first
    } else {
        second
    };
    // Searching left, y1 and y3 change places.
    if step < 0 {
        offset = -offset;
    }
    instrument.frequency(x) as f32 + instrument.frequency_step() as f32 * offset
}

/// `search_peak_value`: the index of the largest (`max`) or smallest value, and
/// that value refined by the parabola through it and its neighbours.
pub(super) fn search_peak<I: Instrument>(instrument: &I, get: Get<I>, max: bool) -> (u16, f32) {
    let points = instrument.sweep_points();
    let mut x = 0;
    let mut y2 = get(instrument, 0);
    for i in 1..points {
        let y = get(instrument, i);
        if if max { y > y2 } else { y < y2 } {
            y2 = y;
            x = i;
        }
    }
    if x < 1 || x >= points - 1 {
        return (x, y2);
    }
    let y1 = get(instrument, x - 1);
    let y3 = get(instrument, x + 1);
    if y1 == y3 {
        return (x, y2);
    }
    let a = 8.0 * (y1 - 2.0 * y2 + y3);
    let b = y3 - y1;
    (x, y2 - b * b / a)
}

/// `measure_get_value`: a channel at frequency `f` by parabolic interpolation.
/// `None` outside the sweep, and unless the point below `f` has both neighbours.
pub(super) fn sample_at<I: Instrument>(instrument: &I, channel: usize, f: u32) -> Option<[f32; 2]> {
    let points = instrument.sweep_points();
    let (start, stop) = instrument.sweep_range();
    if points < 3 || f < start || f > stop {
        return None;
    }
    let steps = u32::from(points) - 1;
    let span = stop - start;
    if span == 0 {
        return None;
    }
    let index = (u64::from(f - start) * u64::from(steps) / u64::from(span)) as u32;
    // C needs 0 < index < steps.
    if index.wrapping_sub(1) > steps - 2 {
        return None;
    }
    let v = u64::from(span) * u64::from(index) + u64::from(steps / 2);
    let low = start.wrapping_add((v / u64::from(steps)) as u32);
    let high = start.wrapping_add(((v + u64::from(span)) / u64::from(steps)) as u32);
    let delta = high.wrapping_sub(low);
    let k = if delta == 0 {
        0.0
    } else {
        f.wrapping_sub(low) as f32 / delta as f32
    };
    let i = index as u16;
    let y1 = instrument.sample(channel, i - 1);
    let y2 = instrument.sample(channel, i);
    let y3 = instrument.sample(channel, i + 1);
    Some([
        parabolic_interpolation(y1[0], y2[0], y3[0], k),
        parabolic_interpolation(y1[1], y2[1], y3[1], k),
    ])
}

/// `parabolic_interpolation`: the parabola through (-1, `y1`), (0, `y2`) and
/// (1, `y3`), at `x`.
pub fn parabolic_interpolation(y1: f32, y2: f32, y3: f32, x: f32) -> f32 {
    let a = 0.5 * (y1 + y3) - y2;
    let b = 0.5 * (y3 - y1);
    a * x * x + b * x + y2
}

/// `linear_interpolation`. The firmware build does not use it.
pub fn linear_interpolation(y1: f32, y2: f32, x: f32) -> f32 {
    y1 + (y2 - y1) * x
}

/// `parabolic_regression`: least squares `y = r[0] + r[1] x + r[2] x²` over the
/// points `0..n`.
pub fn parabolic_regression(
    n: u16,
    get_x: impl Fn(u16) -> f32,
    get_y: impl Fn(u16) -> f32,
) -> [f32; 3] {
    let (mut x, mut y, mut xx, mut xy) = (0.0f32, 0.0f32, 0.0f32, 0.0f32);
    let (mut xxx, mut xxy, mut xxxx) = (0.0f32, 0.0f32, 0.0f32);
    for i in 0..n {
        let (px, py) = (get_x(i), get_y(i));
        let (pxx, pxy) = (px * px, px * py);
        x += px;
        y += py;
        xx += pxx;
        xy += pxy;
        xxx += px * pxx;
        xxy += px * pxy;
        xxxx += pxx * pxx;
    }
    let count = f32::from(n);
    let (xm, ym, xxm) = (x / count, y / count, xx / count);
    xxxx -= xx * xxm;
    xxx -= xx * xm;
    xxy -= xx * ym;
    xx -= x * xm;
    xy -= x * ym;
    let c = (xx * xxy - xxx * xy) / (xxxx * xx - xxx * xxx);
    let b = (xxxx * xy - xxx * xxy) / (xxxx * xx - xxx * xxx);
    let a = ym - b * xm - c * xxm;
    [a, b, c]
}

/// `linear_regression`: least squares `y = r[0] + r[1] x`. The firmware build
/// does not use it.
pub fn linear_regression(
    n: u16,
    get_x: impl Fn(u16) -> f32,
    get_y: impl Fn(u16) -> f32,
) -> [f32; 2] {
    let (mut x, mut y, mut xx, mut xy) = (0.0f32, 0.0f32, 0.0f32, 0.0f32);
    for i in 0..n {
        let (px, py) = (get_x(i), get_y(i));
        x += px;
        y += py;
        xx += px * px;
        xy += px * py;
    }
    let count = f32::from(n);
    let (xm, ym) = (x / count, y / count);
    let b = (xy - x * ym) / (xx - x * xm);
    let a = ym - b * xm;
    [a, b]
}
