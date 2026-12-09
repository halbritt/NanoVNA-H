//! T07 number formatter (`vna_core::fmt`) as the F072 firmware calls it: one
//! export per public operation. `format` writes through a firmware stream whose
//! writes go to an external hook, as C's `chvprintf` (console) and
//! `chvprintf_lcd` (LCD, plot cells) write through the stream's `put`.
//! `format_buf` formats into a caller's buffer, as `plot_printf` and
//! `plot_printf_dot` do. The decimal separator is passed through: the firmware
//! selects it at run time (`DIGIT_SEPARATOR`, or `.` for host formats).
//! The module has no board types, constants or generic parameters.
#![no_std]
// `Decimal` crosses the exports as the Rust enum; only Rust calls them.
#![allow(improper_ctypes_definitions)]

use core::ffi::c_void;
use core::slice;
use vna_core::fmt::{self, Arg, Decimal, Error, Sink};

#[panic_handler]
fn panic(_: &core::panic::PanicInfo<'_>) -> ! {
    loop {}
}

unsafe extern "C" {
    /// The firmware's output stream: console transport, LCD or plot cell glyph writer.
    fn t07_stream_write(stream: *mut c_void, bytes: *const u8, len: usize) -> bool;
}

/// A firmware stream. Every write goes to the external hook.
struct Stream(*mut c_void);

impl Sink for Stream {
    fn write(&mut self, bytes: &[u8]) -> Result<(), Error> {
        if unsafe { t07_stream_write(self.0, bytes.as_ptr(), bytes.len()) } {
            Ok(())
        } else {
            Err(Error::Sink)
        }
    }
}

/// `fmt::format` into a firmware stream (C: `chvprintf`, `chvprintf_lcd`).
///
/// # Safety
/// `pattern` and `args` must be valid for their lengths and `out` for a write.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn t07_format(
    out: *mut Result<usize, Error>,
    stream: *mut c_void,
    pattern: *const u8,
    pattern_len: usize,
    args: *const Arg<'static>,
    args_len: usize,
    decimal: Decimal,
) {
    unsafe {
        let pattern = slice::from_raw_parts(pattern, pattern_len);
        let args = slice::from_raw_parts(args, args_len);
        out.write(fmt::format(&mut Stream(stream), pattern, args, decimal));
    }
}

/// `fmt::format_buf` into a caller's buffer (C: `plot_printf`, `plot_printf_dot`).
///
/// # Safety
/// `storage`, `pattern` and `args` must be valid for their lengths and `out` for a write.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn t07_format_buf(
    out: *mut Result<usize, Error>,
    storage: *mut u8,
    storage_len: usize,
    pattern: *const u8,
    pattern_len: usize,
    args: *const Arg<'static>,
    args_len: usize,
    decimal: Decimal,
) {
    unsafe {
        let storage = slice::from_raw_parts_mut(storage, storage_len);
        let pattern = slice::from_raw_parts(pattern, pattern_len);
        let args = slice::from_raw_parts(args, args_len);
        out.write(fmt::format_buf(storage, pattern, args, decimal));
    }
}
