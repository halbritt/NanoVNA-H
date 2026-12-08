//! Flash cost of the F072 set: one export for each function of `vna_math.c` and
//! `dsp.c` that the F072 firmware links, and nothing else. `../../size.py` adds
//! up the symbols. The window functions (`main.c` in C) are exported too and
//! reported on their own.
#![no_std]
#![no_main]

use core::panic::PanicInfo;
use vna_core::dsp::{Accumulate, AudioBlock, F072Accumulator, SinCosTable};
use vna_core::math::{self, Direction, Response, Window};

#[panic_handler]
fn panic(_: &PanicInfo<'_>) -> ! {
    loop {}
}

#[unsafe(no_mangle)]
pub extern "C" fn p_entry() -> ! {
    loop {}
}

macro_rules! unary {
    ($($name:ident => $func:path),*) => {$(
        #[unsafe(no_mangle)]
        pub extern "C" fn $name(x: f32) -> f32 {
            $func(x)
        }
    )*};
}

unary!(
    sz_sqrtf => math::sqrtf_f072,
    sz_cbrtf => math::cbrtf,
    sz_logf => math::logf,
    sz_log10f_x_10 => math::log10f_x_10,
    sz_expf => math::expf
);

#[unsafe(no_mangle)]
pub extern "C" fn sz_atan2f_deg(y: f32, x: f32) -> f32 {
    math::atan2f_deg(y, x)
}

/// # Safety
/// `out` must be valid for writes.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn sz_sincosf(angle: f32, out: *mut (f32, f32)) {
    unsafe { out.write(math::sincosf(angle)) }
}

/// # Safety
/// `data` must be valid.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn sz_fft(data: *mut [[f32; 2]; 256], inverse: bool) {
    let direction = if inverse {
        Direction::Inverse
    } else {
        Direction::Forward
    };
    math::fft_f072(unsafe { &mut *data }, direction);
}

/// # Safety
/// The pointers must be valid.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn sz_process(
    acc: *mut F072Accumulator,
    table: *const SinCosTable,
    block: *const AudioBlock,
) {
    unsafe { (*acc).process(&*table, &*block) }
}

/// # Safety
/// The pointers must be valid.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn sz_gamma(acc: *const F072Accumulator, out: *mut [f32; 2]) {
    unsafe { out.write((*acc).gamma()) }
}

/// # Safety
/// `table` must be valid.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn sz_generate_table(table: *mut SinCosTable, offset_hz: i32) {
    unsafe { (*table).generate(offset_hz) }
}

/// # Safety
/// `acc` must be valid.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn sz_reset(acc: *mut F072Accumulator) {
    unsafe { (*acc).reset() }
}

/// # Safety
/// `weights` must be valid for `points` values.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn sz_window(response: u8, beta: u16, points: u16, weights: *mut f32) {
    let response = match response {
        0 => Response::Bandpass,
        1 => Response::LowpassImpulse,
        _ => Response::LowpassStep,
    };
    let window = Window::new(response, beta, points, 256);
    for i in 0..points {
        unsafe { weights.add(usize::from(i)).write(window.weight(i)) }
    }
}
