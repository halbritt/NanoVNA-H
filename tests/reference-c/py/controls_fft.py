"""Positive and negative controls for math.fft (T02 milestone (b))."""

import math
import os
import struct
from fractions import Fraction

import controls_cal as cc
import fixture as fx
import models as M
import refmath as R
import verify
from armexec import ArmImage

FFT_SIZE = {"F072": 256, "F303": 512}


def _verify_dyerr_matches_fraction(c):
    """Self-check that fast DyErr equals Fraction Err bit-for-bit on a dense input."""
    rng = fx.SplitMix64(0x123456789ABCDEF0)
    vec = [M.bits(M.f32(((rng.next() / 2.0 ** 64) - 0.5) * 10.0)) for _ in range(512)]
    dy = R.fft_err(vec, 0, c.sin_table, 256, cls=R.DyErr)
    fr = R.fft_err(vec, 0, c.sin_table, 256, cls=R.Err)
    ok = all((a.v, a.e) == (b.v, b.e) for a, b in zip(dy, fr))
    c.results.append((ok, "fft internal: DyErr equals Fraction Err", "match",
                      "match" if ok else "mismatch"))


def _make(c, size_n, fn):
    def mk(_h, cols, rows):
        def row_fn(v):
            in_bits = [int(t, 16) for t in v["in"]]
            out_bits = fn(in_bits, int(v["dir"]), size_n)
            return [fx.tok_f32(b) for b in out_bits]
        return c.map_rows(cols, rows, "out", row_fn)
    return mk


def _nan_mask(rows, cols):
    nan_count = 0
    for row in rows:
        v = fx.split_row(cols, row)
        nan_count += sum(verify._is_nan32(int(t, 16)) for t in v["out"])
    return nan_count


def _other_nan_mk(c):
    def mk(_h, cols, rows):
        out = []
        for row in rows:
            v = fx.split_row(cols, row)
            toks = list(v["out"])
            changed = False
            for k, t in enumerate(toks):
                if verify._is_nan32(int(t, 16)):
                    toks[k] = "0xffc00001" if t == "0x7fc00000" else "0x7fc00000"
                    changed = True
            out.append(c.replace(cols, row, "out", toks) if changed else row)
        return out
    return mk


def _number_for_nan_mk(c):
    def mk(_h, cols, rows):
        out = []
        for row in rows:
            v = fx.split_row(cols, row)
            toks = ["0x3f800000" if verify._is_nan32(int(t, 16)) else t for t in v["out"]]
            out.append(c.replace(cols, row, "out", toks) if toks != v["out"] else row)
        return out
    return mk


def _scaled_mk(c, size_n):
    scale = 1.0 / size_n
    def mk(_h, cols, rows):
        out = []
        for row in rows:
            v = fx.split_row(cols, row)
            toks = [fx.tok_f32(M.bits(M.mul32(M.value(int(t, 16)), scale))) for t in v["out"]]
            out.append(c.replace(cols, row, "out", toks))
        return out
    return mk


def fft_controls(c):
    _verify_dyerr_matches_fraction(c)
    for t in ("F072", "F303"):
        rel = f"math/fft-{t}.vec"
        size_n = FFT_SIZE[t]
        _h, cols, rows = c.load(rel)
        nans = _nan_mask(rows, cols)
        if not nans:
            raise SystemExit(f"controls_fft.py: {rel} has no NaN output")

        c.run(f"fft {t}: another NaN payload on nan_any values (allowed)", rel, True, _other_nan_mk(c))
        c.run(f"fft {t}: 1.0 where expected is NaN", rel, False, _number_for_nan_mk(c), min_failures=nans)
        c.run(f"fft {t}: missing sign flip for dir=0", rel, False,
              _make(c, size_n, lambda vec, d, n: M.fft_model(
                  vec, d, c.sin_table, size_n=n, order="f072" if t == "F072" else "written", no_dir_flip=True)))
        c.run(f"fft {t}: 1/N scaling applied inside fft", rel, False, _scaled_mk(c, size_n))

        if t == "F072":
            c.run("fft F072: independent compiled-order model (corrected rev_nibble)", rel, True,
                  _make(c, size_n, lambda vec, d, n: M.fft_model(vec, d, c.sin_table, size_n=n, order="f072")))

            def one_ulp(_h, cls, rs):
                out = list(rs)
                for i, r in enumerate(rs):
                    v = fx.split_row(cls, r)
                    if v["class"] == "random":
                        toks = list(v["out"])
                        toks[3] = fx.tok_f32(int(toks[3], 16) ^ 1)
                        out[i] = c.replace(cls, r, "out", toks)
                        break
                return out

            c.run("fft F072: one ulp flipped in one output value", rel, False, one_ulp)
            c.run("fft F072: written source order instead of F072 compiled order", rel, False,
                  _make(c, size_n, lambda vec, d, n: M.fft_model(vec, d, c.sin_table, size_n=n, order="written")))
            c.run("fft F072: defective rev_nibble table (0x3,0xB,0x5,0xD)", rel, False,
                  _make(c, size_n, lambda vec, d, n: M.fft_model(
                      vec, d, c.sin_table, size_n=n,
                      rev_fn=lambda x, b: M.reverse_bits_table(x, b, M.REV_NIBBLE_DEFECTIVE),
                      order="f072")))
            im_h = ArmImage(os.path.join(c.build, "arm-F072", "H.elf"), "F072")

            def run_shipped_h(vec, d, n):
                im_h.scratch_reset()
                nbytes = 8 * n
                buf = im_h.alloc(struct.pack(f"<{2 * n}I", *vec), align=8)
                im_h.call("fft", iargs=(buf, d), writable=[(buf, nbytes)], must_write=[(buf, nbytes)])
                return list(struct.unpack(f"<{2 * n}I", im_h.read(buf, nbytes)))

            c.run("fft F072: shipped defective H.elf binary under Unicorn", rel, False,
                  _make(c, size_n, run_shipped_h))
        else:
            c.run("fft F303: written unfused order (no contraction)", rel, True,
                  _make(c, size_n, lambda vec, d, n: M.fft_model(vec, d, c.sin_table, size_n=n, order="written")))
            c.run("fft F303: F303 fused multiply-add model", rel, True,
                  _make(c, size_n, lambda vec, d, n: M.fft_model(vec, d, c.sin_table, size_n=n, order="f303")))

            def nearest_exact_mk(_h, cls, rs):
                out = []
                for r in rs:
                    v = fx.split_row(cls, r)
                    toks = [fx.tok_f32(M.bits(M.f32(verify._f64_value(v["exact"][k]))))
                            if v["rule"][k] == "bound" else v["out"][k]
                            for k in range(2 * size_n)]
                    out.append(c.replace(cls, r, "out", toks))
                return out

            c.run("fft F303: binary32 nearest exact DFT", rel, True, nearest_exact_mk)

            bound_count = sum(v["rule"].count("bound") for v in (fx.split_row(cols, r) for r in rows))

            def _fast_f32_above(ex, tol):
                q = Fraction(ex) + Fraction(tol)
                if q == 0:
                    return 1
                b = M._bits_fast(M._f32_fast(float(q)))
                for _ in range(4):
                    x = M._val_fast(b)
                    if math.isinf(x) or Fraction(x) > q:
                        return b
                    if b == 0x80000000:
                        b = 1
                    elif b & 0x80000000:
                        b -= 1
                    else:
                        b += 1
                return cc.f32_above(q)

            def outside_tol_mk(_h, cls, rs):
                out = []
                for r in rs:
                    v = fx.split_row(cls, r)
                    toks = [fx.tok_f32(_fast_f32_above(verify._f64_value(v["exact"][k]),
                                                       verify._f64_value(v["tol"][k])))
                            if v["rule"][k] == "bound" else v["out"][k]
                            for k in range(2 * size_n)]
                    out.append(c.replace(cls, r, "out", toks))
                return out

            c.run("fft F303: first binary32 above exact+tol (every bound value)", rel, False,
                  outside_tol_mk, min_failures=bound_count)
            c.run("fft F303: defective rev_nibble table instead of RBIT", rel, False,
                  _make(c, size_n, lambda vec, d, n: M.fft_model(
                      vec, d, c.sin_table, size_n=n,
                      rev_fn=lambda x, b: M.reverse_bits_table(x, b, M.REV_NIBBLE_DEFECTIVE),
                      order="written")))

            # Negative control on rule="exact" values in F303 (Inf/unbounded outputs).
            exact_count = sum(
                sum(1 for rk, ok in zip(v["rule"], v["out"]) if rk == "exact" and ok != "0x3f800000")
                for v in (fx.split_row(cols, r) for r in rows)
            )
            if not exact_count:
                raise SystemExit("controls_fft.py: fft F303 has no exact rule values to mutate")

            def exact_to_one(_h, cls, rs):
                out = []
                for r in rs:
                    v = fx.split_row(cls, r)
                    toks = ["0x3f800000" if rk == "exact" and ok != "0x3f800000" else ok
                            for rk, ok in zip(v["rule"], v["out"])]
                    out.append(c.replace(cls, r, "out", toks) if toks != v["out"] else r)
                return out

            c.run("fft F303: 1.0 where rule is exact (Inf/unbounded)", rel, False,
                  exact_to_one, min_failures=exact_count)

    _fft_rule_controls(c)


def _fft_rule_controls(c):
    """Negative controls for verify.fft_rule_problem: malformed rules/dirs must fail."""
    h0, c0, r0 = c.load("math/fft-F072.vec")
    h3, c3, r3 = c.load("math/fft-F303.vec")

    def check_rejects(name, header, cols, mutated):
        fails = verify.judge(header, cols, mutated, mutated)
        ok = len(fails) >= 1 and all("malformed fixture row" in msg for _idx, msg in fails)
        got = f"rejected ({len(fails)} rows)" if ok else f"accepted or unexpected ({fails[:2]})"
        c.results.append((ok, name, "reject", got))

    bad_dir = list(r0)
    bad_dir[0] = c.replace(c0, r0[0], "dir", "2")
    check_rejects("fft F072 rule check: invalid dir=2 rejected", h0, c0, bad_dir)

    bad_rule_f072 = list(r0)
    v0 = fx.split_row(c0, r0[0])
    bad_rule_f072[0] = c.replace(c0, r0[0], "rule", ["bound"] + v0["rule"][1:])
    check_rejects("fft F072 rule check: rule=bound rejected on F072", h0, c0, bad_rule_f072)

    bad_nan_f072 = list(r0)
    bad_nan_f072[0] = c.replace(c0, r0[0], "rule", ["nan_any"] + v0["rule"][1:])
    check_rejects("fft F072 rule check: rule=nan_any on finite output rejected", h0, c0, bad_nan_f072)

    for idx, row in enumerate(r0):
        v = fx.split_row(c0, row)
        if "nan_any" in v["rule"]:
            k = v["rule"].index("nan_any")
            bad_exact_nan = list(r0)
            bad_rules = list(v["rule"])
            bad_rules[k] = "exact"
            bad_exact_nan[idx] = c.replace(c0, row, "rule", bad_rules)
            check_rejects("fft F072 rule check: rule=exact on NaN output rejected", h0, c0, bad_exact_nan)
            break

    v3_b = fx.split_row(c3, r3[0])
    mix_f303 = list(r3)
    mix_f303[0] = c.replace(c3, r3[0], "rule", ["exact"] + v3_b["rule"][1:])
    mix_f303[0] = c.replace(c3, mix_f303[0], "exact", [fx.tok_f64(0.0)] + v3_b["exact"][1:])
    mix_f303[0] = c.replace(c3, mix_f303[0], "tol", [fx.tok_f64(0.0)] + v3_b["tol"][1:])
    check_rejects("fft F303 rule check: mixed exact and bound in one row rejected", h3, c3, mix_f303)

    bad_zero_tol = list(r3)
    bad_zero_tol[0] = c.replace(c3, r3[0], "tol", [fx.tok_f64(0.0)] + v3_b["tol"][1:])
    check_rejects("fft F303 rule check: rule=bound with tol=0 rejected", h3, c3, bad_zero_tol)

    bad_want_bound = list(r3)
    q = Fraction(verify._f64_value(v3_b["exact"][0])) + Fraction(verify._f64_value(v3_b["tol"][0]))
    bad_want_bound[0] = c.replace(c3, r3[0], "out", [fx.tok_f32(cc.f32_above(q))] + v3_b["out"][1:])
    check_rejects("fft F303 rule check: expected value outside its own bound rejected", h3, c3, bad_want_bound)

    for idx, row in enumerate(r3):
        v = fx.split_row(c3, row)
        if v["rule"][0] == "exact":
            bad_tol = list(r3)
            bad_tol[idx] = c.replace(c3, row, "tol", [fx.tok_f64(1.0)] + v["tol"][1:])
            check_rejects("fft F303 rule check: nonzero tol on rule=exact rejected", h3, c3, bad_tol)
            break
