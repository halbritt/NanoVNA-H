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
/// The F072 build computes something else: see [`fft_f072`].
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

/// `fft()` exactly as the F072 build runs it, **including its defect**.
///
/// The nibble table of the C `reverse_bits` (`vna_math.c`) has the entries for
/// 10 and 12, and for 11 and 13, exchanged, so its output is not the transform
/// of its input: 87 of the 256 input values start in the wrong place (29 of the
/// first 101). A single reflection then shows spurious responses 5 to 10 dB
/// below the peak. This function exists for comparison with F072 C and for the
/// case that the port is required to reproduce it; use [`fft`] for a correct
/// transform.
pub fn fft_f072(data: &mut [[f32; 2]; 256], direction: Direction) {
    #[rustfmt::skip]
    const REV_NIBBLE: [u8; 16] = [
        0x0, 0x8, 0x4, 0xC, 0x2, 0xA, 0x6, 0xE, 0x1, 0x9, 0x3, 0xB, 0x5, 0xD, 0x7, 0xF,
    ];
    for i in 0..256 {
        let j = usize::from(REV_NIBBLE[i & 15]) << 4 | usize::from(REV_NIBBLE[i >> 4]);
        if j > i {
            data.swap(i, j);
        }
    }
    butterflies(data, direction);
}

/// The Cooley-Tukey stages shared by both builds, on reordered input.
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
            while k < N {
                let l = k + size;
                let [kre, kim] = data[k];
                let [lre, lim] = data[l];
                // Compiled order, not source order: the source computes
                // `tpre = lre*c - lim*s` and then `kre -/+ tpre`; the F072
                // build reassociates the real parts as below, and following it
                // makes `fft_f072` bit-identical. Baseline H.elf `fft`,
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
