//! The time domain: `transform_domain` (main.c:475–580) and the paths that
//! apply it again after a frequency-domain measurement (main.c:386–391 and
//! 1565–1574).
//!
//! The transform needs a work area of `FFT_SIZE` complex values: 2 KiB on the
//! H, 4 KiB on the H4. C uses `spi_buffer`. Here the board lends it through
//! [`super::Frontend::transform_domain`].

use super::{Frontend, reacquire_sweep};
use crate::app::{AppState, capture, props_mode, redraw, sweep_mask};
use crate::cal::Sample;
use crate::math::{Direction, KAISER_BETA_MAXIMUM, KAISER_BETA_NORMAL, Response, Window, fft};

/// `transform_domain`, main.c:475: replace each channel of `mask` by its
/// time-domain response, window and kind as the settings say. All `POINTS`
/// entries of a channel take the output of the inverse FFT, also those past
/// the sweep points.
///
/// `FFT` is the board's `FFT_SIZE`, 256 or 512. The contents of `scratch` are
/// overwritten and mean nothing afterwards.
///
/// The arrays no longer hold frequency samples, so `capture_flags` are cleared.
pub fn transform_domain<const POINTS: usize, const FFT: usize>(
    app: &mut AppState<POINTS>,
    mask: u16,
    scratch: &mut [Sample; FFT],
) {
    const { assert!(POINTS <= FFT) };
    app.set_capture_flags(0);
    let mode = app.props.mode;
    let response = match mode & props_mode::TD_FUNC {
        props_mode::TD_FUNC_LOWPASS_IMPULSE => Response::LowpassImpulse,
        props_mode::TD_FUNC_LOWPASS_STEP => Response::LowpassStep,
        _ => Response::Bandpass,
    };
    let beta = match mode & props_mode::TD_WINDOW {
        props_mode::TD_WINDOW_NORMAL => KAISER_BETA_NORMAL,
        props_mode::TD_WINDOW_MAXIMUM => KAISER_BETA_MAXIMUM,
        _ => 0,
    };
    let sweep_points = app.props.sweep_points;
    // C computes the window's scale when these settings change and keeps it
    // (`td_cache`, main.c:508–537). It is computed here at each transform: the
    // value is the same and no memory is held for it.
    let window = Window::new(response, beta, sweep_points, FFT as u16);
    let points = usize::from(sweep_points).min(POINTS);
    for (channel, data) in app.measured.iter_mut().enumerate() {
        if mask & (sweep_mask::CH0_MEASURE << channel) == 0 {
            continue;
        }
        // The windowed samples, then zeros.
        let mut samples = data.iter().take(points);
        for (index, out) in scratch.iter_mut().enumerate() {
            *out = match samples.next() {
                Some(&[re, im]) => {
                    let weight = window.weight(index as u16);
                    [re * weight, im * weight]
                }
                None => [0.0; 2],
            };
        }
        transform(scratch, response, points);
        if let Some(output) = scratch.first_chunk() {
            *data = *output;
        }
    }
}

/// The inverse FFT of the windowed samples in `work`, with the handling of the
/// lowpass responses.
fn transform<const FFT: usize>(work: &mut [Sample; FFT], response: Response, points: usize) {
    let lowpass = response != Response::Bandpass;
    if lowpass {
        // The negative frequencies are the conjugates. On the H4 the two
        // halves overlap past 256 points, and the order of the indexes decides
        // what is left there (main.c:560–565).
        for index in 1..points {
            if let Some(&[re, im]) = work.get(index)
                && let Some(out) = work.get_mut(FFT.wrapping_sub(index))
            {
                *out = [re, -im];
            }
        }
    }
    fft(work, Direction::Inverse);
    if lowpass {
        let mut sum = 0.0;
        for (index, out) in work.iter_mut().take(points).enumerate() {
            out[1] = 0.0;
            // The step response is the running sum of the impulse response.
            if response == Response::LowpassStep {
                sum = if index == 0 { out[0] } else { out[0] + sum };
                out[0] = sum;
            }
        }
    }
}

/// `restore_domain_mode`, main.c:386: after a measurement or an export in the
/// frequency domain, transform again when the time domain is selected.
pub fn restore_domain_mode<const POINTS: usize, P: Frontend<POINTS>>(
    app: &mut AppState<POINTS>,
    port: &mut P,
) {
    if app.props.mode & props_mode::DOMAIN_MODE == props_mode::DOMAIN_TIME {
        let mask = app.sweep_mask();
        port.transform_domain(app, mask);
    }
}

/// `remeasure_import_grid`, main.c:1565: measure the active grid again after a
/// file load that changed it or the calibration. A frozen capture stays frozen
/// and in the frequency domain; a live one is shown as the settings say.
pub fn remeasure_import_grid<const POINTS: usize, P: Frontend<POINTS>>(
    app: &mut AppState<POINTS>,
    port: &mut P,
    frozen: bool,
) {
    reacquire_sweep(app, port);
    if frozen {
        app.set_capture_flags(app.capture_flags() | capture::FROZEN);
    } else {
        restore_domain_mode(app, port);
    }
    app.request_to_redraw(redraw::PLOT);
}
