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
