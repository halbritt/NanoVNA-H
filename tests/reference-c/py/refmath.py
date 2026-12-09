"""Independent higher-precision references (exact rational arithmetic).

These do not use the C code or any Rust code.  They implement the
mathematical definition of the quantity that the C code approximates, and
the error bounds of docs/rust-port/VERIFICATION.md section "F303 float".
"""

import math
from fractions import Fraction

U = 2.0 ** -24                         # unit roundoff of binary32
GAMMA_BOUND_UNITS = 10.001             # F303 B: |g_k - G_k| <= B * u * |G| for |acc| <= 2^60
GAMMA_BOUND_UNITS_F072 = 6.001         # F072 B: binary32 accumulators (no int64 conversion)
GAMMA_BOUND_UNITS_EXTENDED = 11.001    # B' for any int64 accumulators (reciprocal may be subnormal)
GAMMA_EXTENDED_ABS = 2.0 ** -149       # plus one subnormal ulp in the extended domain
GAMMA_DOMAIN_MAX = 2 ** 60             # bound B proven for |accumulator| <= 2^60


def gamma_exact(samp_s, samp_c, ref_s, ref_c):
    """Exact reflection coefficient Gamma = S / R from integer accumulators.

    S = samp_c + j*samp_s, R = ref_c + j*ref_s (dsp.c calculate_gamma:
    gamma[0] = (sc*rc + ss*rs)/|R|^2, gamma[1] = (ss*rc - sc*rs)/|R|^2).
    Returns (g0, g1, mag2) as Fractions, or None when |R| = 0.
    """
    d = ref_s * ref_s + ref_c * ref_c
    if d == 0:
        return None
    g0 = Fraction(samp_c * ref_c + samp_s * ref_s, d)
    g1 = Fraction(samp_s * ref_c - samp_c * ref_s, d)
    mag2 = Fraction(samp_s * samp_s + samp_c * samp_c, d)   # |Gamma|^2 = |S|^2/|R|^2
    return g0, g1, mag2


def frac_sqrt_upper(q):
    """An upper bound (as float) of sqrt(q) for a non-negative Fraction q,
    within a relative 2^-50 of the true value."""
    if q == 0:
        return 0.0
    # sqrt(n/d) = sqrt(n*d)/d ; integer square root with 64 guard bits
    n, d = q.numerator, q.denominator
    scale = 128
    r = math.isqrt((n * d) << (2 * scale)) + 1
    return math.ldexp(float(Fraction(r, d)), -scale) * (1 + 2.0 ** -50)


def gamma_tolerance(mag_upper, extended=False, units=GAMMA_BOUND_UNITS):
    """Absolute tolerance for each component: B * u * |Gamma| in the domain
    |acc| <= 2^60, B' * u * |Gamma| + 2^-149 beyond it (VERIFICATION.md)."""
    if extended:
        return GAMMA_BOUND_UNITS_EXTENDED * U * mag_upper + GAMMA_EXTENDED_ABS
    return units * U * mag_upper


SINCOS_MARGIN = Fraction(1001, 1000)   # exact, so the tolerance is computed in rationals (R12 M3)


def sincos_exact(angle, table):
    """Reference for vna_sincosf at a finite |angle| < 2^31.

    The range reduction is evaluated as written in binary32 (it is exact
    except for temp + 1.0f, whose rounding is part of the written
    semantics); the table differences are exact in binary32 (Sterbenz); the
    two interpolations T[i] + frac*d are evaluated exactly.  Returns
    ((sin, cos) as Fractions, (|frac*d_sin|, |frac*d_cos|) as Fractions).
    An implementation rounds the product and the sum (or once, fused), so
    |result - exact| <= u*|exact| + u*(1+u)*|frac*d| (+ 2^-150 per rounding
    whose result is subnormal) per output.
    """
    import struct as _s

    def f32(x):
        return _s.unpack("<f", _s.pack("<f", x))[0]
    i = int(angle)
    temp = f32(angle - float(i))
    if temp < 0.0:
        temp = f32(temp + 1.0)
    temp = f32(temp * 512.0)
    idx = int(temp)
    frac = Fraction(temp) - idx
    sector = 1 << (idx >> 7)
    sidx = idx & 127
    cidx = 128 - sidx
    T = [Fraction(x) for x in table]
    ds = T[sidx + 1] - T[sidx]
    dc = T[cidx - 1] - T[cidx]
    for d, a, b in ((ds, sidx + 1, sidx), (dc, cidx - 1, cidx)):
        if f32(float(d)) != float(d) or Fraction(f32(table[a] - table[b])) != d:
            raise ArithmeticError("table difference not exact in binary32")
    s, c = T[sidx] + frac * ds, T[cidx] + frac * dc
    ps, pc = abs(frac * ds), abs(frac * dc)
    if sector & 0b1010:
        s, c = c, s
        ps, pc = pc, ps
    if sector & 0b0110:
        c = -c
    if sector & 0b1100:
        s = -s
    return (s, c), (ps, pc)


SINCOS_ABS = 2.0 ** -149   # two roundings into the subnormal range (tiny angles): 2 * 2^-150


def sincos_tolerance(exact, prod):
    """SINCOS_MARGIN * u * (|exact| + |frac*d|) + 2^-149, rounded up to binary64."""
    return float(SINCOS_MARGIN * Fraction(U) * (abs(exact) + prod) + Fraction(SINCOS_ABS)) * (1 + 2.0 ** -50)


def f32_ulp_distance(a_bits, b_bits):
    """Distance in units in the last place between two finite binary32
    values given as bit patterns (monotone integer mapping)."""
    def key(bits):
        bits &= 0xFFFFFFFF
        return bits if bits < 0x80000000 else 0x80000000 - bits
    return abs(key(a_bits) - key(b_bits))
