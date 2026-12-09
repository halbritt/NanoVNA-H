"""Independent Python models of C baseline functions.

Each model is written from the C source semantics (dsp.c, data_storage.c at
the C baseline), not from the C binaries and never from Rust.  gen.py uses
them as a third cross-check of the oracles; controls.py uses them as
positive controls and derives the deliberate mutants from them.

binary32 arithmetic: every operation is computed in binary64 and rounded
once to binary32.  For +, -, *, / and sqrt this equals the correctly
rounded binary32 result, because 53 >= 2*24 + 2 (Figueroa, "When is double
rounding innocuous?", SIGNUM 1995).  NaN payloads are not modelled.
"""

import math
import struct

M32 = 0xFFFFFFFF
M64 = (1 << 64) - 1


def f32(x):
    """Round a binary64 value to binary32 (round to nearest even, overflow to inf)."""
    if x != x or x in (math.inf, -math.inf):
        return x
    try:
        return struct.unpack("<f", struct.pack("<f", x))[0]
    except OverflowError:
        return math.copysign(math.inf, x)


def bits(x):
    return struct.unpack("<I", struct.pack("<f", x))[0]


def value(b):
    return struct.unpack("<f", struct.pack("<I", b & M32))[0]


def int_to_f32(n):
    """Exact int -> binary32 conversion, round to nearest even (as a C cast
    from int64_t to float).  Avoids the double rounding of float(n) for
    |n| > 2^53."""
    if n == 0:
        return 0.0
    m = abs(n)
    shift = m.bit_length() - 24
    if shift > 0:
        q, r = divmod(m, 1 << shift)
        half = 1 << (shift - 1)
        if r > half or (r == half and q & 1):
            q += 1
        m = q << shift
    return float(m) if n > 0 else -float(m)


def frac_to_f32(q):
    """Exact rational -> binary32, round to nearest even, with subnormals and
    overflow to infinity.  Used for the fused multiply-add model."""
    from fractions import Fraction
    if q == 0:
        return 0.0
    sign = -1.0 if q < 0 else 1.0
    q = abs(Fraction(q))
    e = q.numerator.bit_length() - q.denominator.bit_length()
    while Fraction(2) ** e > q:
        e -= 1
    while Fraction(2) ** (e + 1) <= q:
        e += 1
    e = max(e, -126)
    ulp = Fraction(2) ** (e - 23)
    m = q / ulp
    n = m.numerator // m.denominator
    r = m - n
    if r > Fraction(1, 2) or (r == Fraction(1, 2) and n & 1):
        n += 1
    v = n * ulp
    if v >= Fraction(2) ** 128:
        return sign * math.inf
    return sign * float(v)


def fma32(a, b, c):
    """binary32 fused multiply-add: a*b + c rounded once."""
    from fractions import Fraction
    return frac_to_f32(Fraction(a) * Fraction(b) + Fraction(c))


def wrap32(v):
    v &= M32
    return v - (1 << 32) if v & 0x80000000 else v


def wrap64(v):
    v &= M64
    return v - (1 << 64) if v & (1 << 63) else v


def tdiv(a, b):
    """C integer division (truncation toward zero)."""
    q = abs(a) // abs(b)
    return q if (a >= 0) == (b > 0) else -q


# -- data_storage.c ----------------------------------------------------------

def checksum_step(value, data, length):
    """properties_checksum_step: value = ROR(value, 31) + word over
    ceil(length/4) little-endian words (the last word is read whole)."""
    nwords = (length + 3) // 4
    if len(data) < 4 * nwords:
        raise ValueError("data shorter than the words read")
    for i in range(nwords):
        word = int.from_bytes(data[4 * i:4 * i + 4], "little")
        value = ((((value << 1) | (value >> 31)) & M32) + word) & M32
    return value


# -- dsp.c -------------------------------------------------------------------

def accumulate_f072(table, blocks, repeat):
    """dsp_process without __USE_DSP__ (F072): per buffer, int32 sums of
    (sample*table)/16 (truncating division, wrapping adds), then the float
    accumulators add the int32 sums.  Returns binary32 values in the order
    samp_s, samp_c, ref_s, ref_c, starting from reset (all +0)."""
    acc = [0.0, 0.0, 0.0, 0.0]
    for _ in range(repeat):
        for blk in blocks:
            ss = sc = rs = rc = 0
            for i in range(0, len(blk), 2):
                ref, smp = blk[i], blk[i + 1]
                s, c = table[i], table[i + 1]
                ss = wrap32(ss + tdiv(smp * s, 16))
                sc = wrap32(sc + tdiv(smp * c, 16))
                rs = wrap32(rs + tdiv(ref * s, 16))
                rc = wrap32(rc + tdiv(ref * c, 16))
            for k, v in enumerate((ss, sc, rs, rc)):
                acc[k] = f32(acc[k] + f32(float(v)))
    return acc


def accumulate_f303(table, blocks, repeat):
    """dsp_process with __USE_DSP__ (F303): SMLAL{TB,TT,BB,BT} into int64
    accumulators, no division.  Returns ints in the order samp_s, samp_c,
    ref_s, ref_c."""
    acc = [0, 0, 0, 0]
    for _ in range(repeat):
        for blk in blocks:
            for i in range(0, len(blk), 2):
                ref, smp = blk[i], blk[i + 1]
                s, c = table[i], table[i + 1]
                acc[0] = wrap64(acc[0] + smp * s)
                acc[1] = wrap64(acc[1] + smp * c)
                acc[2] = wrap64(acc[2] + ref * s)
                acc[3] = wrap64(acc[3] + ref * c)
    return acc


def _isnan_bits(x):
    b = bits(x)
    return (b & 0x7F800000) == 0x7F800000 and (b & 0x007FFFFF) != 0


def _isinf_bits(x):
    return (bits(x) & 0x7FFFFFFF) == 0x7F800000


def gamma_f072(samp_s, samp_c, ref_s, ref_c):
    """calculate_gamma on binary32 values, evaluated in source order with one
    rounding per operation (the F072 soft-float image: no contraction)."""
    rs, rc = ref_s, ref_c
    rr = f32(f32(rs * rs) + f32(rc * rc))
    if rr <= 0.0 or _isnan_bits(rr) or _isinf_bits(rr):
        return 0.0, 0.0
    ss, sc = samp_s, samp_c
    irr = f32(1.0 / rr)
    g0 = f32(f32(f32(sc * rc) + f32(ss * rs)) * irr)
    g1 = f32(f32(f32(ss * rc) - f32(sc * rs)) * irr)
    return g0, g1


def gamma_f303_unfused(samp_s, samp_c, ref_s, ref_c):
    """calculate_gamma from int64 accumulators, every operation rounded
    separately (no contraction).  A valid implementation, not the image's
    exact bits: the F303 image contracts multiply-add."""
    rs, rc = int_to_f32(ref_s), int_to_f32(ref_c)
    rr = f32(f32(rs * rs) + f32(rc * rc))
    if rr <= 0.0 or _isnan_bits(rr) or _isinf_bits(rr):
        return 0.0, 0.0
    ss, sc = int_to_f32(samp_s), int_to_f32(samp_c)
    irr = f32(1.0 / rr)
    g0 = f32(f32(f32(sc * rc) + f32(ss * rs)) * irr)
    g1 = f32(f32(f32(ss * rc) - f32(sc * rs)) * irr)
    return g0, g1


def gamma_f303_fused(samp_s, samp_c, ref_s, ref_c):
    """calculate_gamma from int64 accumulators with fused multiply-adds in
    the sums of products (one of the patterns the bound covers)."""
    rs, rc = int_to_f32(ref_s), int_to_f32(ref_c)
    rr = fma32(rs, rs, f32(rc * rc))
    if rr <= 0.0 or _isnan_bits(rr) or _isinf_bits(rr):
        return 0.0, 0.0
    ss, sc = int_to_f32(samp_s), int_to_f32(samp_c)
    irr = f32(1.0 / rr)
    g0 = f32(fma32(sc, rc, f32(ss * rs)) * irr)
    g1 = f32(fma32(ss, rc, -f32(sc * rs)) * irr)
    return g0, g1


# -- vna_math.c / dsp.c: sine table interpolation and the DSP table -----------

def read_sin_table(vna_math_c):
    """sin_table_512 from the text of vna_math.c, each decimal literal
    rounded once to binary32 (as the compiler does)."""
    import re
    from fractions import Fraction
    with open(vna_math_c, encoding="utf-8") as fh:
        text = fh.read()
    start = text.index("sin_table_512[")
    body = text[text.index("{", start) + 1:text.index("};", start)]
    lits = re.findall(r"[-+]?(?:\d+\.\d*|\.\d+)(?:[eE][-+]?\d+)?", body)
    table = [frac_to_f32(Fraction(t)) for t in lits]
    if len(table) != 129:
        raise ValueError(f"sin_table_512 has {len(table)} entries, expected 129")
    return table


DSP_STEP_RECIPROCAL = 0x36AEC33E   # binary32 nearest to 1/192000, as folded by GCC (-ffast-math)


def sincosf(angle, table, fused):
    """vna_sincosf for finite |angle| < 2^31 (angle in turns).  fused=True
    contracts both interpolations a + frac*(b - a) into one rounding, as
    the F303 image does (vfma.f32); fused=False rounds the product and the
    sum separately, as the F072 image does."""
    if not (abs(angle) < 2.0 ** 31):
        raise ValueError("outside the modelled domain")
    i = int(angle)                         # (int32_t)angle: truncation toward zero
    temp = f32(angle - float(i))
    if temp < 0.0:
        temp = f32(temp + 1.0)
    temp = f32(temp * 512.0)
    idx = int(temp)                        # (uint32_t)temp
    frac = f32(temp - float(idx))
    sector = 1 << (idx >> 7)
    sidx = idx & 127
    cidx = 128 - sidx
    ds = f32(table[sidx + 1] - table[sidx])
    dc = f32(table[cidx - 1] - table[cidx])
    if fused:
        s = fma32(ds, frac, table[sidx])
        c = fma32(dc, frac, table[cidx])
    else:
        s = f32(table[sidx] + f32(frac * ds))
        c = f32(table[cidx] + f32(frac * dc))
    if sector & 0b1010:
        s, c = c, s
    if sector & 0b0110:
        c = -c
    if sector & 0b1100:
        s = -s
    return s, c


# -- float-to-integer conversions and vna_sincosf for every input ------------
#
# vna_sincosf converts twice: (int32_t)angle and (uint32_t)temp.  For angles
# outside +-2^31 and for NaN the two images differ (COMPAT.md, "F303
# float-to-integer conversion"): H.elf calls libgcc, H4.elf uses VCVT.

def f2iz_f072(b):
    """__aeabi_f2iz as linked in H.elf (0x0800143c), on binary32 bits b.
    Truncation toward zero; |x| >= 2^31, infinities and NaN saturate by the
    sign bit to 0x7fffffff or 0x80000000.  Returns the int32 bit pattern."""
    s, e, m = (b >> 31) & 1, (b >> 23) & 0xFF, b & 0x7FFFFF
    if e <= 126:
        return 0
    if e > 157:
        return (s + 0x7FFFFFFF) & M32
    m |= 0x800000
    m = m >> (150 - e) if e <= 149 else m << (e - 150)
    return (-m) & M32 if s else m


def f2uiz_f072(b):
    """__aeabi_f2uiz as linked in H.elf (0x08000614): if x >= 2^31
    (__aeabi_fcmpge, false for NaN) it returns f2iz(x - 2^31) + 0x80000000,
    otherwise f2iz(x) reinterpreted as unsigned, so a negative input or a
    NaN gives the signed result's bit pattern."""
    x = value(b)
    if x >= 2.0 ** 31:
        return (f2iz_f072(bits(add32(x, -(2.0 ** 31)))) + 0x80000000) & M32
    return f2iz_f072(b)


def vcvt_s32(x):
    """VCVT.S32.F32 (H4.elf): truncation, saturating; NaN converts to 0."""
    if x != x:
        return 0
    if x >= 2.0 ** 31:
        return 0x7FFFFFFF
    if x <= -(2.0 ** 31):
        return 0x80000000
    return int(x) & M32


def vcvt_u32(x):
    """VCVT.U32.F32 (H4.elf): truncation, saturating to [0, 2^32 - 1]; NaN
    converts to 0."""
    if x != x:
        return 0
    if x >= 2.0 ** 32:
        return M32
    return int(x) if x > 0.0 else 0


def add32(a, b):
    """binary32 a + b with IEEE special values and signed zeros; finite
    results rounded once from the exact sum."""
    from fractions import Fraction
    if a != a or b != b:
        return math.nan
    if math.isinf(a) or math.isinf(b):
        if math.isinf(a) and math.isinf(b) and (a > 0) != (b > 0):
            return math.nan
        return a if math.isinf(a) else b
    r = Fraction(a) + Fraction(b)
    if r == 0:
        return -0.0 if math.copysign(1.0, a) < 0 and math.copysign(1.0, b) < 0 else 0.0
    return frac_to_f32(r)


def mul32(a, b):
    """binary32 a * b with IEEE special values and signed zeros."""
    from fractions import Fraction
    if a != a or b != b:
        return math.nan
    neg = (math.copysign(1.0, a) < 0) != (math.copysign(1.0, b) < 0)
    if math.isinf(a) or math.isinf(b):
        if a == 0 or b == 0:
            return math.nan
        return -math.inf if neg else math.inf
    r = Fraction(a) * Fraction(b)
    if r == 0:
        return -0.0 if neg else 0.0
    v = frac_to_f32(r)
    return math.copysign(0.0, -1.0 if neg else 1.0) if v == 0 else v


def fma32_ieee(a, b, c):
    """binary32 fused a * b + c with IEEE special values and signed zeros."""
    from fractions import Fraction
    if a != a or b != b or c != c:
        return math.nan
    pneg = (math.copysign(1.0, a) < 0) != (math.copysign(1.0, b) < 0)
    if math.isinf(a) or math.isinf(b):
        if a == 0 or b == 0:
            return math.nan
        p = -math.inf if pneg else math.inf
        if math.isinf(c) and (c > 0) != (p > 0):
            return math.nan
        return p
    if math.isinf(c):
        return c
    prod = Fraction(a) * Fraction(b)
    r = prod + Fraction(c)
    if r == 0:
        if prod == 0:
            return -0.0 if pneg and math.copysign(1.0, c) < 0 else 0.0
        return 0.0
    return frac_to_f32(r)


def sincosf_any(angle_bits, table, fused, conv):
    """vna_sincosf (vna_math.c:266-296) for any binary32 angle, as compiled.

    conv selects the two float-to-integer conversions: "f072" is libgcc as
    linked in H.elf (__aeabi_f2iz, __aeabi_f2uiz), "vcvt" is the F303 image's
    VCVT.  The sector shift `1 << (table_index >> 7)` is a register shift on
    both cores: the amount is the low byte, and 32 or more gives 0.  fused
    contracts both interpolations as the F303 image does.  Returns
    (sin, cos); a NaN is returned as NaN, its sign and payload not
    modelled (rule nan_any)."""
    a = value(angle_bits)
    if conv == "f072":
        i = f2iz_f072(angle_bits & M32)
    elif conv == "vcvt":
        i = vcvt_s32(a)
    else:
        raise ValueError(f"unknown conversion {conv!r}")
    temp = add32(a, -int_to_f32(wrap32(i)))              # angle - (int32_t)angle
    if temp != temp:
        return math.nan, math.nan                        # frac is NaN, so are both results
    if temp < 0.0:
        temp = add32(temp, 1.0)
    temp = mul32(temp, 512.0)                            # temp *= 1 << SIN_TABLE_N
    idx = f2uiz_f072(bits(temp)) if conv == "f072" else vcvt_u32(temp)
    frac = add32(temp, -int_to_f32(idx))
    shift = (idx >> 7) & 0xFF
    sector = (1 << shift) & M32 if shift < 32 else 0
    sidx = idx & 127
    cidx = 128 - sidx
    ds = add32(table[sidx + 1], -table[sidx])
    dc = add32(table[cidx - 1], -table[cidx])
    if fused:
        s = fma32_ieee(ds, frac, table[sidx])
        c = fma32_ieee(dc, frac, table[cidx])
    else:
        s = add32(table[sidx], mul32(frac, ds))
        c = add32(table[cidx], mul32(frac, dc))
    if sector & 0b1010:
        s, c = c, s
    if sector & 0b0110:
        c = -c
    if sector & 0b1100:
        s = -s
    return s, c


def same_nan_any(x, y):
    """Bit equality of two binary32 values, except that a NaN matches any NaN."""
    if x != x or y != y:
        return x != x and y != y
    return bits(x) == bits(y)


def dsp_table(offset, table, fused, divide=False):
    """generate_DSP_Table(offset) as the images compute it: step =
    (float)offset * fl(1/192000) (GCC folds the division, -ffast-math),
    w = step/2, then 48 times: (int16)(sin*32700), (int16)(cos*32700),
    w += step.  divide=True evaluates the written source instead:
    step = (float)offset / 192000.0f, correctly rounded."""
    if divide:
        step = f32(int_to_f32(offset) / 192000.0)
    else:
        step = f32(int_to_f32(offset) * value(DSP_STEP_RECIPROCAL))
    w = f32(step * 0.5)
    out = []
    for _ in range(48):
        s, c = sincosf(w, table, fused)
        out += [int(f32(s * 32700.0)), int(f32(c * 32700.0))]
        w = f32(w + step)
    return out
