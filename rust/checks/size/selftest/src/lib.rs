//! Fixtures for `size.py selftest`. The default build is clean: integer code,
//! one constant table and no panic path. Each feature adds exactly one thing
//! the density rules forbid.
#![no_std]

static TABLE: [u16; 8] = [1, 3, 7, 15, 31, 63, 127, 255];

/// A module named `fmt` in a crate whose name ends in `core` (`selftest_core`):
/// the core::fmt check must not take it for core::fmt.
pub mod fmt {
    /// Sum of the decimal digits.
    #[inline(never)]
    pub fn digit_sum(mut value: u32) -> u32 {
        let mut sum = 0;
        while value != 0 {
            sum += value % 10;
            value /= 10;
        }
        sum
    }
}

/// The only caller of standard-library code here: core's UTF-8 validator, kept
/// out of line by its two call sites, is charged to this module, which the
/// selftest checks against the symbol table.
pub mod alpha {
    #[inline(never)]
    pub fn valid_text(bytes: &[u8]) -> bool {
        core::str::from_utf8(bytes).is_ok()
    }

    #[inline(never)]
    pub fn valid_halves(bytes: &[u8]) -> bool {
        let (head, tail) = bytes.split_at(bytes.len() / 2);
        core::str::from_utf8(head).is_ok() && core::str::from_utf8(tail).is_ok()
    }
}

/// Digit sum of the value, plus 1 when the bytes are UTF-8 and 2 when both
/// halves are.
///
/// # Safety
/// `bytes` must point to `count` readable bytes.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn st_check(value: u32, bytes: *const u8, count: usize) -> u32 {
    let text = unsafe { core::slice::from_raw_parts(bytes, count) };
    fmt::digit_sum(value) + u32::from(alpha::valid_text(text)) + 2 * u32::from(alpha::valid_halves(text))
}

/// Sums the table entries selected by the low three bits of each mask byte.
#[unsafe(no_mangle)]
pub extern "C" fn st_sum(masks: *const u8, count: usize) -> u32 {
    let mut total = 0u32;
    for i in 0..count {
        let index = usize::from(unsafe { *masks.add(i) } & 7);
        total = total.wrapping_add(u32::from(TABLE[index]));
    }
    total
}

#[cfg(feature = "fmt")]
#[unsafe(no_mangle)]
pub extern "C" fn st_format(value: u32, out: *mut u8, capacity: usize) -> usize {
    use core::fmt::Write;
    struct Buffer<'a>(&'a mut [u8], usize);
    impl Write for Buffer<'_> {
        fn write_str(&mut self, s: &str) -> core::fmt::Result {
            let end = self.1 + s.len();
            if end > self.0.len() {
                return Err(core::fmt::Error);
            }
            self.0[self.1..end].copy_from_slice(s.as_bytes());
            self.1 = end;
            Ok(())
        }
    }
    let mut buffer = Buffer(unsafe { core::slice::from_raw_parts_mut(out, capacity) }, 0);
    let _ = write!(buffer, "{value}");
    buffer.1
}

#[cfg(feature = "panic-strings")]
#[unsafe(no_mangle)]
pub extern "C" fn st_lookup(index: usize) -> u16 {
    TABLE[index] // bounds check with a message and a source location
}

#[panic_handler]
fn panic(_info: &core::panic::PanicInfo<'_>) -> ! {
    // Keeps the source location (file name string) without formatting it, so
    // this variant links panic text but not core::fmt.
    #[cfg(feature = "panic-strings")]
    if let Some(location) = _info.location() {
        core::hint::black_box(location.file());
    }
    loop {}
}
