"""FFT fixtures (T02 milestone (b), ruling compat-fft): math.fft on F072 and F303.

On F072, the production image's rev_nibble table (vna_math.c:211) is defective
at nibbles A..D, so it is recorded only in the full generated fixture set as
informational column `image` and is not the oracle.  The oracle is a test-only
ARM C build of a copy of vna_math.c with rev_nibble fixed to {0x5,0xD,0x3,0xB}
at A..D, compiled with exact F072 flags and run under Unicorn (`ArmImage`).
An independent Python model (`models.fft_model(..., order="f072")`) matches it
on every row (`same_nan_any` for NaNs), and exact rational evaluation
(`refmath.fft_err`) bounds every finite value.

The committed fixtures (`rust/fixtures/math/fft-{F072,F303}.vec`) store a
deterministic 36-row subset per target (selected cleanly by `_subset_indices`
from the full 291/547-row sequence seeded by `seed_for("math.fft", target)`,
keeping total size <= 4,000,000 bytes while representing every class, both
directions, rev_nibble A..D indices, compiled-order reassociation, 2^118 large
inputs, 2^120 finite overflow inputs, subnormals, NaN/Inf, and roundtrip).
The full 838-row set stays reproducible via `tests/reference-c/run.sh fft-full`,
and `run.sh check` verifies its SHA-256 digests and byte-identical subset
projection.
"""

import hashlib
import math
import os
import struct

import fixture as fx
import models as M
import refmath as R
from armexec import ArmImage

FFT_SIZE = {"F072": 256, "F303": 512}
NIBBLE_ABCD = frozenset((0xA, 0xB, 0xC, 0xD))
SUBSET_RULE = (
    "deterministic 36-row subset per target from full seed sequence: "
    "impulse/impulse_abcd dir=0 input indices [0,1,2,15,10,11,12,13,173,N-37]; "
    "impulse_inv dir=1 class positions [0,2] (inputs [10,173]); "
    "constant positions [0,1,2]; bin_tone positions [0,2,3,5]; "
    "random positions [0,1,3,4]; all large (4, incl. 2^120 finite overflow); "
    "all subnormal (3); all nonfinite (4); roundtrip_fwd [0] and roundtrip_inv [0]"
)


def _has_nibble_abcd(idx):
    return ((idx & 0xF) in NIBBLE_ABCD) or (((idx >> 4) & 0xF) in NIBBLE_ABCD)


def _run_fft_arm(im, size_n, in_bits, dir_val):
    im.scratch_reset()
    nbytes = 8 * size_n
    buf = im.alloc(struct.pack(f"<{2 * size_n}I", *in_bits), align=8)
    im.call("fft", iargs=(buf, dir_val), writable=[(buf, nbytes)], must_write=[(buf, nbytes)])
    return list(struct.unpack(f"<{2 * size_n}I", im.read(buf, nbytes)))


def _nan32(b):
    return (b & 0x7F800000) == 0x7F800000 and (b & 0x007FFFFF) != 0


def _same_nan_any(a, b):
    return a == b or (_nan32(a) and _nan32(b))


def _within(bits, exact_f64, tol_f64):
    v = M.value(bits)
    return v == v and not math.isinf(v) and abs(R.Fraction(v) - R.Fraction(exact_f64)) <= R.Fraction(tol_f64)


def _rand_f32(rng, lo, hi):
    span = hi - lo
    return M.bits(M.f32(lo + span * (rng.next() / 2.0 ** 64)))


def _tone(size_n, bin_k, amp=1.0, phase=0.0):
    out = []
    for n in range(size_n):
        ang = phase + 2.0 * math.pi * bin_k * n / size_n
        out += [M.bits(M.f32(amp * math.cos(ang))), M.bits(M.f32(amp * math.sin(ang)))]
    return out


def _build_cases(rng, size_n, run_fwd_fn):
    cases = []
    unit_re, unit_im = M.bits(1.0), M.bits(0.5)
    for idx in range(size_n):
        vec = [0] * (2 * size_n)
        vec[2 * idx], vec[2 * idx + 1] = unit_re, unit_im
        cls = "impulse_abcd" if _has_nibble_abcd(idx) else "impulse"
        cases.append((cls, 0, vec))
    for idx in (10, 11, 173, 219):
        vec = [0] * (2 * size_n)
        vec[2 * idx], vec[2 * idx + 1] = M.bits(-0.75), M.bits(1.25)
        cases.append(("impulse_inv", 1, vec))

    cases.append(("constant", 0, [0x80000000 if (i % 3 == 0) else 0 for i in range(2 * size_n)]))
    cases.append(("constant", 0, [M.bits(1.0), 0] * size_n))
    cases.append(("constant", 1, [M.bits(-0.5), M.bits(0.25)] * size_n))
    cases.append(("constant", 0, [M.bits(1.5), M.bits(-1.5)] * size_n))

    for d, k in ((0, 0), (0, 1), (0, 10), (1, 43), (0, size_n // 4), (1, size_n // 2)):
        cases.append(("bin_tone", d, _tone(size_n, k, amp=0.75)))

    for d in (0, 0, 0, 1, 1, 1):
        vec = [_rand_f32(rng, -10.0, 10.0) for _ in range(2 * size_n)]
        cases.append(("random", d, vec))

    for d in (0, 1):
        scale = 2.0 ** 110
        vec = [M.bits(M.f32(((rng.next() / 2.0 ** 64) - 0.5) * scale)) for _ in range(2 * size_n)]
        cases.append(("large", d, vec))
    vec_big = [0] * (2 * size_n)
    vec_big[0], vec_big[1] = M.bits(2.0 ** 118), M.bits(-(2.0 ** 118))
    vec_big[20], vec_big[21] = M.bits(-(2.0 ** 117)), M.bits(2.0 ** 117)
    cases.append(("large", 0, vec_big))
    # Finite inputs overflowing binary32 inside fft (Unbounded("may overflow")
    # in refmath.py) while H4.elf, H-fft.elf, and written order agree bit-for-bit.
    cases.append(("large", 0, [M.bits(2.0 ** 120), 0] * size_n))

    sub_choices = (0x00000001, 0x80000001, 0x00400000, 0x80400000, 0x00000000, 0x80000000)
    for d in (0, 1):
        cases.append(("subnormal", d, [rng.choice(sub_choices) for _ in range(2 * size_n)]))
    vec_sub_mix = [rng.choice((0x00000001, 0x007FFFFF, 0x3F800000, 0)) for _ in range(2 * size_n)]
    cases.append(("subnormal", 0, vec_sub_mix))

    for d, idx, b in ((0, 5, 0x7FC00001), (1, 10, 0xFFA5A5A5), (0, 0, 0x7F800000)):
        vec = [0] * (2 * size_n)
        vec[2 * idx] = b
        cases.append(("nonfinite", d, vec))
    vec_inf_pair = [0] * (2 * size_n)
    vec_inf_pair[0], vec_inf_pair[2] = 0x7F800000, 0xFF800000
    cases.append(("nonfinite", 0, vec_inf_pair))

    rt1 = [_rand_f32(rng, -4.0, 4.0) for _ in range(2 * size_n)]
    cases.append(("roundtrip_fwd", 0, rt1))
    cases.append(("roundtrip_inv", 1, run_fwd_fn(rt1)))
    rt2 = _tone(size_n, 10, amp=0.5)
    rt2[2 * 13] = M.bits(1.25)
    cases.append(("roundtrip_fwd", 0, rt2))
    cases.append(("roundtrip_inv", 1, run_fwd_fn(rt2)))

    return cases


def _subset_indices(cases, size_n):
    """Return sorted row indices of the 36-row committed subset."""
    by_cls = {}
    for i, (cls, _d, _v) in enumerate(cases):
        by_cls.setdefault(cls, []).append(i)
    picked = set([0, 1, 2, 15, 10, 11, 12, 13, 173, size_n - 37])
    picked.update(by_cls["impulse_inv"][k] for k in (0, 2))
    picked.update(by_cls["constant"][k] for k in (0, 1, 2))
    picked.update(by_cls["bin_tone"][k] for k in (0, 2, 3, 5))
    picked.update(by_cls["random"][k] for k in (0, 1, 3, 4))
    picked.update(by_cls["large"])
    picked.update(by_cls["subnormal"])
    picked.update(by_cls["nonfinite"])
    picked.add(by_cls["roundtrip_fwd"][0])
    picked.add(by_cls["roundtrip_inv"][0])
    return sorted(picked)


def _judge_row(t, errs, out_bits, other_bits, fail, where):
    rules, exact, tol = [], [], []
    max_tol = max_err = worst_ratio = 0.0
    if errs is None:
        for k, (ob, xb) in enumerate(zip(out_bits, other_bits)):
            if not _same_nan_any(ob, xb):
                fail(f"{where}[{k}]: {ob:#010x} differs from cross-check {xb:#010x}")
            rules.append("nan_any" if _nan32(ob) else "exact")
            exact.append(0.0)
            tol.append(0.0)
        return rules, exact, tol, 0, 0.0, 0.0, 0.0

    for k, (e, ob, xb) in enumerate(zip(errs, out_bits, other_bits)):
        x, tl = R.exact_and_tol(e)
        if not _within(ob, x, tl):
            fail(f"{where}[{k}]: output {ob:#010x} outside bound tol={tl:.3e}")
        if not _within(xb, x, tl):
            fail(f"{where}[{k}]: cross-check {xb:#010x} outside bound tol={tl:.3e}")
        err_ob = abs(R.Fraction(M.value(ob)) - R.Fraction(x))
        err_xb = abs(R.Fraction(M.value(xb)) - R.Fraction(x))
        max_tol = max(max_tol, tl)
        max_err = max(max_err, float(err_ob), float(err_xb))
        if tl > 0.0:
            worst_ratio = max(worst_ratio, float(err_ob) / tl, float(err_xb) / tl)
        rules.append("exact" if t == "F072" else "bound")
        exact.append(x)
        tol.append(tl)
    return rules, exact, tol, len(out_bits), max_tol, max_err, worst_ratio


def generate(ctx, build_info, seed_for, fail, full_out_dir=None):
    fft_elf = os.path.join(ctx.build, "fft-F072", "H-fft.elf")
    fft_bin = os.path.join(ctx.build, "fft-F072", "H-fft.bin")
    h_bin = os.path.join(ctx.build, "arm-F072", "H.bin")
    im_fft = ArmImage(fft_elf, "F072")
    with open(fft_bin, "rb") as fh:
        fft_img = fh.read()
    with open(h_bin, "rb") as fh:
        h_img = fh.read()
    if im_fft.read(0x08000000, len(fft_img)) != fft_img:
        fail("fft-F072 H-fft.elf load image differs from H-fft.bin")
    diffs = [(i, h_img[i], fft_img[i]) for i in range(max(len(h_img), len(fft_img)))
             if i >= len(h_img) or i >= len(fft_img) or h_img[i] != fft_img[i]]
    if [d[1:] for d in diffs] != [(0x03, 0x05), (0x0B, 0x0D), (0x05, 0x03), (0x0D, 0x0B)] or \
       any(diffs[k][0] != diffs[0][0] + k for k in range(4)):
        fail(f"fft-F072 H-fft.bin differs from H.bin outside the 4-byte rev_nibble fix: {diffs}")
    packed = struct.pack("<129f", *ctx.sin_table)
    if im_fft.elf.symbol_bytes("sin_table_512") != packed:
        fail("fft-F072 H-fft.elf: sin_table_512 differs from pinned source")

    fixtures = []
    full_sets = {}
    for t in ("F072", "F303"):
        size_n = FFT_SIZE[t]
        nvals = 2 * size_n
        seed = seed_for("math.fft", t)
        rng = fx.SplitMix64(seed)
        arm_oracle = im_fft if t == "F072" else ctx.arm["F303"].im
        cases = _build_cases(rng, size_n, lambda vec, arm=arm_oracle, n=size_n: _run_fft_arm(arm, n, vec, 0))
        subset_idx = set(_subset_indices(cases, size_n))

        sub_cols = ["class:str", "dir:u32", f"in:f32[{nvals}]", f"rule:str[{nvals}]",
                    f"exact:f64[{nvals}]", f"tol:f64[{nvals}]", f"out:f32[{nvals}]"]
        full_cols = list(sub_cols) + ([f"image:f32[{nvals}]"] if t == "F072" else [])

        if t == "F072":
            base_notes = [
                f"fft(array, dir) with FFT_SIZE={size_n}; dir=0 forward, dir=1 inverse; unscaled (caller scales at main.c:511)",
                "out: test-only C build of pinned vna_math.c with rev_nibble corrected (0x5,0xD,0x3,0xB at 0xA..0xD), run under Unicorn; not a hardware observation",
                "rule exact: bit for bit against out (and the F072 compiled order model); rule nan_any: any NaN matches",
                "exact, tol (informational on F072): exact rational radix-2 DFT with SIN_TABLE binary32 twiddles and derived Err bound",
            ]
            full_notes = base_notes + ["image (informational): shipped defective H.elf (wrong rev_nibble at nibbles A..D); not the oracle (ruling compat-fft)"]
            sub_notes = base_notes + [
                f"committed subset omits informational image column (shipped defective H.elf, verified separately by controls_fft.py and present in the full {len(cases)}-row set)",
                f"subset rule ({len(subset_idx)} of {len(cases)} rows): {SUBSET_RULE}; full set reproduced by tests/reference-c/run.sh fft-full",
            ]
        else:
            base_notes = [
                f"fft(array, dir) with FFT_SIZE={size_n} (RBIT); dir=0 forward, dir=1 inverse; unscaled",
                "rule bound: finite and |out[k] - exact[k]| <= tol[k]; rule nan_any/exact: nonfinite outputs",
                "exact: exact rational radix-2 DFT with SIN_TABLE binary32 twiddles; tol: derived Err bound (covered for written, F072 reassociated, and F303 fused orders)",
                "out: production F303 image (H4.elf) run under Unicorn; not a hardware observation",
            ]
            full_notes = base_notes
            sub_notes = base_notes + [
                f"subset rule ({len(subset_idx)} of {len(cases)} rows): {SUBSET_RULE}; full set reproduced by tests/reference-c/run.sh fft-full",
            ]

        oracle_name = "test-c+order" if t == "F072" else "exact"
        full_f = fx.Fixture(f"math/fft-{t}.vec", "math.fft", t, oracle_name, seed, full_cols, notes=full_notes)
        sub_f = fx.Fixture(f"math/fft-{t}.vec", "math.fft", t, oracle_name, seed, sub_cols, notes=sub_notes)

        def empty_stats(n):
            s = {"rows": n, "bound_values": 0, "unbounded_values": 0,
                 "max_tol": 0.0, "max_err": 0.0, "worst_bound_ratio": 0.0}
            if t == "F072":
                s["model_equal"] = 0
                s["shipped_image_differs_rows"] = 0
            return s

        full_stats = empty_stats(len(cases))
        sub_stats = empty_stats(len(subset_idx))
        sub_classes = {}

        for idx_row, (cls, d, vec) in enumerate(cases):
            where = f"fft {t} row {idx_row} ({cls} dir={d})"
            out_bits = _run_fft_arm(arm_oracle, size_n, vec, d)
            if t == "F072":
                mod_bits = M.fft_model(vec, d, ctx.sin_table, size_n=size_n, order="f072")
                if any(not _same_nan_any(a, m) for a, m in zip(out_bits, mod_bits)):
                    fail(f"{where}: test-only ARM build differs from F072 compiled-order Python model")
                full_stats["model_equal"] += 1
                img_bits = _run_fft_arm(ctx.arm["F072"].im, size_n, vec, d)
                img_mod = M.fft_model(
                    vec, d, ctx.sin_table, size_n=size_n,
                    rev_fn=lambda x, n: M.reverse_bits_table(x, n, M.REV_NIBBLE_DEFECTIVE),
                    order="f072",
                )
                if any(not _same_nan_any(a, m) for a, m in zip(img_bits, img_mod)):
                    fail(f"{where}: shipped H.elf differs from defective-table F072 Python model")
                diff_img = any(not _same_nan_any(a, b) for a, b in zip(out_bits, img_bits))
                full_stats["shipped_image_differs_rows"] += int(diff_img)
                if idx_row in subset_idx:
                    sub_stats["model_equal"] += 1
                    sub_stats["shipped_image_differs_rows"] += int(diff_img)
                other = mod_bits
            else:
                other = M.fft_model(vec, d, ctx.sin_table, size_n=size_n, order="written")

            if cls == "roundtrip_inv":
                fwd_in = cases[idx_row - 1][2]
                rt_err = max(abs(M.value(out_bits[k]) / size_n - M.value(fwd_in[k])) for k in range(nvals))
                if not math.isfinite(rt_err) or rt_err > 1e-3:
                    fail(f"{where}: roundtrip error {rt_err} unexpectedly large")

            try:
                errs = R.fft_err(vec, d, ctx.sin_table, size_n)
            except R.Unbounded:
                errs = None
                full_stats["unbounded_values"] += nvals
                if idx_row in subset_idx:
                    sub_stats["unbounded_values"] += nvals

            rules, exact, tol, bcnt, mt, me, wr = _judge_row(t, errs, out_bits, other, fail, where)
            full_stats["bound_values"] += bcnt
            full_stats["max_tol"] = max(full_stats["max_tol"], mt)
            full_stats["max_err"] = max(full_stats["max_err"], me)
            full_stats["worst_bound_ratio"] = max(full_stats["worst_bound_ratio"], wr)

            base_fields = [
                cls, str(d),
                [fx.tok_f32(b) for b in vec],
                rules,
                [fx.tok_f64(x) for x in exact],
                [fx.tok_f64(x) for x in tol],
                [fx.tok_f32(b) for b in out_bits],
            ]
            full_fields = list(base_fields) + ([[fx.tok_f32(b) for b in img_bits]] if t == "F072" else [])
            full_f.add(*full_fields)
            if idx_row in subset_idx:
                sub_f.add(*base_fields)
                sub_classes[cls] = sub_classes.get(cls, 0) + 1
                sub_stats["bound_values"] += bcnt
                sub_stats["max_tol"] = max(sub_stats["max_tol"], mt)
                sub_stats["max_err"] = max(sub_stats["max_err"], me)
                sub_stats["worst_bound_ratio"] = max(sub_stats["worst_bound_ratio"], wr)

        full_raw = full_f.text().encode("utf-8")
        full_sha = hashlib.sha256(full_raw).hexdigest()
        if full_out_dir:
            full_f.write(full_out_dir)

        for st in (full_stats, sub_stats):
            st["max_tol"] = float(f"{st['max_tol']:.6g}")
            st["max_err"] = float(f"{st['max_err']:.6g}")
            st["worst_bound_ratio"] = round(st["worst_bound_ratio"], 6)
        sub_stats["class_counts"] = sub_classes
        sub_stats["full_rows"] = full_stats["rows"]
        sub_stats["full_bytes"] = len(full_raw)
        sub_stats["full_sha256"] = full_sha
        full_sets[t] = {
            "path": full_f.relpath,
            "rows": full_stats["rows"],
            "bytes": len(full_raw),
            "sha256": full_sha,
            "command": "tests/reference-c/run.sh fft-full",
            "max_tol": full_stats["max_tol"],
            "max_err": full_stats["max_err"],
            "worst_bound_ratio": full_stats["worst_bound_ratio"],
        }
        ctx.record(sub_f.relpath, **sub_stats)
        fixtures.append(sub_f)

    prov = {
        "purpose": "test-only ARM F072 C build of vna_math.c with rev_nibble corrected (VERIFICATION.md section 8, ruling compat-fft); production tree and H.bin untouched",
        "patch": "vna_math.c:211 rev_nibble[10..13] 0x3,0xB,0x5,0xD -> 0x5,0xD,0x3,0xB",
        "vna_math_copy_sha256": build_info["fft_vna_math_sha256"],
        "bin_file": "fft-F072/H-fft.bin (under ~/.cache build root; differs from H.bin only at those 4 contiguous rev_nibble bytes)",
        "bin_sha256": build_info["fft_bin_sha256"],
        "note": "Executed under Unicorn ARM Cortex-M0 simulator; simulation results are not hardware observations.",
    }
    return fixtures, prov, full_sets
