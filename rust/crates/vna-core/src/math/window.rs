//! The Kaiser window of the time-domain transform (`bessel_I0_ext`,
//! `kaiser_window_ext` and the `window_scale` of `transform_domain`, `main.c`).

/// `TD_WINDOW_MINIMUM`: rectangular.
pub const KAISER_BETA_MINIMUM: u16 = 0;
/// `TD_WINDOW_NORMAL`.
pub const KAISER_BETA_NORMAL: u16 = 6;
/// `TD_WINDOW_MAXIMUM`.
pub const KAISER_BETA_MAXIMUM: u16 = 13;

/// `1 / (n!)^2` for n = 2..=12.
#[allow(clippy::excessive_precision)]
const BESSEL_I0_K: [f32; 11] = [
    2.5000000000000000000000000000000e-01,
    2.7777777777777777777777777777778e-02,
    1.7361111111111111111111111111111e-03,
    6.9444444444444444444444444444444e-05,
    1.9290123456790123456790123456790e-06,
    3.9367598891408415217939027462837e-08,
    6.1511873267825648778029730410683e-10,
    7.5940584281266233059295963469979e-12,
    7.5940584281266233059295963469979e-14,
    6.2760813455591928148178482206594e-16,
    4.3583898233049950102901723754579e-18,
];

// The words of `besseli0_k` in the F072 image.
const _: () = {
    const BITS: [u32; 11] = [
        0x3e80_0000,
        0x3ce3_8e39,
        0x3ae3_8e39,
        0x3891_a2b4,
        0x3601_742e,
        0x3329_1522,
        0x3029_1522,
        0x2d05_9899,
        0x29ab_00c4,
        0x2634_e54e,
        0x22a0_cbd4,
    ];
    let mut i = 0;
    while i < 11 {
        assert!(BESSEL_I0_K[i].to_bits() == BITS[i]);
        i += 1;
    }
};

/// `bessel_I0_ext`: the zero-order modified Bessel function `I0(x)` given
/// `z = (x/2)^2`, as a fixed 12-term series.
pub fn bessel_i0_ext(z: f32) -> f32 {
    let mut term = z;
    let mut ret = 1.0 + z;
    // By reference: iterating by value copies the table with `memcpy`.
    for &k in &BESSEL_I0_K {
        term *= z;
        ret += term * k;
    }
    ret
}

/// `kaiser_window_ext`: sample `k` of an `n`-point Kaiser window, not divided
/// by `I0(beta)`. Callers keep `k < n` and `n >= 2`.
pub fn kaiser_window_ext(k: u32, n: u32, beta: u16) -> f32 {
    if beta == 0 {
        return 1.0;
    }
    let n = n.wrapping_sub(1);
    let beta = u32::from(beta);
    let k = k
        .wrapping_mul(n.wrapping_sub(k))
        .wrapping_mul(beta)
        .wrapping_mul(beta);
    bessel_i0_ext(k as f32 / n.wrapping_mul(n) as f32)
}

/// The time-domain response (`TD_FUNC_*`), which decides how the window is
/// placed and normalized.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Response {
    Bandpass,
    LowpassImpulse,
    LowpassStep,
}

/// The window applied to the sweep points before the inverse FFT.
#[derive(Clone, Copy, Debug)]
pub struct Window {
    offset: u32,
    size: u32,
    beta: u16,
    scale: f32,
}

impl Window {
    /// The window set-up of `transform_domain`: lowpass responses use the upper
    /// half of a window of twice the sweep length. `fft_size` is `FFT_SIZE`.
    pub fn new(response: Response, beta: u16, sweep_points: u16, fft_size: u16) -> Self {
        let points = u32::from(sweep_points);
        let offset = match response {
            Response::Bandpass => 0,
            Response::LowpassImpulse | Response::LowpassStep => points,
        };
        // `window_size` is a `uint16_t` in C.
        let size = u32::from((points + offset) as u16);
        let scale = if response == Response::LowpassStep {
            let b = u32::from(beta);
            f32::from(fft_size) * bessel_i0_ext(b.wrapping_mul(b) as i32 as f32 * 0.25)
        } else {
            let mut sum = 0.0;
            for i in 0..points {
                sum += kaiser_window_ext(i + offset, size, beta);
            }
            if response == Response::LowpassImpulse {
                sum *= 2.0;
            }
            sum
        };
        Self {
            offset,
            size,
            beta,
            scale: 1.0 / scale,
        }
    }

    /// The factor `transform_domain` applies to sweep point `i`.
    pub fn weight(&self, i: u16) -> f32 {
        kaiser_window_ext(u32::from(i) + self.offset, self.size, self.beta) * self.scale
    }

    /// The `window_scale` constant.
    pub fn scale(&self) -> f32 {
        self.scale
    }
}
