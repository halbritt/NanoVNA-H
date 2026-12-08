"""Fixture integrity check and the acceptance criteria of VERIFICATION.md.

    verify.py --fixtures DIR --self-check
        MANIFEST.json lists exactly the files present, with matching sha256
        and size; every .vec file parses against its declared columns and
        its header agrees with the manifest.

    verify.py --fixture FILE --candidate FILE
        Judge a candidate: a copy of the fixture file in which an
        implementation has replaced the output columns with its own results
        (inputs unchanged).  Exit status 1 when any row fails.

judge() is the normative statement of the numerical acceptance policy and
is what controls.py exercises.
"""

import argparse
import hashlib
import json
import math
import os
import struct
import sys
from fractions import Fraction

HERE = os.path.dirname(os.path.abspath(__file__))
sys.path.insert(0, HERE)

import fixture as fx   # noqa: E402

# Output columns per subject; every other column is an input or a reference
# value and must be unchanged in a candidate.
OUTPUTS = {
    "storage.constants": ("value",),
    "storage.layout": ("offset", "size"),
    "storage.checksum": ("checksum",),
    "storage.device": ("computed_checksum", "state"),
    "storage.device_fields": ("stored",),
    "dsp.table": ("table",),
    "dsp.accumulate": ("acc",),
    "dsp.gamma": ("gamma",),
    "math.sincos": ("sin", "cos"),
}


def _f32(tok):
    return int(tok, 16)


def _is_nan32(b):
    return (b & 0x7F800000) == 0x7F800000 and (b & 0x007FFFFF) != 0


def _f32_value(b):
    return struct.unpack("<f", struct.pack("<I", b))[0]


def _f64_value(tok):
    return struct.unpack("<d", struct.pack("<Q", int(tok, 16)))[0]


def _same_bits_nan_any(want, got):
    """Bit-exact, except that a NaN matches any NaN (payload and sign)."""
    w, g = _f32(want), _f32(got)
    return w == g or (_is_nan32(w) and _is_nan32(g))


def _within(got_tok, exact_tok, tol_tok):
    gv = _f32_value(_f32(got_tok))
    if not math.isfinite(gv):
        return False, "not finite"
    err = abs(Fraction(gv) - Fraction(_f64_value(exact_tok)))
    tol = Fraction(_f64_value(tol_tok))
    return err <= tol, f"error {float(err):.4g} > tol {float(tol):.4g}"


def judge(header, columns, fixture_rows, candidate_rows):
    """Return a list of (row, message) failures of candidate against fixture.

    Rules (VERIFICATION.md, "Numerical acceptance"):
      integer, byte and string outputs     equal
      dsp.accumulate                        equal (F072 binary32 bits, F303 int64)
      dsp.table                             equal to column table (the F072 compiled order)
      dsp.gamma, math.sincos, per row:
                  rule exact                bit for bit (F072)
                  rule zero                 +0.0 +0.0 bit for bit
                  rule nan_any              bit for bit, except that a NaN matches any NaN
                  rule bound                finite, |out[k] - exact[k]| <= tol[k] (F303)
    """
    subject = header["subject"]
    outs = OUTPUTS[subject]
    if len(fixture_rows) != len(candidate_rows):
        return [(-1, f"row count {len(candidate_rows)} != {len(fixture_rows)}")]
    fails = []
    for i, (frow, crow) in enumerate(zip(fixture_rows, candidate_rows)):
        try:
            f = fx.split_row(columns, frow)
            c = fx.split_row(columns, crow)
        except (ValueError, KeyError, IndexError) as exc:
            fails.append((i, f"malformed row: {exc}"))
            continue
        for name, _typ in columns:
            if name not in outs and f[name] != c[name]:
                fails.append((i, f"input column {name} changed"))
        if subject == "dsp.gamma":
            fails += [(i, m) for m in _judge_gamma(f, c)]
        elif subject == "math.sincos":
            fails += [(i, m) for m in _judge_sincos(f, c)]
        else:
            for name in outs:
                want, got = f[name], c[name]
                if want == got:
                    continue
                if isinstance(want, list):
                    k = next((k for k, (w, g) in enumerate(zip(want, got)) if w != g), None)
                    if k is None:
                        fails.append((i, f"{name}: {len(got)} values, expected {len(want)}"))
                    else:
                        fails.append((i, f"{name}[{k}] {got[k]} != {want[k]}"))
                else:
                    fails.append((i, f"{name} {got} != {want}"))
    return fails


def _judge_rule(rule, names, f, c, exact, tols):
    out = []
    for k, name in enumerate(names):
        want, got = f[name], c[name]
        if rule == "exact":
            if want != got:
                # Say whether the value would meet the derived bound: an F072
                # result inside the bound but off the F072 compiled order
                # violates the order ruling, not the numerical bound.
                note = ""
                if exact is not None and tols is not None and _f64_value(tols[k]) > 0.0:
                    ok, _why = _within(got, exact[k], tols[k])
                    note = " (inside the derived bound)" if ok else " (outside the derived bound)"
                out.append(f"rule exact: {name} {got} != {want}{note}")
        elif rule == "nan_any":
            if not _same_bits_nan_any(want, got):
                out.append(f"rule nan_any: {name} {got} != {want}")
        elif rule == "zero":
            if _f32(got) != 0:
                out.append(f"rule zero: {name} {got} != +0.0")
        elif rule == "bound":
            ok, why = _within(got, exact[k], tols[k])
            if not ok:
                out.append(f"rule bound: {name} {why}")
        else:
            out.append(f"unknown rule {rule}")
    return out


def _judge_gamma(f, c):
    if len(c["gamma"]) != 2:
        return ["gamma: expected 2 values"]
    split = lambda row: {"g0": row["gamma"][0], "g1": row["gamma"][1]}   # noqa: E731
    return _judge_rule(f["rule"], ("g0", "g1"), split(f), split(c), f["exact"], [f["tol"], f["tol"]])


def _judge_sincos(f, c):
    return _judge_rule(f["rule"], ("sin", "cos"), f, c, f["exact"], f["tol"])


def self_check(root):
    with open(os.path.join(root, "MANIFEST.json"), encoding="utf-8") as fh:
        manifest = json.load(fh)
    listed = {e["path"]: e for e in manifest["files"]}
    present = set()
    for dirpath, _dirs, files in os.walk(root):
        for name in files:
            rel = os.path.relpath(os.path.join(dirpath, name), root)
            if rel not in ("MANIFEST.json", "README.md"):
                present.add(rel)
    problems = []
    for rel in sorted(present - set(listed)):
        problems.append(f"{rel}: not in MANIFEST.json")
    for rel in sorted(set(listed) - present):
        problems.append(f"{rel}: listed but missing")
    rows_total = 0
    for rel in sorted(present & set(listed)):
        entry = listed[rel]
        with open(os.path.join(root, rel), "rb") as fh:
            data = fh.read()
        if hashlib.sha256(data).hexdigest() != entry["sha256"] or len(data) != entry["bytes"]:
            problems.append(f"{rel}: sha256 or size differs from MANIFEST.json")
        if not rel.endswith(".vec"):
            continue
        header, columns, rows = fx.parse(os.path.join(root, rel))
        first = data.split(b"\n", 1)[0].decode()
        if first != f"# {fx.FORMAT}":
            problems.append(f"{rel}: first line is not '# {fx.FORMAT}'")
        for key in ("subject", "target", "oracle"):
            if header.get(key) != entry[key]:
                problems.append(f"{rel}: header {key} {header.get(key)} != manifest {entry[key]}")
        if int(header["rows"]) != len(rows) or len(rows) != entry["rows"]:
            problems.append(f"{rel}: row count mismatch")
        for i, row in enumerate(rows):
            try:
                vals = fx.split_row(columns, row)
                for name, typ in columns:
                    _check_type(typ, vals[name])
            except (ValueError, KeyError, IndexError) as exc:
                problems.append(f"{rel}: row {i}: {exc}")
                break
        rows_total += len(rows)
    return problems, len(present), rows_total


def _check_type(typ, val):
    base = typ.split("[", 1)[0]
    items = val if isinstance(val, list) else [val]
    for tok in items:
        if base in ("u32", "i32", "i64", "u64", "i16"):
            v = int(tok, 10)
            lo, hi = {"u32": (0, 2**32 - 1), "i32": (-2**31, 2**31 - 1), "i64": (-2**63, 2**63 - 1),
                      "u64": (0, 2**64 - 1), "i16": (-2**15, 2**15 - 1)}[base]
            if not lo <= v <= hi:
                raise ValueError(f"{tok} out of range for {base}")
        elif base in ("x32", "f32"):
            if not (tok.startswith("0x") and len(tok) == 10):
                raise ValueError(f"bad {base} token {tok}")
            int(tok, 16)
        elif base in ("x64", "f64"):
            if not (tok.startswith("0x") and len(tok) == 18):
                raise ValueError(f"bad {base} token {tok}")
            int(tok, 16)
        elif base == "bytes":
            if tok != "-":
                bytes.fromhex(tok)
        elif base != "str":
            raise ValueError(f"unknown type {typ}")


def main():
    ap = argparse.ArgumentParser()
    ap.add_argument("--fixtures")
    ap.add_argument("--self-check", action="store_true")
    ap.add_argument("--fixture")
    ap.add_argument("--candidate")
    args = ap.parse_args()
    if args.self_check:
        problems, nfiles, nrows = self_check(args.fixtures)
        for p in problems:
            print("verify.py:", p)
        if problems:
            sys.exit(1)
        print(f"verify.py: self-check passed ({nfiles} files, {nrows} rows)")
    if args.candidate:
        header, columns, frows = fx.parse(args.fixture)
        _h2, _c2, crows = fx.parse(args.candidate)
        fails = judge(header, columns, frows, crows)
        for row, msg in fails[:50]:
            print(f"verify.py: row {row}: {msg}")
        if fails:
            print(f"verify.py: {len(fails)} failures")
            sys.exit(1)
        print(f"verify.py: candidate passes ({len(frows)} rows)")


if __name__ == "__main__":
    main()
