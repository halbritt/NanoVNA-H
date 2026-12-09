"""Fixture integrity check and the acceptance criteria of VERIFICATION.md.

    verify.py --fixtures DIR --self-check
        MANIFEST.json lists exactly the files present, with matching sha256
        and size; every .vec file parses against its declared columns and
        its header agrees with the manifest.

    verify.py --fixture FILE --candidate FILE
        Judge a candidate: a copy of the fixture file in which an
        implementation has replaced the output columns with its own results.
        The candidate's header lines must equal the fixture's, its rows must
        follow the format strictly, and every token must have its column's
        exact form (check_type); input columns must be unchanged.

Exit status: 0 when the self-check or the candidate passes; 1 when anything
fails or a file is malformed (always with a message, never a traceback);
2 when the command is incomplete (argparse usage error).

judge() is the normative statement of the numerical acceptance policy and
is what controls.py exercises; judge_files() adds the file-level checks.
"""

import argparse
import hashlib
import json
import math
import os
import re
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
    "device.console_data": ("re", "im"),
    "dsp.table": ("table",),
    "dsp.accumulate": ("acc",),
    "dsp.gamma": ("gamma",),
    "math.sincos": ("sin", "cos"),
    "math.fft": ("out",),
    "cal.eterm": ("ed", "es", "er", "et", "ex", "status_out"),
    "cal.interpolate": ("ed", "es", "er", "et", "ex"),
    "cal.apply": ("s11a", "s21a"),
}

# The complex outputs of the calibration subjects.  Their values, re before
# im in the order of the output columns, have one rule each in column rule,
# and exact and tol hold the reference and tolerance in the same positions.
CAL_PAIRS = {
    "cal.eterm": ("ed", "es", "er", "et", "ex"),
    "cal.interpolate": ("ed", "es", "er", "et", "ex"),
    "cal.apply": ("s11a", "s21a"),
}
_CAL_RULES = {"F072": ("exact", "nan_any"), "F303": ("exact", "nan_any", "bound")}
_FFT_RULES = {"F072": ("exact", "nan_any"), "F303": ("exact", "nan_any", "bound")}
FFT_SIZES = {"F072": 256, "F303": 512}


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
      math.sincos, column oracle: exact (rule bound), image (this target's
                  image) or contract (F303 rows outside the domain where COMPAT.md
                  compares H4.elf); a fixture row whose marking does not fit its
                  rule and angle is malformed, and failures name the oracle.
      cal.eterm, cal.interpolate, cal.apply: one rule per output value
                  (column rule, re before im in the order of the output
                  columns); status_out equal.  F072 uses exact and nan_any, F303
                  also bound; a fixture row whose rules do not fit its target
                  and expected values is malformed (cal_rule_problem).
    """
    subject = header["subject"]
    if subject not in OUTPUTS:
        return [(-1, f"unknown subject {subject!r}")]
    outs = OUTPUTS[subject]
    if len(fixture_rows) != len(candidate_rows):
        return [(-1, f"row count {len(candidate_rows)} != {len(fixture_rows)}")]
    fails = []
    for i, (frow, crow) in enumerate(zip(fixture_rows, candidate_rows)):
        try:
            f = fx.split_row(columns, frow)
            for name, typ in columns:
                check_type(typ, f[name])
        except ValueError as exc:
            fails.append((i, f"malformed fixture row: {exc}"))
            continue
        try:
            c = fx.split_row(columns, crow)
            for name, typ in columns:
                check_type(typ, c[name])
        except ValueError as exc:
            fails.append((i, f"malformed row: {exc}"))
            continue
        if subject == "math.sincos":
            problem = sincos_oracle_problem(header.get("target"), f)
            if problem:
                fails.append((i, f"malformed fixture row: {problem}"))
                continue
        if subject in CAL_PAIRS:
            problem = cal_rule_problem(subject, header.get("target"), f)
            if problem:
                fails.append((i, f"malformed fixture row: {problem}"))
                continue
        if subject == "math.fft":
            problem = fft_rule_problem(header.get("target"), f)
            if problem:
                fails.append((i, f"malformed fixture row: {problem}"))
                continue
        for name, _typ in columns:
            if name not in outs and f[name] != c[name]:
                fails.append((i, f"input column {name} changed"))
        tag = f"[oracle {f['oracle']}] " if "oracle" in f else ""
        if subject == "dsp.gamma":
            fails += [(i, tag + m) for m in _judge_gamma(f, c)]
        elif subject == "math.sincos":
            fails += [(i, tag + m) for m in _judge_sincos(f, c)]
        elif subject in CAL_PAIRS:
            fails += [(i, m) for m in _judge_cal(subject, f, c)]
        elif subject == "math.fft":
            fails += [(i, m) for m in _judge_fft(f, c)]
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


def _judge_value_rule(rule, name, want, got, exact_tok, tol_tok):
    if rule == "exact":
        if want != got:
            # Say whether the value would meet the derived bound: an F072
            # result inside the bound but off the F072 compiled order
            # violates the order ruling, not the numerical bound.
            note = ""
            if exact_tok is not None and tol_tok is not None and _f64_value(tol_tok) > 0.0:
                ok, _why = _within(got, exact_tok, tol_tok)
                note = " (inside the derived bound)" if ok else " (outside the derived bound)"
            return f"rule exact: {name} {got} != {want}{note}"
        return None
    if rule == "nan_any":
        return None if _same_bits_nan_any(want, got) else f"rule nan_any: {name} {got} != {want}"
    if rule == "zero":
        return None if _f32(got) == 0 else f"rule zero: {name} {got} != +0.0"
    if rule == "bound":
        ok, why = _within(got, exact_tok, tol_tok)
        return None if ok else f"rule bound: {name} {why}"
    return f"unknown rule {rule}"


def _judge_rule(rule, names, f, c, exact, tols):
    out = []
    for k, name in enumerate(names):
        ex_tok = exact[k] if exact is not None else None
        tl_tok = tols[k] if tols is not None else None
        msg = _judge_value_rule(rule, name, f[name], c[name], ex_tok, tl_tok)
        if msg is not None:
            out.append(msg)
    return out


def _judge_gamma(f, c):
    if len(c["gamma"]) != 2:
        return ["gamma: expected 2 values"]
    split = lambda row: {"g0": row["gamma"][0], "g1": row["gamma"][1]}   # noqa: E731
    return _judge_rule(f["rule"], ("g0", "g1"), split(f), split(c), f["exact"], [f["tol"], f["tol"]])


def _judge_sincos(f, c):
    return _judge_rule(f["rule"], ("sin", "cos"), f, c, f["exact"], f["tol"])


def _cal_values(names, row):
    """[("es.re", token), ("es.im", token), ...] of the complex outputs names."""
    return [(f"{name}.{part}", tok) for name in names for part, tok in zip(("re", "im"), row[name])]


def _judge_cal(subject, f, c):
    pairs = CAL_PAIRS[subject]
    out = []
    for i, ((label, want), (_l, got)) in enumerate(zip(_cal_values(pairs, f), _cal_values(pairs, c))):
        msg = _judge_value_rule(f["rule"][i], label, want, got, f["exact"][i], f["tol"][i])
        if msg is not None:
            out.append(msg)
    if "status_out" in f and f["status_out"] != c["status_out"]:
        out.append(f"status_out {c['status_out']} != {f['status_out']}")
    return out


def _judge_fft(f, c):
    out = []
    rules, exs, tols, wants, gots = f["rule"], f["exact"], f["tol"], f["out"], c["out"]
    for i in range(len(wants)):
        msg = _judge_value_rule(rules[i], f"out[{i}]", wants[i], gots[i], exs[i], tols[i])
        if msg is not None:
            out.append(msg)
    return out


def _rule_list_problem(subject, target, f, pairs, allowed):
    n = len(pairs)
    for col in ("rule", "exact", "tol"):
        if not isinstance(f.get(col), list) or len(f[col]) != n:
            return f"{subject} needs {n} values in column {col}"
    rules, exacts, tols = f["rule"], f["exact"], f["tol"]
    for i, (label, want) in enumerate(pairs):
        rule, ex, tol = rules[i], _f64_value(exacts[i]), _f64_value(tols[i])
        if rule not in allowed:
            return f"{label}: rule {rule} is not used for {subject} on {target}"
        if not (math.isfinite(ex) and math.isfinite(tol)) or tol < 0:
            return f"{label}: exact and tol must be finite, tol >= 0"
        if (rule == "nan_any") != _is_nan32(_f32(want)):
            return f"{label}: rule {rule} does not fit the expected value {want}"
        if rule == "bound":
            if tol <= 0.0:
                return f"{label}: rule bound needs tol > 0"
            ok, why = _within(want, exacts[i], tols[i])
            if not ok:
                return f"{label}: the expected value is outside its own bound ({why})"
        elif target == "F303" and (ex != 0.0 or tol != 0.0):
            return f"{label}: rule {rule} on F303 has exact and tol 0"
    return None


def cal_rule_problem(subject, target, f):
    """Return why a calibration fixture row's rules do not fit its target and
    its expected values, or None.  Each output value has one rule:
      exact     the expected value is not a NaN;
      nan_any   the expected value is a NaN;
      bound     F303 only: the expected value (the F072 order's) is finite,
                tol > 0, and the value is within its own bound.
    On F303 an exact or nan_any value has exact = tol = 0 (no arithmetic, or
    no finite bound); on F072 exact and tol are informational and finite."""
    pairs = CAL_PAIRS[subject]
    allowed = _CAL_RULES.get(target)
    if allowed is None:
        return f"target {target} has no calibration rules"
    vals = _cal_values(pairs, f)
    return _rule_list_problem(subject, target, f, vals, allowed)


def fft_rule_problem(target, f):
    """Return why a math.fft fixture row's rules do not fit its target and
    expected values, or None."""
    size_n = FFT_SIZES.get(target)
    allowed = _FFT_RULES.get(target)
    if size_n is None or allowed is None:
        return f"target {target} has no fft rules"
    if f.get("dir") not in ("0", "1"):
        return f"math.fft dir must be 0 or 1, got {f.get('dir')!r}"
    n = 2 * size_n
    if not isinstance(f.get("in"), list) or len(f["in"]) != n:
        return f"math.fft needs {n} values in column in"
    if not isinstance(f.get("out"), list) or len(f["out"]) != n:
        return f"math.fft needs {n} values in column out"
    vals = [(f"out[{i}]", tok) for i, tok in enumerate(f["out"])]
    problem = _rule_list_problem("math.fft", target, f, vals, allowed)
    if problem:
        return problem
    if target == "F303" and "bound" in f["rule"] and any(r != "bound" for r in f["rule"]):
        return "math.fft F303 cannot mix bound and non-bound rules in one row"
    return None


def outside_f303_sincos_domain(angle_bits):
    """True where COMPAT.md ("F303 float-to-integer conversion") does not
    compare the port with the shipped H4 image: a NaN angle, or an angle at
    or below -2^31 (the infinity included).  There the port follows the F072
    libgcc conversions, so the F072 image is the oracle (oracle contract)."""
    a = angle_bits & 0xFFFFFFFF
    if (a & 0x7FFFFFFF) > 0x7F800000:
        return True
    return bool(a & 0x80000000) and (a & 0x7FFFFFFF) >= 0x4F000000


_SINCOS_ORACLES = {"F072": {"exact": ("image",), "nan_any": ("image",)},
                   "F303": {"bound": ("exact",), "nan_any": ("image", "contract")}}


def sincos_oracle_problem(target, f):
    """Return why a math.sincos fixture row's oracle marking is invalid, or None."""
    if "oracle" not in f:
        return "math.sincos needs an oracle column"
    allowed = _SINCOS_ORACLES.get(target, {}).get(f["rule"])
    if allowed is None:
        return f"rule {f['rule']} is not used for math.sincos on {target}"
    if f["oracle"] not in allowed:
        return f"oracle {f['oracle']} does not fit rule {f['rule']} on {target}"
    if target == "F303":
        outside = outside_f303_sincos_domain(int(f["angle"], 16))
        if outside != (f["oracle"] == "contract"):
            need = "oracle contract" if outside else "an oracle other than contract"
            return f"oracle {f['oracle']}: angle {f['angle']} needs {need}"
    return None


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
        try:
            header, columns, rows = fx.parse(os.path.join(root, rel))
        except fx.FormatError as exc:
            problems.append(str(exc))
            continue
        for key in ("subject", "target", "oracle"):
            if header.get(key) != entry[key]:
                problems.append(f"{rel}: header {key} {header.get(key)} != manifest {entry[key]}")
        if len(rows) != entry["rows"]:
            problems.append(f"{rel}: {len(rows)} rows, manifest says {entry['rows']}")
        if header["subject"] not in OUTPUTS:
            problems.append(f"{rel}: subject {header['subject']} has no acceptance rule in verify.OUTPUTS")
        for i, row in enumerate(rows):
            try:
                vals = fx.split_row(columns, row)
                for name, typ in columns:
                    check_type(typ, vals[name])
            except ValueError as exc:
                problems.append(f"{rel}: row {i}: {exc}")
                break
            if header["subject"] == "math.sincos":
                problem = sincos_oracle_problem(header["target"], vals)
                if problem:
                    problems.append(f"{rel}: row {i}: {problem}")
                    break
            if header["subject"] in CAL_PAIRS:
                problem = cal_rule_problem(header["subject"], header["target"], vals)
                if problem:
                    problems.append(f"{rel}: row {i}: {problem}")
                    break
            if header["subject"] == "math.fft":
                problem = fft_rule_problem(header["target"], vals)
                if problem:
                    problems.append(f"{rel}: row {i}: {problem}")
                    break
        rows_total += len(rows)
    return problems, len(present), rows_total


_HEX8 = re.compile(r"0x[0-9a-f]{8}")
_HEX16 = re.compile(r"0x[0-9a-f]{16}")
_DECIMAL = re.compile(r"0|-?[1-9][0-9]*")
_BYTES = re.compile(r"-|(?:[0-9a-f]{2})+")
_STR = re.compile(r"[!-~]+")
_INT_RANGE = {"u32": (0, 2**32 - 1), "i32": (-2**31, 2**31 - 1), "i64": (-2**63, 2**63 - 1),
              "u64": (0, 2**64 - 1), "i16": (-2**15, 2**15 - 1)}


def check_type(typ, val):
    """Raise FormatError unless val (a token, or a list for T[N]) has the
    exact form of column type typ (fixture.py module docstring)."""
    base = typ.split("[", 1)[0]
    if ("[" in typ) != isinstance(val, list):
        raise fx.FormatError(f"{typ}: wrong shape")
    for tok in (val if isinstance(val, list) else [val]):
        if base in _INT_RANGE:
            if not _DECIMAL.fullmatch(tok):
                raise fx.FormatError(f"{tok[:40]!r} is not a decimal {base}")
            lo, hi = _INT_RANGE[base]
            if not lo <= int(tok) <= hi:
                raise fx.FormatError(f"{tok} is out of range for {base}")
        elif base in ("x32", "f32"):
            if not _HEX8.fullmatch(tok):
                raise fx.FormatError(f"{tok[:40]!r} is not a {base} token (0x and 8 lowercase hex digits)")
        elif base in ("x64", "f64"):
            if not _HEX16.fullmatch(tok):
                raise fx.FormatError(f"{tok[:40]!r} is not a {base} token (0x and 16 lowercase hex digits)")
        elif base == "bytes":
            if not _BYTES.fullmatch(tok):
                raise fx.FormatError(f"{tok[:40]!r} is not a bytes token")
        elif base == "str":
            if not _STR.fullmatch(tok):
                raise fx.FormatError(f"{tok[:40]!r} is not a str token")
        else:
            raise fx.FormatError(f"unknown column type {typ}")


def judge_files(fixture_path, candidate_path):
    """judge() plus the file-level checks: both files parse strictly, and the
    candidate's header (format line, subject, target, oracle, seed, columns,
    rows, notes) equals the fixture's.  Raises FormatError for a malformed
    file; returns the list of failures otherwise."""
    header, columns, frows = fx.parse(fixture_path, "fixture")
    cheader, _ccolumns, crows = fx.parse(candidate_path, "candidate")
    fails = []
    for key in fx.HEADER_KEYS + ("note",):
        if cheader.get(key) != header.get(key):
            fails.append((-1, f"candidate header {key} {cheader.get(key)!r} != fixture {header.get(key)!r}"))
    if fails:
        return fails
    return judge(header, columns, frows, crows)


def main(argv=None):
    ap = argparse.ArgumentParser(description="Fixture self-check, or judge a candidate against a fixture.")
    ap.add_argument("--fixtures", metavar="DIR", help="fixture directory (with --self-check)")
    ap.add_argument("--self-check", action="store_true", help="check MANIFEST.json and every fixture file")
    ap.add_argument("--fixture", metavar="FILE", help="fixture file (with --candidate)")
    ap.add_argument("--candidate", metavar="FILE", help="candidate file (with --fixture)")
    args = ap.parse_args(argv)
    judging = args.fixture is not None or args.candidate is not None
    if args.self_check and judging:
        ap.error("--self-check and --fixture/--candidate are separate commands")
    if args.self_check:
        if not args.fixtures:
            ap.error("--self-check needs --fixtures DIR")
        problems, nfiles, nrows = self_check(args.fixtures)
        for p in problems:
            print("verify.py:", p)
        if problems:
            return 1
        print(f"verify.py: self-check passed ({nfiles} files, {nrows} rows)")
        return 0
    if not judging:
        ap.error("nothing to do: give --self-check --fixtures DIR, or --fixture FILE --candidate FILE")
    if args.fixture is None or args.candidate is None:
        ap.error("judging needs both --fixture FILE and --candidate FILE")
    fails = judge_files(args.fixture, args.candidate)
    for row, msg in fails[:50]:
        print(f"verify.py: row {row}: {msg}")
    if fails:
        print(f"verify.py: {len(fails)} failures")
        return 1
    print(f"verify.py: candidate passes ({len(fx.parse(args.candidate, 'candidate')[2])} rows)")
    return 0


def cli(argv=None):
    """main() with every error turned into a message and exit status 1."""
    try:
        return main(argv)
    except (fx.FormatError, OSError) as exc:
        print(f"verify.py: {exc}", file=sys.stderr)
        return 1
    except Exception as exc:   # never a traceback and never a pass
        print(f"verify.py: internal error: {type(exc).__name__}: {exc}", file=sys.stderr)
        return 1


if __name__ == "__main__":
    sys.exit(cli())
