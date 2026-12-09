"""Controls for the calibration fixtures (cal.eterm, cal.interpolate, cal.apply).

Called by controls.py.  The positive controls recompute every output from the
row's inputs with py/models.py (the F072 compiled order, written from the
image's disassembly and the C source) and variants that the F303 bound must
accept; the negative controls are mutations of them that the judge must
reject.  Each control names how many failures it needs where a mutation
changes only some rows.
"""

import functools
import math
import os
from fractions import Fraction

import fixture as fx
import models as M
import verify

TERMS = ("ed", "es", "er", "et", "ex")
APPLY, INTERPOLATED, ENHANCED = M.CALSTAT_APPLY, M.CALSTAT_INTERPOLATED, M.CALSTAT_ENHANCED_RESPONSE
TH = M.value(M.CAL_DENOMINATOR_MIN)
NAN_FILL = 0x7FC00001
_m, _a, _s = M._m, M._a, M._s


def tok_pair(z):
    return [fx.tok_f32(M.bits(z[0])), fx.tok_f32(M.bits(z[1]))]


def pairs(tokens):
    v = [M.value(int(t, 16)) for t in tokens]
    return [(v[2 * i], v[2 * i + 1]) for i in range(len(v) // 2)]


def is_nan_tok(t):
    return verify._is_nan32(int(t, 16))


# -- variants of the F072 order -------------------------------------------------

def guard_lt(d):
    """d < 1e-12f instead of d <= 1e-12f."""
    return d < TH or d != d


def guard_no_nan(d):
    """The isnan test left out."""
    return d <= TH


def es_vdiv(ed, opn, sht):
    """The H.elf Es tree with both quotients divided (vdiv) instead of one reciprocal."""
    a, b, d = M._es_denominator_f072(opn, sht)
    if M.cal_guard(d):
        return 0.0, 0.0
    c = _s(_s(_a(opn[0], sht[0]), ed[0]), ed[0])
    e = _s(_s(_a(opn[1], sht[1]), ed[1]), ed[1])
    return M.div32_ieee(_a(_m(c, a), _m(e, b)), d), M.div32_ieee(_s(_m(e, a), _m(c, b)), d)


def es_written(ed, opn, sht):
    """eterm_calc_es as written (main.c:1898-1917, s11ao = 1): Ed subtracted
    from open and short first, then two divisions."""
    o = (_s(opn[0], ed[0]), _s(opn[1], ed[1]))
    s = (_s(sht[0], ed[0]), _s(sht[1], ed[1]))
    numr, numi = _a(s[0], _s(_m(o[0], 1.0), _m(o[1], 0.0))), _a(s[1], _a(_m(o[1], 1.0), _m(o[0], 0.0)))
    dr, di = _s(o[0], s[0]), _s(o[1], s[1])
    d = _a(_m(dr, dr), _m(di, di))
    if M.cal_guard(d):
        return 0.0, 0.0
    return M.div32_ieee(_a(_m(numr, dr), _m(numi, di)), d), M.div32_ieee(_s(_m(numi, dr), _m(numr, di)), d)


def et_written(thru, isoln):
    """eterm_calc_et as written (main.c:1958-1966): two divisions."""
    a, b, sq = M._es_denominator_f072(thru, isoln)
    if M.cal_guard(sq):
        return 1.0, 0.0
    return M.div32_ieee(a, sq), M.div32_ieee(-b, sq)


def et_not_conjugated(thru, isoln):
    re, im = M.cal_et_f072(thru, isoln)
    return re, -im


def er_open_sign(ed, sht, es, sign):
    """The open-only branch with eterm_calc_er(-1) instead of (1)."""
    return M.cal_er_f072(ed, sht, es, -1 if sign > 0 else sign)


def done_status(change):
    """cal_done_f072 with the status after the call changed by change(before, after)."""
    def done(st, slots, cg, sg, *fns):
        s, out = M.cal_done_f072(st, slots, cg, sg, *fns)
        return s, change(st & 0xFFFF, out)
    return done


def ch0_vdiv(s11m, ed, es, er):
    """The H.elf CH0 tree with both quotients divided."""
    s11mr, s11mi = _s(s11m[0], ed[0]), _s(s11m[1], ed[1])
    err = _s(_a(_m(s11mr, es[0]), er[0]), _m(s11mi, es[1]))
    eri = _a(_a(_m(s11mr, es[1]), _m(s11mi, es[0])), er[1])
    sq = _a(_m(err, err), _m(eri, eri))
    return M.div32_ieee(_a(_m(s11mr, err), _m(s11mi, eri)), sq), M.div32_ieee(_s(_m(s11mi, err), _m(s11mr, eri)), sq)


def ch0_written(s11m, ed, es, er):
    """apply_CH0_error_term as written (main.c:2049-2054): Er first in eri, two divisions."""
    s11mr, s11mi = _s(s11m[0], ed[0]), _s(s11m[1], ed[1])
    err = _s(_a(er[0], _m(s11mr, es[0])), _m(s11mi, es[1]))
    eri = _a(_a(er[1], _m(s11mr, es[1])), _m(s11mi, es[0]))
    sq = _a(_m(err, err), _m(eri, eri))
    return M.div32_ieee(_a(_m(s11mr, err), _m(s11mi, eri)), sq), M.div32_ieee(_s(_m(s11mi, err), _m(s11mr, eri)), sq)


def ch1_written(s11a, s21m, es, et, ex, enhanced):
    """apply_CH1_error_term as written (main.c:2061-2073)."""
    re, im = M.apply_ch1_f072(s11a, s21m, es, et, ex, False)
    if not enhanced:
        return re, im
    d0, d1 = s11a
    esr = _s(1.0, _s(_m(es[0], d0), _m(es[1], d1)))
    esi = _s(0.0, _a(_m(es[1], d0), _m(es[0], d1)))
    return _s(_m(esr, re), _m(esi, im)), _a(_m(esi, re), _m(esr, im))


def ch1_plus_es(s11a, s21m, es, et, ex, enhanced):
    """1 + Es*S11a instead of 1 - Es*S11a."""
    return M.apply_ch1_f072(s11a, s21m, (-es[0], -es[1]), et, ex, enhanced)


def ch1_no_ex(s11a, s21m, es, et, ex, enhanced):
    return M.apply_ch1_f072(s11a, s21m, es, et, (0.0, 0.0), enhanced)


def ch1_never_enhanced(s11a, s21m, es, et, ex, enhanced):
    return M.apply_ch1_f072(s11a, s21m, es, et, ex, False)


def ch0_h4(s11m, ed, es, er):
    return M.apply_ch0_h4(s11m, ed, es, er)


def ch1_h4(s11a, s21m, es, et, ex, enhanced):
    return M.apply_ch1_h4(s11a, s21m, es, et, ex, enhanced)


def sweep_s11m_for_ch1(mask, status, s11m, s21m, terms, ch0_fn=None, ch1_fn=None):
    """A CH1-only sweep that corrects S21 with the raw S11m instead of +0 +0."""
    s11a, s21a = M.sweep_point_f072(mask, status, s11m, s21m, terms)
    if mask & M.SWEEP_CH1_MEASURE and not mask & M.SWEEP_CH0_MEASURE:
        ed, es, er, et, ex = terms
        s21a = M.apply_ch1_f072(s11m, s21m, es, et, ex, bool(status & ENHANCED))
    return s11a, s21a


# -- candidates -------------------------------------------------------------------

class CalControls:
    def __init__(self, c):
        self.c = c
        self.tables = M.read_band_tables(os.path.join(c.build, "src", "si5351.c"))

    # recompute(v) returns {output column: [re, im] tokens} for one row (and
    # "status_out" for cal.eterm); fn(v, i, name, j) works on output value i,
    # component j of column name, and returns a token or None (unchanged).
    def candidate(self, recompute, where=lambda v: True, only_bound=False):
        """Rows with the outputs replaced by recompute(v); with only_bound,
        only the values whose rule is bound (the others keep the expected value)."""
        c = self.c

        def mk(header, cols, rows):
            outs = verify.CAL_PAIRS[header["subject"]]
            out = []
            for row in rows:
                v = fx.split_row(cols, row)
                if where(v):
                    new = recompute(v)
                    for k, name in enumerate(outs):
                        toks = [new[name][j] if not only_bound or v["rule"][2 * k + j] == "bound" else v[name][j]
                                for j in (0, 1)]
                        row = c.replace(cols, row, name, toks)
                    if "status_out" in new and not only_bound:
                        row = c.replace(cols, row, "status_out", new["status_out"])
                out.append(row)
            return out
        return mk

    def from_columns(self, fn, where=lambda v: True):
        c = self.c

        def mk(header, cols, rows):
            outs = verify.CAL_PAIRS[header["subject"]]
            out = []
            for row in rows:
                v = fx.split_row(cols, row)
                if where(v):
                    for k, name in enumerate(outs):
                        toks = list(v[name])
                        for j in (0, 1):
                            new = fn(v, 2 * k + j, name, j)
                            if new is not None:
                                toks[j] = new
                        if toks != v[name]:
                            row = c.replace(cols, row, name, toks)
                out.append(row)
            return out
        return mk

    def counts(self, rel, fn):
        """Sum of fn(v, i, name, j) over every output value of the fixture."""
        header, cols, rows = self.c.load(rel)
        outs = verify.CAL_PAIRS[header["subject"]]
        n = 0
        for row in rows:
            v = fx.split_row(cols, row)
            n += sum(fn(v, 2 * k + j, name, j) for k, name in enumerate(outs) for j in (0, 1))
        return n

    def differing(self, rel, recompute, where=lambda v: True):
        """Values without rule bound where recompute(v) differs from the
        expected value (a NaN matching any NaN)."""
        header, cols, rows = self.c.load(rel)
        outs = verify.CAL_PAIRS[header["subject"]]
        n = 0
        for row in rows:
            v = fx.split_row(cols, row)
            if not where(v):
                continue
            new = recompute(v)
            n += sum(not verify._same_bits_nan_any(v[name][j], new[name][j])
                     for k, name in enumerate(outs) for j in (0, 1) if v["rule"][2 * k + j] != "bound")
        return n

    def eterm(self, es_fn=None, er_fn=None, et_fn=None, done=M.cal_done_f072):
        def recompute(v):
            slots = [pairs(v[f"slot{i}"])[0] for i in range(5)]
            s, st = done(int(v["status"]), slots, tuple(int(x) for x in v["cal_grid"]),
                         tuple(int(x) for x in v["sweep_grid"]), es_fn, er_fn, et_fn)
            out = {name: tok_pair(s[k]) for k, name in enumerate(TERMS)}
            out["status_out"] = str(st)
            return out
        return recompute

    def interp(self, value_fn=M.cal_interp_value_f072, plan_fn=M.cal_interpolate_plan, threshold=None):
        """cal_interpolate from the row's window: the calibration table holds lo
        at point w, hi at w + 1 and the NaN 0x7fc00001 elsewhere."""
        nan = M.value(NAN_FILL)

        def recompute(v):
            grid = tuple(int(x) for x in v["cal_grid"])
            mode, thr, f, w = int(v["band_mode"]), int(v["threshold"]), int(v["f"]), int(v["w"])
            thr = thr if threshold is None else threshold
            lo, hi = pairs(v["lo"]), pairs(v["hi"])

            def cell(e, i):
                return lo[e] if i == w else hi[e] if i == w + 1 else (nan, nan)
            kind, idx, info = plan_fn(f, grid, lambda x: M.harmonic_level(x, mode, thr, self.tables))
            if kind == "copy":
                res = [cell(e, idx) for e in range(5)]
            else:
                k = info[0]
                res = [tuple(value_fn(cell(e, idx)[j], cell(e, idx + 1)[j], k) for j in (0, 1)) for e in range(5)]
            return {name: tok_pair(res[e]) for e, name in enumerate(TERMS)}
        return recompute

    def apply(self, ch0_fn=None, ch1_fn=None, sweep=M.sweep_point_f072):
        def recompute(v):
            terms = [pairs(v[n])[0] for n in TERMS]
            s11a, s21a = sweep(int(v["mask"]), int(v["status"]), pairs(v["s11m"])[0], pairs(v["s21m"])[0],
                               terms, ch0_fn, ch1_fn)
            return {"s11a": tok_pair(s11a), "s21a": tok_pair(s21a)}
        return recompute


def image_value(v, i, name, j):
    return v["image"][i]


def f32_above(q):
    """The smallest binary32 above the rational q (an infinity if none is finite)."""
    b = M.bits(M.frac_to_f32(q))
    for _ in range(4):
        x = M.value(b)
        if math.isinf(x) or Fraction(x) > q:
            return b
        if b == 0x80000000:
            b = 1
        elif b & 0x80000000:
            b -= 1
        else:
            b += 1
    raise RuntimeError("f32_above did not converge")


def nearest_exact(v, i, name, j):
    if v["rule"][i] != "bound":
        return None
    return fx.tok_f32(M.bits(M.f32(verify._f64_value(v["exact"][i]))))


def outside_tol(v, i, name, j):
    if v["rule"][i] != "bound":
        return None
    return fx.tok_f32(f32_above(Fraction(verify._f64_value(v["exact"][i])) + Fraction(verify._f64_value(v["tol"][i]))))


def other_nan(v, i, name, j):
    t = v[name][j]
    if not is_nan_tok(t):
        return None
    return "0xffc00001" if t == "0x7fc00000" else "0x7fc00000"


def number_for_nan(v, i, name, j):
    return "0x3f800000" if is_nan_tok(v[name][j]) else None


def cal_controls(c):
    cc = CalControls(c)
    for t in ("F072", "F303"):
        eterm_controls(c, cc, t)
        interpolate_controls(c, cc, t)
        apply_controls(c, cc, t)


def common_controls(c, cc, t, rel, label):
    """Bound and NaN controls shared by the three subjects."""
    nan_values = cc.counts(rel, lambda v, i, name, j: is_nan_tok(v[name][j]))
    if not nan_values:
        raise SystemExit(f"controls.py: {rel} has no NaN output; the nan_any controls tell nothing")
    c.run(f"{label}: another NaN payload or sign where the expected value is NaN", rel, True,
          cc.from_columns(other_nan))
    c.run(f"{label}: 1.0 where the expected value is NaN", rel, False, cc.from_columns(number_for_nan),
          min_failures=nan_values)
    if t == "F072":
        state = {"done": False}

        def one_ulp(v, i, name, j):
            if state["done"] or v["rule"][i] != "exact" or is_nan_tok(v[name][j]):
                return None
            state["done"] = True
            return fx.tok_f32(int(v[name][j], 16) ^ 1)
        c.run(f"{label}: one ulp changed in one output value", rel, False, cc.from_columns(one_ulp))
        return
    bound = cc.counts(rel, lambda v, i, name, j: v["rule"][i] == "bound")
    if not bound:
        raise SystemExit(f"controls.py: {rel} has no bound value")
    c.run(f"{label}: the binary32 nearest to the exact value for every bound value", rel, True,
          cc.from_columns(nearest_exact))
    c.run(f"{label}: the first binary32 above exact + tol for every bound value", rel, False,
          cc.from_columns(outside_tol), min_failures=bound)


def variant_controls(c, cc, rel, label, name, recompute):
    """An F303 variant that the bound must accept.  It passes on every bound
    value; on the other values (no arithmetic, or no finite bound) the H
    order governs, so where the variant differs there it fails exactly
    there, and where it does not it passes."""
    c.run(f"{label}: {name} on every bound value", rel, True, cc.candidate(recompute, only_bound=True))
    n = cc.differing(rel, recompute)
    if n:
        c.run(f"{label}: {name} on every value (differs on {n} values without a bound)", rel, False,
              cc.candidate(recompute), min_failures=n)
    else:
        c.run(f"{label}: {name} on every value", rel, True, cc.candidate(recompute))


def image_controls(c, cc, rel, label, where=lambda v: True, scope=""):
    """Column image (the F303 image's results) as a candidate, like a variant."""
    c.run(f"{label}: column image (H4.elf){scope} on every bound value", rel, True,
          cc.from_columns(lambda v, i, name, j: v["image"][i] if v["rule"][i] == "bound" else None, where=where))
    n = cc.counts(rel, lambda v, i, name, j: where(v) and v["rule"][i] != "bound"
                  and not verify._same_bits_nan_any(v[name][j], v["image"][i]))
    if n:
        c.run(f"{label}: column image (H4.elf){scope} on every value (differs on {n} values without a bound)",
              rel, False, cc.from_columns(image_value, where=where), min_failures=n)
    else:
        c.run(f"{label}: column image (H4.elf){scope} on every value", rel, True,
              cc.from_columns(image_value, where=where))


def eterm_controls(c, cc, t):
    rel, label = f"cal/eterm-{t}.vec", f"cal.eterm {t}"
    model = cc.eterm()
    c.run(f"{label}: model of the F072 compiled order (py/models.py)", rel, True, cc.candidate(model))
    for name, rec in (
            ("guard d < 1e-12f instead of <=", cc.eterm(functools.partial(M.cal_es_f072, guard=guard_lt),
                                                        None, functools.partial(M.cal_et_f072, guard=guard_lt))),
            ("guard without isnan", cc.eterm(functools.partial(M.cal_es_f072, guard=guard_no_nan),
                                             None, functools.partial(M.cal_et_f072, guard=guard_no_nan))),
            ("open-only branch with eterm_calc_er(-1)", cc.eterm(None, er_open_sign)),
            ("Et not conjugated", cc.eterm(None, None, et_not_conjugated)),
            ("APPLY never set", cc.eterm(done=done_status(lambda st, out: (out & ~APPLY) | (st & APPLY)))),
            ("APPLY recomputed from its condition (cleared where no term is present)",
             cc.eterm(done=done_status(lambda st, out: (out & ~APPLY) | (APPLY if out & M.CALSTAT_TERM_MASK else 0)))),
            ("INTERPOLATED never set", cc.eterm(done=done_status(lambda st, out: out & ~INTERPOLATED))),
            ("INTERPOLATED kept from before the call",
             cc.eterm(done=done_status(lambda st, out: (out & ~INTERPOLATED) | (st & INTERPOLATED))))):
        c.run(f"{label}: {name}", rel, False, cc.candidate(rec))
    h4_test = cc.eterm(functools.partial(M.cal_es_h4, unfused_guard=True), M.cal_er_h4,
                       functools.partial(M.cal_et_h4, unfused_guard=True))
    vdiv = cc.eterm(es_vdiv, None, et_written)
    if t == "F072":
        c.run(f"{label}: Es as written (Ed subtracted first, two divisions)", rel, False,
              cc.candidate(cc.eterm(es_written)))
        c.run(f"{label}: Es and Et divided instead of one reciprocal", rel, False, cc.candidate(vdiv))
        c.run(f"{label}: test-only H4 order (fused, divided, unfused guards)", rel, False, cc.candidate(h4_test))
    else:
        variant_controls(c, cc, rel, label, "Es and Et divided instead of one reciprocal", vdiv)
        variant_controls(c, cc, rel, label, "test-only H4 order (fused, divided, unfused guards)", h4_test)
        fused = lambda v: v["class"].startswith("fused_")      # noqa: E731
        fused_rows = cc.counts(rel, lambda v, i, name, j: i == 0 and fused(v))
        if not fused_rows:
            raise SystemExit("controls.py: cal.eterm F303 has no fused_* row")
        c.run(f"{label}: the shipped H4 order (fused guards) on the fused_* rows", rel, False,
              cc.candidate(cc.eterm(M.cal_es_h4, M.cal_er_h4, M.cal_et_h4), where=fused), min_failures=fused_rows)
        image_controls(c, cc, rel, label, where=lambda v: not fused(v), scope=" outside the fused_* rows")
        c.run(f"{label}: column image (H4.elf) on the fused_* rows", rel, False,
              cc.from_columns(image_value, where=fused), min_failures=fused_rows)
    common_controls(c, cc, t, rel, label)


def interpolate_controls(c, cc, t):
    rel, label = f"cal/interpolate-{t}.vec", f"cal.interpolate {t}"
    c.run(f"{label}: model of the F072 compiled order (py/models.py)", rel, True, cc.candidate(cc.interp()))

    def plan_no_harmonic(f, grid, level):
        return M.cal_interpolate_plan(f, grid, lambda x: 0)

    def plan_interp_at_points(f, grid, level):
        """Interpolation with k = 0 where cal_interpolate copies point idx at f == src_f0."""
        kind, idx, info = M.cal_interpolate_plan(f, grid, level)
        f0, f1, n = grid
        if kind == "copy" and f0 < f < f1:
            return "interp", idx, (0.0, 0, 0, 0)
        return kind, idx, info

    def plan_k_exact(f, grid, level):
        """k = (f - src_f0)/delta rounded once from the exact quotient."""
        kind, idx, info = M.cal_interpolate_plan(f, grid, level)
        if kind == "interp":
            _k, num, delta, adjust = info
            k = M.frac_to_f32(Fraction(num, delta)) if delta else 0.0
            k = _a(k, 1.0) if adjust > 0 else _s(k, 1.0) if adjust < 0 else k
            info = (k, num, delta, adjust)
        return kind, idx, info

    for name, rec, need in (
            ("lo and hi swapped", cc.interp(value_fn=lambda lo, hi, k: M.cal_interp_value_f072(hi, lo, k)), 1),
            ("harmonic boundaries ignored", cc.interp(plan_fn=plan_no_harmonic), 1),
            ("interpolation with k = 0 where the call copies a point", cc.interp(plan_fn=plan_interp_at_points), 1),
            ("the default harmonic threshold for every row", cc.interp(threshold=c_default_threshold(cc)), 1)):
        c.run(f"{label}: {name}", rel, False, cc.candidate(rec), min_failures=need)
    fused = cc.interp(value_fn=M.cal_interp_value_h4)
    kexact = cc.interp(plan_fn=plan_k_exact)
    if t == "F072":
        c.run(f"{label}: fused multiply-add (H4 order)", rel, False, cc.candidate(fused))
        c.run(f"{label}: k from the exact quotient", rel, False, cc.candidate(kexact))
    else:
        variant_controls(c, cc, rel, label, "fused multiply-add (H4 order)", fused)
        variant_controls(c, cc, rel, label, "k from the exact quotient", kexact)
        image_controls(c, cc, rel, label)
    common_controls(c, cc, t, rel, label)


def c_default_threshold(cc):
    """config._harmonic_freq_threshold as the fixture rows of class harmonic use it."""
    header, cols, rows = cc.c.load("cal/interpolate-F072.vec")
    for row in rows:
        v = fx.split_row(cols, row)
        if v["class"] == "harmonic":
            return int(v["threshold"])
    raise SystemExit("controls.py: cal.interpolate F072 has no harmonic row")


def apply_controls(c, cc, t):
    rel, label = f"cal/apply-{t}.vec", f"cal.apply {t}"
    c.run(f"{label}: model of the F072 compiled order (py/models.py)", rel, True, cc.candidate(cc.apply()))
    for name, rec in (
            ("enhanced response ignored", cc.apply(ch1_fn=ch1_never_enhanced)),
            ("1 + Es*S11a instead of 1 - Es*S11a", cc.apply(ch1_fn=ch1_plus_es)),
            ("Ex not subtracted", cc.apply(ch1_fn=ch1_no_ex)),
            ("a CH1-only sweep corrects with S11m instead of +0 +0", cc.apply(sweep=sweep_s11m_for_ch1))):
        c.run(f"{label}: {name}", rel, False, cc.candidate(rec))
    vdiv = cc.apply(ch0_fn=ch0_vdiv)
    h4 = cc.apply(ch0_fn=ch0_h4, ch1_fn=ch1_h4)
    if t == "F072":
        c.run(f"{label}: CH0 as written (Er first, two divisions)", rel, False, cc.candidate(cc.apply(ch0_fn=ch0_written)))
        c.run(f"{label}: CH1 enhanced factor as written", rel, False, cc.candidate(cc.apply(ch1_fn=ch1_written)))
        c.run(f"{label}: CH0 divided instead of one reciprocal", rel, False, cc.candidate(vdiv))
        c.run(f"{label}: H4 order (fused, divided)", rel, False, cc.candidate(h4))
    else:
        variant_controls(c, cc, rel, label, "CH0 divided instead of one reciprocal", vdiv)
        variant_controls(c, cc, rel, label, "H4 order (fused, divided)", h4)
        image_controls(c, cc, rel, label)
    common_controls(c, cc, t, rel, label)
