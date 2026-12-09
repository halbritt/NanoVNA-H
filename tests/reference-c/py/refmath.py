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


# -- calibration: exact references with running error bounds ----------------
#
# Err(v, e): v is the exact value of one node of the F072 expression tree of
# a calibration function (the compiled tree read from H.elf, models.cal_* and
# models.apply_*), and e bounds |computed - v| for every binary32 evaluation
# of that tree in which
#   - each operation rounds once to nearest, or a product and the add or
#     subtract that consumes it round once together (fused multiply-add), and
#   - each quotient is a division, or a rounded reciprocal times the
#     numerator.
# Rounding: |fl(z) - z| <= u|z| in the normal range and <= 2^-150 below it;
# a sum whose result is subnormal is exact.  So every product and quotient
# adds u(|v| + p) + 2^-150 and every sum u(|v| + p), where p is the error
# propagated from the operands.  A fused a*b + c rounds once, which the
# product's and the sum's terms cover; the reciprocal form (two roundings)
# is bounded above the division (one rounding), so the bound of the tree as
# H.elf evaluates it covers H4.elf's divisions too (VERIFICATION.md 3.7).
# Error bounds are rounded up to 64 significant bits after every step.

CAL_U = Fraction(1, 1 << 24)
CAL_TINY = Fraction(1, 1 << 150)
F32_OVERFLOW = Fraction((1 << 128) - (1 << 103))   # the smallest magnitude that rounds to infinity


class Unbounded(ArithmeticError):
    """No finite bound: a denominator's error bound reaches zero, or a
    value may overflow."""


def _up(q):
    """q >= 0 rounded up to a dyadic rational with at most 64 significant bits."""
    if q <= 0:
        return Fraction(0)
    n, d = q.numerator, q.denominator
    e = n.bit_length() - d.bit_length() - 64
    if e >= 0:
        return Fraction(-((-n) // (d << e)) << e)
    return Fraction(-((-(n << -e)) // d), 1 << -e)


class Err:
    __slots__ = ("v", "e")

    def __init__(self, v, e=0):
        self.v = Fraction(v)
        self.e = Fraction(e)

    @staticmethod
    def exact(x):
        """A finite binary32 input (a Python float), exact."""
        if x != x or x in (math.inf, -math.inf):
            raise Unbounded("not finite")
        return Err(Fraction(x))

    @staticmethod
    def convert(n):
        """(float)n for an unsigned integer n: the conversion rounds to nearest."""
        from models import int_to_f32
        return Err(n, abs(Fraction(int_to_f32(n)) - n))

    @staticmethod
    def _make(v, p, tiny):
        if abs(v) + p >= F32_OVERFLOW:
            raise Unbounded("may overflow")
        return Err(v, _up(p + CAL_U * (abs(v) + p) + (CAL_TINY if tiny else 0)))

    def __add__(self, o):
        return Err._make(self.v + o.v, self.e + o.e, False)

    def __sub__(self, o):
        return Err._make(self.v - o.v, self.e + o.e, False)

    def __neg__(self):
        return Err(-self.v, self.e)

    def __mul__(self, o):
        p = abs(self.v) * o.e + abs(o.v) * self.e + self.e * o.e
        return Err._make(self.v * o.v, p, True)

    def recip(self):
        a = abs(self.v)
        if self.e >= a:
            raise Unbounded("the denominator's error bound reaches zero")
        return Err._make(1 / self.v, self.e / (a * (a - self.e)), True)

    def __truediv__(self, o):
        a = abs(o.v)
        if o.e >= a:
            raise Unbounded("the denominator's error bound reaches zero")
        return Err._make(self.v / o.v, (abs(self.v) * o.e / a + self.e) / (a - o.e), True)


def _pair(z):
    return Err.exact(z[0]), Err.exact(z[1])


ONE = Err(1)
ZERO_PAIR = (Err(0), Err(0))


def cal_es_err(ed, opn, sht):
    """eterm_calc_es at one point, on the H.elf tree (models.cal_es_f072),
    for a row in which the F072 guard computed Es."""
    ed, opn, sht = _pair(ed), _pair(opn), _pair(sht)
    a, b = opn[0] - sht[0], opn[1] - sht[1]
    d = a * a + b * b
    c = ((opn[0] + sht[0]) - ed[0]) - ed[0]
    e = ((opn[1] + sht[1]) - ed[1]) - ed[1]
    inv = d.recip()
    return (c * a + e * b) * inv, (e * a - c * b) * inv


def cal_er_err(ed, sht, es, sign):
    """eterm_calc_er(sign) at one point (models.cal_er_f072); es is a pair
    of Err (a computed Es) or ZERO_PAIR (Es set to 0)."""
    ed, sht = _pair(ed), _pair(sht)
    a, b = sht[0] - ed[0], sht[1] - ed[1]
    if sign > 0:
        p = ONE - es[0]
        return a * p - (ed[1] - sht[1]) * es[1], (ed[0] - sht[0]) * es[1] + b * p
    p = es[0] + ONE
    return b * es[1] - a * p, -(b * p + a * es[1])


def cal_et_err(thru, isoln):
    """eterm_calc_et at one point (models.cal_et_f072), Et inverted."""
    thru, isoln = _pair(thru), _pair(isoln)
    a, b = thru[0] - isoln[0], thru[1] - isoln[1]
    r = (a * a + b * b).recip()
    return a * r, (isoln[1] - thru[1]) * r


def cal_k_err(num, delta, adjust):
    """k = (float)(f - src_f0) / delta, then k + adjust (adjust -1, 0, +1)."""
    k = Err(0) if delta == 0 else Err.convert(num) / Err.convert(delta)
    if adjust > 0:
        k = k + ONE
    elif adjust < 0:
        k = k - ONE
    return k


def cal_interp_err(lo, hi, k):
    """((hi - lo)*k) + lo for one component (models.cal_interp_value_f072)."""
    lo, hi = Err.exact(lo), Err.exact(hi)
    return (hi - lo) * k + lo


def apply_ch0_err(s11m, ed, es, er):
    """apply_CH0_error_term (models.apply_ch0_f072)."""
    s11m, ed, es, er = _pair(s11m), _pair(ed), _pair(es), _pair(er)
    s11mr, s11mi = s11m[0] - ed[0], s11m[1] - ed[1]
    err = (s11mr * es[0] + er[0]) - s11mi * es[1]
    eri = (s11mr * es[1] + s11mi * es[0]) + er[1]
    r = (err * err + eri * eri).recip()
    return (s11mr * err + s11mi * eri) * r, (s11mi * err - s11mr * eri) * r


def apply_ch1_err(s11a, s21m, es, et, ex, enhanced):
    """apply_CH1_error_term (models.apply_ch1_f072); s11a is a pair of Err
    (the CH0 result of the same point) or ZERO_PAIR (CH1-only sweep)."""
    s21m, es, et, ex = _pair(s21m), _pair(es), _pair(et), _pair(ex)
    s21mr, s21mi = s21m[0] - ex[0], s21m[1] - ex[1]
    ta, tb = s21mr * et[0], s21mi * et[1]
    re, im = ta - tb, s21mi * et[0] + s21mr * et[1]
    if not enhanced:
        return re, im
    d0, d1 = s11a
    esr = (es[1] * d1 + ONE) - es[0] * d0
    w = es[1] * d0 + d1 * es[0]
    return re * esr + im * w, (tb - ta) * w + im * esr


# The source formulas in exact complex arithmetic: an independent check that
# the compiled tree above has the same exact value (gen_cal compares them).

def _cdiv(n, d):
    m = d[0] * d[0] + d[1] * d[1]
    return (n[0] * d[0] + n[1] * d[1]) / m, (n[1] * d[0] - n[0] * d[1]) / m


def _cmul(x, y):
    return x[0] * y[0] - x[1] * y[1], x[0] * y[1] + x[1] * y[0]


def _fr(z):
    return Fraction(z[0]), Fraction(z[1])


def es_source(ed, opn, sht):
    """Es = (S11ms' + S11mo'/s11ao) / (S11mo' - S11ms'), s11ao = 1 (main.c:1880)."""
    ed, opn, sht = _fr(ed), _fr(opn), _fr(sht)
    o = (opn[0] - ed[0], opn[1] - ed[1])
    s = (sht[0] - ed[0], sht[1] - ed[1])
    return _cdiv((s[0] + o[0], s[1] + o[1]), (o[0] - s[0], o[1] - s[1]))


def er_source(ed, sht, es, sign):
    """Er = sign*(1 - sign*Es)*S11ms' (main.c:1924); es exact."""
    ed, sht = _fr(ed), _fr(sht)
    s = (sht[0] - ed[0], sht[1] - ed[1])
    f = _cmul((1 - sign * es[0], -sign * es[1]), s)
    return sign * f[0], sign * f[1]


def et_source(thru, isoln):
    """Et = 1/(S21mt - Ex) (main.c:1953)."""
    thru, isoln = _fr(thru), _fr(isoln)
    return _cdiv((Fraction(1), Fraction(0)), (thru[0] - isoln[0], thru[1] - isoln[1]))


def ch0_source(s11m, ed, es, er):
    """S11a = S11m' / (Er + Es S11m'), S11m' = S11m - Ed (main.c:2044)."""
    s11m, ed, es, er = _fr(s11m), _fr(ed), _fr(es), _fr(er)
    s = (s11m[0] - ed[0], s11m[1] - ed[1])
    p = _cmul(es, s)
    return _cdiv(s, (er[0] + p[0], er[1] + p[1]))


def ch1_source(s11a, s21m, es, et, ex, enhanced):
    """S21a = (S21m - Ex) Et, times 1 - Es S11a with enhanced response
    (main.c:2057); s11a exact."""
    s21m, es, et, ex = _fr(s21m), _fr(es), _fr(et), _fr(ex)
    r = _cmul((s21m[0] - ex[0], s21m[1] - ex[1]), et)
    if not enhanced:
        return r
    p = _cmul(es, s11a)
    return _cmul(r, (1 - p[0], -p[1]))


def f64_up(q):
    """A binary64 value >= q >= 0."""
    x = float(q)
    while Fraction(x) < q:
        x = math.nextafter(x, math.inf)
    return x


def exact_and_tol(err):
    """(exact rounded to binary64, tolerance) for one Err: the tolerance adds
    the binary64 rounding of the exact value and is rounded up."""
    x = float(err.v)
    return x, f64_up(err.e + abs(err.v - Fraction(x)))


# -- fft: fast dyadic-rational Err evaluator for radix-2 butterflies --------

_F32_OVERFLOW_INT = (1 << 128) - (1 << 103)


class DyErr:
    """Exact dyadic-rational equivalent of Err for +, - and * trees."""
    __slots__ = ("vn", "ve", "en", "ee")

    def __init__(self, vn, ve=0, en=0, ee=0):
        self.vn, self.ve, self.en, self.ee = vn, ve, en, ee

    @staticmethod
    def exact(x):
        if x != x or x in (math.inf, -math.inf):
            raise Unbounded("not finite")
        q = Fraction(x)
        if q == 0:
            return DyErr(0, 0, 0, 0)
        return DyErr(q.numerator, -(q.denominator.bit_length() - 1), 0, 0)

    def to_err(self):
        v = Fraction(self.vn << self.ve) if self.ve >= 0 else Fraction(self.vn, 1 << -self.ve)
        e = Fraction(self.en << self.ee) if self.ee >= 0 else Fraction(self.en, 1 << -self.ee)
        return Err(v, e)

    @staticmethod
    def _add(an, ae, bn, be):
        if an == 0:
            return bn, be
        if bn == 0:
            return an, ae
        n, e = ((an << (ae - be)) + bn, be) if ae >= be else (an + (bn << (be - ae)), ae)
        if n == 0:
            return 0, 0
        tz = (n & -n).bit_length() - 1
        return n >> tz, e + tz

    @staticmethod
    def _cmp_pos(an, ae, bn, be):
        if an == 0:
            return -1 if bn > 0 else 0
        if bn == 0:
            return 1
        la, lb = an.bit_length() + ae, bn.bit_length() + be
        if la != lb:
            return 1 if la > lb else -1
        diff = ((an << (ae - be)) - bn) if ae >= be else (an - (bn << (be - ae)))
        return (diff > 0) - (diff < 0)

    @staticmethod
    def _up(n, e):
        if n <= 0:
            return 0, 0
        shift = n.bit_length() + e - 65
        if e >= shift:
            tz = (n & -n).bit_length() - 1
            return n >> tz, e + tz
        r = -((-n) >> (shift - e))
        tz = (r & -r).bit_length() - 1
        return r >> tz, shift + tz

    @staticmethod
    def _make(vn, ve, pn, pe, tiny):
        sn, se = DyErr._add(abs(vn), ve, pn, pe)
        if sn > 0 and (sn << se if se >= 0 else sn >> (-se)) >= _F32_OVERFLOW_INT:
            raise Unbounded("may overflow")
        en, ee = DyErr._add(pn, pe, sn, se - 24)
        if tiny:
            en, ee = DyErr._add(en, ee, 1, -150)
        en, ee = DyErr._up(en, ee)
        return DyErr(vn, ve, en, ee)

    def __add__(self, o):
        vn, ve = DyErr._add(self.vn, self.ve, o.vn, o.ve)
        pn, pe = DyErr._add(self.en, self.ee, o.en, o.ee)
        return DyErr._make(vn, ve, pn, pe, False)

    def __sub__(self, o):
        vn, ve = DyErr._add(self.vn, self.ve, -o.vn, o.ve)
        pn, pe = DyErr._add(self.en, self.ee, o.en, o.ee)
        return DyErr._make(vn, ve, pn, pe, False)

    def __neg__(self):
        return DyErr(-self.vn, self.ve, self.en, self.ee)

    def __mul__(self, o):
        vn, ve = self.vn * o.vn, self.ve + o.ve
        if vn:
            tz = (vn & -vn).bit_length() - 1
            vn >>= tz
            ve += tz
        pn, pe = DyErr._add(abs(self.vn) * o.en, self.ve + o.ee, abs(o.vn) * self.en, o.ve + self.ee)
        pn, pe = DyErr._add(pn, pe, self.en * o.en, self.ee + o.ee)
        return DyErr._make(vn, ve, pn, pe, True)


def fft_err(in_bits, dir_val, sin_table, size_n, cls=DyErr):
    """Exact DFT (with SIN_TABLE binary32 twiddles) and per-output derived
    Err bound over the radix-2 DIT butterflies.  For real parts, takes the
    max error bound of written order (kr +- (p1 - p2)) and GCC -ffast-math
    reassociated order ((kr + p2) - p1, (kr + p1) - p2), covering unfused
    written order, H.elf unfused reassociated, and H4.elf fused orders."""
    import struct
    def f32v(b):
        return struct.unpack("<f", struct.pack("<I", b & 0xFFFFFFFF))[0]
    fft_n = size_n.bit_length() - 1
    arr = [[cls.exact(f32v(in_bits[2 * i])), cls.exact(f32v(in_bits[2 * i + 1]))] for i in range(size_n)]
    for i in range(size_n):
        j, x = 0, i
        for _ in range(fft_n):
            j = (j << 1) | (x & 1)
            x >>= 1
        if j > i:
            arr[i], arr[j] = arr[j], arr[i]
    st = [cls.exact(v) for v in sin_table]
    size, tablestep = 1, 256
    while size < size_n:
        for i in range(size):
            tidx = i * tablestep
            sidx, sector = tidx & 127, tidx >> 7
            sv, cv = st[sidx], st[128 - sidx]
            s = cv if (sector & 1) else sv
            c = -sv if (sector & 1) else cv
            if not dir_val:
                s = -s
            k = i
            while k < size_n:
                l = k + size
                lr, li = arr[l]
                kr, ki = arr[k]
                p1, p2, p3, p4 = lr * c, li * s, lr * s, li * c
                tpim = p3 + p4
                lw, kw = kr - (p1 - p2), kr + (p1 - p2)
                lr2, kr2 = (p2 + kr) - p1, (p1 + kr) - p2
                if cls is DyErr:
                    el = lw if DyErr._cmp_pos(lw.en, lw.ee, lr2.en, lr2.ee) >= 0 else lr2
                    ek = kw if DyErr._cmp_pos(kw.en, kw.ee, kr2.en, kr2.ee) >= 0 else kr2
                    arr[l][0] = DyErr(lr2.vn, lr2.ve, el.en, el.ee)
                    arr[k][0] = DyErr(kr2.vn, kr2.ve, ek.en, ek.ee)
                else:
                    arr[l][0] = Err(lr2.v, max(lw.e, lr2.e))
                    arr[k][0] = Err(kr2.v, max(kw.e, kr2.e))
                arr[l][1] = ki - tpim
                arr[k][1] = ki + tpim
                k = l + size
        tablestep >>= 1
        size <<= 1
    out = [x for pair in arr for x in pair]
    return [x.to_err() for x in out] if cls is DyErr else out
