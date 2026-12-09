"""Calibration fixtures (T02 milestone (a)): cal.eterm, cal.interpolate, cal.apply.

gen.py calls generate().  The production images run under Unicorn
(arm/calexec.py): cal_done() and cal_interpolate() directly, and the inlined
apply_CH0/CH1_error_term inside sweep().

Expected values (docs/rust-port/VERIFICATION.md section 3.7):
  F072  the image H.elf, bit for bit (rule exact; nan_any where it gives a
        NaN); the independent model (py/models.py) agrees on every row.
  F303  rule bound: the exact rational reference with the running error
        bound of refmath.Err, for each computed output that is finite and
        bounded.  Rule exact or nan_any otherwise, against H.elf's result
        for the same inputs: the order Rust uses on both targets (COMPAT.md,
        "F303 reciprocal in calibration division").  Guards, branches, flags
        and the interpolation window follow H.elf.  H4.elf's result is in
        column image and equals the H4-order model on every row.
"""

import hashlib
import json
import math
import os
import struct
from fractions import Fraction

import fixture as fx
import models as M
import refmath as R
from calexec import CalImage, CalSweep, NAN_FILL

TARGETS = ("F072", "F303")
IMAGES = {"F072": ("H.elf", "H.bin"), "F303": ("H4.elf", "H4.bin")}
TERMS = ("ed", "es", "er", "et", "ex")
LOAD, OPEN, SHORT, THRU, ISOLN = M.CALSTAT_LOAD, M.CALSTAT_OPEN, M.CALSTAT_SHORT, M.CALSTAT_THRU, M.CALSTAT_ISOLN
ES, ER, ET = M.CALSTAT_ES, M.CALSTAT_ER, M.CALSTAT_ET
APPLY, INTERPOLATED, ENHANCED = M.CALSTAT_APPLY, M.CALSTAT_INTERPOLATED, M.CALSTAT_ENHANCED_RESPONSE
RAW_ALL = LOAD | OPEN | SHORT | THRU | ISOLN
H_POINTS = 101                      # the F072 image's calibration table
NAN_PAIR = (NAN_FILL, NAN_FILL)
SPECIALS = (0x7FC00000, 0xFFC00000, 0x7F800001, 0x7FA5A5A5, 0x7F800000, 0xFF800000)
ZERO_BITS = (0, 0)


def val(b):
    return M.value(b)


def fb(x):
    return M.bits(M.f32(x))


def pair_bits(z):
    return fb(z[0]), fb(z[1])


def pair_val(p):
    return val(p[0]), val(p[1])


def nan32(b):
    return (b & 0x7F800000) == 0x7F800000 and (b & 0x7FFFFF) != 0


def same(p, q):
    """Bit equality of two bit pairs, a NaN matching any NaN."""
    return all(a == b or (nan32(a) and nan32(b)) for a, b in zip(p, q))


# -- deterministic input helpers (no libm: +, -, *, /, sqrt round correctly) --

def uni(rng):
    return (rng.next() >> 11) * 2.0 ** -53


def unit(rng):
    while True:
        x, y = 2 * uni(rng) - 1, 2 * uni(rng) - 1
        q = x * x + y * y
        if 0.0625 <= q <= 1.0:
            s = math.sqrt(q)
            return x / s, y / s


def cplx(rng, e_lo, e_hi):
    """A complex value of magnitude in [2^e_lo, 2^e_hi), uniform direction."""
    m = math.ldexp(1.0 + uni(rng), rng.between(e_lo, e_hi - 1))
    u = unit(rng)
    return m * u[0], m * u[1]


def scaled(u, m):
    return u[0] * m, u[1] * m


def cadd(x, y):
    return x[0] + y[0], x[1] + y[1]


def csub(x, y):
    return x[0] - y[0], x[1] - y[1]


def cmul(x, y):
    return x[0] * y[0] - x[1] * y[1], x[0] * y[1] + x[1] * y[0]


def cdiv(x, y):
    m = y[0] * y[0] + y[1] * y[1]
    return (x[0] * y[0] + x[1] * y[1]) / m, (x[1] * y[0] - x[0] * y[1]) / m


def rand_bits(rng, e_lo, e_hi):
    """A binary32 with a random sign and mantissa and a biased exponent in
    [e_lo, e_hi] (1..254 normal, 0 subnormal)."""
    return (rng.below(2) << 31) | (rng.between(e_lo, e_hi) << 23) | rng.below(1 << 23)


def rand_terms(rng):
    """Error terms of a plausible NanoVNA front end (binary64): directivity
    ed, source match es, reflection tracking er, thru transmission tt (Et is
    its inverse) and isolation ex."""
    return (cplx(rng, -10, -2), cplx(rng, -8, -2), scaled(unit(rng), 0.2 + 1.4 * uni(rng)),
            scaled(unit(rng), 0.05 + 1.95 * uni(rng)), cplx(rng, -20, -7))


def standards(terms, rng=None):
    """Raw standards measured through the error model, as binary32 pairs:
    load = ed, open = ed + er/(1 - es), short = ed - er/(1 + es),
    thru = ex + tt, isoln = ex; with rng, measurement noise of 2^-22..2^-14."""
    ed, es, er, tt, ex = terms
    vals = [ed, cadd(ed, cdiv(er, csub((1.0, 0.0), es))), csub(ed, cdiv(er, cadd((1.0, 0.0), es))),
            cadd(ex, tt), ex]
    if rng is not None:
        vals = [cadd(v, cplx(rng, -22, -14)) for v in vals]
    return [pair_bits(v) for v in vals]


def solved_terms(terms):
    """The five calibration terms as cal_done stores them (Et inverted), binary32 pairs."""
    ed, es, er, tt, ex = terms
    return [pair_bits(ed), pair_bits(es), pair_bits(er), pair_bits(cdiv((1.0, 0.0), tt)), pair_bits(ex)]


def ulp32(x):
    e = (M.bits(x) >> 23) & 0xFF
    return math.ldexp(1.0, max(e, 1) - 150)


def split_difference(rng, a):
    """Binary32 x, y with x - y == a exactly, so fl(x - y) == a."""
    u = ulp32(a)
    big = int(round(a / u))
    while True:
        c = rng.between(-(1 << 23), 1 << 23)
        if abs(c + big) < (1 << 24):
            return (c + big) * u, c * u


# -- the bench unit's calibration ---------------------------------------------

def device_terms(root, layout):
    """Slot 0 of the bench unit's storage area (tests/reference-c/evidence/F072):
    the 101 calibration points as (ed, es, er, tt, ex) in binary64, tt = 1/Et."""
    ev = os.path.join(root, "evidence", "F072")
    with open(os.path.join(ev, "provenance.json"), encoding="utf-8") as fh:
        prov = json.load(fh)
    with open(os.path.join(ev, prov["file"]), "rb") as fh:
        area = fh.read()
    if hashlib.sha256(area).hexdigest() != prov["sha256"]:
        raise ValueError("device evidence does not match its recorded hash")
    off = layout["properties_t._cal_data"][0]
    n = struct.unpack_from("<H", area, layout["properties_t._cal_sweep_points"][0])[0]
    if n != H_POINTS:
        raise ValueError(f"device slot 0 has {n} calibration points")
    out = []
    for i in range(n):
        t = [struct.unpack_from("<2f", area, off + (e * H_POINTS + i) * 8) for e in range(5)]
        out.append((t[0], t[1], t[2], cdiv((1.0, 0.0), t[3]), t[4]))
    status = struct.unpack_from("<H", area, layout["properties_t._cal_status"][0])[0]
    return out, status


# -- rules -----------------------------------------------------------------------

RULE_NOTE = ("rule (one per output value, in the order of the output columns, re before im): exact = bit for bit; "
             "nan_any = bit for bit, a NaN matches any NaN")
BOUND_NOTE = ("rule bound: the value is finite and |value - exact| <= tol, with exact and tol in the same position "
              "as the rule")

class Judged:
    """Rules, exact values and tolerances of a row's outputs, one per
    component, with the image checks and the statistics of a fixture."""

    def __init__(self, t, fail):
        self.t, self.fail = t, fail
        self.stats = {"bound_values": 0, "unbounded_values": 0, "image_within_bound": 0,
                      "image_differs_unbounded": 0}
        self.units = []

    def row(self, where, expected, errs, image=None, exempt=()):
        """expected: the F072-order bit pairs of the outputs.  errs[k]: None
        (a copy, constant or guard result), "unbounded" (computed, no finite
        bound) or a pair whose components are refmath.Err or None (that
        component has no finite bound).  image: the F303 image's bit pairs,
        checked against the bound except for the outputs in exempt."""
        rules, exact, tol = [], [], []
        for k, pair in enumerate(expected):
            err = errs[k]
            comps = err if isinstance(err, tuple) else (None, None)
            mag = max((abs(e.v) for e in comps if e is not None), default=0)
            for j in (0, 1):
                b, e = pair[j], comps[j]
                if e is None:
                    rules.append("nan_any" if nan32(b) else "exact")
                    exact.append(0.0)
                    tol.append(0.0)
                    if err is not None:
                        self.stats["unbounded_values"] += 1
                else:
                    x, tl = R.exact_and_tol(e)
                    if not within(b, x, tl):
                        self.fail(f"{where}: the F072-order value {b:#010x} is outside its bound")
                    rules.append("bound" if self.t == "F303" else "exact")
                    exact.append(x)
                    tol.append(tl)
                    self.stats["bound_values"] += 1
                    if mag:
                        self.units.append(float(e.e / mag) / 2.0 ** -24)
                if image is None or k in exempt:
                    continue
                if e is not None:
                    if not within(image[k][j], x, tl):
                        self.fail(f"{where}: the F303 image's value {image[k][j]:#010x} is outside the bound")
                    self.stats["image_within_bound"] += 1
                elif not same((image[k][j],), (b,)):
                    self.stats["image_differs_unbounded"] += 1
        return rules, exact, tol

    def summary(self):
        xs = sorted(self.units)
        out = dict(self.stats)
        out["bound_units_median"] = round(xs[len(xs) // 2], 3) if xs else None
        out["bound_units_max"] = float("%.4g" % xs[-1]) if xs else None
        return out


def within(bits, exact, tol):
    v = val(bits)
    return v == v and not math.isinf(v) and abs(Fraction(v) - Fraction(exact)) <= Fraction(tol)


def tokens_f64(xs):
    return [fx.tok_f64(x) for x in xs]


def tokens_pairs(pairs):
    return [fx.tok_f32(b) for p in pairs for b in p]


class CalGen:
    def __init__(self, ctx, root, seed_for, fail):
        self.ctx, self.seed_for, self.fail = ctx, seed_for, fail
        self.layout = {t: {n: (o, s) for n, o, s in ctx.host[t].layout} for t in TARGETS}
        self.img, self.sweep = {}, {}
        for t in TARGETS:
            elf, binf = (os.path.join(ctx.build, f"arm-{t}", n) for n in IMAGES[t])
            self.img[t] = CalImage(elf, binf, t, self.layout[t])
            self.sweep[t] = CalSweep(elf, binf, t, self.layout[t])
        self.points = {t: self.img[t].points for t in TARGETS}
        if self.points["F072"] != H_POINTS:
            fail("F072 calibration table is not 101 points")
        self.tables = M.read_band_tables(os.path.join(ctx.build, "src", "si5351.c"))
        for t in TARGETS:
            im = self.img[t].im
            if im.sym_size("band_modes") != 8 * len(self.tables):
                fail(f"{t}: band_modes has {im.sym_size('band_modes') // 8} entries, the source {len(self.tables)}")
            for mode, freqs in self.tables.items():
                if self.img[t].band_table(mode) != freqs:
                    fail(f"{t}: band_modes[{mode}] in the image differs from si5351.c")
        thr = {self.img[t].initial_threshold() for t in TARGETS}
        if len(thr) != 1:
            fail(f"the images initialise _harmonic_freq_threshold differently: {thr}")
        self.threshold = thr.pop()
        self.device, self.device_status = device_terms(root, self.layout["F072"])

    def level_fn(self, band_mode, threshold):
        return lambda freq: M.harmonic_level(freq, band_mode, threshold, self.tables)

    # ======================================================================
    # cal.eterm
    # ======================================================================

    def threshold_pairs(self, rng, quota):
        """(a, b) binary32 pairs whose F072 denominator fl(fl(a*a) + fl(b*b))
        is 1e-12f, the binary32 below it or above it, and pairs that H4.elf's
        fused fma(a, a, fl(b*b)) decides differently."""
        th = val(M.CAL_DENOMINATOR_MIN)
        found = {"at": [], "below": [], "above": [], "fused_zero": [], "fused_compute": []}
        for _ in range(400000):
            if all(len(v) >= quota for v in found.values()):
                break
            bb = M.f32(math.sqrt(th * (0.02 + 0.96 * uni(rng))))
            rem = th - M.f32(bb * bb)
            a0 = M.f32(math.sqrt(rem))
            for step in range(-8, 9):
                a = val(M.bits(a0) + step)
                d = M.f32(M.f32(a * a) + M.f32(bb * bb))
                dh = M.fma32_ieee(a, a, M.f32(bb * bb))
                sa = -a if rng.below(2) else a
                sb = -bb if rng.below(2) else bb
                if M.bits(d) == M.CAL_DENOMINATOR_MIN:
                    found["at"].append((sa, sb))
                elif M.bits(d) == M.CAL_DENOMINATOR_MIN - 1:
                    found["below"].append((sa, sb))
                elif M.bits(d) == M.CAL_DENOMINATOR_MIN + 1:
                    found["above"].append((sa, sb))
                if M.cal_guard(d) and not M.cal_guard(dh):
                    found["fused_compute"].append((sa, sb))
                elif not M.cal_guard(d) and M.cal_guard(dh):
                    found["fused_zero"].append((sa, sb))
        short = [k for k, v in found.items() if len(v) < quota]
        if short:
            self.fail(f"threshold search found too few pairs: {short}")
        return {k: v[:quota] for k, v in found.items()}

    def eterm_cases(self, t, rng):
        cases = []
        g_dev = (50000, 900000000, 1)

        def grid():
            f0 = rng.choice([50000, 10000, 100000, rng.between(0, 900000000)])
            f1 = rng.choice([900000000, 2700000000, f0, rng.between(f0, 0xFFFFFFFF)])
            return f0, f1, 1

        def extra():
            return (rng.below(8) << 5) | (INTERPOLATED if rng.below(4) == 0 else 0) | (ENHANCED if rng.below(3) == 0 else 0)
        # the bench unit's calibration, measured back through its own error terms
        for terms in self.device:
            cases.append(("device_terms", RAW_ALL, g_dev, g_dev, standards(terms)))
        for _ in range(64):
            g = grid()
            cases.append(("full", RAW_ALL | extra(), g, g, standards(rand_terms(rng), rng)))
        for raw in range(32):
            for _ in range(2):
                g = grid()
                slots = standards(rand_terms(rng), rng)
                if rng.below(3) == 0:      # some slots already hold solved terms
                    slots = [s if raw & (1 << e) else st for e, (s, st) in
                             enumerate(zip(slots, solved_terms(rand_terms(rng))))]
                cases.append(("partial", raw | extra(), g, g, slots))
        for k in range(24):
            g = grid()
            # every fourth row: APPLY set before the call and no standard or
            # term, so cal_done keeps APPLY (it only ever sets the bit)
            st = rng.below(1 << 16) if k % 4 else APPLY | (rng.below(1 << 5) << 11) | (rng.below(4) << 9)
            cases.append(("status_bits", st, g, g, standards(rand_terms(rng), rng)))
        for k in range(24):
            cg = grid()
            f0, f1, n = cg
            sg = [(f0 + 1, f1, n), (f0, f1 - 1 if f1 else 1, n), (f0, f1, 101), (f0, f1, 0), cg, cg][k % 6]
            st = (rng.below(32) | extra()) | (INTERPOLATED if k % 6 >= 4 else 0)
            cases.append(("grid", st, cg, sg, standards(rand_terms(rng), rng)))
        # the 1e-12f guards: coarse lattice at |open| ~ 1.5, then exact threshold pairs
        for which in ("es", "et"):
            for _ in range(12):
                m, n = rng.between(-9, 9), rng.between(-9, 9)
                if not 60 <= m * m + n * n <= 84:
                    m, n = 8, rng.choice([-3, -2, 2, 3])
                x = tuple(math.copysign(1.25 + 0.5 * uni(rng), rng.below(2) - 0.5) for _ in range(2))
                x = (M.f32(x[0]), M.f32(x[1]))
                y = (x[0] - m * 2.0 ** -23, x[1] - n * 2.0 ** -23)
                cases.append(self.threshold_case(rng, which, x, y, "threshold_" + which))
            pairs = self.threshold_pairs(rng, 6)
            for kind, lst in pairs.items():
                for a, bb in lst:
                    (x0, y0), (x1, y1) = split_difference(rng, a), split_difference(rng, bb)
                    cases.append(self.threshold_case(rng, which, (x0, x1), (y0, y1), "threshold_" + which))
        # degenerate finite inputs
        for k in range(40):
            terms = rand_terms(rng)
            slots = standards(terms, rng)
            st = RAW_ALL
            if k % 8 == 0:
                slots[2] = slots[1]                                   # open == short: d = 0
            elif k % 8 == 1:
                slots[3] = slots[4]                                   # thru == isoln: sq = 0
            elif k % 8 == 2:
                a, bb = split_difference(rng, val(rand_bits(rng, 30, 50)))
                c, d = split_difference(rng, val(rand_bits(rng, 30, 50)))
                slots[1], slots[2] = (fb(a), fb(c)), (fb(bb), fb(d))     # d underflows
            elif k % 8 == 3:
                slots[1] = (rand_bits(rng, 220, 254) & 0x7FFFFFFF, rand_bits(rng, 220, 254))
                slots[2] = (rand_bits(rng, 220, 254) | 0x80000000, rand_bits(rng, 220, 254))   # d overflows
            elif k % 8 == 4:
                slots = [ZERO_BITS] * 5
            elif k % 8 == 5:
                slots[0] = (rand_bits(rng, 150, 200), rand_bits(rng, 150, 200))                 # large Ed
            elif k % 8 == 6:
                slots[3] = (rand_bits(rng, 1, 40), rand_bits(rng, 1, 40))
                slots[4] = ZERO_BITS                                  # tiny thru: sq underflows
            else:
                slots = [(rand_bits(rng, 0, 0), rand_bits(rng, 0, 0)) for _ in range(5)]   # subnormals
            st |= extra() & ~(ES | ER | ET)
            g = grid()
            cases.append(("degenerate", st, g, g, slots))
        for _ in range(32):
            g = grid()
            slots = standards(rand_terms(rng), rng)
            for _ in range(rng.between(1, 3)):
                e, c = rng.below(5), rng.below(2)
                p = list(slots[e])
                p[c] = rng.choice(SPECIALS)
                slots[e] = tuple(p)
            cases.append(("nonfinite", rng.below(32) | extra(), g, g, slots))
        for _ in range(40):
            g = grid()
            slots = [(rand_bits(rng, 87, 167), rand_bits(rng, 87, 167)) for _ in range(5)]
            cases.append(("random_bits", rng.below(32) | extra(), g, g, slots))
        return cases

    def threshold_case(self, rng, which, x, y, cls):
        """A full calibration whose open and short (es) or thru and isoln (et)
        are x and y; their binary32 differences must be exact."""
        slots = standards(rand_terms(rng), rng)
        i = 1 if which == "es" else 3
        slots[i], slots[i + 1] = pair_bits(x), pair_bits(y)
        a, b, _d = M._es_denominator_f072(pair_val(slots[i]), pair_val(slots[i + 1]))
        if (a, b) != (x[0] - y[0], x[1] - y[1]):
            self.fail("cal.eterm threshold case: the binary32 differences are not exact")
        g = (50000, 900000000, 1)
        return cls, RAW_ALL, g, g, slots

    @staticmethod
    def eterm_errs(status, slots):
        """refmath.Err pairs of the outputs cal_done computes, on the path the
        F072 order takes; None for copies, constants and guard results."""
        st = status
        errs = [None] * 5
        ed = slots[0] if st & LOAD else (0.0, 0.0)
        iso = slots[4] if st & ISOLN else (0.0, 0.0)

        def attempt(fn, *args):
            try:
                return fn(*args)
            except (R.Unbounded, ZeroDivisionError):
                return "unbounded"
        if st & SHORT and st & OPEN:
            if M.cal_guarded_f072(slots[1], slots[2]):
                es = R.ZERO_PAIR
            else:
                es = errs[1] = attempt(R.cal_es_err, ed, slots[1], slots[2])
            errs[2] = "unbounded" if es == "unbounded" else attempt(R.cal_er_err, ed, slots[2], es, -1)
        elif st & OPEN:
            errs[2] = attempt(R.cal_er_err, ed, slots[1], R.ZERO_PAIR, 1)
        elif st & SHORT:
            errs[2] = attempt(R.cal_er_err, ed, slots[2], R.ZERO_PAIR, -1)
        if st & THRU and not M.cal_guarded_f072(slots[3], iso):
            errs[3] = attempt(R.cal_et_err, slots[3], iso)
        return errs

    @staticmethod
    def eterm_source_check(status, slots, errs):
        """The exact values of the tree equal the source formulas (main.c)."""
        st = status
        ed = slots[0] if st & LOAD else (0.0, 0.0)
        iso = slots[4] if st & ISOLN else (0.0, 0.0)
        if isinstance(errs[1], tuple):
            if (errs[1][0].v, errs[1][1].v) != R.es_source(ed, slots[1], slots[2]):
                raise AssertionError("Es tree differs from the source formula")
        if isinstance(errs[2], tuple):
            if st & SHORT and st & OPEN:
                es, sht, sign = ((errs[1][0].v, errs[1][1].v) if isinstance(errs[1], tuple) else (0, 0)), slots[2], -1
            elif st & OPEN:
                es, sht, sign = (0, 0), slots[1], 1
            else:
                es, sht, sign = (0, 0), slots[2], -1
            if (errs[2][0].v, errs[2][1].v) != R.er_source(ed, sht, es, sign):
                raise AssertionError("Er tree differs from the source formula")
        if isinstance(errs[3], tuple):
            if (errs[3][0].v, errs[3][1].v) != R.et_source(slots[3], iso):
                raise AssertionError("Et tree differs from the source formula")

    def gen_eterm(self, t):
        subject = "cal.eterm"
        seed = self.seed_for(subject, t)
        rng = fx.SplitMix64(seed)
        cases = self.eterm_cases(t, rng)
        cols = (["class:str", "status:u32", "cal_grid:u32[3]", "sweep_grid:u32[3]"]
                + [f"slot{i}:f32[2]" for i in range(5)]
                + ["rule:str[10]", "exact:f64[10]", "tol:f64[10]"]
                + [f"{n}:f32[2]" for n in TERMS] + ["status_out:u32"]
                + (["image:f32[10]"] if t == "F303" else []))
        notes = [
            "cal_done() on a one-point calibration (main.c:2167): status = cal_status before the call; "
            "cal_grid = cal_frequency0 cal_frequency1 cal_sweep_points; sweep_grid = frequency0 frequency1 sweep_points; "
            "slot0..slot4 = cal_data[0..4][0] before the call, re im (load open short thru isoln, or terms already solved)",
            "outputs: ed es er et ex = cal_data[0..4][0] after the call, re im; status_out = cal_status after the call",
            RULE_NOTE,
        ]
        if t == "F072":
            notes += [
                "outputs (expected): the production F072 image (H.elf cal_done 0x08007d10, eterm_calc_er 0x0800533c): "
                "soft float, every operation rounded, Es and Et by one reciprocal 1.0f/d; py/models.py agrees on every row",
                "exact, tol (informational on F072): the exact value of each computed value and the running error bound "
                "of the H.elf tree (VERIFICATION.md 3.7), which the image meets; 0 for copies, constants, guard results "
                "and values without a finite bound",
            ]
        else:
            notes += [
                BOUND_NOTE + ": the exact value of a computed value (Es, Er, Et) and the running error bound of the "
                "H.elf tree, which covers fused multiply-adds and division (VERIFICATION.md 3.7)",
                "outputs (expected): H.elf's results for these inputs: the 1e-12f guards and the branches decide as the "
                "unfused F072 order does, the order Rust uses on both targets (COMPAT.md, \"F303 reciprocal in calibration "
                "division\"); rule exact and nan_any compare with them (copies, constants, guard results and values "
                "without a finite bound), and the bound holds them",
                "image: the production F303 image (H4.elf cal_done 0x08007ee8: fused d, two divisions), informational; "
                "class fused_es and fused_et: H4.elf's fused guard decides differently from the expected one",
            ]
        f = fx.Fixture(f"cal/eterm-{t}.vec", subject, t, "arm-image" if t == "F072" else "exact", seed, cols, notes)
        judged = Judged(t, self.fail)
        stats = {"rows": 0, "model_equal": 0, "image_model_equal": 0, "fused_decision_rows": 0}
        h = self.img["F072"]
        for cls, st, cg, sg, slots in cases:
            vals = [pair_val(p) for p in slots]
            er_calls = 1 if st & (OPEN | SHORT) else 0
            copies = 1 if st & (OPEN | SHORT) == OPEN else 0
            got_h, st_h = h.cal_done(st, slots, cg, sg, er_calls, copies)
            model, st_m = M.cal_done_f072(st, vals, cg, sg)
            if st_h != st_m or not all(same(g, pair_bits(m)) for g, m in zip(got_h, model)):
                self.fail(f"cal.eterm {t} {cls}: H.elf {got_h} 0x{st_h:04x} differs from the model {model} 0x{st_m:04x}")
            stats["model_equal"] += 1
            image, exempt = None, set()
            if t == "F303":
                image, st_i = self.img[t].cal_done(st, slots, cg, sg, er_calls, copies)
                h4, _st_h4 = M.cal_done_f072(st, vals, cg, sg, M.cal_es_h4, M.cal_er_h4, M.cal_et_h4)
                if st_i != st_h or not all(same(g, pair_bits(m)) for g, m in zip(image, h4)):
                    self.fail(f"cal.eterm F303 {cls}: H4.elf {image} differs from the H4-order model {h4}")
                stats["image_model_equal"] += 1
                iso = vals[4] if st & ISOLN else (0.0, 0.0)
                fused_es = (bool(st & OPEN and st & SHORT)
                            and M.cal_guarded_f072(vals[1], vals[2]) != M.cal_guarded_h4(vals[1], vals[2]))
                fused_et = bool(st & THRU) and M.cal_guarded_f072(vals[3], iso) != M.cal_guarded_h4(vals[3], iso)
                if fused_es or fused_et:
                    # H4.elf decides the guard differently: Es and Er, or Et, are not comparable
                    cls = "fused_es" if fused_es else "fused_et"
                    exempt = ({1, 2} if fused_es else set()) | ({3} if fused_et else set())
                    stats["fused_decision_rows"] += 1
            errs = self.eterm_errs(st, vals)
            self.eterm_source_check(st, vals, errs)
            rules, exact, tol = judged.row(f"cal.eterm {t} {cls}", got_h, errs, image, exempt)
            f.add(cls, st, list(cg), list(sg), tokens_pairs(slots), rules, tokens_f64(exact), tokens_f64(tol),
                  tokens_pairs(got_h), st_h, *([tokens_pairs(image)] if t == "F303" else []))
            stats["rows"] += 1
        stats.update(judged.summary())
        self.ctx.record(f.relpath, **stats)
        return f

    # ======================================================================
    # cal.interpolate
    # ======================================================================

    def interp_detail(self, f, grid, level):
        """The branch cal_interpolate takes (for the case classes)."""
        f0, f1, n = grid
        if f <= f0 or f >= f1:
            return "endpoint"
        sp = n - 1
        span = f1 - f0
        idx = (f - f0) * sp // span
        v = span * idx + sp // 2
        s0, s1 = f0 + v // sp, f0 + (v + span) // sp
        if f == s0:
            return "exact_point"
        if level(s0) == level(s1):
            return "interp"
        if level(s0) == level(f):
            return "prev_limit" if idx < 1 else "prev"
        return "next_limit" if idx + 1 >= sp else "next"

    def rand_window(self, rng):
        """Calibration values at two neighbouring points: plausible terms
        that change by up to 1/8 between the points."""
        ed, es, er, tt, ex = rand_terms(rng)
        lo = [ed, es, er, cdiv((1.0, 0.0), tt), ex]
        hi = [cadd(z, scaled(unit(rng), (abs(z[0]) + abs(z[1])) * uni(rng) / 8)) for z in lo]
        return [pair_bits(z) for z in lo], [pair_bits(z) for z in hi]

    def interp_cases(self, t, rng):
        P = self.points[t]
        cases = []
        thr = self.threshold

        def realistic_grid():
            f0 = rng.choice([50000, 10000, 100000, 1000000, rng.between(0, 1500000000)])
            span = rng.choice([900000000 - 50000, 2700000000, 1500000000, rng.between(100000, 2700000000)])
            f1 = min(f0 + span, 0xFFFFFFFF)
            n = rng.choice([P, P, 101, 51, 11, 2, rng.between(2, P)])
            return f0, f1, n

        def add(cls, grid, mode, threshold, f, window=None):
            lo, hi = window or self.rand_window(rng)
            cases.append((cls, grid, mode, threshold, f, lo, hi))
        for _ in range(128):
            g = realistic_grid()
            add("interp", g, 0, thr, rng.between(g[0] + 1, g[1] - 1))
        for _ in range(24):
            g = realistic_grid()
            f = rng.choice([0, g[0], max(g[0] - rng.between(1, 1000000), 0), g[1], 0xFFFFFFFF,
                            min(g[1] + rng.between(1, 1000000), 0xFFFFFFFF)])
            add("endpoint", g, rng.below(3), thr, f)
        for _ in range(20):
            g = realistic_grid()
            sp = g[2] - 1
            idx = rng.between(1, sp - 1) if sp > 1 else 0
            v = (g[1] - g[0]) * idx + sp // 2
            f = g[0] + v // sp
            if g[0] < f < g[1]:
                add("exact_point", g, 0, thr, f)
        # harmonic boundaries: quotas per branch, every band mode, several thresholds
        quota = {"prev": 40, "next": 40, "prev_limit": 15, "next_limit": 15}
        got = {k: 0 for k in quota}
        modes = [0, 0, 0, 1, 2, 3, 255]
        thresholds = [thr, thr, thr, 0, 1, 19, 20, 0xFFFFFFFF, 150000000, 60000000]
        for _ in range(200000):
            if all(got[k] >= quota[k] for k in quota):
                break
            mode, threshold = rng.choice(modes), rng.choice(thresholds)
            table = self.tables[mode if mode < len(self.tables) else 0]
            limits = sorted({(x * threshold if x < 20 else x) for x in table[:-1]} - {0})
            limits = [x for x in limits if 1000 < x < 0xFFFFFFFF - 1000]
            if not limits:
                continue
            b = rng.choice(limits)
            n = rng.choice([2, 3, 5, 11, 101, P, rng.between(2, P)])
            want = min(quota, key=lambda k: got[k] - quota[k])
            step = rng.between(1, 4000000)
            if want == "prev_limit":
                f0 = b - rng.between(0, step)
            elif want == "next_limit":
                f0 = b - step * (n - 1) + rng.between(0, step)
            else:
                f0 = b - step * rng.between(1, max(1, n - 1)) + rng.between(0, step)
            f0 = max(f0, 0)
            f1 = min(f0 + step * (n - 1) + rng.between(0, n), 0xFFFFFFFF)
            if f1 <= f0 + 1:
                continue
            f = min(max(b + rng.between(-step, step), f0 + 1), f1 - 1)
            level = self.level_fn(mode, threshold)
            kind = self.interp_detail(f, (f0, f1, n), level)
            if kind in got and got[kind] < quota[kind]:
                got[kind] += 1
                cls = "harmonic" if mode == 0 and threshold == thr else "band_mode" if threshold == thr else "threshold"
                add(cls, (f0, f1, n), mode, threshold, f)
        if any(got[k] < quota[k] for k in quota):
            self.fail(f"cal.interpolate {t}: harmonic search fell short: {got}")
        # windows that depend on the threshold: a band limit of the default
        # threshold near f, judged with another threshold, under which the
        # limit lies elsewhere (or nowhere)
        default_limits = [x * thr for x in self.tables[0][:-1] if 0 < x < 20]
        default_limits = [x for x in default_limits if 1000 < x < 0xFFFFFFFF - 1000]
        for threshold in (0, 1, 19, 20, 0xFFFFFFFF, 150000000, 60000000, thr + 1000000):
            for _ in range(2):
                b = rng.choice(default_limits)
                n = rng.choice([11, 101, P])
                step = rng.between(100000, 4000000)
                f0 = max(b - step * rng.between(1, n - 2) - rng.between(0, step - 1), 0)
                f1 = min(f0 + step * (n - 1) + rng.between(0, n), 0xFFFFFFFF)
                add("threshold", (f0, f1, n), 0, threshold, min(max(b + rng.between(-step, step), f0 + 1), f1 - 1))
        for _ in range(20):
            f0 = rng.between(0, 1000)
            f1 = rng.between(1 << 25, 0xFFFFFFFF)
            add("convert", (f0, f1, rng.choice([2, 2, 3])), 0, thr, rng.between(f0 + 1, f1 - 1))
        for _ in range(12):
            f0 = rng.between(0, 900000000)
            f1 = f0 + rng.between(2, 60)
            add("tiny_span", (f0, f1, rng.choice([P, 101, 51])), 0, thr, rng.between(f0 + 1, f1 - 1))
        for _ in range(10):
            f0 = rng.between(0, 900000000)
            f1 = rng.choice([f0, f0 + rng.between(1, 100000000)])
            f = rng.choice([rng.between(0, f0), rng.between(f1, 0xFFFFFFFF)])
            add("one_point", (f0, f1, 1), 0, thr, f)
        for _ in range(20):
            g = realistic_grid()
            g = (g[0], g[1], min(g[2], H_POINTS))           # H.elf runs these rows (F303 too)
            lo, hi = self.rand_window(rng)
            for _ in range(rng.between(1, 3)):
                which, e, c = rng.below(2), rng.below(5), rng.below(2)
                side = lo if which == 0 else hi
                p = list(side[e])
                p[c] = rng.choice(SPECIALS)
                side[e] = tuple(p)
            add("nonfinite", g, 0, thr, rng.between(g[0] + 1, g[1] - 1), (lo, hi))
        for _ in range(20):
            g = realistic_grid()
            lo = [(rand_bits(rng, 67, 187), rand_bits(rng, 67, 187)) for _ in range(5)]
            hi = [(rand_bits(rng, 67, 187), rand_bits(rng, 67, 187)) for _ in range(5)]
            add("random_bits", g, 0, thr, rng.between(g[0] + 1, g[1] - 1), (lo, hi))
        return cases

    def gen_interpolate(self, t):
        subject = "cal.interpolate"
        seed = self.seed_for(subject, t)
        rng = fx.SplitMix64(seed)
        cases = self.interp_cases(t, rng)
        cols = (["class:str", "cal_grid:u32[3]", "band_mode:u32", "threshold:u32", "f:u32", "w:u32",
                 "lo:f32[10]", "hi:f32[10]", "rule:str[10]", "exact:f64[10]", "tol:f64[10]"]
                + [f"{n}:f32[2]" for n in TERMS] + (["image:f32[10]"] if t == "F303" else []))
        notes = [
            "cal_interpolate(-1, f, data) (main.c:2206) after si5351_set_band_mode(band_mode), with "
            "config._harmonic_freq_threshold = threshold and cal_frequency0 cal_frequency1 cal_sweep_points = cal_grid",
            "w: the first calibration point the call reads; lo = cal_data[ed es er et ex][w] re im; "
            "hi = cal_data[...][w + 1] re im where the call interpolates; every other cell of the table holds the NaN "
            "0x7fc00001, hi included where the call copies point w (a copy reads only lo)",
            "outputs: ed es er et ex = data[0..4] re im",
            RULE_NOTE,
        ]
        if t == "F072":
            notes += [
                "outputs (expected): the production F072 image (H.elf cal_interpolate 0x0800550c): k = fl(fl(f - src_f0) / "
                "fl(delta)) (+- 1.0f at a harmonic boundary), then ((hi - lo)*k) + lo, every operation rounded; "
                "py/models.py agrees on every row",
                "exact, tol (informational on F072): lo + k*(hi - lo) with k = (f - src_f0)/delta (+- 1) exact, and the "
                "running error bound of the H.elf tree (VERIFICATION.md 3.7); 0 where the call copies or no finite "
                "bound exists",
            ]
        else:
            notes += [
                BOUND_NOTE + ": lo + k*(hi - lo) with k = (f - src_f0)/delta (+- 1) exact, and the running error "
                "bound of the H.elf tree, which covers the fused multiply-add (VERIFICATION.md 3.7)",
                "outputs (expected): the F072 order (py/models.py, equal to H.elf cal_interpolate on every row that fits "
                "its 101-point table), the order Rust uses on both targets; rule exact and nan_any compare with it "
                "(copies of lo, and values from an infinite or NaN lo or hi)",
                "image: the production F303 image (H4.elf cal_interpolate 0x08005940: fma(hi - lo, k, lo)), informational",
            ]
        f = fx.Fixture(f"cal/interpolate-{t}.vec", subject, t, "arm-image" if t == "F072" else "exact", seed, cols, notes)
        judged = Judged(t, self.fail)
        stats = {"rows": 0, "model_equal": 0, "h_elf_rows": 0, "image_model_equal": 0, "copy_rows": 0}
        for cls, grid, mode, threshold, freq, lo, hi in cases:
            level = self.level_fn(mode, threshold)
            kind, idx, info = M.cal_interpolate_plan(freq, grid, level)
            detail = self.interp_detail(freq, grid, level)
            if (kind == "copy") != (detail in ("endpoint", "exact_point", "prev_limit", "next_limit")):
                self.fail(f"cal.interpolate {t} {cls}: plan {kind} disagrees with branch {detail}")
            if kind == "copy":
                hi = [NAN_PAIR] * 5
            cells = {(e, idx): lo[e] for e in range(5)}
            if kind == "interp":
                cells.update({(e, idx + 1): hi[e] for e in range(5)})
            lo_v, hi_v = [pair_val(p) for p in lo], [pair_val(p) for p in hi]
            if kind == "copy":
                model = [lo[e] for e in range(5)]
                h4 = model
            else:
                k = info[0]
                model = [tuple(fb(M.cal_interp_value_f072(lo_v[e][j], hi_v[e][j], k)) for j in (0, 1)) for e in range(5)]
                h4 = [tuple(M.bits(M.cal_interp_value_h4(lo_v[e][j], hi_v[e][j], k)) for j in (0, 1)) for e in range(5)]
            out = self.img[t].interpolate(grid, mode, threshold, freq, cells)
            image = None
            if t == "F072":
                if not all(same(o, m) for o, m in zip(out, model)):
                    self.fail(f"cal.interpolate F072 {cls} {grid} f={freq}: H.elf {out} differs from the model {model}")
                expected = out
                stats["h_elf_rows"] += 1
            else:
                image = out
                if not all(same(o, m) for o, m in zip(out, h4)):
                    self.fail(f"cal.interpolate F303 {cls}: H4.elf {out} differs from the H4-order model {h4}")
                stats["image_model_equal"] += 1
                expected = model
                if grid[2] <= H_POINTS:
                    got_h = self.img["F072"].interpolate(grid, mode, threshold, freq, cells)
                    if not all(same(o, m) for o, m in zip(got_h, model)):
                        self.fail(f"cal.interpolate F303 row {cls}: H.elf {got_h} differs from the model {model}")
                    stats["h_elf_rows"] += 1
            stats["model_equal"] += 1
            errs = [None] * 5
            if kind == "interp":
                _k, num, delta, adjust = info
                kerr = R.cal_k_err(num, delta, adjust)
                kx = (Fraction(0) if delta == 0 else Fraction(num, delta)) + adjust
                for e in range(5):
                    comps = []
                    for j in (0, 1):
                        try:
                            c = R.cal_interp_err(lo_v[e][j], hi_v[e][j], kerr)
                        except R.Unbounded:
                            c = None
                        if c is not None and c.v != Fraction(lo_v[e][j]) + kx * (Fraction(hi_v[e][j]) - Fraction(lo_v[e][j])):
                            self.fail("cal.interpolate: the tree differs from lo + k*(hi - lo)")
                        comps.append(c)
                    errs[e] = tuple(comps)
            rules, exact, tol = judged.row(f"cal.interpolate {t} {cls}", expected, errs, image)
            stats["copy_rows"] += kind == "copy"
            f.add(cls, list(grid), mode, threshold, freq, idx, tokens_pairs(lo), tokens_pairs(hi), rules,
                  tokens_f64(exact), tokens_f64(tol), tokens_pairs(expected),
                  *([tokens_pairs(image)] if t == "F303" else []))
            stats["rows"] += 1
        stats.update(judged.summary())
        self.ctx.record(f.relpath, **stats)
        return f

    # ======================================================================
    # cal.apply
    # ======================================================================

    def apply_cases(self, t, rng):
        cases = []
        full = LOAD | ISOLN | ES | ER | ET | APPLY

        def measured(terms, gamma, s21):
            ed, es, er, tt, ex = terms
            s11m = cadd(ed, cdiv(cmul(er, gamma), csub((1.0, 0.0), cmul(es, gamma))))
            return pair_bits(s11m), pair_bits(cadd(ex, cmul(s21, tt)))

        def rand_gamma():
            return scaled(unit(rng), uni(rng))
        for i, terms in enumerate(self.device):
            s11m, s21m = measured(terms, rand_gamma(), rand_gamma())
            cases.append(("device_terms", 3, full | (ENHANCED if i % 2 else 0), s11m, s21m, solved_terms(terms)))
        for mask in (1, 2, 3):
            for enhanced in (0, ENHANCED):
                for _ in range(30):
                    terms = rand_terms(rng)
                    s11m, s21m = measured(terms, rand_gamma(), rand_gamma())
                    cases.append(("typical", mask, full | enhanced, s11m, s21m, solved_terms(terms)))
                for _ in range(20):
                    r = lambda: (fb(2.4 * uni(rng) - 1.2), fb(2.4 * uni(rng) - 1.2))   # noqa: E731
                    cases.append(("raw_random", mask, full | enhanced, r(), r(), [r() for _ in range(5)]))
        for k in range(40):
            terms = rand_terms(rng)
            ed, es, er, tt, ex = terms
            eps = scaled(unit(rng), math.ldexp(1.0, -rng.between(4, 26)))
            sp = cmul(cdiv(er, es), (-1.0 - eps[0], -eps[1]))          # Er + Es*s' = -Er*eps
            s11m = pair_bits(cadd(ed, sp))
            s21m = measured(terms, rand_gamma(), rand_gamma())[1]
            cases.append(("ill_conditioned", rng.choice([1, 3]), full | (ENHANCED if k % 2 else 0),
                          s11m, s21m, solved_terms(terms)))
        for k in range(24):
            terms = solved_terms(rand_terms(rng))
            terms[1], terms[2] = ZERO_BITS, ZERO_BITS                  # Es = Er = 0: sq = 0
            s11m = terms[0] if k % 3 == 0 else pair_bits(cplx(rng, -6, 0))
            s21m = pair_bits(cplx(rng, -6, 0))
            cases.append(("singular", rng.choice([1, 3]), full | (ENHANCED if k % 2 else 0), s11m, s21m, terms))
        for k in range(40):
            lo, hi = (1, 60) if k % 2 == 0 else (190, 254)
            vals = [(rand_bits(rng, lo, hi), rand_bits(rng, lo, hi)) for _ in range(7)]
            cases.append(("extreme", rng.choice([1, 2, 3]), full | (ENHANCED if rng.below(2) else 0),
                          vals[0], vals[1], vals[2:]))
        for _ in range(40):
            terms = solved_terms(rand_terms(rng))
            s11m, s21m = pair_bits(cplx(rng, -6, 0)), pair_bits(cplx(rng, -6, 0))
            slots = [list(s11m), list(s21m)] + [list(p) for p in terms]
            for _ in range(rng.between(1, 2)):
                slots[rng.below(7)][rng.below(2)] = rng.choice(SPECIALS)
            slots = [tuple(p) for p in slots]
            cases.append(("nonfinite", rng.choice([1, 2, 3]), full | (ENHANCED if rng.below(2) else 0),
                          slots[0], slots[1], slots[2:]))
        for _ in range(24):
            terms = rand_terms(rng)
            s11m, s21m = measured(terms, rand_gamma(), rand_gamma())
            cases.append(("status_bits", rng.choice([1, 2, 3]), rng.below(1 << 16), s11m, s21m, solved_terms(terms)))
        return cases

    def run_sweeps(self, t, img_t, cases):
        """Results of every case on image img_t ("F072" or "F303"), sweeping
        the cases of one mask and status together."""
        cap = self.points[img_t]
        results = [None] * len(cases)
        groups = {}
        for i, c in enumerate(cases):
            groups.setdefault((c[1], c[2]), []).append(i)
        for (mask, status), idxs in sorted(groups.items()):
            for s in range(0, len(idxs), cap):
                chunk = idxs[s:s + cap]
                terms = [cases[i][5] for i in chunk]
                samples = []
                for i in chunk:
                    if mask & 1:
                        samples.append(cases[i][3])
                    if mask & 2:
                        samples.append(cases[i][4])
                m0, m1 = self.sweep[img_t].run(mask, status, terms, samples)
                for j, i in enumerate(chunk):
                    results[i] = (m0[j] if m0 else ZERO_BITS, m1[j] if m1 else ZERO_BITS)
        return results

    def gen_apply(self, t):
        subject = "cal.apply"
        seed = self.seed_for(subject, t)
        rng = fx.SplitMix64(seed)
        cases = self.apply_cases(t, rng)
        cols = (["class:str", "mask:u32", "status:u32", "s11m:f32[2]", "s21m:f32[2]"]
                + [f"{n}:f32[2]" for n in TERMS]
                + ["rule:str[4]", "exact:f64[4]", "tol:f64[4]", "s11a:f32[2]", "s21a:f32[2]"]
                + (["image:f32[4]"] if t == "F303" else []))
        notes = [
            "one point of sweep(false, mask | SWEEP_APPLY_CALIBRATION) (main.c:1305-1345): mask bit 0 measures S11 "
            "(apply_CH0_error_term, main.c:2044), bit 1 S21 (apply_CH1_error_term, main.c:2057); status = cal_status, "
            "of which bit 10 (CALSTAT_ENHANCED_RESPONSE) is read",
            "inputs: s11m s21m = the measured values (sample_func results), re im; ed es er et ex = the calibration "
            "terms of the point (Et inverted), re im",
            "outputs: s11a s21a = data[0..1] and data[2..3] after the corrections; a channel the mask does not measure "
            "keeps sweep()'s initial +0 +0, and a CH1-only sweep's enhanced response multiplies by 1 - Es*(+0 +0)",
            RULE_NOTE,
        ]
        if t == "F072":
            notes += [
                "outputs (expected): the production F072 image (H.elf sweep 0x08006a28, the corrections at 0x08006b64 and "
                "0x08006cc0): soft float, every operation rounded, the CH0 quotient by one reciprocal 1.0f/sq; "
                "py/models.py agrees on every row",
                "exact, tol (informational on F072): the exact value and the running error bound of the H.elf tree "
                "(VERIFICATION.md 3.7); 0 for an unmeasured channel and where no finite bound exists",
            ]
        else:
            notes += [
                BOUND_NOTE + ": the exact corrected value (the S21 enhanced factor uses the exact S11a of the same "
                "point) and the running error bound of the H.elf tree, which covers fused multiply-adds and division "
                "(VERIFICATION.md 3.7)",
                "outputs (expected): H.elf's results for these inputs, the order Rust uses on both targets (COMPAT.md, "
                "\"F303 reciprocal in calibration division\"); rule exact and nan_any compare with them (an unmeasured "
                "channel, and values without a finite bound), and the bound holds them",
                "image: the production F303 image (H4.elf sweep 0x08006d8c: fused, two divisions), informational",
            ]
        f = fx.Fixture(f"cal/apply-{t}.vec", subject, t, "arm-image" if t == "F072" else "exact", seed, cols, notes)
        res_h = self.run_sweeps(t, "F072", cases)
        res_i = self.run_sweeps(t, t, cases) if t == "F303" else res_h
        judged = Judged(t, self.fail)
        stats = {"rows": 0, "model_equal": 0, "image_model_equal": 0}
        for i, (cls, mask, status, s11m, s21m, terms) in enumerate(cases):
            tv = [pair_val(p) for p in terms]
            s11v, s21v = pair_val(s11m), pair_val(s21m)
            enhanced = bool(status & ENHANCED)
            model = [pair_bits(z) for z in M.sweep_point_f072(mask, status, s11v, s21v, tv)]
            got_h = list(res_h[i])
            if not all(same(g, m) for g, m in zip(got_h, model)):
                self.fail(f"cal.apply {t} {cls}: H.elf {got_h} differs from the model {model}")
            stats["model_equal"] += 1
            image = None
            if t == "F303":
                image = list(res_i[i])
                h4 = [tuple(M.bits(x) for x in z) for z in
                      M.sweep_point_f072(mask, status, s11v, s21v, tv, M.apply_ch0_h4, M.apply_ch1_h4)]
                if not all(same(g, m) for g, m in zip(image, h4)):
                    self.fail(f"cal.apply F303 {cls}: H4.elf {image} differs from the H4-order model {h4}")
                stats["image_model_equal"] += 1
            errs = [None, None]
            ch0 = None
            if mask & 1:
                try:
                    ch0 = errs[0] = R.apply_ch0_err(s11v, tv[0], tv[1], tv[2])
                    if (ch0[0].v, ch0[1].v) != R.ch0_source(s11v, tv[0], tv[1], tv[2]):
                        self.fail("cal.apply: CH0 tree differs from the source formula")
                except (R.Unbounded, ZeroDivisionError):
                    errs[0] = "unbounded"
            if mask & 2:
                s11_used = R.ZERO_PAIR if not mask & 1 else ch0
                if s11_used is None and enhanced:
                    errs[1] = "unbounded"
                else:
                    try:
                        s11_used = s11_used or R.ZERO_PAIR
                        errs[1] = R.apply_ch1_err(s11_used, s21v, tv[1], tv[3], tv[4], enhanced)
                        src = R.ch1_source((s11_used[0].v, s11_used[1].v), s21v, tv[1], tv[3], tv[4], enhanced)
                        if (errs[1][0].v, errs[1][1].v) != src:
                            self.fail("cal.apply: CH1 tree differs from the source formula")
                    except R.Unbounded:
                        errs[1] = "unbounded"
            rules, exact, tol = judged.row(f"cal.apply {t} {cls}", got_h, errs, image)
            f.add(cls, mask, status, tokens_pairs([s11m]), tokens_pairs([s21m]), tokens_pairs(terms), rules,
                  tokens_f64(exact), tokens_f64(tol), tokens_pairs(got_h),
                  *([tokens_pairs(image)] if t == "F303" else []))
            stats["rows"] += 1
        stats.update(judged.summary())
        self.ctx.record(f.relpath, **stats)
        return f


def generate(ctx, root, seed_for, fail):
    g = CalGen(ctx, root, seed_for, fail)
    out = []
    for t in TARGETS:
        out += [g.gen_eterm(t), g.gen_interpolate(t), g.gen_apply(t)]
    return out
