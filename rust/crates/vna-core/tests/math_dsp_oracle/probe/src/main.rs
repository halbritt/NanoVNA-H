//! Plain C-ABI symbols over `vna_core::{math, dsp}` for emulation. Floats cross
//! the boundary as bit patterns so both float ABIs look the same to the caller.
#![no_std]
#![no_main]

#[path = "../../fft_f072.rs"]
mod f072_fft;

use core::panic::PanicInfo;
use vna_core::dsp::{Accumulate, AudioBlock, F072Accumulator, F303Accumulator, SinCosTable, Sums};
use vna_core::math::{self, Direction, Response, Window};

#[panic_handler]
fn panic(_: &PanicInfo<'_>) -> ! {
    loop {}
}

#[unsafe(no_mangle)]
pub extern "C" fn p_entry() -> ! {
    loop {}
}

fn f(bits: u32) -> f32 {
    f32::from_bits(bits)
}

macro_rules! unary {
    ($($name:ident => $func:path),*) => {$(
        #[unsafe(no_mangle)]
        pub extern "C" fn $name(x: u32) -> u32 {
            $func(f(x)).to_bits()
        }
    )*};
}

unary!(
    p_sqrtf_f072 => math::sqrtf_f072,
    p_sqrtf_f303 => math::sqrtf_f303,
    p_cbrtf => math::cbrtf,
    p_logf => math::logf,
    p_log10f_x_10 => math::log10f_x_10,
    p_expf => math::expf,
    p_bessel_i0_ext => math::bessel_i0_ext
);

#[unsafe(no_mangle)]
pub extern "C" fn p_atan2f(y: u32, x: u32) -> u32 {
    math::atan2f(f(y), f(x)).to_bits()
}

#[unsafe(no_mangle)]
pub extern "C" fn p_atan2f_deg(y: u32, x: u32) -> u32 {
    math::atan2f_deg(f(y), f(x)).to_bits()
}

#[unsafe(no_mangle)]
pub extern "C" fn p_f2iz(x: u32) -> i32 {
    math::f32_to_i32(f(x))
}

#[unsafe(no_mangle)]
pub extern "C" fn p_f2uiz(x: u32) -> u32 {
    math::f32_to_u32(f(x))
}

/// # Safety
/// `out` must be valid for writes of two words.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn p_sincosf(angle: u32, out: *mut [u32; 2]) {
    let (s, c) = math::sincosf(f(angle));
    unsafe { out.write([s.to_bits(), c.to_bits()]) }
}

/// # Safety
/// `out` must be valid for writes of two words.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn p_modff(x: u32, out: *mut [u32; 2]) {
    let (frac, int) = math::modff(f(x));
    unsafe { out.write([frac.to_bits(), int.to_bits()]) }
}

fn direction(inverse: u32) -> Direction {
    if inverse != 0 {
        Direction::Inverse
    } else {
        Direction::Forward
    }
}

/// # Safety
/// `data` must be valid for reads and writes of 256 complex values.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn p_fft256(data: *mut [[f32; 2]; 256], inverse: u32) {
    math::fft(unsafe { &mut *data }, direction(inverse));
}

/// # Safety
/// `data` must be valid for reads and writes of 256 complex values.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn p_fft256_f072(data: *mut [[f32; 2]; 256], inverse: u32) {
    f072_fft::fft_f072(unsafe { &mut *data }, direction(inverse));
}

/// # Safety
/// `data` must be valid for reads and writes of 512 complex values.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn p_fft512(data: *mut [[f32; 2]; 512], inverse: u32) {
    math::fft(unsafe { &mut *data }, direction(inverse));
}

#[unsafe(no_mangle)]
pub extern "C" fn p_kaiser_window_ext(k: u32, n: u32, beta: u32) -> u32 {
    math::kaiser_window_ext(k, n, beta as u16).to_bits()
}

/// The window scale; `response` is 0 bandpass, 1 lowpass impulse, 2 lowpass step.
#[unsafe(no_mangle)]
pub extern "C" fn p_window_scale(response: u32, beta: u32, points: u32, fft_size: u32) -> u32 {
    let response = match response {
        0 => Response::Bandpass,
        1 => Response::LowpassImpulse,
        _ => Response::LowpassStep,
    };
    Window::new(response, beta as u16, points as u16, fft_size as u16)
        .scale()
        .to_bits()
}

// --- DSP -------------------------------------------------------------------

/// The reference table, readable by the harness as 96 `i16`.
#[unsafe(no_mangle)]
pub static mut P_TABLE: SinCosTable = SinCosTable::ZERO;

#[unsafe(no_mangle)]
pub extern "C" fn p_generate_table(offset_hz: i32) {
    // The harness calls one function at a time.
    let table = unsafe { &mut *core::ptr::addr_of_mut!(P_TABLE) };
    table.generate(offset_hz);
}

/// The F072 interrupt path as a plain symbol (experiment E2).
///
/// # Safety
/// The pointers must be valid for their types.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn p_dsp_process_f072(
    acc: *mut F072Accumulator,
    table: *const SinCosTable,
    block: *const AudioBlock,
) {
    unsafe { (*acc).process(&*table, &*block) }
}

/// The F303 interrupt path as a plain symbol.
///
/// # Safety
/// The pointers must be valid for their types.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn p_dsp_process_f303(
    acc: *mut F303Accumulator,
    table: *const SinCosTable,
    block: *const AudioBlock,
) {
    unsafe { (*acc).process(&*table, &*block) }
}

/// F072 accumulators in the order samp_s, samp_c, ref_s, ref_c.
#[repr(C)]
pub struct Words4F([u32; 4]);
/// F303 accumulators in the same order.
#[repr(C)]
pub struct Words4L([i64; 4]);

fn acc_f072(words: &Words4F) -> F072Accumulator {
    let [a, b, c, d] = words.0;
    F072Accumulator::from_sums(Sums {
        samp_s: f(a),
        samp_c: f(b),
        ref_s: f(c),
        ref_c: f(d),
    })
}

fn acc_f303(words: &Words4L) -> F303Accumulator {
    let [samp_s, samp_c, ref_s, ref_c] = words.0;
    F303Accumulator::from_sums(Sums {
        samp_s,
        samp_c,
        ref_s,
        ref_c,
    })
}

/// # Safety
/// The pointers must be valid; `acc` points at accumulator storage.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn p_f072_store(acc: *mut F072Accumulator, sums: *const Words4F) {
    unsafe { acc.write(acc_f072(&*sums)) }
}

/// # Safety
/// The pointers must be valid.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn p_f072_load(acc: *const F072Accumulator, out: *mut Words4F) {
    let s = unsafe { (*acc).sums() };
    unsafe {
        out.write(Words4F([
            s.samp_s.to_bits(),
            s.samp_c.to_bits(),
            s.ref_s.to_bits(),
            s.ref_c.to_bits(),
        ]))
    }
}

/// # Safety
/// The pointers must be valid; `acc` points at accumulator storage.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn p_f303_store(acc: *mut F303Accumulator, sums: *const Words4L) {
    unsafe { acc.write(acc_f303(&*sums)) }
}

/// # Safety
/// The pointers must be valid.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn p_f303_load(acc: *const F303Accumulator, out: *mut Words4L) {
    let s = unsafe { (*acc).sums() };
    unsafe { out.write(Words4L([s.samp_s, s.samp_c, s.ref_s, s.ref_c])) }
}

/// `which`: 0 gamma, 1 amplitude, 2 reference amplitude.
fn read_out(acc: &dyn Accumulate, which: u32) -> [u32; 2] {
    let [a, b] = match which {
        0 => acc.gamma(),
        1 => acc.amplitude(),
        _ => acc.amplitude_ref(),
    };
    [a.to_bits(), b.to_bits()]
}

/// # Safety
/// The pointers must be valid.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn p_f072_read(sums: *const Words4F, which: u32, out: *mut [u32; 2]) {
    let acc = acc_f072(unsafe { &*sums });
    unsafe { out.write(read_out(&acc, which)) }
}

/// # Safety
/// The pointers must be valid.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn p_f303_read(sums: *const Words4L, which: u32, out: *mut [u32; 2]) {
    let acc = acc_f303(unsafe { &*sums });
    unsafe { out.write(read_out(&acc, which)) }
}
