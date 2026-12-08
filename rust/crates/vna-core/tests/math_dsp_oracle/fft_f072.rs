//! The F072 firmware's `fft()`, **including its defect**. Test support only: it
//! documents what the C image does and is not part of vna-core.
//!
//! The nibble table of the C `reverse_bits` (`vna_math.c`, `rev_nibble`) has the
//! entries for 10 and 12, and for 11 and 13, exchanged, so 87 of the 256 input
//! values start in the wrong place (29 of the first 101) and the output is not
//! the transform of the input. A single reflection then shows spurious responses
//! 5 to 10 dB below the peak.

use vna_core::math::{Direction, fft};

pub fn fft_f072(data: &mut [[f32; 2]; 256], direction: Direction) {
    #[rustfmt::skip]
    const REV_NIBBLE: [u8; 16] = [
        0x0, 0x8, 0x4, 0xC, 0x2, 0xA, 0x6, 0xE, 0x1, 0x9, 0x3, 0xB, 0x5, 0xD, 0x7, 0xF,
    ];
    // The reordering of the C build.
    for i in 0..256 {
        let j = usize::from(REV_NIBBLE[i & 15]) << 4 | usize::from(REV_NIBBLE[i >> 4]);
        if j > i {
            data.swap(i, j);
        }
    }
    // `fft` begins with the true bit reversal, which is its own inverse: apply it
    // here as well, so that its butterflies run on the order of the C build.
    for i in 0..=u8::MAX {
        let j = i.reverse_bits();
        if j > i {
            data.swap(usize::from(i), usize::from(j));
        }
    }
    fft(data, direction);
}
