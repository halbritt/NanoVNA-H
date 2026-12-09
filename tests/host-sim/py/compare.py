#!/usr/bin/env python3
"""Mechanical comparator and negative-control suite for T11 (Rust host-sim vs T12a C oracle).

Standard library only; invoke with `python3 -I -B`.

Comparison tiers (per accepted T11 M0 plan and lead Decision 6):
  1. Byte-for-byte exact:
     - Framebuffers (*.rgb565): full-frame exact; any pixel diff fails.
     - Console text structure & non-float commands (greeting, echoes, prompts,
       info/version/sweep/freq/frequencies/pause/resume/errors, capture reply).
     - Saved flash (flash.bin) and tick-stripped flash.trace when present.
     - Tick-stripped I2C payload sequence (i2c.trace).
  2. Stated-rule comparison:
     - Host float command replies (data, scan): exact row count & syntax;
       normwise diff against C oracle <= data_tol (default 1e-5) AND against
       scenario tone-DUT expectation when provided.
     - LCD wire trace (lcd.trace): structural/MADCTL/RAMWR invariants (final
       pixel equality is enforced full-frame exact on *.rgb565).
     - Virtual timestamps in traces/events.log: not compared for equality.
  3. Out of scope: ARM codegen/ABI/libgcc floats (T12 Unicorn), retained C
     board support / ISR preemption (T16 hardware).
"""

import argparse
import hashlib
import json
import math
import re
import shutil
import subprocess
import sys
from pathlib import Path

PROMPT = b"ch> "
FLOAT_LINE_RE = re.compile(r"^[+-]?(?:\d+\.\d*|\.\d+|\d+)(?:[eE][+-]?\d+)?$")


def sha256_file(path: Path) -> str:
    return hashlib.sha256(path.read_bytes()).hexdigest()


def verify_sha256sums(rec_dir: Path, label: str, errors: list[str]) -> None:
    sums_path = rec_dir / "SHA256SUMS"
    if not sums_path.is_file():
        errors.append(f"{label}: missing SHA256SUMS")
        return
    for lineno, line in enumerate(sums_path.read_text("utf-8").splitlines(), 1):
        parts = line.split()
        if len(parts) != 2:
            errors.append(f"{label}: SHA256SUMS:{lineno}: malformed line")
            continue
        want, fname = parts
        target = rec_dir / fname
        if not target.is_file():
            errors.append(f"{label}: SHA256SUMS references missing file {fname}")
            continue
        got = sha256_file(target)
        if got != want:
            errors.append(f"{label}: SHA256SUMS mismatch for {fname}: got {got[:12]} want {want[:12]}")


def compare_framebuffers(c_dir: Path, r_dir: Path, errors: list[str], summary: dict) -> None:
    c_frames = sorted(p.name for p in c_dir.glob("*.rgb565"))
    r_frames = sorted(p.name for p in r_dir.glob("*.rgb565"))
    if not c_frames:
        errors.append("no *.rgb565 framebuffers found in C record")
        return
    if c_frames != r_frames:
        errors.append(f"framebuffer set differs: C={c_frames} Rust={r_frames}")
    frame_info = {}
    for fname in c_frames:
        cp = c_dir / fname
        rp = r_dir / fname
        if not rp.is_file():
            continue
        cb = cp.read_bytes()
        rb = rp.read_bytes()
        if len(cb) != len(rb):
            errors.append(f"frame {fname}: size differs (C={len(cb)} Rust={len(rb)})")
            continue
        if cb == rb:
            frame_info[fname] = {"status": "exact", "bytes": len(cb)}
            continue
        width = 480 if len(cb) == 480 * 320 * 2 else 320
        diff_px = 0
        first = None
        for i in range(0, len(cb), 2):
            if cb[i : i + 2] != rb[i : i + 2]:
                diff_px += 1
                if first is None:
                    px_idx = i // 2
                    first = (px_idx % width, px_idx // width, cb[i : i + 2].hex(), rb[i : i + 2].hex())
        errors.append(
            f"frame {fname}: {diff_px} differing pixel(s), first at ({first[0]},{first[1]}) "
            f"C=0x{first[2]} Rust=0x{first[3]}"
        )
        frame_info[fname] = {"status": "mismatch", "diff_pixels": diff_px, "first": first}
    summary["frames"] = frame_info


def split_console_segments(blob: bytes) -> tuple[bytes, list[tuple[bytes, bytes]]]:
    """Split console.bin into (greeting, [(command_line, reply_bytes), ...]).

    Each segment is delimited by the prompt `ch> `. Command lines end at `\\r\\n`.
    Binary `capture` replies may contain arbitrary bytes, so we handle `capture`
    by exact framebuffer length (153600 or 307200) when encountered.
    """
    idx = blob.find(PROMPT)
    if idx < 0:
        return blob, []
    greeting = blob[: idx + len(PROMPT)]
    pos = idx + len(PROMPT)
    segments = []
    while pos < len(blob):
        eol = blob.find(b"\r\n", pos)
        if eol < 0:
            segments.append((blob[pos:], b""))
            break
        cmd = blob[pos:eol]
        reply_start = eol + 2
        if cmd.strip() == b"capture":
            # Binary capture payload is 153600 B (F072) or 307200 B (F303) before prompt.
            found = None
            for cap_len in (153600, 307200):
                end = reply_start + cap_len
                if blob[end : end + len(PROMPT)] == PROMPT:
                    found = end
                    break
            if found is not None:
                segments.append((cmd, blob[reply_start:found]))
                pos = found + len(PROMPT)
                continue
        nxt = blob.find(PROMPT, reply_start)
        if nxt < 0:
            segments.append((cmd, blob[reply_start:]))
            break
        segments.append((cmd, blob[reply_start:nxt]))
        pos = nxt + len(PROMPT)
    return greeting, segments


def parse_float_rows(reply: bytes) -> list[list[float]] | None:
    lines = reply.split(b"\r\n")
    if lines and lines[-1] == b"":
        lines = lines[:-1]
    rows = []
    for raw in lines:
        try:
            toks = raw.decode("ascii").split()
        except UnicodeDecodeError:
            return None
        if not toks or any(not FLOAT_LINE_RE.match(t) for t in toks):
            return None
        rows.append([float(t) for t in toks])
    return rows


def parse_scenario_expectations(scenario_path: Path | None) -> list[dict]:
    if scenario_path is None or not scenario_path.is_file():
        return []
    exps = []
    for line in scenario_path.read_text("utf-8").splitlines():
        line = line.split("#", 1)[0].strip()
        toks = line.split()
        if len(toks) >= 2 and toks[0] == "expect-magnitude":
            rec = {"kind": toks[1]}
            for t in toks[2:]:
                if "=" in t:
                    k, v = t.split("=", 1)
                    rec[k] = int(v) if k == "points" else float(v)
            exps.append(rec)
    return exps


def compare_console(
    c_dir: Path,
    r_dir: Path,
    data_tol: float,
    allow_build_time_diff: bool,
    expectations: list[dict],
    errors: list[str],
    summary: dict,
) -> None:
    cb = (c_dir / "console.bin").read_bytes()
    rb = (r_dir / "console.bin").read_bytes()
    cg, c_segs = split_console_segments(cb)
    rg, r_segs = split_console_segments(rb)
    if cg != rg:
        errors.append(f"console greeting differs: C={cg!r} Rust={rg!r}")
    if len(c_segs) != len(r_segs):
        errors.append(f"console command count differs: C={len(c_segs)} Rust={len(r_segs)}")
        return
    exp_iter = iter(expectations)
    max_float_diff = 0.0
    max_dut_dev = 0.0
    for idx, ((ccmd, crep), (rcmd, rrep)) in enumerate(zip(c_segs, r_segs)):
        if ccmd != rcmd:
            errors.append(f"console cmd #{idx}: echo differs C={ccmd!r} Rust={rcmd!r}")
            continue
        verb = ccmd.decode("ascii", "replace").strip().split()
        name = verb[0] if verb else ""
        if name in ("data", "scan"):
            crows = parse_float_rows(crep)
            rrows = parse_float_rows(rrep)
            if crows is None or rrows is None:
                if crep != rrep:
                    errors.append(f"console cmd #{idx} ({name}): non-float reply differs")
                continue
            if len(crows) != len(rrows):
                errors.append(f"console cmd #{idx} ({name}): row count C={len(crows)} Rust={len(rrows)}")
                continue
            exp = next(exp_iter, None) if expectations else None
            if exp and exp.get("kind") == "data" and "points" in exp and len(rrows) != exp["points"]:
                errors.append(f"console cmd #{idx} (data): expected {exp['points']} rows, got {len(rrows)}")
            for r_i, (cr, rr) in enumerate(zip(crows, rrows)):
                if len(cr) != len(rr):
                    errors.append(f"console cmd #{idx} ({name}) row {r_i}: col count C={len(cr)} Rust={len(rr)}")
                    break
                if name == "data" and len(cr) == 2:
                    diff = math.hypot(rr[0] - cr[0], rr[1] - cr[1])
                    max_float_diff = max(max_float_diff, diff)
                    if diff > data_tol:
                        errors.append(
                            f"console cmd #{idx} (data) row {r_i}: |Rust-C|={diff:.3e} > tol {data_tol:.3e}"
                        )
                    if exp and exp.get("kind") == "data":
                        dev = abs(math.hypot(rr[0], rr[1]) - exp["s"])
                        max_dut_dev = max(max_dut_dev, dev)
                        if dev > exp["tol"]:
                            errors.append(
                                f"console cmd #{idx} (data) row {r_i}: |mag-{exp['s']}|={dev:.3e} > tol {exp['tol']:.3e}"
                            )
                else:
                    for c_j, (cv, rv) in enumerate(zip(cr, rr)):
                        diff = abs(rv - cv)
                        max_float_diff = max(max_float_diff, diff)
                        if diff > data_tol:
                            errors.append(
                                f"console cmd #{idx} ({name}) row {r_i} col {c_j}: diff={diff:.3e} > tol {data_tol:.3e}"
                            )
        elif name == "info" and allow_build_time_diff:
            clines = [l for l in crep.split(b"\r\n") if not l.startswith(b"Build Time:")]
            rlines = [l for l in rrep.split(b"\r\n") if not l.startswith(b"Build Time:")]
            if clines != rlines:
                errors.append(f"console cmd #{idx} (info): non-Build-Time lines differ")
        else:
            if crep != rrep:
                errors.append(
                    f"console cmd #{idx} ({name}): reply differs (C {len(crep)}B vs Rust {len(rrep)}B)"
                )
    summary["console"] = {
        "commands": len(c_segs),
        "max_float_diff": max_float_diff,
        "max_dut_dev": max_dut_dev,
    }


def strip_tick_lines(path: Path) -> list[str]:
    out = []
    for line in path.read_text("utf-8").splitlines():
        s = line.strip()
        if not s or s.startswith("#"):
            continue
        parts = s.split(None, 1)
        out.append(parts[1] if len(parts) == 2 else s)
    return out


def compare_i2c_trace(c_dir: Path, r_dir: Path, errors: list[str], summary: dict) -> None:
    cp = c_dir / "i2c.trace"
    rp = r_dir / "i2c.trace"
    if not cp.is_file() or not rp.is_file():
        errors.append("missing i2c.trace in C or Rust record")
        return
    cl = strip_tick_lines(cp)
    rl = strip_tick_lines(rp)
    if len(cl) != len(rl):
        errors.append(f"i2c.trace event count differs: C={len(cl)} Rust={len(rl)}")
    for idx, (a, b) in enumerate(zip(cl, rl)):
        if a != b:
            errors.append(f"i2c.trace event #{idx} differs: C={a!r} Rust={b!r}")
            break
    summary["i2c"] = {"c_events": len(cl), "rust_events": len(rl)}


def compare_lcd_trace(r_dir: Path, errors: list[str], summary: dict) -> None:
    rp = r_dir / "lcd.trace"
    if not rp.is_file():
        errors.append("missing lcd.trace in candidate record")
        return
    ramwr = 0
    madctls = []
    for line in strip_tick_lines(rp):
        toks = line.split()
        if not toks:
            continue
        if toks[0] == "2C":
            ramwr += 1
        elif toks[0] == "36" and len(toks) >= 2:
            madctls.append(toks[1])
    if ramwr == 0:
        errors.append("lcd.trace has zero RAMWR (2C) commands")
    bad_madctl = [m for m in madctls if m.upper() != "28"]
    if bad_madctl:
        errors.append(f"lcd.trace has unexpected MADCTL value(s): {bad_madctl}")
    summary["lcd_trace"] = {"ramwr_commands": ramwr, "madctl_writes": madctls}


def compare_flash(c_dir: Path, r_dir: Path, errors: list[str], summary: dict) -> None:
    cf = c_dir / "flash.bin"
    rf = r_dir / "flash.bin"
    if cf.is_file() and rf.is_file():
        cb = cf.read_bytes()
        rb = rf.read_bytes()
        if cb != rb:
            errors.append(f"flash.bin differs (C={len(cb)}B Rust={len(rb)}B)")
        summary["flash_bin"] = {"status": "exact" if cb == rb else "mismatch", "bytes": len(cb)}
    ct = c_dir / "flash.trace"
    rt = r_dir / "flash.trace"
    if ct.is_file() and rt.is_file():
        cl = strip_tick_lines(ct)
        rl = strip_tick_lines(rt)
        if cl != rl:
            errors.append(f"flash.trace differs (C={len(cl)} ops Rust={len(rl)} ops)")


def compare_records(
    c_dir: Path,
    r_dir: Path,
    scenario: Path | None = None,
    data_tol: float = 1e-5,
    allow_build_time_diff: bool = False,
) -> tuple[bool, list[str], dict]:
    errors: list[str] = []
    summary: dict = {}
    verify_sha256sums(c_dir, "C", errors)
    verify_sha256sums(r_dir, "Rust", errors)
    compare_framebuffers(c_dir, r_dir, errors, summary)
    expectations = parse_scenario_expectations(scenario)
    if (c_dir / "console.bin").is_file() and (r_dir / "console.bin").is_file():
        compare_console(c_dir, r_dir, data_tol, allow_build_time_diff, expectations, errors, summary)
    else:
        errors.append("missing console.bin in C or Rust record")
    compare_i2c_trace(c_dir, r_dir, errors, summary)
    compare_lcd_trace(r_dir, errors, summary)
    compare_flash(c_dir, r_dir, errors, summary)
    return (len(errors) == 0), errors, summary


def _resign_sums(rec_dir: Path) -> None:
    lines = []
    for p in sorted(rec_dir.iterdir()):
        if p.is_file() and p.name not in ("SHA256SUMS", "manifest.json"):
            lines.append(f"{sha256_file(p)}  {p.name}\n")
    (rec_dir / "SHA256SUMS").write_text("".join(lines), encoding="utf-8")


def _make_copy(src: Path, dst: Path) -> Path:
    if dst.exists():
        shutil.rmtree(dst)
    shutil.copytree(src, dst)
    return dst


def run_self_check(
    c_dir: Path,
    scenario: Path,
    work_dir: Path,
    host_sim_bin: Path | None,
) -> int:
    if str(work_dir.resolve()).startswith(("/tmp/", "/var/tmp/")):
        print(f"compare.py: refusing work dir under /tmp: {work_dir}", file=sys.stderr)
        return 2
    work_dir.mkdir(parents=True, exist_ok=True)

    # Baseline positive check: C record compared against clean synthetic copy (with shifted ticks).
    base_copy = _make_copy(c_dir, work_dir / "ctrl-baseline")
    # Shift virtual ticks in i2c.trace to prove tick-independence of Tier 1 payload check.
    i2c_lines = (base_copy / "i2c.trace").read_text("utf-8").splitlines()
    shifted = []
    for line in i2c_lines:
        if line and not line.startswith("#"):
            parts = line.split(None, 1)
            if len(parts) == 2 and parts[0].isdigit():
                shifted.append(f"{int(parts[0]) + 777} {parts[1]}")
                continue
        shifted.append(line)
    (base_copy / "i2c.trace").write_text("\n".join(shifted) + "\n", encoding="utf-8")
    _resign_sums(base_copy)
    ok, errs, _ = compare_records(c_dir, base_copy, scenario=scenario)
    if not ok:
        print(f"[self-check FAIL] baseline clean copy failed: {errs}", file=sys.stderr)
        return 1
    print("[self-check PASS] baseline synthetic copy (tick-shifted) accepted")

    all_ok = True

    def check_neg(name: str, rec: Path, expected_substr: str) -> None:
        nonlocal all_ok
        _resign_sums(rec)
        ok_n, errs_n, _ = compare_records(c_dir, rec, scenario=scenario)
        matched = (not ok_n) and any(expected_substr in e for e in errs_n)
        tag = "OK-FAIL" if matched else "UNEXPECTED-PASS"
        detail = errs_n[0] if errs_n else "no error reported"
        print(f"[control {tag}] {name}: {detail}")
        if not matched:
            all_ok = False

    # Control 1: DUT magnitude perturbation (scale first data 0 row by 0.6/0.5 = 1.2x).
    c1 = _make_copy(c_dir, work_dir / "ctrl-1-dut-mag")
    raw = (c1 / "console.bin").read_bytes()
    marker = b"ch> data 0\r\n"
    pos = raw.index(marker) + len(marker)
    eol = raw.index(b"\r\n", pos)
    a, b = (float(x) for x in raw[pos:eol].decode("ascii").split())
    mut_row = f"{a * 1.2:.9f} {b * 1.2:.9f}".encode("ascii")
    (c1 / "console.bin").write_bytes(raw[:pos] + mut_row + raw[eol:])
    check_neg("1. dut-magnitude-perturbed (data 0)", c1, "(data) row 0:")

    # Control 2: 1-byte console text corruption in sweep reply.
    c2 = _make_copy(c_dir, work_dir / "ctrl-2-console-byte")
    raw2 = bytearray((c2 / "console.bin").read_bytes())
    spos = raw2.index(b"ch> sweep\r\n") + len(b"ch> sweep\r\n")
    raw2[spos] ^= 0x01
    (c2 / "console.bin").write_bytes(bytes(raw2))
    check_neg("2. console-byte-flipped (sweep)", c2, "(sweep): reply differs")

    # Control 3: 1-pixel framebuffer corruption in main.rgb565.
    c3 = _make_copy(c_dir, work_dir / "ctrl-3-frame-pixel")
    fb = bytearray((c3 / "main.rgb565").read_bytes())
    fb[(120 * 320 + 160) * 2] ^= 0x08
    (c3 / "main.rgb565").write_bytes(bytes(fb))
    check_neg("3. framebuffer-pixel-flipped (main.rgb565)", c3, "frame main.rgb565: 1 differing pixel")

    # Control 4: I2C bus perturbation (flip codec/synth byte in i2c.trace).
    c4 = _make_copy(c_dir, work_dir / "ctrl-4-i2c-bus")
    lines4 = (c4 / "i2c.trace").read_text("utf-8").splitlines()
    for i, line in enumerate(lines4):
        if " W 18 " in line and "p1r37=" in line:
            lines4[i] = line.replace("input=0", "input=1", 1) if "input=0" in line else line.replace(" 18 ", " 19 ", 1)
            break
    (c4 / "i2c.trace").write_text("\n".join(lines4) + "\n", encoding="utf-8")
    check_neg("4. i2c-bus-perturbed (codec p1r37)", c4, "i2c.trace event #")

    # Control 5: Runaway-loop & trace-cap guard in nanovna-host-sim binary (must exit 3).
    if host_sim_bin is None or not host_sim_bin.is_file():
        print("[control FAIL] 5. runaway-loop-and-trace-cap: missing --host-sim-bin", file=sys.stderr)
        all_ok = False
    else:
        proc = subprocess.run([str(host_sim_bin), "cap-control"], text=True, capture_output=True)
        out = (proc.stdout + proc.stderr).strip()
        ok5 = proc.returncode == 3 and "loop step limit exceeded" in out and "i2c trace limit exceeded" in out
        tag5 = "OK-FAIL" if ok5 else "UNEXPECTED-PASS"
        print(f"[control {tag5}] 5. runaway-loop-and-trace-cap (exit={proc.returncode}): {out}")
        if not ok5:
            all_ok = False

    return 0 if all_ok else 1


def main(argv: list[str]) -> int:
    ap = argparse.ArgumentParser(description="Compare T11 host-sim record against T12a C oracle record.")
    ap.add_argument("--c-dir", type=Path, required=True, help="C oracle output directory")
    ap.add_argument("--rust-dir", type=Path, help="Rust host-sim output directory")
    ap.add_argument("--scenario", type=Path, help="Scenario file (.scn) for inline magnitude expectations")
    ap.add_argument("--data-tol", type=float, default=1e-5, help="Max normwise float diff vs C oracle")
    ap.add_argument("--allow-build-time-diff", action="store_true", help="Allow info Build Time line to differ")
    ap.add_argument("--json-out", type=Path, help="Optional JSON summary output path")
    ap.add_argument("--self-check", action="store_true", help="Run baseline + 5 negative controls on synthetic records")
    ap.add_argument("--work-dir", type=Path, help="Scratch directory under ~/.cache for --self-check")
    ap.add_argument("--host-sim-bin", type=Path, help="Path to nanovna-host-sim binary for control 5")
    args = ap.parse_args(argv)

    if args.self_check:
        if args.scenario is None or args.work_dir is None:
            ap.error("--self-check requires --scenario and --work-dir")
        return run_self_check(args.c_dir, args.scenario, args.work_dir, args.host_sim_bin)

    if args.rust_dir is None:
        ap.error("--rust-dir is required unless --self-check is given")
    ok, errs, summary = compare_records(
        args.c_dir,
        args.rust_dir,
        scenario=args.scenario,
        data_tol=args.data_tol,
        allow_build_time_diff=args.allow_build_time_diff,
    )
    if args.json_out:
        args.json_out.write_text(
            json.dumps({"ok": ok, "errors": errs, "summary": summary}, indent=2, sort_keys=True) + "\n",
            encoding="utf-8",
        )
    if ok:
        print(f"compare.py: PASS ({summary.get('console', {}).get('commands', 0)} commands, {len(summary.get('frames', {}))} frames)")
        return 0
    for e in errs:
        print(f"compare.py: FAIL: {e}", file=sys.stderr)
    return 1


if __name__ == "__main__":
    raise SystemExit(main(sys.argv[1:]))
