//! Cooley-Tukey radix-2 decimation-in-time FFT over `(re, im)` pairs.

use super::sin_table::SIN_TABLE;

/// `fft_forward` / `fft_inverse`. Neither direction scales by 1/N.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Direction {
    Forward,
    Inverse,
}

/// A radix-2 FFT in place, as the F303 build computes it (it reorders its input
/// with the `rbit` instruction). `N` is the firmware's `FFT_SIZE`: 256 or 512.
///
/// The F072 build computes something else, because the nibble table of its
/// `reverse_bits` is wrong (`vna_math.c`, `rev_nibble`). Both boards use this
/// correct transform. `tests/math_dsp_oracle/fft_f072.rs` reproduces the defect
/// for comparison with the C image.
pub fn fft<const N: usize>(data: &mut [[f32; 2]; N], direction: Direction) {
    const {
        assert!(
            N == 256 || N == 512,
            "the firmware builds FFT_SIZE 256 and 512"
        )
    };
    let shift = u32::BITS - N.trailing_zeros();
    for i in 0..N {
        let j = ((i as u32).reverse_bits() >> shift) as usize;
        if j > i {
            data.swap(i, j);
        }
    }
    butterflies(data, direction);
}

/// The Cooley-Tukey stages, on reordered input.
fn butterflies<const N: usize>(data: &mut [[f32; 2]; N], direction: Direction) {
    // The table step of a 512-point circle: half a turn for the first stage.
    let mut tablestep = 256;
    let mut size = 1;
    while size < N {
        for i in 0..size {
            let table_index = i * tablestep; // below 256: the first half turn
            let sidx = table_index & 127;
            let (sin, cos) = (SIN_TABLE[sidx], SIN_TABLE[128 - sidx]);
            let (mut s, c) = if table_index & 128 != 0 {
                (cos, -sin)
            } else {
                (sin, cos)
            };
            if direction == Direction::Forward {
                s = -s;
            }
            let mut k = i;
            // The same test as `k < N`, N being a multiple of `2 * size`, but one
            // that lets the compiler drop the bounds checks.
            while k + size < N {
                let l = k + size;
                let [kre, kim] = data[k];
                let [lre, lim] = data[l];
                // Compiled order, not source order: the source computes
                // `tpre = lre*c - lim*s` and then `kre -/+ tpre`; the F072
                // build reassociates the real parts as below, and following it
                // makes the stages bit-identical to F072 C. Baseline H.elf `fft`,
                // 0x080127c0..0x08012948: real parts at 0x080128a0..0x080128c0.
                let re_c = lre * c;
                let im_s = lim * s;
                let tpim = lre * s + lim * c;
                data[l] = [(im_s + kre) - re_c, kim - tpim];
                data[k] = [(re_c + kre) - im_s, kim + tpim];
                k = l + size;
            }
        }
        tablestep >>= 1;
        size <<= 1;
    }
}
