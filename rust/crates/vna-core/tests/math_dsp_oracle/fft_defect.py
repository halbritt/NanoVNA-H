"""The F072 firmware's FFT reordering defect (`vna_math.c`, `rev_nibble`).

Runs the shipped F072 `fft` on one ideal reflection, 101 points zero-padded to
256, and prints the time-domain result beside an exact DFT of the same input.
The Rust code is not involved.
"""

import cmath
import math
import struct

from images import Images, bits, c_fft, f32

# The table as the C source has it: 0x3, 0xB, 0x5, 0xD should read 0x5, 0xD, 0x3, 0xB.
C_NIBBLE = [0x0, 0x8, 0x4, 0xC, 0x2, 0xA, 0x6, 0xE, 0x1, 0x9, 0x3, 0xB, 0x5, 0xD, 0x7, 0xF]
SIZE, POINTS = 256, 101


def misplaced():
    """Inputs that the C swap loop leaves away from their bit-reversed place."""
    order = list(range(SIZE))
    for i in range(SIZE):
        j = C_NIBBLE[i & 15] << 4 | C_NIBBLE[i >> 4]
        if j > i:
            order[i], order[j] = order[j], order[i]
    return [v for place, v in enumerate(order) if v != int(format(place, "08b")[::-1], 2)]


def as_single(z):
    return complex(*(struct.unpack("<f", struct.pack("<f", v))[0] for v in (z.real, z.imag)))


def summary(output, delay):
    """(peak magnitude, largest output over 8 bins from the delay, in dB below the peak)."""
    magnitude = [abs(v) for v in output]
    peak = max(magnitude)
    far = max(m for n, m in enumerate(magnitude)
              if min((n - delay) % SIZE, (delay - n) % SIZE) > 8)
    return peak, 20 * math.log10(far / peak)


def main():
    img = Images().c0
    wrong = misplaced()
    print(f"{len(wrong)} of {SIZE} inputs start in the wrong place, "
          f"{sum(v < POINTS for v in wrong)} of the first {POINTS}")
    kaiser = [f32(img.fcall("kaiser_window_ext", ints=[k, POINTS, 6])) for k in range(POINTS)]
    windows = {"none": [1 / POINTS] * POINTS, "normal (beta 6)": [w / sum(kaiser) for w in kaiser]}
    print(f"{'window':16s} {'delay':>5s}   {'peak: C':>8s} {'exact':>6s}   "
          f"{'far response: C':>15s} {'exact':>8s}")
    for name, weights in windows.items():
        for delay in (20.0, 37.5, 64.0):
            data = [as_single(weights[k] * cmath.exp(-2j * math.pi * k * delay / SIZE))
                    for k in range(POINTS)] + [0j] * (SIZE - POINTS)
            words = [bits(v) for z in data for v in (z.real, z.imag)]
            out = [f32(w) for w in c_fft(img, words, True)]
            shipped = [complex(out[2 * n], out[2 * n + 1]) for n in range(SIZE)]
            exact = [sum(data[k] * cmath.exp(2j * math.pi * k * n / SIZE) for k in range(POINTS))
                     for n in range(SIZE)]
            (c_peak, c_far), (e_peak, e_far) = summary(shipped, delay), summary(exact, delay)
            print(f"{name:16s} {delay:5.1f}   {c_peak:8.3f} {e_peak:6.3f}   "
                  f"{c_far:12.1f} dB {e_far:5.1f} dB")


if __name__ == "__main__":
    main()
