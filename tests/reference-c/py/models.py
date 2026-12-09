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


# -- main.c: calibration (cal_done, cal_interpolate, the sweep corrections) ---
#
# The F072 compiled order, read from H.elf (soft float, one rounding per
# operation); each function cites its address range.  The pinned build has
# -ffast-math, so GCC reassociates some sums, folds (o - Ed) - (s - Ed) into
# o - s, moves negations, and replaces the two divisions by one denominator
# with one reciprocal 1.0f/x and two products (GCC 8: two divisions suffice
# without a hardware divider).  The F303 image keeps the tree but fuses
# multiply-adds and divides twice (COMPAT.md, "F303 reciprocal in calibration
# division").  NaN signs and payloads are not modelled (rule nan_any).

CALSTAT_LOAD, CALSTAT_OPEN, CALSTAT_SHORT, CALSTAT_THRU, CALSTAT_ISOLN = 0x001, 0x002, 0x004, 0x008, 0x010
CALSTAT_ES, CALSTAT_ER, CALSTAT_ET = 0x020, 0x040, 0x080
CALSTAT_APPLY, CALSTAT_INTERPOLATED, CALSTAT_ENHANCED_RESPONSE = 0x100, 0x200, 0x400
CALSTAT_RAW_MASK = CALSTAT_OPEN | CALSTAT_SHORT | CALSTAT_THRU
CALSTAT_TERM_MASK = CALSTAT_LOAD | CALSTAT_ES | CALSTAT_ER | CALSTAT_ET | CALSTAT_ISOLN
CAL_DENOMINATOR_MIN = 0x2B8CBCCC          # 1e-12f, the Es and Et guards (d <= 1e-12f || isnan(d))
SWEEP_CH0_MEASURE, SWEEP_CH1_MEASURE = 0x01, 0x02


def _m(a, b):
    return f32(a * b)


def _a(a, b):
    return f32(a + b)


def _s(a, b):
    return f32(a - b)


def _rdiv(a, b):
    """binary32 a / b with IEEE special cases (Python raises on b == 0)."""
    if b == 0.0:
        if a != a or a == 0.0:
            return math.nan
        neg = (math.copysign(1.0, a) < 0) != (math.copysign(1.0, b) < 0)
        return -math.inf if neg else math.inf
    return f32(a / b)


def cal_guard(d):
    """The Es and Et guard: d <= 1e-12f || isnan(d)."""
    return d <= value(CAL_DENOMINATOR_MIN) or d != d


def _es_denominator_f072(x, y):
    """a = x - y per component and d = a*a + b*b, every operation rounded
    (the denominators of Es, x = open, y = short, and of Et, x = thru,
    y = isoln, in H.elf)."""
    a = _s(x[0], y[0])
    b = _s(x[1], y[1])
    return a, b, _a(_m(a, a), _m(b, b))


def cal_guarded_f072(x, y):
    """True when the F072 order zeroes Es (x, y = open, short) or sets Et to
    1 (x, y = thru, isoln)."""
    return cal_guard(_es_denominator_f072(x, y)[2])


def cal_es_f072(ed, opn, sht, guard=cal_guard):
    """eterm_calc_es at one point (main.c:1880), inlined in H.elf cal_done
    0x08007d6c-0x08007e56.  a, b = open - short (Ed cancels); d = a*a + b*b
    decides; c = ((open + short) - Ed) - Ed per component; one reciprocal.
    guard(d) replaces the decision (controls)."""
    a, b, d = _es_denominator_f072(opn, sht)
    if guard(d):
        return 0.0, 0.0
    c = _s(_s(_a(opn[0], sht[0]), ed[0]), ed[0])
    e = _s(_s(_a(opn[1], sht[1]), ed[1]), ed[1])
    inv = _rdiv(1.0, d)
    return _m(_a(_m(c, a), _m(e, b)), inv), _m(_s(_m(e, a), _m(c, b)), inv)


def cal_er_f072(ed, sht, es, sign):
    """eterm_calc_er(sign) at one point (main.c:1924), H.elf 0x0800533c.
    Er = sign*(1 - sign*Es)*(short - Ed), with the negations moved into the
    operands: sign +1 uses (Ed - short) for the cross terms, sign -1 subtracts
    in reverse order and negates the imaginary sum."""
    a = _s(sht[0], ed[0])
    b = _s(sht[1], ed[1])
    if sign > 0:
        p = _s(1.0, es[0])
        return (_s(_m(a, p), _m(_s(ed[1], sht[1]), es[1])),
                _a(_m(_s(ed[0], sht[0]), es[1]), _m(b, p)))
    p = _a(es[0], 1.0)
    return _s(_m(b, es[1]), _m(a, p)), -_a(_m(b, p), _m(a, es[1]))


def cal_et_f072(thru, isoln, guard=cal_guard):
    """eterm_calc_et at one point (main.c:1953), inlined in H.elf cal_done
    0x08007ef0-0x08007f6c.  Et is stored inverted: conj(e)/|e|^2 with one
    reciprocal; the guard gives 1 + 0j.  guard(sq) replaces the decision."""
    a, b, sq = _es_denominator_f072(thru, isoln)
    if guard(sq):
        return 1.0, 0.0
    r = _rdiv(1.0, sq)
    return _m(a, r), _m(_s(isoln[1], thru[1]), r)


def cal_done_f072(status, slots, cal_grid, sweep_grid, es_fn=None, er_fn=None, et_fn=None):
    """cal_done() (main.c:2167) for a one-point calibration.  slots: five
    (re, im) pairs (load/Ed, open/Es, short/Er, thru/Et, isoln/Ex); grids:
    (start, stop, points).  Returns (slots, status) after the call.  The
    *_fn arguments replace the per-point arithmetic (controls)."""
    es_fn, er_fn, et_fn = es_fn or cal_es_f072, er_fn or cal_er_f072, et_fn or cal_et_f072
    s = [tuple(x) for x in slots]
    st = status & 0xFFFF
    if not st & CALSTAT_LOAD:
        s[0] = (0.0, 0.0)
    if not st & CALSTAT_ISOLN:
        s[4] = (0.0, 0.0)
    if st & CALSTAT_SHORT and st & CALSTAT_OPEN:
        s[1] = es_fn(s[0], s[1], s[2])
        st = (st & ~CALSTAT_OPEN) | CALSTAT_ES
        s[2] = er_fn(s[0], s[2], s[1], -1)
        st = (st & ~CALSTAT_SHORT) | CALSTAT_ER
    elif st & CALSTAT_OPEN:
        s[2] = s[1]                                   # eterm_copy(CAL_SHORT, CAL_OPEN)
        st &= ~CALSTAT_OPEN
        s[1] = (0.0, 0.0)
        s[2] = er_fn(s[0], s[2], s[1], 1)
        st = (st & ~CALSTAT_SHORT) | CALSTAT_ER
    elif st & CALSTAT_SHORT:
        s[1] = (0.0, 0.0)
        s[2] = er_fn(s[0], s[2], s[1], -1)
        st = (st & ~CALSTAT_SHORT) | CALSTAT_ER
    if st & CALSTAT_THRU:
        s[3] = et_fn(s[3], s[4])
        st = (st & ~CALSTAT_THRU) | CALSTAT_ET
    # cal_eterm_defaults()
    if not st & CALSTAT_LOAD:
        s[0] = (0.0, 0.0)
    if not st & CALSTAT_ISOLN:
        s[4] = (0.0, 0.0)
    if not st & CALSTAT_ET:
        s[3] = (1.0, 0.0)
    if not st & CALSTAT_ER:
        s[2] = (1.0, 0.0)
    if not st & CALSTAT_ES:
        s[1] = (0.0, 0.0)
    if (st & CALSTAT_RAW_MASK) == 0 and (st & CALSTAT_TERM_MASK) != 0:
        st |= CALSTAT_APPLY
    if tuple(sweep_grid) != tuple(cal_grid):          # needInterpolate(frequency0, frequency1, sweep_points)
        st |= CALSTAT_INTERPOLATED
    else:
        st &= ~CALSTAT_INTERPOLATED
    return s, st


def read_band_tables(si5351_c):
    """The frequency column of each band_modes[] entry, from the text of
    si5351.c: {mode index: [freq, ...]}.  Entries below 20 are multiples of
    the harmonic threshold (si5351_get_harmonic_lvl)."""
    import re
    with open(si5351_c, encoding="utf-8") as fh:
        text = fh.read()
    start = text.index("static const struct band_mode_entry band_modes[]")
    body = text[text.index("{", start) + 1:text.index("};", start)]
    body = re.sub(r"/\*.*?\*/", "", body, flags=re.S)
    names = re.findall(r"\{\s*(band_strategy_\w+)\s*,\s*ARRAY_COUNT\(\1\)\s*\}", body)
    tables = {}
    for mode, name in enumerate(names):
        at = text.index(f"band_strategy_t {name}[] = {{")
        arr = text[text.index("{", at) + 1:text.index("};", at)]
        arr = re.sub(r"//[^\n]*", "", arr)
        tables[mode] = [int(m) for m in re.findall(r"\{\s*(\d+)U?\s*,", arr)]
    return tables


def harmonic_level(freq, band_mode, threshold, tables):
    """si5351_get_harmonic_lvl(freq) after si5351_set_band_mode(band_mode)
    (si5351.c:507-528): the first band whose limit is >= freq, limits below
    20 scaled by the threshold in 64 bits; out-of-range modes select mode 0."""
    table = tables[band_mode if band_mode < len(tables) else 0]
    last = len(table) - 1
    if last < 1:
        return 0
    for i in range(last):
        f = table[i]
        if f < 20:
            f *= threshold
        if freq <= f:
            return i
    return last


def cal_interpolate_plan(f, cal_grid, level):
    """The integer part of cal_interpolate(-1, f, data) (main.c:2206).

    Returns ("copy", idx, None) or ("interp", idx, (k, num, delta, adjust)):
    num = f - src_f0, delta = src_f1 - src_f0, adjust the +-1 step at a
    harmonic boundary, and k as the F072 image computes it (H.elf
    0x0800550c: __aeabi_ui2f of num and of delta, __aeabi_fdiv, then
    k +- 1.0f).  level(freq) is the harmonic level.  Needs cal_grid points
    >= 2 unless f is outside (start, stop): the C divides by points - 1."""
    f0, f1, npoints = cal_grid
    src_points = (npoints - 1) & 0xFFFF
    if f <= f0:
        return "copy", 0, None
    if f >= f1:
        return "copy", src_points, None
    if src_points == 0:
        raise ValueError("one-point grid with start < f < stop: the C divides by zero")
    span = (f1 - f0) & M32
    idx = (f - f0) * src_points // span
    v = span * idx + src_points // 2
    src_f0 = (f0 + v // src_points) & M32
    src_f1 = (f0 + (v + span) // src_points) & M32
    delta = (src_f1 - src_f0) & M32
    if f == src_f0:
        return "copy", idx, None
    num = (f - src_f0) & M32
    k = 0.0 if delta == 0 else _rdiv(int_to_f32(num), int_to_f32(delta))
    adjust = 0
    hf0 = level(src_f0)
    if hf0 != level(src_f1):
        if hf0 == level(f):
            if idx < 1:
                return "copy", idx, None
            idx -= 1
            k = _a(k, 1.0)
            adjust = 1
        else:
            idx += 1
            if idx >= src_points:
                return "copy", idx, None
            k = _s(k, 1.0)
            adjust = -1
    return "interp", idx, (k, num, delta, adjust)


def cal_interp_value_f072(lo, hi, k):
    """lo + k*(hi - lo) as H.elf evaluates it: ((hi - lo)*k) + lo."""
    return _a(_m(_s(hi, lo), k), lo)


def apply_ch0_f072(s11m, ed, es, er):
    """apply_CH0_error_term (main.c:2044), inlined in H.elf sweep
    0x08006b64-0x08006c28: err = (s'r*Es_r + Er_r) - s'i*Es_i,
    eri = (s'r*Es_i + s'i*Es_r) + Er_i, sq = err^2 + eri^2, r = 1.0f/sq,
    then the two numerators times r.  No guard: sq = 0 gives inf or NaN."""
    s11mr = _s(s11m[0], ed[0])
    s11mi = _s(s11m[1], ed[1])
    err = _s(_a(_m(s11mr, es[0]), er[0]), _m(s11mi, es[1]))
    eri = _a(_a(_m(s11mr, es[1]), _m(s11mi, es[0])), er[1])
    sq = _a(_m(err, err), _m(eri, eri))
    r = _rdiv(1.0, sq)
    return _m(_a(_m(s11mr, err), _m(s11mi, eri)), r), _m(_s(_m(s11mi, err), _m(s11mr, eri)), r)


def apply_ch1_f072(s11a, s21m, es, et, ex, enhanced):
    """apply_CH1_error_term (main.c:2057), inlined in H.elf sweep
    0x08006cc0-0x08006dac.  s11a is data[0..1] at that moment: the corrected
    S11 of the same point in a CH0+CH1 sweep, +0 +0 in a CH1-only sweep.
    The enhanced factor 1 - Es*S11a is evaluated as (Es_i*d1 + 1) - Es_r*d0
    and w = Es_i*d0 + d1*Es_r, then re*esr + im*w and (tb - ta)*w + im*esr."""
    s21mr = _s(s21m[0], ex[0])
    s21mi = _s(s21m[1], ex[1])
    ta = _m(s21mr, et[0])
    tb = _m(s21mi, et[1])
    re = _s(ta, tb)
    im = _a(_m(s21mi, et[0]), _m(s21mr, et[1]))
    if not enhanced:
        return re, im
    d0, d1 = s11a
    esr = _s(_a(_m(es[1], d1), 1.0), _m(es[0], d0))
    w = _a(_m(es[1], d0), _m(d1, es[0]))
    return _a(_m(re, esr), _m(im, w)), _a(_m(_s(tb, ta), w), _m(im, esr))


def sweep_point_f072(mask, status, s11m, s21m, terms, ch0_fn=None, ch1_fn=None):
    """One sweep() point with SWEEP_APPLY_CALIBRATION (main.c:1305-1345):
    returns (s11a, s21a); an unselected channel keeps sweep()'s data[] value
    +0 +0.  terms: (ed, es, er, et, ex) pairs."""
    ch0_fn, ch1_fn = ch0_fn or apply_ch0_f072, ch1_fn or apply_ch1_f072
    ed, es, er, et, ex = terms
    s11a = s21a = (0.0, 0.0)
    if mask & SWEEP_CH0_MEASURE:
        s11a = ch0_fn(s11m, ed, es, er)
    if mask & SWEEP_CH1_MEASURE:
        s21a = ch1_fn(s11a, s21m, es, et, ex, bool(status & CALSTAT_ENHANCED_RESPONSE))
    return s11a, s21a


# The F303 image's order (H4.elf, VFP): the same trees, with the multiply-adds
# fused (vfma/vfms) and both quotients divided (vdiv).  A cross-check of the
# informational image column and a control; the F303 criterion is the bound.

def div32_ieee(a, b):
    """binary32 a / b with IEEE special values and signed zeros."""
    from fractions import Fraction
    if a != a or b != b:
        return math.nan
    neg = (math.copysign(1.0, a) < 0) != (math.copysign(1.0, b) < 0)
    if math.isinf(a):
        return math.nan if math.isinf(b) else (-math.inf if neg else math.inf)
    if math.isinf(b):
        return -0.0 if neg else 0.0
    if b == 0:
        return math.nan if a == 0 else (-math.inf if neg else math.inf)
    if a == 0:
        return -0.0 if neg else 0.0
    v = frac_to_f32(Fraction(a) / Fraction(b))
    return math.copysign(0.0, -1.0 if neg else 1.0) if v == 0 else v


def _fms(a, b, c):
    """vfms: c - a*b rounded once."""
    return fma32_ieee(-a, b, c)


def cal_guarded_h4(x, y):
    """The guard as H4.elf decides it: d = fma(a, a, b*b)."""
    a, b = add32(x[0], -y[0]), add32(x[1], -y[1])
    return cal_guard(fma32_ieee(a, a, mul32(b, b)))


def cal_es_h4(ed, opn, sht, unfused_guard=False):
    """H4.elf cal_done 0x08007f30-0x08007fa2: d = fma(a, a, b*b) decides and
    divides.  unfused_guard: decide with the unfused d of the F072 order, as
    COMPAT.md ("F303 reciprocal in calibration division") requires on H and on
    test-only H4.  (Test-only H4 is H4 built with -ffp-contract=off: it divides
    but does not fuse.)"""
    a, b = add32(opn[0], -sht[0]), add32(opn[1], -sht[1])
    d = fma32_ieee(a, a, mul32(b, b))
    if (cal_guarded_f072(opn, sht) if unfused_guard else cal_guard(d)):
        return 0.0, 0.0
    c = add32(add32(add32(opn[0], sht[0]), -ed[0]), -ed[0])
    e = add32(add32(add32(opn[1], sht[1]), -ed[1]), -ed[1])
    return div32_ieee(fma32_ieee(c, a, mul32(e, b)), d), div32_ieee(fma32_ieee(e, a, -mul32(b, c)), d)


def cal_er_h4(ed, sht, es, sign):
    """H4.elf eterm_calc_er 0x0800582c."""
    a, b = add32(sht[0], -ed[0]), add32(sht[1], -ed[1])
    if sign > 0:
        p = add32(1.0, -es[0])
        return (fma32_ieee(a, p, -mul32(es[1], add32(ed[1], -sht[1]))),
                fma32_ieee(b, p, mul32(add32(ed[0], -sht[0]), es[1])))
    p = add32(es[0], 1.0)
    return add32(mul32(b, es[1]), -mul32(a, p)), -fma32_ieee(b, p, mul32(a, es[1]))


def cal_et_h4(thru, isoln, unfused_guard=False):
    """H4.elf cal_done 0x08008038-0x0800807e: sq = fma(a, a, b*b) decides
    and divides; unfused_guard as in cal_es_h4."""
    a, b = add32(thru[0], -isoln[0]), add32(thru[1], -isoln[1])
    sq = fma32_ieee(a, a, mul32(b, b))
    if (cal_guarded_f072(thru, isoln) if unfused_guard else cal_guard(sq)):
        return 1.0, 0.0
    return div32_ieee(a, sq), div32_ieee(add32(isoln[1], -thru[1]), sq)


def cal_interp_value_h4(lo, hi, k):
    """H4.elf cal_interpolate 0x08005a54-0x08005a70: fma(hi - lo, k, lo)."""
    return fma32_ieee(add32(hi, -lo), k, lo)


def apply_ch0_h4(s11m, ed, es, er):
    """H4.elf sweep 0x08006ea4-0x08006f00."""
    s11mr, s11mi = add32(s11m[0], -ed[0]), add32(s11m[1], -ed[1])
    err = _fms(s11mi, es[1], fma32_ieee(s11mr, es[0], er[0]))
    eri = add32(fma32_ieee(s11mr, es[1], mul32(s11mi, es[0])), er[1])
    sq = fma32_ieee(err, err, mul32(eri, eri))
    num0 = fma32_ieee(s11mr, err, mul32(s11mi, eri))
    num1 = fma32_ieee(s11mi, err, -mul32(eri, s11mr))
    return div32_ieee(num0, sq), div32_ieee(num1, sq)


def apply_ch1_h4(s11a, s21m, es, et, ex, enhanced):
    """H4.elf sweep 0x08006f8c-0x0800700a."""
    s21mr, s21mi = add32(s21m[0], -ex[0]), add32(s21m[1], -ex[1])
    tb = mul32(s21mi, et[1])
    im = fma32_ieee(s21mi, et[0], mul32(s21mr, et[1]))
    ta = mul32(s21mr, et[0])
    re = add32(ta, -tb)
    if not enhanced:
        return re, im
    d0, d1 = s11a
    esr = _fms(es[0], d0, fma32_ieee(es[1], d1, 1.0))
    w = fma32_ieee(es[1], d0, mul32(d1, es[0]))
    return fma32_ieee(re, esr, mul32(im, w)), fma32_ieee(w, add32(tb, -ta), mul32(im, esr))


# -- vna_math.c: fft(array, dir) --------------------------------------------

REV_NIBBLE_DEFECTIVE = (0x0, 0x8, 0x4, 0xC, 0x2, 0xA, 0x6, 0xE, 0x1, 0x9, 0x3, 0xB, 0x5, 0xD, 0x7, 0xF)
REV_NIBBLE_FIXED = (0x0, 0x8, 0x4, 0xC, 0x2, 0xA, 0x6, 0xE, 0x1, 0x9, 0x5, 0xD, 0x3, 0xB, 0x7, 0xF)


def reverse_bits_table(x, n, table=REV_NIBBLE_FIXED):
    """vna_math.c:210-216 reverse_bits using nibble table."""
    y = (table[x & 0xF] << 8) | (table[(x >> 4) & 0xF] << 4) | table[(x >> 8) & 0xF]
    return y >> (12 - n)


def reverse_bits_rbit(x, n):
    """vna_math.c:196-200 Cortex-M4 RBIT bit reversal."""
    r = 0
    for _ in range(n):
        r = (r << 1) | (x & 1)
        x >>= 1
    return r


_F32_STRUCT = struct.Struct("<f")
_U32_STRUCT = struct.Struct("<I")
_LIBM_FMAF = None


def _get_fmaf():
    global _LIBM_FMAF
    if _LIBM_FMAF is None:
        import ctypes
        libm = ctypes.CDLL("libm.so.6")
        libm.fmaf.restype = ctypes.c_float
        libm.fmaf.argtypes = (ctypes.c_float, ctypes.c_float, ctypes.c_float)
        _LIBM_FMAF = libm.fmaf
    return _LIBM_FMAF


def _f32_fast(x):
    if math.isfinite(x):
        try:
            return _F32_STRUCT.unpack(_F32_STRUCT.pack(x))[0]
        except OverflowError:
            return math.copysign(math.inf, x)
    return x


def _bits_fast(x):
    try:
        return _U32_STRUCT.unpack(_F32_STRUCT.pack(x))[0]
    except OverflowError:
        return 0xFF800000 if x < 0 else 0x7F800000


def _val_fast(b):
    return _F32_STRUCT.unpack(_U32_STRUCT.pack(b & M32))[0]


def fft_model(in_bits, dir_val, sin_table, size_n=256, rev_fn=None, order="f072", no_dir_flip=False):
    """Independent binary32 model of fft(array, dir) in vna_math.c:228-263.

    order='f072': exact H.elf/H-fft.elf soft-float sequence (0x080127c0):
      p1=lr*c, p2=li*s, p3=lr*s, p4=li*c, tpim=p3+p4,
      l_re=(p2+kr)-p1, k_re=(p1+kr)-p2, l_im=ki-tpim, k_im=ki+tpim.
    order='written': written C expression order without contraction.
    order='f303': H4.elf fused order (0x08011f5c).
    """
    fft_n = size_n.bit_length() - 1
    if rev_fn is None:
        rev_fn = (lambda x, n: reverse_bits_table(x, n, REV_NIBBLE_FIXED)) if size_n == 256 else reverse_bits_rbit
    arr = [[_val_fast(in_bits[2 * i]), _val_fast(in_bits[2 * i + 1])] for i in range(size_n)]
    for i in range(size_n):
        j = rev_fn(i, fft_n)
        if j > i:
            arr[i], arr[j] = arr[j], arr[i]
    fmaf = _get_fmaf() if order == "f303" else None
    f = _f32_fast
    size, tablestep = 1, 256
    while size < size_n:
        for i in range(size):
            tidx = i * tablestep
            sidx, sector = tidx & 127, tidx >> 7
            sv, cv = sin_table[sidx], sin_table[128 - sidx]
            s = cv if (sector & 1) else sv
            c = -sv if (sector & 1) else cv
            if not no_dir_flip and not dir_val:
                s = -s
            k = i
            while k < size_n:
                l = k + size
                lr, li = arr[l]
                kr, ki = arr[k]
                if order == "f303":
                    l_re = fmaf(-lr, c, fmaf(li, s, kr))
                    k_re = fmaf(-li, s, fmaf(lr, c, kr))
                    tpim = fmaf(lr, s, f(li * c))
                    l_im = f(ki - tpim)
                    k_im = f(ki + tpim)
                else:
                    p1, p2 = f(lr * c), f(li * s)
                    p3, p4 = f(lr * s), f(li * c)
                    tpim = f(p3 + p4)
                    if order == "f072":
                        l_re = f(f(p2 + kr) - p1)
                        k_re = f(f(p1 + kr) - p2)
                    elif order == "written":
                        tpre = f(p1 - p2)
                        l_re = f(kr - tpre)
                        k_re = f(kr + tpre)
                    else:
                        raise ValueError(order)
                    l_im = f(ki - tpim)
                    k_im = f(ki + tpim)
                arr[l][0], arr[k][0] = l_re, k_re
                arr[l][1], arr[k][1] = l_im, k_im
                k = l + size
        tablestep >>= 1
        size <<= 1
    return [_bits_fast(b) for pair in arr for b in pair]
