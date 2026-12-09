//! Trace values and their descriptions (plot.c:443–886).
//!
//! The C build uses `-ffast-math`; the operation order and folded constants
//! below follow the F072 image, which also sets them for F303.

use super::board::Board;
use super::seam::Math;
use crate::app::AppState;
use crate::cal::Grid;

/// Trace types (`TRC_*`).
pub mod kind {
    pub const LOGMAG: u8 = 0;
    pub const PHASE: u8 = 1;
    pub const DELAY: u8 = 2;
    pub const SMITH: u8 = 3;
    pub const POLAR: u8 = 4;
    pub const LINEAR: u8 = 5;
    pub const SWR: u8 = 6;
    pub const REAL: u8 = 7;
    pub const IMAG: u8 = 8;
    pub const R: u8 = 9;
    pub const X: u8 = 10;
    pub const Z: u8 = 11;
    pub const ZPHASE: u8 = 12;
    pub const G: u8 = 13;
    pub const B: u8 = 14;
    pub const Y: u8 = 15;
    pub const RP: u8 = 16;
    pub const XP: u8 = 17;
    pub const CS: u8 = 18;
    pub const LS: u8 = 19;
    pub const CP: u8 = 20;
    pub const LP: u8 = 21;
    pub const Q: u8 = 22;
    pub const RSER: u8 = 23;
    pub const XSER: u8 = 24;
    pub const ZSER: u8 = 25;
    pub const RSH: u8 = 26;
    pub const XSH: u8 = 27;
    pub const ZSH: u8 = 28;
    pub const QS21: u8 = 29;
    pub const COUNT: u8 = 30;
}

/// Marker display formats of a Smith or polar trace (`MS_*`).
pub mod smith {
    pub const LIN: u8 = 0;
    pub const LOG: u8 = 1;
    pub const REIM: u8 = 2;
    pub const RX: u8 = 3;
    pub const RLC: u8 = 4;
    pub const GB: u8 = 5;
    pub const GLC: u8 = 6;
    pub const RPXP: u8 = 7;
    pub const RPLC: u8 = 8;
    pub const SHUNT_RX: u8 = 9;
    pub const SHUNT_RLC: u8 = 10;
    pub const SERIES_RX: u8 = 11;
    pub const SERIES_RLC: u8 = 12;
    pub const COUNT: u8 = 13;
}

/// True for the types drawn on the rectangular grid.
pub(super) fn is_rectangular(kind: u8) -> bool {
    kind < kind::COUNT && kind != kind::SMITH && kind != kind::POLAR
}

pub(super) fn is_round(kind: u8) -> bool {
    kind == kind::SMITH || kind == kind::POLAR
}

fn is_one_of(format: u8, set: u16) -> bool {
    format < smith::COUNT && set & (1 << format) != 0
}

/// `ADMIT_MARKER_VALUE`.
pub(super) fn is_admittance(format: u8) -> bool {
    is_one_of(
        format,
        1 << smith::GB | 1 << smith::GLC | 1 << smith::RPXP | 1 << smith::RPLC,
    )
}

/// `LC_MARKER_VALUE`.
pub(super) fn is_inductance_capacitance(format: u8) -> bool {
    is_one_of(
        format,
        1 << smith::RLC
            | 1 << smith::GLC
            | 1 << smith::RPLC
            | 1 << smith::SHUNT_RLC
            | 1 << smith::SERIES_RLC,
    )
}

/// The `n`th entry of a list of NUL terminated strings.
fn entry(mut list: &'static [u8], n: u8) -> &'static [u8] {
    let mut skip = n;
    while skip > 0
        && let Some((&byte, rest)) = list.split_first()
    {
        skip -= u8::from(byte == 0);
        list = rest;
    }
    let length = list.iter().position(|&b| b == 0).unwrap_or(list.len());
    list.get(..length).unwrap_or(list)
}

const NAMES: &[u8] = b"LOGMAG\0PHASE\0DELAY\0SMITH\0POLAR\0LINEAR\0SWR\0REAL\0IMAG\0R\0X\0|Z|\0\
Z phase\0G\0B\0|Y|\0Rp\0Xp\0Cs\0Ls\0Cp\0Lp\0Q\0Rser\0Xser\0|Zser|\0Rsh\0Xsh\0|Zsh|\0Q";

/// `get_trace_typename`.
pub fn type_name(kind: u8, smith_format: u8) -> &'static [u8] {
    if kind == kind::SMITH && is_admittance(smith_format) {
        b"ADMIT"
    } else {
        entry(NAMES, kind)
    }
}

/// `get_smith_format_names`.
pub fn smith_format_name(format: u8) -> &'static [u8] {
    entry(
        b"LIN\0LOG\0Re + Im\0R + jX\0R + L/C\0G + jB\0G + L/C\0Rp + jXp\0Rp + L/C\0\
R+jX SHUNT\0R+L/C SH..\0R+jX SERIES\0R+L/C SER..",
        format,
    )
}

/// Value precision, delta precision, `%F` and a `j` suffix of each type.
const FORMATS: [u8; kind::COUNT as usize] = {
    const fn fixed(value: u8, delta: u8) -> u8 {
        value | delta << 3
    }
    const fn scaled(digits: u8) -> u8 {
        fixed(digits, digits) | 0x40
    }
    [
        fixed(2, 3),        // LOGMAG
        fixed(2, 2),        // PHASE
        scaled(4),          // DELAY
        0,                  // SMITH
        0,                  // POLAR
        scaled(4),          // LINEAR
        fixed(3, 3),        // SWR
        fixed(6, 5),        // REAL
        fixed(6, 5) | 0x80, // IMAG
        scaled(3),          // R
        scaled(3),          // X
        scaled(3),          // |Z|
        fixed(1, 2),        // Z phase
        scaled(3),          // G
        scaled(3),          // B
        scaled(3),          // |Y|
        scaled(3),          // Rp
        scaled(3),          // Xp
        scaled(4),          // Cs
        scaled(4),          // Ls
        scaled(4),          // Cp
        scaled(4),          // Lp
        fixed(4, 3),        // Q
        scaled(3),          // Rser
        scaled(3),          // Xser
        scaled(3),          // |Zser|
        scaled(3),          // Rsh
        scaled(3),          // Xsh
        scaled(3),          // |Zsh|
        fixed(4, 3),        // Q S21
    ]
};

/// The `printf` pattern of a value, taking `(value, symbol)`, written into
/// `buffer`: the formatter takes no `*`, so the precision is part of it. The
/// delta forms start with the delta glyph, except DELAY.
pub(super) fn value_format(kind: u8, delta: bool, buffer: &mut [u8; 8]) -> &[u8] {
    let code = FORMATS.get(usize::from(kind)).copied().unwrap_or(0);
    let pattern: &[u8] = if code & 0x80 != 0 {
        b"\x17%.0fj%s"
    } else if code & 0x40 != 0 {
        b"\x17%.0F%s"
    } else {
        b"\x17%.0f%s"
    };
    for (to, &from) in buffer.iter_mut().zip(pattern) {
        *to = from;
    }
    let precision = if delta { code >> 3 & 7 } else { code & 7 };
    if let Some(digit) = buffer.get_mut(3) {
        *digit = b'0' | precision;
    }
    let skip = usize::from(!delta || kind == kind::DELAY);
    buffer.get(skip..pattern.len()).unwrap_or(&[])
}

/// `trace_info_list[].symbol`.
pub(super) fn symbol(kind: u8) -> &'static [u8] {
    const CODES: [u8; kind::COUNT as usize] = [
        1, 2, 3, 0, 0, 0, 0, 0, 0, 4, 4, 4, 2, 5, 5, 5, 4, 4, 6, 7, 6, 7, 0, 4, 4, 4, 4, 4, 4, 0,
    ];
    let code = CODES.get(usize::from(kind)).copied().unwrap_or(0);
    entry(b"\0dB\0\x1F\0s\0\x1E\0S\0F\0H", code)
}

/// Default reference position and scale of a type (`trace_info_list`), used
/// when a trace changes type.
pub fn defaults(kind: u8) -> (f32, f32) {
    // Reference position in the high bits, scale index in the low four.
    const CODES: [u8; kind::COUNT as usize] = [
        0x70, 0x41, 0x42, 0x03, 0x03, 0x04, 0x05, 0x45, 0x45, 0x06, 0x46, 0x07, 0x41, 0x08, 0x48,
        0x09, 0x06, 0x46, 0x4A, 0x4A, 0x4A, 0x4A, 0x00, 0x46, 0x46, 0x46, 0x46, 0x46, 0x46, 0x00,
    ];
    const SCALES: [f32; 11] = [
        10.0, 90.0, 1e-9, 1.0, 0.125, 0.25, 100.0, 50.0, 0.01, 0.02, 1e-8,
    ];
    let code = CODES.get(usize::from(kind)).copied().unwrap_or(0);
    let scale = SCALES.get(usize::from(code & 0x0F)).copied().unwrap_or(1.0);
    (f32::from(code >> 4), scale)
}

/// Real part type, imaginary part type and pattern of a marker format.
pub(super) fn smith_parts(format: u8) -> Option<(u8, u8, &'static [u8])> {
    use kind::*;
    const PARTS: [[u8; 3]; smith::COUNT as usize] = [
        [LINEAR, PHASE, 0],
        [LOGMAG, PHASE, 1],
        [REAL, IMAG, 2],
        [R, X, 3],
        [R, X, 4],
        [G, B, 5],
        [G, XP, 6],
        [RP, XP, 3],
        [RP, XP, 4],
        [RSH, XSH, 3],
        [RSH, XSH, 4],
        [RSER, XSER, 3],
        [RSER, XSER, 4],
    ];
    let &[real, imaginary, pattern] = PARTS.get(usize::from(format))?;
    let pattern: &'static [u8] = match pattern {
        0 => b"%.2f %+.1f\x1F",
        1 => b"%.1fdB %+.1f\x1F",
        2 => b"%F%+jF",
        3 => b"%F%+jF\x1E",
        4 => b"%F\x1E %F%c",
        5 => b"%F%+jFS",
        _ => b"%FS %F%c",
    };
    Some((real, imaginary, pattern))
}

fn norm(re: f32, im: f32) -> f32 {
    re * re + im * im
}

/// `parallel_x`: -1 / susceptance.
fn parallel_reactance(re: f32, im: f32) -> f32 {
    let b = susceptance(re, im);
    if b == 0.0 { f32::INFINITY } else { -1.0 / b }
}

fn conductance(re: f32, im: f32) -> f32 {
    let a = 1.0 + re;
    let l = norm(a, im);
    if l == 0.0 {
        f32::INFINITY
    } else {
        (0.04 * a / l - 0.02).abs()
    }
}

fn susceptance(re: f32, im: f32) -> f32 {
    let a = 1.0 + re;
    let l = norm(a, im);
    if l == 0.0 { 0.0 } else { -0.04 * im / l }
}

fn impedance<M: Math>(re: f32, im: f32) -> f32 {
    let l = norm(1.0 - re, im);
    if l == 0.0 {
        f32::INFINITY
    } else {
        50.0 * M::sqrtf(norm(1.0 + re, im) / l)
    }
}

/// `1 / x` with 0 and infinity exchanged (`parallel_r`, `mod_y`).
fn reciprocal(x: f32) -> f32 {
    if x == 0.0 {
        f32::INFINITY
    } else if x.is_infinite() {
        0.0
    } else {
        1.0 / x
    }
}

/// The value of one sample for the types that need no frequency. Zero for the
/// others, including SMITH and POLAR.
pub fn sample_value<M: Math>(kind: u8, sample: [f32; 2]) -> f32 {
    use kind::*;
    let [re, im] = sample;
    match kind {
        LOGMAG => M::log10f_x_10(norm(re, im)),
        PHASE => M::atan2f_deg(im, re),
        LINEAR => M::sqrtf(norm(re, im)),
        SWR => {
            let x = M::sqrtf(norm(re, im));
            if x > 0.99 {
                f32::INFINITY
            } else {
                (1.0 + x) / (1.0 - x)
            }
        }
        REAL => re,
        IMAG => im,
        R => {
            let a = 1.0 - re;
            let l = norm(a, im);
            if l == 0.0 {
                f32::INFINITY
            } else {
                (100.0 * a / l - 50.0).abs()
            }
        }
        X => {
            let l = norm(1.0 - re, im);
            if l == 0.0 { 0.0 } else { 100.0 * im / l }
        }
        Z => impedance::<M>(re, im),
        ZPHASE => {
            let r = 1.0 - norm(re, im);
            M::atan2f_deg(2.0 * im, r)
        }
        G => conductance(re, im),
        B => susceptance(re, im),
        Y => reciprocal(impedance::<M>(re, im)),
        RP => reciprocal(conductance(re, im)),
        XP => parallel_reactance(re, im),
        Q => {
            let r = 1.0 - norm(re, im);
            let x = 2.0 * im;
            if r == 0.0 {
                if x == 0.0 { 0.0 } else { f32::INFINITY }
            } else {
                (x / r).abs()
            }
        }
        RSER => {
            let l = norm(re, im);
            if l == 0.0 {
                f32::INFINITY
            } else {
                100.0 * re / l - 100.0
            }
        }
        XSER => {
            let l = norm(re, im);
            if l == 0.0 { 0.0 } else { -100.0 * im / l }
        }
        ZSER => {
            let l1 = norm(re, im);
            if l1 == 0.0 {
                f32::INFINITY
            } else {
                100.0 * M::sqrtf(norm(1.0 - re, im) / l1)
            }
        }
        RSH => {
            let a = 1.0 - re;
            let l = norm(a, im);
            if l == 0.0 {
                f32::INFINITY
            } else {
                25.0 * a / l - 25.0
            }
        }
        XSH => {
            let l = norm(1.0 - re, im);
            if l == 0.0 { 0.0 } else { 25.0 * im / l }
        }
        ZSH => {
            let l2 = norm(1.0 - re, im);
            if l2 == 0.0 {
                f32::INFINITY
            } else {
                25.0 * M::sqrtf(norm(re, im) / l2)
            }
        }
        QS21 => {
            let d = re - norm(re, im);
            if d == 0.0 {
                if im == 0.0 { 0.0 } else { f32::INFINITY }
            } else {
                (im / d).abs()
            }
        }
        _ => 0.0,
    }
}

/// `groupdelay_from_array` around point `i` of a measured array.
fn group_delay<M: Math>(measured: &[[f32; 2]], i: usize, sweep: &Grid) -> f32 {
    let points = i32::from(sweep.points);
    if points <= 1 {
        return 0.0;
    }
    let bottom = usize::from(i != 0);
    let top = usize::from(i as i32 != points - 1);
    let span = sweep.stop.wrapping_sub(sweep.start);
    let delta = span as f32 * (top + bottom) as i32 as f32 / (points - 1) as f32;
    if delta == 0.0 {
        return 0.0;
    }
    let [vr, vi] = sample(measured, i - bottom);
    let [wr, wi] = sample(measured, i + top);
    let r = wr * vr + wi * vi;
    let q = wr * vi - wi * vr;
    M::atan2f_deg(q, r) * (1.0 / 360.0) / delta
}

fn sample(measured: &[[f32; 2]], i: usize) -> [f32; 2] {
    measured.get(i).copied().unwrap_or_default()
}

/// `get_w`: 2 pi times the frequency of a point.
pub(super) fn omega<const N: usize>(state: &AppState<N>, i: usize) -> f32 {
    core::f32::consts::TAU * state.frequency(i as u16) as f32
}

/// The value of point `i` of a channel (`trace_info_list[].get_value_cb`).
/// Zero for the Smith and polar types, which have none.
pub fn value<M: Math, const N: usize>(kind: u8, state: &AppState<N>, channel: u8, i: usize) -> f32 {
    let measured = &state.measured[usize::from(channel & 1)];
    let v = sample(measured, i);
    let [re, im] = v;
    match kind {
        kind::DELAY => group_delay::<M>(measured, i, &state.props.sweep()),
        kind::CS => {
            let x = sample_value::<M>(kind::X, v);
            let w = omega(state, i);
            if w == 0.0 || x == 0.0 {
                f32::INFINITY
            } else {
                -1.0 / (w * x)
            }
        }
        kind::LS | kind::CP | kind::LP => {
            let numerator = match kind {
                kind::LS => sample_value::<M>(kind::X, v),
                kind::CP => susceptance(re, im),
                _ => parallel_reactance(re, im),
            };
            let w = omega(state, i);
            if w == 0.0 { 0.0 } else { numerator / w }
        }
        _ => sample_value::<M>(kind, v),
    }
}

/// `time_of_index`: the time of a point of a transformed trace, in seconds.
pub(super) fn time_of_index<Bd: Board>(i: i32, sweep: &Grid) -> f32 {
    let span = sweep.stop.wrapping_sub(sweep.start);
    (i * (i32::from(sweep.points) - 1)) as f32 * (1.0 / Bd::FFT_SIZE as f32) / span as f32
}

/// `distance_of_index`: the cable length that matches `time_of_index`, in metres.
pub(super) fn distance_of_index<Bd: Board>(i: i32, sweep: &Grid, velocity_factor: u8) -> f32 {
    const HALF_SPEED_OF_LIGHT: f32 = 299_792_458.0 / 200.0;
    f32::from(velocity_factor) * HALF_SPEED_OF_LIGHT * time_of_index::<Bd>(i, sweep)
}
