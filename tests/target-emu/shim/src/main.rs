//! Marshalling shim exporting production `vna-core` functions with C ABI
//! symbols for Unicorn execution on `thumbv6m-none-eabi` and
//! `thumbv7em-none-eabihf`.
//!
//! Production algorithms and tables live in `vna-core`. Where a fixture asks
//! for a summary classification (e.g. all-0xFF "erased" vs invalid recall) or a
//! derived size constant not exported singly by the pinned storage revision,
//! `storage.rs` labels that shim-side glue explicitly.

#![no_std]
#![no_main]

use core::panic::PanicInfo;

#[panic_handler]
fn panic(_: &PanicInfo<'_>) -> ! {
    loop {}
}

#[unsafe(no_mangle)]
pub extern "C" fn emu_entry() -> ! {
    loop {}
}

/// Two-float return aggregate exercising both target calling conventions:
/// - `thumbv6m-none-eabi` (base AAPCS): 8-byte composite returned via hidden
///   `sret` pointer in `r0`.
/// - `thumbv7em-none-eabihf` (AAPCS-VFP): 2-element float HFA returned in
///   `s0` (`a`) and `s1` (`b`).
#[repr(C)]
pub struct FloatPair {
    pub a: f32,
    pub b: f32,
}

#[cfg(feature = "storage")]
mod storage;

#[cfg(feature = "math-dsp")]
mod math_dsp_entries {
    use super::FloatPair;
    use vna_core::dsp::{
        AUDIO_ADC_FREQ, Accumulate, AudioBlock, F072Accumulator, F303Accumulator, SinCosTable, Sums,
    };

    #[unsafe(no_mangle)]
    pub extern "C" fn emu_dsp_audio_adc_freq() -> u32 {
        AUDIO_ADC_FREQ
    }

    #[unsafe(no_mangle)]
    pub extern "C" fn emu_sincosf(angle: f32) -> FloatPair {
        let (s, c) = vna_core::math::sincosf(angle);
        FloatPair { a: s, b: c }
    }

    #[unsafe(no_mangle)]
    pub extern "C" fn emu_dsp_table(offset_hz: i32, out: *mut SinCosTable) {
        // SAFETY: Caller maps a 48x2 i16 SinCosTable output buffer in emulator RAM.
        // Operate in place so measured stack depth reflects SinCosTable::generate,
        // not a shim-side 192 B stack copy.
        unsafe {
            out.write(SinCosTable::ZERO);
            (*out).generate(offset_hz);
        }
    }

    #[unsafe(no_mangle)]
    pub extern "C" fn emu_f072_acc_reset(acc: *mut F072Accumulator) {
        // SAFETY: Caller maps an aligned F072Accumulator in emulator RAM.
        unsafe { acc.write(F072Accumulator::new()) };
        unsafe { (*acc).reset() };
    }

    #[unsafe(no_mangle)]
    pub extern "C" fn emu_f072_acc_process(
        acc: *mut F072Accumulator,
        table: *const SinCosTable,
        block: *const AudioBlock,
    ) {
        // SAFETY: Caller maps valid initialized arguments in emulator RAM.
        unsafe { (*acc).process(&*table, &*block) };
    }

    #[unsafe(no_mangle)]
    pub extern "C" fn emu_f072_acc_read(acc: *const F072Accumulator, out: *mut [f32; 4]) {
        // SAFETY: Caller maps valid accumulator and 4-float output buffer.
        let s = unsafe { (*acc).sums() };
        unsafe { out.write([s.samp_s, s.samp_c, s.ref_s, s.ref_c]) };
    }

    #[unsafe(no_mangle)]
    pub extern "C" fn emu_f303_acc_reset(acc: *mut F303Accumulator) {
        // SAFETY: Caller maps an aligned F303Accumulator in emulator RAM.
        unsafe { acc.write(F303Accumulator::new()) };
        unsafe { (*acc).reset() };
    }

    #[unsafe(no_mangle)]
    pub extern "C" fn emu_f303_acc_process(
        acc: *mut F303Accumulator,
        table: *const SinCosTable,
        block: *const AudioBlock,
    ) {
        // SAFETY: Caller maps valid initialized arguments in emulator RAM.
        unsafe { (*acc).process(&*table, &*block) };
    }

    #[unsafe(no_mangle)]
    pub extern "C" fn emu_f303_acc_read(acc: *const F303Accumulator, out: *mut [i64; 4]) {
        // SAFETY: Caller maps valid accumulator and 4-i64 output buffer.
        let s = unsafe { (*acc).sums() };
        unsafe { out.write([s.samp_s, s.samp_c, s.ref_s, s.ref_c]) };
    }

    #[unsafe(no_mangle)]
    pub extern "C" fn emu_f303_acc_read_f32(acc: *const F303Accumulator, out: *mut [f32; 4]) {
        // SAFETY: Caller maps valid accumulator and 4-f32 output buffer (negative control).
        let s = unsafe { (*acc).sums() };
        unsafe { out.write([s.samp_s as f32, s.samp_c as f32, s.ref_s as f32, s.ref_c as f32]) };
    }

    #[unsafe(no_mangle)]
    pub extern "C" fn emu_gamma_f072(
        samp_s: f32,
        samp_c: f32,
        ref_s: f32,
        ref_c: f32,
    ) -> FloatPair {
        let [re, im] = F072Accumulator::from_sums(Sums {
            samp_s,
            samp_c,
            ref_s,
            ref_c,
        })
        .gamma();
        FloatPair { a: re, b: im }
    }

    #[unsafe(no_mangle)]
    pub extern "C" fn emu_gamma_f303(sums: *const [i64; 4]) -> FloatPair {
        // SAFETY: Caller maps 4 i64 values in emulator RAM.
        let [samp_s, samp_c, ref_s, ref_c] = unsafe { *sums };
        let [re, im] = F303Accumulator::from_sums(Sums {
            samp_s,
            samp_c,
            ref_s,
            ref_c,
        })
        .gamma();
        FloatPair { a: re, b: im }
    }
}
