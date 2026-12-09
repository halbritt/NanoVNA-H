"""Positive and negative controls for the fixtures and their acceptance checks.

    controls.py --build BUILD_DIR --fixtures rust/fixtures

A positive control is a correct implementation written independently of the
C binaries (py/models.py, from the C source semantics); the judge in
verify.py must accept it.  A negative control is a deliberate mutation of
such an implementation (or of a fixture's expected values) that the judge
must reject.  The run fails if any control behaves otherwise.  The judge is
the same code a Rust candidate file is checked with.
"""

import argparse
import copy
import functools
import os
import shutil
import struct
import subprocess
import sys
from fractions import Fraction

HERE = os.path.dirname(os.path.abspath(__file__))
sys.path.insert(0, HERE)
sys.path.insert(0, os.path.join(os.path.dirname(HERE), "arm"))

import controls_cal    # noqa: E402
import controls_fft    # noqa: E402
import fixture as fx   # noqa: E402
import models          # noqa: E402
import refmath         # noqa: E402
import verify          # noqa: E402

M32 = 0xFFFFFFFF


class Controls:
    def __init__(self, fixtures, build):
        self.root = fixtures
        self.build = build
        self.results = []
        self.sin_table = models.read_sin_table(os.path.join(build, "src", "vna_math.c"))

    def load(self, rel):
        header, columns, rows = fx.parse(os.path.join(self.root, rel))
        return header, columns, rows

    def run(self, name, rel, expect_pass, make_rows, min_failures=1):
        header, columns, rows = self.load(rel)
        cand = make_rows(header, columns, copy.deepcopy(rows))
        fails = verify.judge(header, columns, rows, cand)
        passed = not fails
        ok = passed if expect_pass else len(fails) >= min_failures
        self.results.append((ok, name, "pass" if expect_pass else "fail",
                             "pass" if passed else f"fail ({len(fails)} values)"))

    # -- helpers --------------------------------------------------------------
    @staticmethod
    def replace(columns, row, name, tokens):
        """Return row with column `name` replaced by tokens (list or str)."""
        out, i = [], 0
        vals = fx.split_row(columns, row)
        for col, _typ in columns:
            v = vals[col]
            n = len(v) if isinstance(v, list) else 1
            if col == name:
                out += tokens if isinstance(tokens, list) else [tokens]
            else:
                out += row[i:i + n]
            i += n
        return out

    def map_rows(self, columns, rows, column, fn, where=lambda vals: True):
        out = []
        for row in rows:
            vals = fx.split_row(columns, row)
            out.append(self.replace(columns, row, column, fn(vals)) if where(vals) else row)
        return out


def checksum_controls(c):
    rel = "storage/checksum.vec"

    def model(step):
        def make(_h, cols, rows):
            def fn(v):
                data = b"" if v["data"] == "-" else bytes.fromhex(v["data"])
                return fx.tok_x32(step(int(v["init"], 16), data, int(v["len"])))
            return c.map_rows(cols, rows, "checksum", fn)
        return make

    def big_endian(value, data, n):
        for i in range((n + 3) // 4):
            word = int.from_bytes(data[4 * i:4 * i + 4], "big")
            value = ((((value << 1) | (value >> 31)) & M32) + word) & M32
        return value

    def rotate_right(value, data, n):
        for i in range((n + 3) // 4):
            word = int.from_bytes(data[4 * i:4 * i + 4], "little")
            value = ((((value >> 1) | (value << 31)) & M32) + word) & M32
        return value

    def zero_tail(value, data, n):
        return models.checksum_step(value, data[:n] + b"\0" * (len(data) - n), n)

    c.run("checksum: independent model", rel, True, model(models.checksum_step))
    c.run("checksum: big-endian words", rel, False, model(big_endian))
    c.run("checksum: rotate right instead of left", rel, False, model(rotate_right))
    c.run("checksum: bytes after len read as zero", rel, False, model(zero_tail))


def accumulate_controls(c):
    for t in ("F072", "F303"):
        rel = f"dsp/accumulate-{t}.vec"
        # The F303 table of an offset outside FUSED_OFFSETS equals the
        # unfused one; the table model gives the right table for both.
        @functools.lru_cache(maxsize=None)
        def table_of(off, t=t):
            return tuple(models.dsp_table(off, c.sin_table, fused=(t == "F303")))

        def blocks_of(v):
            s = [int(x) for x in v["samples"]]
            return [s[96 * k:96 * (k + 1)] for k in range(int(v["nblocks"]))]

        def make(acc_fn, mutate_blocks=None, mutate_table=None, t=t):
            def mk(_h, cols, rows):
                def fn(v):
                    tbl = list(table_of(int(v["offset"])))
                    blocks = blocks_of(v)
                    if mutate_blocks:
                        blocks = [mutate_blocks(b) for b in blocks]
                    if mutate_table:
                        tbl = mutate_table(tbl)
                    acc = acc_fn(tbl, blocks, int(v["repeat"]))
                    return [fx.tok_f32(models.bits(a)) for a in acc] if t == "F072" else [str(a) for a in acc]
                return c.map_rows(cols, rows, "acc", fn)
            return mk

        model = models.accumulate_f072 if t == "F072" else models.accumulate_f303
        swap_ch = lambda b: [b[i ^ 1] for i in range(len(b))]                   # noqa: E731
        swap_sc = lambda tb: [tb[i ^ 1] for i in range(len(tb))]                 # noqa: E731
        c.run(f"accumulate {t}: independent model", rel, True, make(model))
        c.run(f"accumulate {t}: ref/smp channels swapped", rel, False, make(model, mutate_blocks=swap_ch))
        c.run(f"accumulate {t}: sin/cos table columns swapped", rel, False, make(model, mutate_table=swap_sc))
        if t == "F072":
            def saturating(tbl, blocks, repeat):
                acc = [0.0] * 4
                for _ in range(repeat):
                    for blk in blocks:
                        sums = [0, 0, 0, 0]
                        for i in range(0, 96, 2):
                            ref, smp, s, co = blk[i], blk[i + 1], tbl[i], tbl[i + 1]
                            for k, p in enumerate((smp * s, smp * co, ref * s, ref * co)):
                                sums[k] = max(-2**31, min(2**31 - 1, sums[k] + models.tdiv(p, 16)))
                        acc = [models.f32(a + models.f32(float(x))) for a, x in zip(acc, sums)]
                return acc

            def floor_div(tbl, blocks, repeat):
                acc = [0.0] * 4
                for _ in range(repeat):
                    for blk in blocks:
                        sums = [0, 0, 0, 0]
                        for i in range(0, 96, 2):
                            ref, smp, s, co = blk[i], blk[i + 1], tbl[i], tbl[i + 1]
                            for k, p in enumerate((smp * s, smp * co, ref * s, ref * co)):
                                sums[k] = models.wrap32(sums[k] + (p >> 4))
                        acc = [models.f32(a + models.f32(float(x))) for a, x in zip(acc, sums)]
                return acc

            def one_ulp(tbl, blocks, repeat, state={"n": 0}):
                acc = models.accumulate_f072(tbl, blocks, repeat)
                state["n"] += 1
                if state["n"] == 7:                    # one accumulator of one row
                    acc[2] = models.value(models.bits(acc[2]) + 1)
                return acc

            c.run("accumulate F072: saturating int32 sums instead of wrapping", rel, False, make(saturating))
            c.run("accumulate F072: >>4 (floor) instead of /16 (truncation)", rel, False, make(floor_div))
            c.run("accumulate F072: one ulp in one accumulator", rel, False, make(one_ulp))
        else:
            def scaled(tbl, blocks, repeat):
                acc = [0, 0, 0, 0]
                for _ in range(repeat):
                    for blk in blocks:
                        for i in range(0, 96, 2):
                            ref, smp, s, co = blk[i], blk[i + 1], tbl[i], tbl[i + 1]
                            for k, p in enumerate((smp * s, smp * co, ref * s, ref * co)):
                                acc[k] += models.tdiv(p, 16)
                return acc
            c.run("accumulate F303: F072 scaling (/16) applied", rel, False, make(scaled))


def table_controls(c):
    for t in ("F072", "F303"):
        rel = f"dsp/table-{t}.vec"

        def make(fused_flag, divide=False):
            def mk(_h, cols, rows):
                def fn(v):
                    off = int(v["offset"])
                    if divide:
                        # step = offset / 192000.0f, correctly rounded division
                        step = models.f32(models.int_to_f32(off) / 192000.0)
                        w = models.f32(step * 0.5)
                        out = []
                        for _ in range(48):
                            s, co = models.sincosf(w, c.sin_table, fused_flag)
                            out += [int(models.f32(s * 32700.0)), int(models.f32(co * 32700.0))]
                            w = models.f32(w + step)
                        return [str(x) for x in out]
                    return [str(x) for x in models.dsp_table(off, c.sin_table, fused_flag)]
                return c.map_rows(cols, rows, "table", fn)
            return mk
        c.run(f"table {t}: model of the F072 compiled order (folded reciprocal, unfused)", rel, True, make(False))
        c.run(f"table {t}: fused interpolation (as the F303 image)", rel, False, make(True))
        c.run(f"table {t}: written order (true division)", rel, False, make(False, divide=True))


def offset_by(c, units, bound_units):
    """Candidate: exact + units*u*|Gamma| on gamma[0], exact on gamma[1],
    both rounded to binary32, for every rule-bound row."""
    def mk(_h, cols, rows):
        out = []
        for row in rows:
            v = fx.split_row(cols, row)
            tol = verify._f64_value(v["tol"])
            if v["rule"] != "bound" or tol == 0.0:
                out.append(row)
                continue
            if v["class"] == "extreme":
                mag = (tol - refmath.GAMMA_EXTENDED_ABS) / refmath.GAMMA_BOUND_UNITS_EXTENDED / refmath.U
            else:
                mag = tol / bound_units / refmath.U
            e0, e1 = (verify._f64_value(x) for x in v["exact"])
            g = [models.f32(e0 + units * refmath.U * mag), models.f32(e1)]
            out.append(c.replace(cols, row, "gamma", [fx.tok_f32(models.bits(x)) for x in g]))
        return out
    return mk


def bound_rows(c, rel):
    _h, columns, rows = c.load(rel)
    n = 0
    for r in rows:
        v = fx.split_row(columns, r)
        n += v["rule"] == "bound" and verify._f64_value(v["tol"]) > 0.0
    return n


def gamma_f072_controls(c):
    rel = "dsp/gamma-F072.vec"
    def make(fn_gamma, where=lambda v: True):
        def mk(_h, cols, rows):
            def fn(v):
                acc = [models.value(int(x, 16)) for x in v["acc"]]
                return [fx.tok_f32(models.bits(g)) for g in fn_gamma(*acc)]
            return c.map_rows(cols, rows, "gamma", fn, where)
        return mk

    def divide(ss, sc, rs, rc):
        f32 = models.f32
        rr = f32(f32(rs * rs) + f32(rc * rc))
        if rr <= 0.0 or models._isnan_bits(rr) or models._isinf_bits(rr):
            return 0.0, 0.0
        return (f32(f32(f32(sc * rc) + f32(ss * rs)) / rr), f32(f32(f32(ss * rc) - f32(sc * rs)) / rr))

    def swap(*acc):
        g0, g1 = models.gamma_f072(*acc)
        return g1, g0

    def neg_zero(ss, sc, rs, rc):
        if rs == 0 and rc == 0:
            return -0.0, 0.0
        return models.gamma_f072(ss, sc, rs, rc)

    def one_ulp_one_row(_h, cols, rows):
        out = list(rows)
        for i, row in enumerate(rows):
            v = fx.split_row(cols, row)
            if v["class"] == "stratified":
                g = list(v["gamma"])
                g[1] = fx.tok_f32(int(g[1], 16) + 1)
                out[i] = c.replace(cols, row, "gamma", g)
                break
        return out

    def nan_payload(_h, cols, rows):
        out = list(rows)
        for i, row in enumerate(rows):
            v = fx.split_row(cols, row)
            g = [int(x, 16) for x in v["gamma"]]
            if v["rule"] == "nan_any" and verify._is_nan32(g[0]):
                g[0] ^= 0x80000001 if g[0] & 0x7FFFFE else 0x80000002
                out[i] = c.replace(cols, row, "gamma", [fx.tok_f32(x) for x in g])
        return out

    def nan_to_number(_h, cols, rows):
        out = list(rows)
        for i, row in enumerate(rows):
            v = fx.split_row(cols, row)
            g = [int(x, 16) for x in v["gamma"]]
            if v["rule"] == "nan_any" and verify._is_nan32(g[0]):
                out[i] = c.replace(cols, row, "gamma", [fx.tok_f32(0), v["gamma"][1]])
                break
        return out

    c.run("gamma F072: model of the F072 compiled order (equals the image)", rel, True, make(models.gamma_f072))
    c.run("gamma F072: one ulp added to one result", rel, False, one_ulp_one_row)
    c.run("gamma F072: division by rr instead of the reciprocal", rel, False, make(divide))
    c.run("gamma F072: components swapped", rel, False, make(swap))
    c.run("gamma F072: -0.0 for a zero reference", rel, False, make(neg_zero))
    c.run("gamma F072: other NaN payload and sign out of domain (allowed)", rel, True, nan_payload)
    c.run("gamma F072: a number where the image gives NaN", rel, False, nan_to_number)


def gamma_f303_controls(c):
    rel = "dsp/gamma-F303.vec"
    B = refmath.GAMMA_BOUND_UNITS

    def make(fn_gamma):
        def mk(_h, cols, rows):
            def fn(v):
                acc = [int(x) for x in v["acc"]]
                return [fx.tok_f32(models.bits(g)) for g in fn_gamma(*acc)]
            return c.map_rows(cols, rows, "gamma", fn)
        return mk

    def swap(ss, sc, rs, rc):
        g0, g1 = models.gamma_f303_unfused(ss, sc, rs, rc)
        return g1, g0

    def conj(ss, sc, rs, rc):
        g0, g1 = models.gamma_f303_unfused(ss, sc, rs, rc)
        return g0, -g1

    def truncate19(ss, sc, rs, rc):
        g = models.gamma_f303_unfused(ss, sc, rs, rc)
        return tuple(models.value(models.bits(x) & ~0xF) for x in g)

    def neg_zero(ss, sc, rs, rc):
        if rs == 0 and rc == 0:
            return -0.0, 0.0
        return models.gamma_f303_unfused(ss, sc, rs, rc)

    def int32_acc(ss, sc, rs, rc):
        return models.gamma_f303_unfused(*(models.wrap32(x) for x in (ss, sc, rs, rc)))

    n = bound_rows(c, rel)
    c.run("gamma F303: production image results (recorded)", rel, True, lambda _h, _c, rows: rows)
    c.run("gamma F303: model without contraction", rel, True, make(models.gamma_f303_unfused))
    c.run("gamma F303: model with fused multiply-add", rel, True, make(models.gamma_f303_fused))
    c.run("gamma F303: exact + 9u|G| on gamma[0] (inside B=10.001)", rel, True, offset_by(c, 9.0, B))
    c.run("gamma F303: exact + 12.5u|G| on gamma[0] (outside, every row)", rel, False, offset_by(c, 12.5, B),
          min_failures=n)
    c.run("gamma F303: components swapped", rel, False, make(swap))
    c.run("gamma F303: conjugated", rel, False, make(conj))
    c.run("gamma F303: last 4 mantissa bits cleared", rel, False, make(truncate19))
    c.run("gamma F303: -0.0 for a zero reference", rel, False, make(neg_zero))
    c.run("gamma F303: accumulators truncated to int32", rel, False, make(int32_acc))


def sincos_controls(c):
    import math
    for t in ("F072", "F303"):
        rel = f"math/sincos-{t}.vec"

        def make(fn, swap=False):
            def mk(_h, cols, rows):
                out = []
                for row in rows:
                    v = fx.split_row(cols, row)
                    if v["rule"] == "nan_any":
                        out.append(row)
                        continue
                    s_, co = fn(models.value(int(v["angle"], 16)))
                    if swap:
                        s_, co = co, s_
                    row = c.replace(cols, row, "sin", fx.tok_f32(models.bits(s_)))
                    out.append(c.replace(cols, row, "cos", fx.tok_f32(models.bits(co))))
                return out
            return mk

        def libm(a):
            return models.f32(math.sin(2 * math.pi * a)), models.f32(math.cos(2 * math.pi * a))

        def ood_changed(_h, cols, rows):
            out = list(rows)
            for i, row in enumerate(rows):
                v = fx.split_row(cols, row)
                if v["rule"] == "nan_any" and not verify._is_nan32(int(v["sin"], 16)):
                    out[i] = c.replace(cols, row, "sin", fx.tok_f32(int(v["sin"], 16) ^ 1))
                    break
            return out

        c.run(f"sincos {t}: model of the F072 compiled order (unfused)", rel, True,
              make(lambda a: models.sincosf(a, c.sin_table, False)))
        c.run(f"sincos {t}: fused interpolation (as the F303 image)", rel, t == "F303",
              make(lambda a: models.sincosf(a, c.sin_table, True)))
        c.run(f"sincos {t}: accurate sin/cos instead of the table interpolation", rel, False, make(libm))
        c.run(f"sincos {t}: sin and cos swapped", rel, False,
              make(lambda a: models.sincosf(a, c.sin_table, False), swap=True))
        c.run(f"sincos {t}: out-of-domain result changed by one bit", rel, False, ood_changed)
        if t == "F303":
            sincos_contract_controls(c, rel)


def sincos_contract_controls(c, rel):
    """F303 rows outside the domain where COMPAT.md compares H4.elf take the
    F072 libgcc conversions as their oracle (oracle contract)."""
    def rule_on(oracles, fused, conv):
        def mk(_h, cols, rows):
            out = []
            for row in rows:
                v = fx.split_row(cols, row)
                if v["oracle"] in oracles:
                    s_, co = models.sincosf_any(int(v["angle"], 16), c.sin_table, fused, conv)
                    row = c.replace(cols, row, "sin", fx.tok_f32(models.bits(s_)))
                    row = c.replace(cols, row, "cos", fx.tok_f32(models.bits(co)))
                out.append(row)
            return out
        return mk

    # The port's rule: the F072 conversions on every row; contraction must not matter.
    c.run("sincos F303: the F072 conversions on every row, unfused (the port's rule)", rel, True,
          rule_on(("exact", "image", "contract"), False, "f072"))
    c.run("sincos F303: the F072 conversions on every row, fused", rel, True,
          rule_on(("exact", "image", "contract"), True, "f072"))
    # The shipped H4 image's own conversion (VCVT clamps a negative table index
    # to 0): every output where it differs from the contract must fail.
    header, cols, rows = c.load(rel)
    differing = 0
    for row in rows:
        v = fx.split_row(cols, row)
        if v["oracle"] == "contract":
            got = models.sincosf_any(int(v["angle"], 16), c.sin_table, True, "vcvt")
            want = (models.value(int(v["sin"], 16)), models.value(int(v["cos"], 16)))
            differing += sum(not models.same_nan_any(g, w) for g, w in zip(got, want))
    if differing == 0:
        raise SystemExit("controls.py: no contract row of sincos F303 tells the two conversions apart")
    c.run("sincos F303: the H4 image's VCVT result on the contract rows", rel, False,
          rule_on(("contract",), True, "vcvt"), min_failures=differing)
    # The judge checks the fixture's marking against the angle, both ways:
    # exactly the re-marked rows must be rejected.
    for was, now in (("contract", "image"), ("image", "contract")):
        marked = {i for i, row in enumerate(rows) if fx.split_row(cols, row)["oracle"] == was}
        bad = c.map_rows(cols, copy.deepcopy(rows), "oracle", lambda v, now=now: now,
                         where=lambda v, was=was: v["oracle"] == was)
        fails = verify.judge(header, cols, bad, bad)
        ok = (bool(marked) and {i for i, _m in fails} == marked
              and all("malformed fixture row" in m for _i, m in fails))
        c.results.append((ok, f"sincos F303: a fixture marking its {was} rows as {now} is rejected", "fail",
                          f"fail ({len(fails)} rows)" if fails else "pass"))


def layout_controls(c):
    for t in ("F072", "F303"):
        rel = f"storage/layout-{t}.vec"

        def shift(_h, cols, rows):
            out = list(rows)
            for i, row in enumerate(rows):
                if row[0] == "properties_t._cal_data":
                    out[i] = [row[0], str(int(row[1]) + 4), row[2]]
            return out
        c.run(f"layout {t}: properties_t._cal_data moved by 4 bytes", rel, False, shift)


def device_controls(c):
    rel = "storage/device-F072.vec"
    with open(os.path.join(c.root, "device", "F072", "storage-area.bin"), "rb") as fh:
        area = bytearray(fh.read())
    _h, ccols, crows = c.load("storage/constants-F072.vec")
    const = {r[0]: int(r[1], 16) for r in crows}
    magic_of = {"properties_t": const["PROPERTIES_MAGIC"], "config_t": const["CONFIG_MAGIC"]}
    base = const["SAVE_PROP_CONFIG_ADDR"]

    def recompute(image):
        def mk(_h, cols, rows):
            out = []
            for row in rows:
                v = fx.split_row(cols, row)
                start = int(v["address"], 16) - base
                size = int(v["size"])
                blob = bytes(image[start:start + size])
                ck = models.checksum_step(0, blob, size - 4)
                span = const["SAVE_PROP_CONFIG_SIZE"] if v["struct"] == "properties_t" else const["SAVE_CONFIG_SIZE"]
                full = image[start:start + span]
                magic = struct.unpack_from("<I", blob, 0)[0]
                stored = struct.unpack_from("<I", blob, size - 4)[0]
                state = "erased" if full == b"\xff" * len(full) else (
                    "valid" if magic == magic_of[v["struct"]] and stored == ck else "invalid")
                row = c.replace(cols, row, "computed_checksum", fx.tok_x32(ck))
                out.append(c.replace(cols, row, "state", state))
            return out
        return mk

    c.run("device F072: independent parse of the storage area", rel, True, recompute(area))
    flipped = bytearray(area)
    flipped[0x100] ^= 0x01                      # one bit inside slot 0's cal data
    c.run("device F072: one bit flipped in slot 0", rel, False, recompute(flipped))

    # Field decode: read each field at the offset and size the row states.
    frel = "storage/device-F072-fields.vec"

    def decode(shift_field=None, shift=0):
        def mk(_h, cols, rows):
            out = []
            for row in rows:
                v = fx.split_row(cols, row)
                start = 0 if v["region"] == "slot0" else const["SAVE_CONFIG_ADDR"] - base
                off = int(v["offset"]) + (shift if v["field"] == shift_field else 0)
                raw = bytes(area[start + off:start + off + int(v["size"])])
                is_f32 = v["stored"].startswith("0x")
                tok = fx.tok_f32(struct.unpack("<I", raw)[0]) if is_f32 else str(int.from_bytes(raw, "little"))
                out.append(c.replace(cols, row, "stored", tok))
            return out
        return mk

    c.run("device F072 fields: independent decode at the stated offsets", frel, True, decode())
    c.run("device F072 fields: _sweep_points read 2 bytes early (_mode)", frel, False,
          decode("_sweep_points", -2))
    console_data_controls(c)


def nearest_f32_by_neighbours(text):
    """The binary32 nearest to a decimal, found without models.frac_to_f32 or
    strtof: the binary32 rounding of the binary64 parse and its two
    neighbours, compared exactly (ties to the even pattern)."""
    q = Fraction(text)
    if q == 0:
        return 0x80000000 if text.startswith("-") else 0
    b = models.bits(models.f32(float(text)))
    return min((b - 1, b, b + 1), key=lambda x: (abs(Fraction(models.value(x)) - q), x & 1))


def console_data_controls(c):
    rel = "device/F072/console-data.vec"
    _h, cols, rows0 = c.load(rel)
    by_key = {}
    for row in rows0:
        v = fx.split_row(cols, row)
        by_key[(v["channel"], v["read"], v["index"])] = v
    if len(by_key) != len(rows0):
        raise SystemExit("controls.py: console data rows are not unique by channel, read and index")

    def parse_with(fn, where=lambda v: True, source=lambda v: v):
        def mk(_h, cols, rows):
            out = []
            for row in rows:
                v = fx.split_row(cols, row)
                if where(v):
                    s = source(v)
                    row = c.replace(cols, row, "re", fx.tok_f32(fn(s["re_text"])))
                    row = c.replace(cols, row, "im", fx.tok_f32(fn(s["im_text"])))
                out.append(row)
            return out
        return mk

    def toward_zero(text):
        d = float(text)
        b = models.bits(models.f32(d))
        return b - 1 if abs(models.value(b)) > abs(d) else b

    def one_ulp(_h, cols, rows):
        rows[37] = c.replace(cols, rows[37], "re", fx.tok_f32(int(fx.split_row(cols, rows[37])["re"], 16) + 1))
        return rows

    swapped = lambda v: by_key[(str(1 - int(v["channel"])), v["read"], v["index"])]   # noqa: E731
    first = lambda v: by_key[(v["channel"], "0", v["index"])]                          # noqa: E731

    def values_differing(source, where=lambda v: True):
        """The judge reports each differing output value: count them."""
        return sum((v["re"] != source(v)["re"]) + (v["im"] != source(v)["im"])
                   for v in by_key.values() if where(v))
    differ_swapped = values_differing(swapped)
    differ_reads = values_differing(first, lambda v: v["read"] == "1")
    if not differ_swapped or not differ_reads:
        raise SystemExit("controls.py: console data channels or reads are equal; a control tells nothing")
    c.run("console data F072: independent nearest-binary32 parse", rel, True,
          parse_with(nearest_f32_by_neighbours))
    c.run("console data F072: one ulp added to one value", rel, False, one_ulp)
    c.run("console data F072: rounded toward zero", rel, False, parse_with(toward_zero), min_failures=100)
    c.run("console data F072: S11 and S21 values swapped", rel, False,
          parse_with(nearest_f32_by_neighbours, source=swapped), min_failures=differ_swapped)
    c.run("console data F072: the first read used for both reads", rel, False,
          parse_with(nearest_f32_by_neighbours, where=lambda v: v["read"] == "1", source=first),
          min_failures=differ_reads)


def judge_cli_controls(c):
    """verify.py as a command (R12 R1).  A correct candidate passes; every
    malformed candidate and every incomplete command ends with a message and
    a non-zero status (1, or 2 for usage errors), never with a pass or a
    Python traceback."""
    work = os.path.join(c.build, "judge-cli")
    shutil.rmtree(work, ignore_errors=True)
    os.makedirs(work)
    verify_py = os.path.join(HERE, "verify.py")

    def run(name, args, expect):
        p = subprocess.run([sys.executable, "-I", "-B", verify_py] + args, capture_output=True, text=True,
                           timeout=300, check=False)
        out = p.stdout + p.stderr
        clean = "Traceback" not in out and "verify.py:" in out
        ok = p.returncode == expect and clean
        got = f"exit {p.returncode}" + ("" if clean else " (traceback or no message)")
        c.results.append((ok, name, f"exit {expect}", got))

    def candidate(rel, tag, mutate):
        with open(os.path.join(c.root, rel), encoding="utf-8") as fh:
            lines = fh.read().split("\n")
        text = mutate(lines)
        path = os.path.join(work, f"{tag}.vec")
        with open(path, "w", encoding="utf-8", newline="") as fh:
            fh.write(text)
        return ["--fixture", os.path.join(c.root, rel), "--candidate", path]

    def set_line(n, text):
        def mut(lines):
            lines = list(lines)
            lines[n] = text
            return "\n".join(lines)
        return mut

    def first_row(rel, pred):
        header, columns, rows = c.load(rel)
        for k, row in enumerate(rows):
            vals = fx.split_row(columns, row)
            if pred(vals):
                return columns, k, row
        raise RuntimeError(f"{rel}: no row for this control")

    def set_output(rel, pred, tok):
        columns, k, row = first_row(rel, pred)
        vals = fx.split_row(columns, row)
        new = " ".join(c.replace(columns, row, "gamma", [tok, vals["gamma"][1]]))
        header_lines = 7 + len(c.load(rel)[0].get("note", []))
        return set_line(header_lines + k, new)

    g303, g072 = "dsp/gamma-F303.vec", "dsp/gamma-F072.vec"
    run("judge cli: unchanged copy of gamma-F303 passes", candidate(g303, "same", "\n".join), 0)
    run("judge cli: format line # nanovna-fixture 999", candidate(g303, "fmt", set_line(0, "# nanovna-fixture 999")), 1)
    run("judge cli: subject completely.wrong", candidate(g303, "subj", set_line(1, "# subject: completely.wrong")), 1)
    run("judge cli: target F072 in an F303 candidate", candidate(g303, "tgt", set_line(2, "# target: F072")), 1)
    run("judge cli: columns bogus:str", candidate(g303, "cols", set_line(5, "# columns: bogus:str")), 1)
    run("judge cli: rows header 1", candidate(g303, "rows", set_line(6, "# rows: 1")), 1)

    zero = lambda v: v["rule"] == "zero"                                   # noqa: E731
    zrel = g072 if any(zero(fx.split_row(c.load(g072)[1], r)) for r in c.load(g072)[2]) else g303
    for tag, tok in (("zero_bare", "0"), ("zero_0x0", "0x0"), ("zero_neg", "-0x0")):
        run(f"judge cli: rule zero output {tok!r}", candidate(zrel, tag, set_output(zrel, zero, tok)), 1)

    # a bounded row with a normal, non-zero expected value: the lenient judge
    # of 67baf7f accepted these token forms for it
    bound = lambda v: v["rule"] == "bound" and 0x00800000 <= int(v["gamma"][0], 16) & 0x7FFFFFFF < 0x7F800000  # noqa: E731
    _cols, _k, brow = first_row(g303, bound)
    want = fx.split_row(_cols, brow)["gamma"][0]
    for tag, tok in (("bound_noprefix", want[2:]), ("bound_short", want[:8]),
                     ("bound_upper", "0X" + want[2:].upper()), ("bound_9digits", "0x1" + want[2:]),
                     ("bound_nothex", "not_a_hex")):
        run(f"judge cli: rule bound output {tok!r}", candidate(g303, tag, set_output(g303, bound, tok)), 1)

    nan = lambda v: v["rule"] == "nan_any" and verify._is_nan32(int(v["gamma"][0], 16))   # noqa: E731
    _cols, _k, nrow = first_row(g072, nan)
    ntok = fx.split_row(_cols, nrow)["gamma"][0]
    run(f"judge cli: rule nan_any output {ntok[2:]!r} without 0x",
        candidate(g072, "nan_noprefix", set_output(g072, nan, ntok[2:])), 1)

    run("judge cli: empty candidate file", candidate(g303, "empty", lambda lines: ""), 1)

    def blank_row(lines):
        lines = list(lines)
        lines.insert(10, "   ")
        return "\n".join(lines)
    run("judge cli: whitespace-only line among the rows", candidate(g303, "blank", blank_row), 1)

    fixture = os.path.join(c.root, g303)
    run("judge cli: no arguments", [], 2)
    run("judge cli: --fixture without --candidate", ["--fixture", fixture], 2)
    run("judge cli: --candidate without --fixture", ["--candidate", fixture], 2)
    run("judge cli: --self-check without --fixtures", ["--self-check"], 2)


def main():
    ap = argparse.ArgumentParser()
    ap.add_argument("--build", required=True)
    ap.add_argument("--fixtures", required=True)
    args = ap.parse_args()
    c = Controls(args.fixtures, args.build)
    checksum_controls(c)
    table_controls(c)
    accumulate_controls(c)
    gamma_f072_controls(c)
    gamma_f303_controls(c)
    sincos_controls(c)
    layout_controls(c)
    device_controls(c)
    controls_cal.cal_controls(c)
    controls_fft.fft_controls(c)
    judge_cli_controls(c)
    bad = 0
    for ok, name, expect, got in c.results:
        print(f"{'ok ' if ok else 'BAD'}  expect {expect:<4}  got {got:<22} {name}")
        bad += not ok
    print(f"controls.py: {len(c.results) - bad}/{len(c.results)} controls behaved as designed")
    if bad:
        sys.exit(1)


if __name__ == "__main__":
    main()
