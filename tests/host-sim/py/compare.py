#!/usr/bin/env python3
"""Mechanical comparator and negative-control suite for T11 (Rust host-sim vs T12a C oracle).

Standard library only; invoke with `python3 -I -B`.

Comparison tiers (per accepted T11 M0 plan, lead Decision 6, R33 F1/F2, and R53):
  1. Independent per-bundle integrity & metadata checks (raw files differ across C and Rust):
     - SHA256SUMS: each bundle is verified against its own hashes (no malformed
       lines, missing targets, tampered files, or unhashed files), and both
       bundles must contain the same set of hashed file names.
     - manifest.json: exit_status == 0 on both sides, scenario SHA-256 matches
       --scenario on both sides, and production Rust records (schema
       "nanovna-host-sim/1" or containing "spi_timing") must match
       --expected-spi-timing (default "zero-tick"; C-vs-C fixtures without
       Rust schema/spi_timing stay accepted).
     - events.log: zero FAIL or "-> FAIL" lines on either side, and equal
       bus-level flash counts (flash_erases, flash_programs, flash_errors).
     - lcd.trace: candidate wire invariants only (non-zero RAMWR 2C, non-zero
       MADCTL 36, all MADCTL values 28). Raw LCD wire traces differ across C/Rust.
  2. Cross-language byte-exact / tick-stripped-exact checks:
     - Framebuffers (*.rgb565): identical file set, full-frame byte-exact.
     - Console bytes (console.bin): exact greeting, echoes, non-float replies
       (--allow-build-time-diff normalizes only the `Build Time:` line on
       `info` and never skips scenario assertions), capture replies, and
       trailing `ch> ` prompt presence on every segment.
     - flash.bin (required whenever flash_erases/flash_programs > 0, and
       compared whenever present on either side): byte-exact; flash.trace (if
       present on either side): tick-stripped exact.
     - i2c.trace: strict tick-stripped payload sequence exact.
  3. Stated-rule comparison:
     - Host float command replies (data, scan): exact `\r\n` line endings,
       exact single-space delimiters (no tabs/extra spaces), exact fixed-point
       decimal precision matching C (no scientific notation), exact integer
       frequency column in `scan`, exact row count, normwise diff vs C oracle
       <= data_tol (default 1e-5, per T11 M0 decision 96a2b6d0: host x86-64
       SSE floats vs C host oracle; ARM F072 bit-exactness lives in T12).
     - Scenario expectations (`expect-magnitude data`, `expect-magnitude scan`,
       `expect-capture`, `expect-reply`): bound to their exact preceding `send`
       command index; non-float replies and unevaluated expectations fail explicitly.
     - Virtual timestamps and C two-thread scheduler counters: not compared.
  4. Out of scope: ARM codegen/ABI/libgcc floats (T12 Unicorn), retained C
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
FIXED_FLOAT_RE = re.compile(rb"^-?(?:0|[1-9]\d*)\.\d+$")
INT_TOK_RE = re.compile(rb"^\d+$")
FLASH_KEYS = ("flash_erases", "flash_programs", "flash_errors")


def sha256_file(path: Path) -> str:
    return hashlib.sha256(path.read_bytes()).hexdigest()


def verify_sha256sums(rec_dir: Path, label: str, errors: list[str]) -> set[str]:
    sums_path = rec_dir / "SHA256SUMS"
    listed: set[str] = set()
    if not sums_path.is_file():
        errors.append(f"{label}: missing SHA256SUMS")
        return listed
    for lineno, line in enumerate(sums_path.read_text("utf-8").splitlines(), 1):
        parts = line.split()
        if len(parts) != 2:
            errors.append(f"{label}: SHA256SUMS:{lineno}: malformed line")
            continue
        want, fname = parts
        listed.add(fname)
        target = rec_dir / fname
        if not target.is_file():
            errors.append(f"{label}: SHA256SUMS references missing file {fname}")
            continue
        got = sha256_file(target)
        if got != want:
            errors.append(f"{label}: SHA256SUMS mismatch for {fname}: got {got[:12]} want {want[:12]}")
    on_disk = {p.name for p in rec_dir.iterdir() if p.is_file() and p.name not in ("SHA256SUMS", "manifest.json")}
    unhashed = sorted(on_disk - listed)
    if unhashed:
        errors.append(f"{label}: unhashed file(s) absent from SHA256SUMS: {unhashed}")
    return listed


def compare_file_sets(c_files: set[str], r_files: set[str], errors: list[str]) -> None:
    if c_files != r_files:
        errors.append(f"file set differs: C={sorted(c_files)} Rust={sorted(r_files)}")


def _manifest_scenario_sha(data: dict) -> str | None:
    scn = data.get("scenario")
    if isinstance(scn, dict) and isinstance(scn.get("sha256"), str):
        return scn["sha256"]
    if isinstance(data.get("scenario_sha256"), str):
        return data["scenario_sha256"]
    return None


def compare_manifest(
    c_dir: Path,
    r_dir: Path,
    scenario: Path | None,
    errors: list[str],
    summary: dict,
    expected_spi_timing: str = "zero-tick",
) -> None:
    cm = c_dir / "manifest.json"
    rm = r_dir / "manifest.json"
    want_sha = sha256_file(scenario) if (scenario is not None and scenario.is_file()) else None
    c_exit = None
    r_exit = None
    c_sha = None
    r_sha = None
    r_spi_timing = None
    for label, mp in (("C", cm), ("Rust", rm)):
        if not mp.is_file():
            errors.append(f"{label}: missing manifest.json")
            continue
        try:
            data = json.loads(mp.read_text("utf-8"))
            if not isinstance(data, dict):
                raise ValueError("expected JSON object")
        except (OSError, ValueError) as exc:
            errors.append(f"{label}: malformed manifest.json: {exc}")
            continue
        ex = data.get("exit_status")
        scn_sha = _manifest_scenario_sha(data)
        if label == "C":
            c_exit, c_sha = ex, scn_sha
        else:
            r_exit, r_sha = ex, scn_sha
            if "spi_timing" in data or data.get("schema") == "nanovna-host-sim/1":
                r_spi_timing = data.get("spi_timing")
                if r_spi_timing != expected_spi_timing:
                    errors.append(
                        f"manifest.json spi_timing mismatch (Rust): got {r_spi_timing!r} want {expected_spi_timing!r}"
                    )
        if ex != 0:
            errors.append(f"manifest.json exit_status: {label} exit_status={ex} (must be 0)")
        if want_sha is not None and scn_sha != want_sha:
            errors.append(
                f"manifest.json scenario sha256 mismatch ({label}): got {scn_sha!r} want {want_sha}"
            )
    summary["manifest"] = {
        "c_exit_status": c_exit,
        "rust_exit_status": r_exit,
        "scenario_sha256": want_sha,
        "c_scenario_sha256": c_sha,
        "rust_scenario_sha256": r_sha,
        "rust_spi_timing": r_spi_timing,
    }


def _parse_events_log(path: Path, label: str, errors: list[str]) -> dict[str, int] | None:
    if not path.is_file():
        errors.append(f"{label}: missing events.log")
        return None
    counts: dict[str, int] | None = None
    for line in path.read_text("utf-8").splitlines():
        parts = line.strip().split(None, 2)
        if len(parts) >= 2 and parts[1] == "FAIL":
            errors.append(f"{label}: events.log contains FAIL: {line.strip()}")
        elif " -> FAIL" in line:
            errors.append(f"{label}: events.log contains directive FAIL: {line.strip()}")
        if len(parts) >= 3 and parts[1] == "summary":
            kv = {}
            for tok in parts[2].split():
                if "=" in tok:
                    k, v = tok.split("=", 1)
                    if k in FLASH_KEYS:
                        try:
                            kv[k] = int(v)
                        except ValueError:
                            errors.append(f"{label}: events.log non-integer {tok}")
            counts = kv
    if counts is None or any(k not in counts for k in FLASH_KEYS):
        errors.append(f"{label}: events.log missing summary flash counts ({FLASH_KEYS})")
        return None
    return counts


def compare_events_log(
    c_dir: Path, r_dir: Path, errors: list[str], summary: dict
) -> tuple[dict[str, int] | None, dict[str, int] | None]:
    cc = _parse_events_log(c_dir / "events.log", "C", errors)
    rc = _parse_events_log(r_dir / "events.log", "Rust", errors)
    if cc is not None and rc is not None and cc != rc:
        errors.append(f"events.log flash counts differ: C={cc} Rust={rc}")
    summary["events_flash"] = {"c": cc, "rust": rc}
    return cc, rc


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


def split_console_segments(blob: bytes) -> tuple[bytes, bool, list[tuple[bytes, bytes, bool]]]:
    """Split console.bin into (greeting, greeting_has_prompt, [(cmd, reply, has_prompt), ...])."""
    idx = blob.find(PROMPT)
    if idx < 0:
        return blob, False, []
    greeting = blob[: idx + len(PROMPT)]
    pos = idx + len(PROMPT)
    segments: list[tuple[bytes, bytes, bool]] = []
    while pos < len(blob):
        eol = blob.find(b"\r\n", pos)
        if eol < 0:
            segments.append((blob[pos:], b"", False))
            break
        cmd = blob[pos:eol]
        reply_start = eol + 2
        if cmd.strip() == b"capture":
            found = None
            for cap_len in (153600, 307200):
                end = reply_start + cap_len
                if blob[end : end + len(PROMPT)] == PROMPT:
                    found = end
                    break
            if found is not None:
                segments.append((cmd, blob[reply_start:found], True))
                pos = found + len(PROMPT)
                continue
        nxt = blob.find(PROMPT, reply_start)
        if nxt < 0:
            segments.append((cmd, blob[reply_start:], False))
            break
        segments.append((cmd, blob[reply_start:nxt], True))
        pos = nxt + len(PROMPT)
    return greeting, True, segments


def _unescape_send(quoted: str) -> bytes:
    out = bytearray()
    i = 0
    raw = quoted.encode("utf-8")
    while i < len(raw):
        if raw[i] != 0x5C:  # backslash
            out.append(raw[i])
            i += 1
            continue
        i += 1
        if i >= len(raw):
            break
        c = raw[i]
        if c == ord("r"):
            out.append(0x0D)
        elif c == ord("n"):
            out.append(0x0A)
        elif c == ord("t"):
            out.append(0x09)
        elif c == ord("x") and i + 2 < len(raw):
            out.append(int(raw[i + 1 : i + 3].decode("ascii"), 16))
            i += 2
        else:
            out.append(c)
        i += 1
    return bytes(out)


def parse_scenario_expectations(scenario_path: Path | None, errors: list[str]) -> list[dict]:
    """Parse scenario expectations and bind each to its exact preceding `send` command index."""
    if scenario_path is None or not scenario_path.is_file():
        errors.append(f"missing scenario file: {scenario_path}")
        return []
    exps: list[dict] = []
    cmd_count = 0
    last_cmd_idx: int | None = None
    last_frame: str | None = None
    for lineno, raw_line in enumerate(scenario_path.read_text("utf-8").splitlines(), 1):
        # Strip comment outside double quotes.
        in_q = False
        cleaned = []
        i = 0
        while i < len(raw_line):
            ch = raw_line[i]
            if ch == "\\" and in_q and i + 1 < len(raw_line):
                cleaned.append(ch)
                cleaned.append(raw_line[i + 1])
                i += 2
                continue
            if ch == '"':
                in_q = not in_q
            if ch == "#" and not in_q:
                break
            cleaned.append(ch)
            i += 1
        line = "".join(cleaned).strip()
        if not line:
            continue
        if line.startswith("send ") or line == "send":
            m = re.match(r'^send\s+"((?:\\.|[^"\\])*)"$', line)
            if not m:
                errors.append(f"scenario line {lineno}: malformed send directive")
                continue
            payload = _unescape_send(m.group(1))
            # Each \r submits one console command.
            n_cmds = max(1, payload.count(b"\r"))
            for _ in range(n_cmds):
                last_cmd_idx = cmd_count
                cmd_count += 1
            continue
        toks = line.split()
        if toks[0] == "frame" and len(toks) == 2:
            last_frame = toks[1]
        elif toks[0] == "expect-capture":
            exps.append({"kind": "capture", "cmd_idx": last_cmd_idx, "frame": last_frame, "line": lineno})
        elif toks[0] == "expect-reply":
            m_rep = re.match(r'^expect-reply\s+"((?:\\.|[^"\\])*)"$', line)
            if not m_rep:
                errors.append(f"scenario line {lineno}: malformed expect-reply directive")
                continue
            exps.append({"kind": "reply", "cmd_idx": last_cmd_idx, "bytes": _unescape_send(m_rep.group(1)), "line": lineno})
        elif toks[0] == "expect-magnitude":
            rec: dict = {"kind": toks[1] if len(toks) >= 2 else "", "cmd_idx": last_cmd_idx, "line": lineno}
            bad_mag = len(toks) < 2 or rec["kind"] not in ("data", "scan")
            for t in toks[2:]:
                if "=" not in t:
                    bad_mag = True
                    break
                k, v = t.split("=", 1)
                try:
                    rec[k] = int(v) if k == "points" else float(v)
                except ValueError:
                    bad_mag = True
                    break
            if not bad_mag:
                if "tol" not in rec:
                    bad_mag = True
                elif rec["kind"] == "data" and "s" not in rec:
                    bad_mag = True
                elif rec["kind"] == "scan" and "s11" not in rec and "s21" not in rec:
                    bad_mag = True
            if bad_mag:
                errors.append(f"scenario line {lineno}: malformed expect-magnitude directive")
                continue
            exps.append(rec)
    return exps


def _parse_strict_numeric_reply(
    name: str,
    reply: bytes,
    *,
    has_freq: bool,
    allow_trailing_space: bool,
) -> tuple[bool, list[bool], list[list[bytes]], str | None]:
    """Parse a strict CRLF, single-space-delimited numeric reply (data or scan).

    Returns (trailing_crlf, row_trailing_spaces, rows_of_raw_tokens, error_reason).
    Rejects bare LF/CR, tabs, multiple/leading spaces, unexpected trailing space,
    and non-fixed floats (e.g. scientific notation).
    """
    if not reply:
        return False, [], [], "empty reply"
    stripped = reply.replace(b"\r\n", b"")
    if b"\n" in stripped or b"\r" in stripped:
        return False, [], [], "line-ending syntax differs (bare LF/CR)"
    trailing_crlf = reply.endswith(b"\r\n")
    lines = reply.split(b"\r\n")
    if trailing_crlf:
        lines = lines[:-1]
    rows: list[list[bytes]] = []
    row_ts: list[bool] = []
    for r_i, raw in enumerate(lines):
        if b"\t" in raw:
            return trailing_crlf, [], [], f"row {r_i}: delimiter/syntax differs (tab character)"
        if not raw or raw.startswith(b" ") or b"  " in raw:
            return trailing_crlf, [], [], f"row {r_i}: delimiter/syntax differs (whitespace)"
        ts = raw.endswith(b" ")
        if ts:
            if not allow_trailing_space:
                return trailing_crlf, [], [], f"row {r_i}: delimiter/syntax differs (trailing space)"
            raw = raw[:-1]
            if not raw or raw.endswith(b" "):
                return trailing_crlf, [], [], f"row {r_i}: delimiter/syntax differs (whitespace)"
        parts = raw.split(b" ")
        for c_j, tok in enumerate(parts):
            if has_freq and c_j == 0:
                if not INT_TOK_RE.match(tok):
                    return trailing_crlf, [], [], f"row {r_i} col 0: frequency syntax invalid {tok!r}"
            else:
                if not FIXED_FLOAT_RE.match(tok):
                    return trailing_crlf, [], [], f"row {r_i} col {c_j}: number format differs ({tok!r} not fixed-point)"
        rows.append(parts)
        row_ts.append(ts)
    return trailing_crlf, row_ts, rows, None


def _compare_numeric_reply(
    idx: int,
    name: str,
    cmd_args: list[str],
    crep: bytes,
    rrep: bytes,
    data_tol: float,
    bound_exps: list[dict],
    evaluated: set[int],
    errors: list[str],
) -> tuple[float, float]:
    scan_mask = 0
    if name == "scan":
        scan_mask = int(cmd_args[4]) if len(cmd_args) >= 5 and cmd_args[4].isdigit() else 0
        if (scan_mask & 7) == 0 or (scan_mask & 0x80):
            if crep != rrep:
                errors.append(f"console cmd #{idx} (scan): non-text reply differs")
            for exp in bound_exps:
                if exp["kind"] in ("data", "scan"):
                    evaluated.add(exp["_idx"])
                    errors.append(f"expect-magnitude {exp['kind']} on cmd #{idx}: scan outmask={scan_mask} has no text floats")
            return 0.0, 0.0
    has_freq = (name == "scan") and bool(scan_mask & 1)
    allow_ts = name == "scan"
    c_crlf, c_ts, crows, c_err = _parse_strict_numeric_reply(
        name, crep, has_freq=has_freq, allow_trailing_space=allow_ts
    )
    r_crlf, r_ts, rrows, r_err = _parse_strict_numeric_reply(
        name, rrep, has_freq=has_freq, allow_trailing_space=allow_ts
    )
    if c_err is not None:
        # C reply itself is non-float (e.g., usage/error reply): compare exact bytes,
        # and fail any expect-magnitude bound to this command!
        if crep != rrep:
            errors.append(f"console cmd #{idx} ({name}): non-float reply differs")
        for exp in bound_exps:
            if exp["kind"] in ("data", "scan"):
                evaluated.add(exp["_idx"])
                errors.append(f"expect-magnitude {exp['kind']} on cmd #{idx}: non-float reply ({c_err})")
        return 0.0, 0.0
    if r_err is not None:
        errors.append(f"console cmd #{idx} ({name}) {r_err}")
        for exp in bound_exps:
            if exp["kind"] in ("data", "scan"):
                evaluated.add(exp["_idx"])
        return 0.0, 0.0
    if c_crlf != r_crlf:
        errors.append(f"console cmd #{idx} ({name}): line-ending syntax differs (trailing CRLF C={c_crlf} Rust={r_crlf})")
        for exp in bound_exps:
            if exp["kind"] in ("data", "scan"):
                evaluated.add(exp["_idx"])
        return 0.0, 0.0
    if len(crows) != len(rrows):
        errors.append(f"console cmd #{idx} ({name}): row count C={len(crows)} Rust={len(rrows)}")
        for exp in bound_exps:
            if exp["kind"] in ("data", "scan"):
                evaluated.add(exp["_idx"])
        return 0.0, 0.0

    expected_scan_cols = (
        int(bool(scan_mask & 1))
        + 2 * int(bool(scan_mask & 2))
        + 2 * int(bool(scan_mask & 4))
    )
    max_diff = 0.0
    max_dev = 0.0
    for r_i, (cr, rr) in enumerate(zip(crows, rrows)):
        if c_ts[r_i] != r_ts[r_i]:
            errors.append(
                f"console cmd #{idx} ({name}) row {r_i}: delimiter/syntax differs (trailing space C={c_ts[r_i]} Rust={r_ts[r_i]})"
            )
            continue
        if len(cr) != len(rr):
            errors.append(f"console cmd #{idx} ({name}) row {r_i}: col count C={len(cr)} Rust={len(rr)}")
            break
        # Strict per-column syntax & precision check against C.
        fmt_bad = False
        for c_j, (ctok, rtok) in enumerate(zip(cr, rr)):
            if has_freq and c_j == 0:
                if ctok != rtok:
                    errors.append(f"console cmd #{idx} (scan) row {r_i} col 0: frequency differs C={ctok!r} Rust={rtok!r}")
                    fmt_bad = True
            else:
                c_dec = len(ctok.split(b".", 1)[1])
                r_dec = len(rtok.split(b".", 1)[1])
                if c_dec != r_dec:
                    errors.append(
                        f"console cmd #{idx} ({name}) row {r_i} col {c_j}: number format differs "
                        f"(decimal digits C={c_dec} Rust={r_dec}, C={ctok!r} Rust={rtok!r})"
                    )
                    fmt_bad = True
        if fmt_bad:
            continue
        if name == "data":
            if len(cr) != 2:
                errors.append(f"console cmd #{idx} (data) row {r_i}: expected 2 columns, got {len(cr)}")
                continue
            c0, c1 = float(cr[0]), float(cr[1])
            r0, r1 = float(rr[0]), float(rr[1])
            diff = math.hypot(r0 - c0, r1 - c1)
            max_diff = max(max_diff, diff)
            if diff > data_tol:
                errors.append(
                    f"console cmd #{idx} (data) row {r_i}: |Rust-C|={diff:.3e} > tol {data_tol:.3e}"
                )
        else:
            if len(cr) != expected_scan_cols:
                errors.append(
                    f"console cmd #{idx} (scan) row {r_i}: expected {expected_scan_cols} columns for outmask={scan_mask}, got {len(cr)}"
                )
                continue
            first_float = 1 if has_freq else 0
            for p_start in range(first_float, len(cr), 2):
                c0, c1 = float(cr[p_start]), float(cr[p_start + 1])
                r0, r1 = float(rr[p_start]), float(rr[p_start + 1])
                diff = math.hypot(r0 - c0, r1 - c1)
                max_diff = max(max_diff, diff)
                if diff > data_tol:
                    errors.append(
                        f"console cmd #{idx} (scan) row {r_i} cols {p_start}:{p_start+1}: |Rust-C|={diff:.3e} > tol {data_tol:.3e}"
                    )

    # Evaluate every scenario magnitude expectation bound to this exact command.
    for exp in bound_exps:
        if exp["kind"] == "data":
            evaluated.add(exp["_idx"])
            if name != "data":
                errors.append(f"expect-magnitude data bound to non-data cmd #{idx} ({name})")
                continue
            if "points" in exp and len(rrows) != exp["points"]:
                errors.append(f"console cmd #{idx} (data): expected {exp['points']} rows, got {len(rrows)}")
            for r_i, rr in enumerate(rrows):
                if len(rr) != 2:
                    break
                dev = abs(math.hypot(float(rr[0]), float(rr[1])) - exp["s"])
                max_dev = max(max_dev, dev)
                if dev > exp["tol"]:
                    errors.append(
                        f"console cmd #{idx} (data) row {r_i}: |mag-{exp['s']}|={dev:.3e} > tol {exp['tol']:.3e}"
                    )
        elif exp["kind"] == "scan":
            evaluated.add(exp["_idx"])
            if name != "scan":
                errors.append(f"expect-magnitude scan bound to non-scan cmd #{idx} ({name})")
                continue
            outmask = scan_mask
            has_freq = bool(outmask & 1)
            has_s11 = bool(outmask & 2)
            has_s21 = bool(outmask & 4)
            col = 1 if has_freq else 0
            s11_cols = (col, col + 1) if has_s11 else None
            if has_s11:
                col += 2
            s21_cols = (col, col + 1) if has_s21 else None
            for r_i, rr in enumerate(rrows):
                if "s11" in exp:
                    if s11_cols is None or s11_cols[1] >= len(rr):
                        errors.append(f"console cmd #{idx} (scan) row {r_i}: s11 columns missing")
                        break
                    dev = abs(math.hypot(float(rr[s11_cols[0]]), float(rr[s11_cols[1]])) - exp["s11"])
                    max_dev = max(max_dev, dev)
                    if dev > exp["tol"]:
                        errors.append(
                            f"console cmd #{idx} (scan) row {r_i}: |s11-{exp['s11']}|={dev:.3e} > tol {exp['tol']:.3e}"
                        )
                if "s21" in exp:
                    if s21_cols is None or s21_cols[1] >= len(rr):
                        errors.append(f"console cmd #{idx} (scan) row {r_i}: s21 columns missing")
                        break
                    dev = abs(math.hypot(float(rr[s21_cols[0]]), float(rr[s21_cols[1]])) - exp["s21"])
                    max_dev = max(max_dev, dev)
                    if dev > exp["tol"]:
                        errors.append(
                            f"console cmd #{idx} (scan) row {r_i}: |s21-{exp['s21']}|={dev:.3e} > tol {exp['tol']:.3e}"
                        )
    return max_diff, max_dev


def _evaluate_non_magnitude_exp(
    idx: int,
    name: str,
    rrep: bytes,
    r_dir: Path,
    b: dict,
    errors: list[str],
) -> bool:
    if b["kind"] == "capture":
        if name != "capture":
            errors.append(f"expect-capture bound to non-capture cmd #{idx} ({name})")
            return True
        fname = b.get("frame")
        fp = (r_dir / f"{fname}.rgb565") if fname else None
        if fp is None or not fp.is_file():
            errors.append(f"expect-capture on cmd #{idx}: missing frame {fname}.rgb565")
        elif rrep != fp.read_bytes():
            errors.append(f"expect-capture on cmd #{idx}: capture bytes differ from {fname}.rgb565")
        return True
    if b["kind"] == "reply":
        if rrep != b["bytes"]:
            errors.append(f"expect-reply on cmd #{idx}: got {rrep!r} want {b['bytes']!r}")
        return True
    return False


def _normalize_info_build_time(reply: bytes) -> list[bytes]:
    return [
        b"Build Time: <normalized>" if line.startswith(b"Build Time:") else line
        for line in reply.split(b"\r\n")
    ]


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
    cg, c_gp, c_segs = split_console_segments(cb)
    rg, r_gp, r_segs = split_console_segments(rb)
    if cg != rg or c_gp != r_gp:
        errors.append(f"console greeting differs: C={cg!r} Rust={rg!r}")
    if len(c_segs) != len(r_segs):
        errors.append(f"console command count differs: C={len(c_segs)} Rust={len(r_segs)}")
        return

    by_cmd: dict[int, list[dict]] = {}
    evaluated: set[int] = set()
    for e_idx, exp in enumerate(expectations):
        cid = exp.get("cmd_idx")
        if cid is None:
            errors.append(f"unevaluated scenario expectation: line {exp.get('line')} ({exp.get('kind')}) has no preceding send")
            evaluated.add(e_idx)
        else:
            by_cmd.setdefault(cid, []).append({**exp, "_idx": e_idx})

    max_float_diff = 0.0
    max_dut_dev = 0.0
    for idx, ((ccmd, crep, c_has_p), (rcmd, rrep, r_has_p)) in enumerate(zip(c_segs, r_segs)):
        if ccmd != rcmd:
            errors.append(f"console cmd #{idx}: echo differs C={ccmd!r} Rust={rcmd!r}")
            continue
        verb = ccmd.decode("ascii", "replace").strip().split()
        name = verb[0] if verb else ""
        if c_has_p != r_has_p:
            errors.append(
                f"console cmd #{idx} ({name}): trailing prompt differs (C={c_has_p} Rust={r_has_p})"
            )
        bound = by_cmd.get(idx, [])
        remaining: list[dict] = []
        for b in bound:
            if _evaluate_non_magnitude_exp(idx, name, rrep, r_dir, b, errors):
                evaluated.add(b["_idx"])
            else:
                remaining.append(b)
        if name in ("data", "scan"):
            d_diff, d_dev = _compare_numeric_reply(
                idx, name, verb, crep, rrep, data_tol, remaining, evaluated, errors
            )
            max_float_diff = max(max_float_diff, d_diff)
            max_dut_dev = max(max_dut_dev, d_dev)
        else:
            if name == "info" and allow_build_time_diff:
                if _normalize_info_build_time(crep) != _normalize_info_build_time(rrep):
                    errors.append(f"console cmd #{idx} (info): non-Build-Time lines differ")
            elif crep != rrep:
                errors.append(
                    f"console cmd #{idx} ({name}): reply differs (C {len(crep)}B vs Rust {len(rrep)}B)"
                )
            for b in remaining:
                if b["kind"] in ("data", "scan"):
                    evaluated.add(b["_idx"])
                    errors.append(f"expect-magnitude {b['kind']} bound to non-numeric cmd #{idx} ({name})")

    for e_idx, exp in enumerate(expectations):
        if e_idx not in evaluated:
            errors.append(
                f"unevaluated scenario expectation: line {exp.get('line')} ({exp.get('kind')}) bound to cmd #{exp.get('cmd_idx')}"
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
        elif toks[0] == "36":
            madctls.append(toks[1] if len(toks) >= 2 else "<missing>")
    if ramwr == 0:
        errors.append("lcd.trace has zero RAMWR (2C) commands")
    if not madctls:
        errors.append("lcd.trace has zero MADCTL (36) commands")
    bad_madctl = [m for m in madctls if m.upper() != "28"]
    if bad_madctl:
        errors.append(f"lcd.trace has unexpected MADCTL value(s): {bad_madctl}")
    summary["lcd_trace"] = {"ramwr_commands": ramwr, "madctl_writes": madctls}


def compare_flash(
    c_dir: Path,
    r_dir: Path,
    c_counts: dict[str, int] | None,
    r_counts: dict[str, int] | None,
    errors: list[str],
    summary: dict,
) -> None:
    cf = c_dir / "flash.bin"
    rf = r_dir / "flash.bin"
    flash_written = any(
        (counts or {}).get("flash_erases", 0) > 0 or (counts or {}).get("flash_programs", 0) > 0
        for counts in (c_counts, r_counts)
    )
    if flash_written and (not cf.is_file() or not rf.is_file()):
        errors.append(
            f"flash.bin required when flash_erases/flash_programs > 0 "
            f"(C={cf.is_file()} Rust={rf.is_file()})"
        )
    elif cf.is_file() or rf.is_file():
        if not cf.is_file() or not rf.is_file():
            errors.append(f"flash.bin presence differs (C={cf.is_file()} Rust={rf.is_file()})")
        else:
            cb = cf.read_bytes()
            rb = rf.read_bytes()
            if cb != rb:
                errors.append(f"flash.bin differs (C={len(cb)}B Rust={len(rb)}B)")
            summary["flash_bin"] = {"status": "exact" if cb == rb else "mismatch", "bytes": len(cb)}
    ct = c_dir / "flash.trace"
    rt = r_dir / "flash.trace"
    if ct.is_file() or rt.is_file():
        if not ct.is_file() or not rt.is_file():
            errors.append(f"flash.trace presence differs (C={ct.is_file()} Rust={rt.is_file()})")
        else:
            cl = strip_tick_lines(ct)
            rl = strip_tick_lines(rt)
            if cl != rl:
                errors.append(f"flash.trace differs (C={len(cl)} ops Rust={len(rl)} ops)")


def compare_records(
    c_dir: Path,
    r_dir: Path,
    scenario: Path,
    data_tol: float = 1e-5,
    allow_build_time_diff: bool = False,
    expected_spi_timing: str = "zero-tick",
) -> tuple[bool, list[str], dict]:
    errors: list[str] = []
    summary: dict = {}
    c_files = verify_sha256sums(c_dir, "C", errors)
    r_files = verify_sha256sums(r_dir, "Rust", errors)
    compare_file_sets(c_files, r_files, errors)
    compare_manifest(c_dir, r_dir, scenario, errors, summary, expected_spi_timing=expected_spi_timing)
    c_flash_counts, r_flash_counts = compare_events_log(c_dir, r_dir, errors, summary)
    compare_framebuffers(c_dir, r_dir, errors, summary)
    expectations = parse_scenario_expectations(scenario, errors)
    if (c_dir / "console.bin").is_file() and (r_dir / "console.bin").is_file():
        compare_console(c_dir, r_dir, data_tol, allow_build_time_diff, expectations, errors, summary)
    else:
        errors.append("missing console.bin in C or Rust record")
    compare_i2c_trace(c_dir, r_dir, errors, summary)
    compare_lcd_trace(r_dir, errors, summary)
    compare_flash(c_dir, r_dir, c_flash_counts, r_flash_counts, errors, summary)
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


def _bind_manifest_scenario(
    rec_dir: Path,
    scn: Path,
    *,
    rust_schema: bool = False,
    spi_timing: str | None = "zero-tick",
) -> None:
    mp = rec_dir / "manifest.json"
    data = json.loads(mp.read_text("utf-8"))
    digest = sha256_file(scn)
    if rust_schema:
        data.pop("scenario", None)
        data["schema"] = "nanovna-host-sim/1"
        data["scenario"] = scn.stem
        data["scenario_sha256"] = digest
        if spi_timing is not None:
            data["spi_timing"] = spi_timing
        else:
            data.pop("spi_timing", None)
    elif isinstance(data.get("scenario"), dict):
        data["scenario"]["sha256"] = digest
    else:
        data["scenario_sha256"] = digest
    mp.write_text(json.dumps(data, indent=2) + "\n", encoding="utf-8")


def build_self_check_cases(
    c_dir: Path,
    scenario: Path,
    work_dir: Path,
) -> tuple[list[tuple], list[tuple]]:
    if str(work_dir.resolve()).startswith(("/tmp/", "/var/tmp/")):
        raise ValueError(f"compare.py: refusing work dir under /tmp: {work_dir}")
    work_dir.mkdir(parents=True, exist_ok=True)
    pos_cases: list[tuple] = []
    neg_cases: list[tuple] = []

    # Positive control: C record vs tick-shifted copy using Rust flat manifest schema.
    base_copy = _make_copy(c_dir, work_dir / "ctrl-baseline")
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
    _bind_manifest_scenario(base_copy, scenario, rust_schema=True)
    _resign_sums(base_copy)
    pos_cases.append(("baseline synthetic copy (tick-shifted, Rust manifest schema)", c_dir, base_copy, scenario, False))

    # Positive control: info Build Time line difference accepted under --allow-build-time-diff
    # (also acts as a C-vs-C fixture without Rust schema/spi_timing).
    bt_copy = _make_copy(c_dir, work_dir / "ctrl-info-bt-ok")
    raw_bt = (bt_copy / "console.bin").read_bytes()
    bt_idx = raw_bt.index(b"Build Time: ")
    bt_eol = raw_bt.index(b"\r\n", bt_idx)
    (bt_copy / "console.bin").write_bytes(raw_bt[:bt_idx] + b"Build Time: Dec 31 2099 - 23:59:59" + raw_bt[bt_eol:])
    _resign_sums(bt_copy)
    pos_cases.append(("allow-build-time-diff positive control (C-vs-C schema)", c_dir, bt_copy, scenario, True))

    def check_neg(
        name: str,
        rec: Path,
        expected_substr: str,
        *,
        ref_dir: Path = c_dir,
        scn: Path = scenario,
        resign: bool = True,
        allow_build_time_diff: bool = False,
    ) -> None:
        if resign:
            _resign_sums(rec)
        neg_cases.append((name, ref_dir, rec, scn, expected_substr, allow_build_time_diff))

    # 1. SHA256SUMS integrity (tampered file + unhashed extra file; R33b B:77).
    c_sha = _make_copy(c_dir, work_dir / "ctrl-sha256")
    (c_sha / "i2c.trace").write_bytes((c_sha / "i2c.trace").read_bytes() + b" ")
    check_neg("sha256sums-tampered", c_sha, "SHA256SUMS mismatch for i2c.trace", resign=False)

    c_unh = _make_copy(c_dir, work_dir / "ctrl-unhashed")
    (c_unh / "unhashed.bin").write_bytes(b"stray")
    check_neg("sha256sums-unhashed-file", c_unh, "unhashed file(s) absent from SHA256SUMS", resign=False)

    # 2. File set equality (extra file in candidate, e.g. unexpected flash.bin).
    c_fset = _make_copy(c_dir, work_dir / "ctrl-fileset")
    (c_fset / "extra.bin").write_bytes(b"stray")
    check_neg("file-set-extra-file", c_fset, "file set differs:")

    # 3. manifest.json exit_status != 0 and missing manifest.json.
    c_exit = _make_copy(c_dir, work_dir / "ctrl-exit-status")
    mf = json.loads((c_exit / "manifest.json").read_text("utf-8"))
    mf["exit_status"] = 3
    (c_exit / "manifest.json").write_text(json.dumps(mf, indent=2) + "\n", encoding="utf-8")
    check_neg("manifest-exit-status-nonzero", c_exit, "manifest.json exit_status:")

    c_mfs = _make_copy(c_dir, work_dir / "ctrl-manifest-missing")
    (c_mfs / "manifest.json").unlink()
    check_neg("manifest-missing", c_mfs, "Rust: missing manifest.json")

    # R33d LOW 2: truncated/malformed manifest.json (:98).
    c_mtrunc = _make_copy(c_dir, work_dir / "ctrl-manifest-truncated")
    (c_mtrunc / "manifest.json").write_text('{"exit_status": 0', encoding="utf-8")
    check_neg("manifest-truncated", c_mtrunc, "Rust: malformed manifest.json:")

    # R33d LOW 1: empty --scenario file and mismatched Rust scenario_sha256 MUST fail.
    scn_empty = work_dir / "ctrl-empty.scn"
    scn_empty.write_text("", encoding="utf-8")
    c_empty = _make_copy(c_dir, work_dir / "ctrl-empty-scn-cand")
    check_neg("manifest-scenario-empty-file", c_empty, "manifest.json scenario sha256 mismatch (C):", scn=scn_empty)

    c_rsha = _make_copy(c_dir, work_dir / "ctrl-manifest-rust-sha")
    _bind_manifest_scenario(c_rsha, scn_empty, rust_schema=True)
    check_neg("manifest-scenario-sha256-mismatch-rust", c_rsha, "manifest.json scenario sha256 mismatch (Rust):")

    # 4. events.log flash counts differ and missing summary line (R33d LOW 2:133).
    c_evf = _make_copy(c_dir, work_dir / "ctrl-events-flash")
    ev_txt = (c_evf / "events.log").read_text("utf-8").replace("flash_erases=0", "flash_erases=1")
    (c_evf / "events.log").write_text(ev_txt, encoding="utf-8")
    check_neg("events-log-flash-counts-differ", c_evf, "events.log flash counts differ:")

    c_nosum = _make_copy(c_dir, work_dir / "ctrl-events-no-summary")
    ev_lines = [l for l in (c_nosum / "events.log").read_text("utf-8").splitlines() if " summary " not in l]
    (c_nosum / "events.log").write_text("\n".join(ev_lines) + "\n", encoding="utf-8")
    check_neg("events-log-missing-summary", c_nosum, "Rust: events.log missing summary flash counts")

    # 5. events.log contains a FAIL line or a "-> FAIL" directive line (R33b E).
    c_fail = _make_copy(c_dir, work_dir / "ctrl-events-fail")
    (c_fail / "events.log").write_text(
        (c_fail / "events.log").read_text("utf-8") + "134825 FAIL synthetic failure\n", encoding="utf-8"
    )
    check_neg("events-log-fail-line", c_fail, "events.log contains FAIL:")

    c_dfail = _make_copy(c_dir, work_dir / "ctrl-events-directive-fail")
    (c_dfail / "events.log").write_text(
        (c_dfail / "events.log").read_text("utf-8")
        + "134825 expect-magnitude data s=0.5 points=101 tol=1e-4 -> FAIL 101 rows, largest deviation 1.000e-01\n",
        encoding="utf-8",
    )
    check_neg("events-log-directive-fail", c_dfail, "events.log contains directive FAIL:")

    # 6. flash.bin and flash.trace comparisons (when both records contain them).
    f_ref = _make_copy(c_dir, work_dir / "ctrl-flash-ref")
    f_cand = _make_copy(c_dir, work_dir / "ctrl-flash-cand")
    (f_ref / "flash.bin").write_bytes(b"\xff" * 64)
    (f_cand / "flash.bin").write_bytes(b"\xff" * 63 + b"\x00")
    _resign_sums(f_ref)
    check_neg("flash-bin-differs", f_cand, "flash.bin differs", ref_dir=f_ref)

    ft_ref = _make_copy(c_dir, work_dir / "ctrl-flashtrace-ref")
    ft_cand = _make_copy(c_dir, work_dir / "ctrl-flashtrace-cand")
    (ft_ref / "flash.trace").write_text("100 E 0801f800\n", encoding="utf-8")
    (ft_cand / "flash.trace").write_text("200 E 0801f000\n", encoding="utf-8")
    _resign_sums(ft_ref)
    check_neg("flash-trace-differs", ft_cand, "flash.trace differs", ref_dir=ft_ref)

    # R33b C: equal non-zero flash_erases/flash_programs with no flash.bin on either side MUST fail.
    fn_ref = _make_copy(c_dir, work_dir / "ctrl-flash-missing-ref")
    fn_cand = _make_copy(c_dir, work_dir / "ctrl-flash-missing-cand")
    for d in (fn_ref, fn_cand):
        (d / "flash.bin").unlink(missing_ok=True)
        ev_w = (d / "events.log").read_text("utf-8").replace("flash_erases=0 flash_programs=0", "flash_erases=1 flash_programs=58")
        (d / "events.log").write_text(ev_w, encoding="utf-8")
    _resign_sums(fn_ref)
    check_neg(
        "flash-written-without-flash-bin",
        fn_cand,
        "flash.bin required when flash_erases/flash_programs > 0",
        ref_dir=fn_ref,
    )

    # R33d LOW 3: flash.bin demanded for flash_programs > 0 alone (erases=0) and from Rust counts alone (C=0).
    fp_ref = _make_copy(c_dir, work_dir / "ctrl-flash-prog-only-ref")
    fp_cand = _make_copy(c_dir, work_dir / "ctrl-flash-prog-only-cand")
    for d in (fp_ref, fp_cand):
        (d / "flash.bin").unlink(missing_ok=True)
        ev_p = (d / "events.log").read_text("utf-8").replace("flash_programs=0", "flash_programs=58")
        (d / "events.log").write_text(ev_p, encoding="utf-8")
    _resign_sums(fp_ref)
    check_neg(
        "flash-programs-only-without-flash-bin",
        fp_cand,
        "flash.bin required when flash_erases/flash_programs > 0",
        ref_dir=fp_ref,
    )

    fr_ref = _make_copy(c_dir, work_dir / "ctrl-flash-rust-only-ref")
    fr_cand = _make_copy(c_dir, work_dir / "ctrl-flash-rust-only-cand")
    (fr_ref / "flash.bin").unlink(missing_ok=True)
    (fr_cand / "flash.bin").unlink(missing_ok=True)
    _resign_sums(fr_ref)
    ev_r = (fr_cand / "events.log").read_text("utf-8").replace("flash_programs=0", "flash_programs=58")
    (fr_cand / "events.log").write_text(ev_r, encoding="utf-8")
    check_neg(
        "flash-rust-only-without-flash-bin",
        fr_cand,
        "flash.bin required when flash_erases/flash_programs > 0",
        ref_dir=fr_ref,
    )

    # 7. Console greeting differs.
    c_greet = _make_copy(c_dir, work_dir / "ctrl-greeting")
    raw_g = (c_greet / "console.bin").read_bytes().replace(b"NanoVNA Shell", b"NanoVNA Xhell", 1)
    (c_greet / "console.bin").write_bytes(raw_g)
    check_neg("console-greeting-differs", c_greet, "console greeting differs:")

    # 8. Console command echo differs.
    c_echo = _make_copy(c_dir, work_dir / "ctrl-echo")
    raw_e = (c_echo / "console.bin").read_bytes().replace(b"ch> sweep\r\n", b"ch> sweeX\r\n", 1)
    (c_echo / "console.bin").write_bytes(raw_e)
    check_neg("console-cmd-echo-differs", c_echo, "echo differs")

    # 9. Final trailing `ch> ` prompt missing (R33 F1b).
    c_prm = _make_copy(c_dir, work_dir / "ctrl-trailing-prompt")
    raw_p = (c_prm / "console.bin").read_bytes()
    if not raw_p.endswith(PROMPT):
        raise ValueError("C record console.bin does not end with ch> ")
    (c_prm / "console.bin").write_bytes(raw_p[: -len(PROMPT)])
    check_neg("console-trailing-prompt-missing", c_prm, "trailing prompt differs")

    # 10. Non-float console reply byte flip (`sweep`) and command count mismatch (R33b B:525).
    c_swp = _make_copy(c_dir, work_dir / "ctrl-console-sweep")
    raw_s = bytearray((c_swp / "console.bin").read_bytes())
    spos = raw_s.index(b"ch> sweep\r\n") + len(b"ch> sweep\r\n")
    raw_s[spos] ^= 0x01
    (c_swp / "console.bin").write_bytes(bytes(raw_s))
    check_neg("console-nonfloat-byte-flipped", c_swp, "(sweep): reply differs")

    c_ccnt = _make_copy(c_dir, work_dir / "ctrl-cmd-count")
    raw_cc = (c_ccnt / "console.bin").read_bytes()
    cut = raw_cc.index(b"ch> data 0\r\n") + len(PROMPT)
    (c_ccnt / "console.bin").write_bytes(raw_cc[:cut])
    check_neg("console-cmd-count-differs", c_ccnt, "console command count differs:")

    # R33d LOW 2: different non-Build-Time info reply under --allow-build-time-diff (:569).
    c_info = _make_copy(c_dir, work_dir / "ctrl-info-non-bt")
    raw_inf = (c_info / "console.bin").read_bytes().replace(b"Board: NanoVNA", b"Board: XanoVNA", 1)
    (c_info / "console.bin").write_bytes(raw_inf)
    check_neg(
        "info-non-build-time-differs",
        c_info,
        "(info): non-Build-Time lines differ",
        allow_build_time_diff=True,
    )


    # 11. Data row count differs (drop last row of `data 0`).
    c_rcnt = _make_copy(c_dir, work_dir / "ctrl-row-count")
    raw_rc = (c_rcnt / "console.bin").read_bytes()
    dpos = raw_rc.index(b"ch> data 0\r\n") + len(b"ch> data 0\r\n")
    dend = raw_rc.index(PROMPT, dpos)
    dlines = raw_rc[dpos:dend].split(b"\r\n")[:-1]
    (c_rcnt / "console.bin").write_bytes(raw_rc[:dpos] + b"\r\n".join(dlines[:-1]) + b"\r\n" + raw_rc[dend:])
    check_neg("data-row-count-differs", c_rcnt, "(data): row count")

    # 12. Data delimiter syntax differs (tab instead of single space, R33 F1c).
    c_tab = _make_copy(c_dir, work_dir / "ctrl-data-tab")
    raw_t = (c_tab / "console.bin").read_bytes()
    tpos = raw_t.index(b"ch> data 0\r\n") + len(b"ch> data 0\r\n")
    teol = raw_t.index(b"\r\n", tpos)
    (c_tab / "console.bin").write_bytes(raw_t[:tpos] + raw_t[tpos:teol].replace(b" ", b"\t", 1) + raw_t[teol:])
    check_neg("data-delimiter-tab", c_tab, "delimiter/syntax differs")

    # 13. Data number format differs (scientific notation, decimal digits, bare LF; R33 F1c).
    c_sci = _make_copy(c_dir, work_dir / "ctrl-data-sci")
    raw_sc = (c_sci / "console.bin").read_bytes()
    scpos = raw_sc.index(b"ch> data 0\r\n") + len(b"ch> data 0\r\n")
    sceol = raw_sc.index(b"\r\n", scpos)
    sa, sb = (float(x) for x in raw_sc[scpos:sceol].decode("ascii").split())
    sci_row = f"{sa:.5e} {sb:.5e}".encode("ascii")
    (c_sci / "console.bin").write_bytes(raw_sc[:scpos] + sci_row + raw_sc[sceol:])
    check_neg("data-format-scientific", c_sci, "not fixed-point")

    c_dec = _make_copy(c_dir, work_dir / "ctrl-data-dec")
    dec_row = f"{sa:.6f} {sb:.6f}".encode("ascii")
    (c_dec / "console.bin").write_bytes(raw_sc[:scpos] + dec_row + raw_sc[sceol:])
    check_neg("data-decimal-digits", c_dec, "decimal digits")

    c_lf = _make_copy(c_dir, work_dir / "ctrl-data-lf")
    (c_lf / "console.bin").write_bytes(raw_sc[:sceol] + b"\n" + raw_sc[sceol + 2 :])
    check_neg("data-bare-lf", c_lf, "line-ending syntax differs")

    # R33b F: reject leading '+' and leading zero before another digit.
    c_plus = _make_copy(c_dir, work_dir / "ctrl-data-plus")
    plus_row = f"+{sa:.9f} {sb:.9f}".encode("ascii")
    (c_plus / "console.bin").write_bytes(raw_sc[:scpos] + plus_row + raw_sc[sceol:])
    check_neg("data-leading-plus", c_plus, "not fixed-point")

    c_lzero = _make_copy(c_dir, work_dir / "ctrl-data-lzero")
    lz_row = f"0{sa:.9f} {sb:.9f}".encode("ascii")
    (c_lzero / "console.bin").write_bytes(raw_sc[:scpos] + lz_row + raw_sc[sceol:])
    check_neg("data-leading-zero", c_lzero, "not fixed-point")

    # R33b B:390 (missing trailing CRLF on data reply) and B:405 (extra 3rd column on data row).
    c_tcrlf = _make_copy(c_dir, work_dir / "ctrl-data-no-trailing-crlf")
    dend_sc = raw_sc.index(PROMPT, scpos)
    (c_tcrlf / "console.bin").write_bytes(raw_sc[: dend_sc - 2] + raw_sc[dend_sc:])
    check_neg("data-missing-trailing-crlf", c_tcrlf, "trailing CRLF")

    c_col3 = _make_copy(c_dir, work_dir / "ctrl-data-col3")
    (c_col3 / "console.bin").write_bytes(raw_sc[:sceol] + b" 0.000000000" + raw_sc[sceol:])
    check_neg("data-extra-column", c_col3, "col count C=2 Rust=3")

    # R33b B:381 (different error/non-float text where C prints one on data).
    nf_ref = _make_copy(c_dir, work_dir / "ctrl-data-nonfloat-ref")
    nf_cand = _make_copy(c_dir, work_dir / "ctrl-data-nonfloat-cand")
    (nf_ref / "console.bin").write_bytes((nf_ref / "console.bin").read_bytes() + b"data 99\r\nusage: data [array]\r\n" + PROMPT)
    (nf_cand / "console.bin").write_bytes((nf_cand / "console.bin").read_bytes() + b"data 99\r\nusage: data [WRONG]\r\n" + PROMPT)
    _resign_sums(nf_ref)
    check_neg("data-nonfloat-error-differs", nf_cand, "(data): non-float reply differs", ref_dir=nf_ref)

    # 14. Data vs C-oracle tolerance ONLY (rotate row 0 phase by 0.002 rad so |mag| == 0.5
    #     passes DUT expectation while |Rust-C| ~= 1e-3 > 1e-5 fails oracle tolerance; R33 F2).
    c_otol = _make_copy(c_dir, work_dir / "ctrl-data-oracle-tol")
    raw_o = (c_otol / "console.bin").read_bytes()
    opos = raw_o.index(b"ch> data 0\r\n") + len(b"ch> data 0\r\n")
    oeol = raw_o.index(b"\r\n", opos)
    oa, ob = (float(x) for x in raw_o[opos:oeol].decode("ascii").split())
    ang = 0.002
    ra = oa * math.cos(ang) - ob * math.sin(ang)
    rb = oa * math.sin(ang) + ob * math.cos(ang)
    rot_row = f"{ra:.9f} {rb:.9f}".encode("ascii")
    (c_otol / "console.bin").write_bytes(raw_o[:opos] + rot_row + raw_o[oeol:])
    check_neg("data-oracle-tol-only", c_otol, "|Rust-C|=")

    # R33d LOW 3: perturb LAST row (row 100, not row 0) so only-first-row mutants fail.
    c_lrot = _make_copy(c_dir, work_dir / "ctrl-data-last-row-tol")
    raw_lr = (c_lrot / "console.bin").read_bytes()
    lr_pos = raw_lr.index(b"ch> data 0\r\n") + len(b"ch> data 0\r\n")
    lr_end = raw_lr.index(PROMPT, lr_pos)
    lr_rows = raw_lr[lr_pos:lr_end].split(b"\r\n")[:-1]
    la, lb = (float(x) for x in lr_rows[-1].decode("ascii").split())
    lra = la * math.cos(ang) - lb * math.sin(ang)
    lrb = la * math.sin(ang) + lb * math.cos(ang)
    lr_rows[-1] = f"{lra:.9f} {lrb:.9f}".encode("ascii")
    (c_lrot / "console.bin").write_bytes(raw_lr[:lr_pos] + b"\r\n".join(lr_rows) + b"\r\n" + raw_lr[lr_end:])
    check_neg("data-last-row-oracle-tol", c_lrot, "(data) row 100: |Rust-C|=")

    ld_ref = _make_copy(c_dir, work_dir / "ctrl-data-last-row-dut-ref")
    ld_cand = _make_copy(c_dir, work_dir / "ctrl-data-last-row-dut-cand")
    ld_rows = raw_lr[lr_pos:lr_end].split(b"\r\n")[:-1]
    ld_rows[-1] = b"0.900000000 0.000000000"
    ld_blob = raw_lr[:lr_pos] + b"\r\n".join(ld_rows) + b"\r\n" + raw_lr[lr_end:]
    for d in (ld_ref, ld_cand):
        (d / "console.bin").write_bytes(ld_blob)
    _resign_sums(ld_ref)
    check_neg("data-last-row-dut-expect", ld_cand, "(data) row 100: |mag-0.5|=", ref_dir=ld_ref)

    # 15. DUT expect-magnitude data ONLY (identical C and Rust records, scenario expects s=0.9; R33 F2).
    scn_bad_data = work_dir / "ctrl-bad-data.scn"
    scn_bad_data.write_text(
        scenario.read_text("utf-8").replace("s=0.5", "s=0.9"), encoding="utf-8"
    )
    c_dutd_ref = _make_copy(c_dir, work_dir / "ctrl-dut-expect-data-ref")
    c_dutd = _make_copy(c_dir, work_dir / "ctrl-dut-expect-data")
    for d in (c_dutd_ref, c_dutd):
        _bind_manifest_scenario(d, scn_bad_data)
    _resign_sums(c_dutd_ref)
    check_neg("dut-expect-data-only", c_dutd, "|mag-0.9|=", ref_dir=c_dutd_ref, scn=scn_bad_data)

    # 16. Scan DUT expectation ONLY and Scan vs C-oracle tolerance ONLY (real C trailing space).
    scan_ref = _make_copy(c_dir, work_dir / "ctrl-scan-ref")
    scan_cand = _make_copy(c_dir, work_dir / "ctrl-scan-cand")
    scan_reply = (
        b"scan 1000000 2000000 2 7\r\n"
        b"1000000 0.500000000 0.000000000 0.800000000 0.000000000 \r\n"
        b"2000000 0.500000000 0.000000000 0.800000000 0.000000000 \r\nch> "
    )
    for d in (scan_ref, scan_cand):
        (d / "console.bin").write_bytes((d / "console.bin").read_bytes() + scan_reply)
    scn_bad_scan = work_dir / "ctrl-bad-scan.scn"
    scn_bad_scan.write_text(
        scenario.read_text("utf-8").replace(
            "\nend",
            '\nsend "scan 1000000 2000000 2 7\\r"\nrun until console-wait\nexpect-magnitude scan s11=0.9 s21=0.8 tol=1e-4\nend',
        ),
        encoding="utf-8",
    )
    for d in (scan_ref, scan_cand):
        _bind_manifest_scenario(d, scn_bad_scan)
    _resign_sums(scan_ref)
    check_neg("dut-expect-scan-only", scan_cand, "|s11-0.9|=", ref_dir=scan_ref, scn=scn_bad_scan)

    scn_ok_scan = work_dir / "ctrl-ok-scan.scn"
    scn_ok_scan.write_text(
        scenario.read_text("utf-8").replace(
            "\nend",
            '\nsend "scan 1000000 2000000 2 7\\r"\nrun until console-wait\nexpect-magnitude scan s11=0.5 s21=0.8 tol=1e-4\nend',
        ),
        encoding="utf-8",
    )
    scan_ok_ref = _make_copy(scan_ref, work_dir / "ctrl-scan-ok-ref")
    _bind_manifest_scenario(scan_ok_ref, scn_ok_scan)
    _resign_sums(scan_ok_ref)

    # R33b B:503 (scenario s21 expectation violated on scan).
    scn_bad_s21 = work_dir / "ctrl-bad-s21.scn"
    scn_bad_s21.write_text(
        scenario.read_text("utf-8").replace(
            "\nend",
            '\nsend "scan 1000000 2000000 2 7\\r"\nrun until console-wait\nexpect-magnitude scan s11=0.5 s21=0.9 tol=1e-4\nend',
        ),
        encoding="utf-8",
    )
    scan_s21_ref = _make_copy(scan_ref, work_dir / "ctrl-scan-s21-ref")
    scan_s21_cand = _make_copy(scan_cand, work_dir / "ctrl-scan-s21-cand")
    for d in (scan_s21_ref, scan_s21_cand):
        _bind_manifest_scenario(d, scn_bad_s21)
    _resign_sums(scan_s21_ref)
    check_neg("dut-expect-scan-s21-only", scan_s21_cand, "|s21-0.9|=", ref_dir=scan_s21_ref, scn=scn_bad_s21)

    # R33b B:412 (wrong scan frequency in col 0) and trailing-space mismatch on scan.
    scan_freq = _make_copy(scan_ok_ref, work_dir / "ctrl-scan-freq")
    (scan_freq / "console.bin").write_bytes(
        (scan_freq / "console.bin").read_bytes().replace(b"\r\n1000000 0.500000000", b"\r\n1000001 0.500000000", 1)
    )
    check_neg("scan-freq-differs", scan_freq, "(scan) row 0 col 0: frequency differs", ref_dir=scan_ok_ref, scn=scn_ok_scan)

    scan_nots = _make_copy(scan_ok_ref, work_dir / "ctrl-scan-no-trailing-space")
    (scan_nots / "console.bin").write_bytes(
        (scan_nots / "console.bin").read_bytes().replace(b"0.800000000 0.000000000 \r\n", b"0.800000000 0.000000000\r\n", 1)
    )
    check_neg("scan-missing-trailing-space", scan_nots, "trailing space C=True Rust=False", ref_dir=scan_ok_ref, scn=scn_ok_scan)

    # R33b B:364 (different binary scan bytes, outmask 135 = 0x80 | 7).
    sbin_ref = _make_copy(c_dir, work_dir / "ctrl-scan-bin-ref")
    sbin_cand = _make_copy(c_dir, work_dir / "ctrl-scan-bin-cand")
    bin_ok = b"scan 1000000 2000000 2 135\r\n\x87\x00\x02\x00\x11\x22\x33\x44\x55\x66\x77\x88" + PROMPT
    bin_bad = b"scan 1000000 2000000 2 135\r\n\x87\x00\x02\x00\x11\x22\x33\x44\x55\x66\x77\x89" + PROMPT
    (sbin_ref / "console.bin").write_bytes((sbin_ref / "console.bin").read_bytes() + bin_ok)
    (sbin_cand / "console.bin").write_bytes((sbin_cand / "console.bin").read_bytes() + bin_bad)
    _resign_sums(sbin_ref)
    check_neg("scan-binary-differs", sbin_cand, "(scan): non-text reply differs", ref_dir=sbin_ref)

    scan_otol = _make_copy(scan_ok_ref, work_dir / "ctrl-scan-oracle-tol")
    rot_s11 = f"{0.5 * math.cos(0.002):.9f} {0.5 * math.sin(0.002):.9f}".encode("ascii")
    raw_so = (scan_otol / "console.bin").read_bytes().replace(b"0.500000000 0.000000000", rot_s11, 1)
    (scan_otol / "console.bin").write_bytes(raw_so)
    check_neg("scan-oracle-tol-only", scan_otol, "(scan) row 0 cols 1:2: |Rust-C|=", ref_dir=scan_ok_ref, scn=scn_ok_scan)

    # R33d LOW 3: scan row 1 (not row 0) oracle tolerance and DUT expectation controls.
    scan_r1_tol = _make_copy(scan_ok_ref, work_dir / "ctrl-scan-row1-tol")
    raw_s1 = (scan_r1_tol / "console.bin").read_bytes().replace(b"2000000 0.500000000 0.000000000", b"2000000 " + rot_s11, 1)
    (scan_r1_tol / "console.bin").write_bytes(raw_s1)
    check_neg("scan-last-row-oracle-tol", scan_r1_tol, "(scan) row 1 cols 1:2: |Rust-C|=", ref_dir=scan_ok_ref, scn=scn_ok_scan)

    scan_r1_ref = _make_copy(scan_ok_ref, work_dir / "ctrl-scan-row1-dut-ref")
    scan_r1_cand = _make_copy(scan_ok_ref, work_dir / "ctrl-scan-row1-dut-cand")
    s1_bad_s21 = (scan_r1_ref / "console.bin").read_bytes().replace(
        b"2000000 0.500000000 0.000000000 0.800000000 0.000000000 ",
        b"2000000 0.500000000 0.000000000 0.900000000 0.000000000 ",
        1,
    )
    for d in (scan_r1_ref, scan_r1_cand):
        (d / "console.bin").write_bytes(s1_bad_s21)
    _resign_sums(scan_r1_ref)
    check_neg("scan-last-row-dut-expect", scan_r1_cand, "(scan) row 1: |s21-0.8|=", ref_dir=scan_r1_ref, scn=scn_ok_scan)

    # expect-capture mismatch (identical C/Rust capture bytes, but mismatched against main.rgb565).
    cap_ref = _make_copy(c_dir, work_dir / "ctrl-cap-ref")
    cap_cand = _make_copy(c_dir, work_dir / "ctrl-cap-cand")
    bad_cap = bytearray((cap_ref / "main.rgb565").read_bytes())
    bad_cap[0] ^= 0xFF
    cap_seg = b"capture\r\n" + bytes(bad_cap) + PROMPT
    scn_cap = work_dir / "ctrl-cap.scn"
    scn_cap.write_text(
        scenario.read_text("utf-8").replace(
            "\nend",
            '\nsend "capture\\r"\nrun until console-wait\nexpect-capture\nend',
        ),
        encoding="utf-8",
    )
    for d in (cap_ref, cap_cand):
        (d / "console.bin").write_bytes((d / "console.bin").read_bytes() + cap_seg)
        _bind_manifest_scenario(d, scn_cap)
    _resign_sums(cap_ref)
    check_neg("expect-capture-mismatch", cap_cand, "expect-capture on cmd #", ref_dir=cap_ref, scn=scn_cap)

    # S2 expect-reply mismatch (identical C/Rust replies that both disagree with scenario expect-reply).
    er_ref = _make_copy(c_dir, work_dir / "ctrl-expect-reply-ref")
    er_cand = _make_copy(c_dir, work_dir / "ctrl-expect-reply-cand")
    scn_er = work_dir / "ctrl-expect-reply.scn"
    scn_er.write_text(
        scenario.read_text("utf-8").replace(
            'send "sweep\\r"\nrun until console-wait',
            'send "sweep\\r"\nrun until console-wait\nexpect-reply "WRONG\\r\\n"',
        ),
        encoding="utf-8",
    )
    for d in (er_ref, er_cand):
        _bind_manifest_scenario(d, scn_er)
    _resign_sums(er_ref)
    check_neg("expect-reply-mismatch", er_cand, "expect-reply on cmd #", ref_dir=er_ref, scn=scn_er)

    # 17. Unevaluated scenario expectation fails explicitly (R33 F1d).
    scn_unused = work_dir / "ctrl-unused-exp.scn"
    scn_unused.write_text(
        scenario.read_text("utf-8").replace(
            "\nend",
            '\nsend "scan 1000000 2000000 2 7\\r"\nexpect-magnitude scan s11=0.5 tol=1e-4\nend',
        ),
        encoding="utf-8",
    )
    c_un_ref = _make_copy(c_dir, work_dir / "ctrl-unused-exp-ref")
    c_un = _make_copy(c_dir, work_dir / "ctrl-unused-exp")
    for d in (c_un_ref, c_un):
        _bind_manifest_scenario(d, scn_unused)
    _resign_sums(c_un_ref)
    check_neg("unused-scenario-expectation", c_un, "unevaluated scenario expectation:", ref_dir=c_un_ref, scn=scn_unused)

    # R33b D: missing scenario file fails explicitly (never silently returns zero expectations).
    c_mscn = _make_copy(c_dir, work_dir / "ctrl-missing-scn")
    check_neg("missing-scenario-file", c_mscn, "missing scenario file:", scn=work_dir / "no-such.scn")

    # 18. Framebuffer set differs (drop boot.rgb565) and frame size short (R33b B:161).
    c_fset2 = _make_copy(c_dir, work_dir / "ctrl-frame-set")
    (c_fset2 / "boot.rgb565").unlink()
    check_neg("framebuffer-set-differs", c_fset2, "framebuffer set differs:")

    c_fsz = _make_copy(c_dir, work_dir / "ctrl-frame-size")
    (c_fsz / "main.rgb565").write_bytes((c_fsz / "main.rgb565").read_bytes()[:-2])
    check_neg("frame-size-short", c_fsz, "frame main.rgb565: size differs")

    # 19. Framebuffer 1-pixel flip in main.rgb565.
    c_px = _make_copy(c_dir, work_dir / "ctrl-frame-pixel")
    fb = bytearray((c_px / "main.rgb565").read_bytes())
    fb[(120 * 320 + 160) * 2] ^= 0x08
    (c_px / "main.rgb565").write_bytes(bytes(fb))
    check_neg("framebuffer-pixel-flipped", c_px, "frame main.rgb565: 1 differing pixel")

    # 20. I2C bus perturbation (flip codec/synth byte in i2c.trace).
    c_i2c = _make_copy(c_dir, work_dir / "ctrl-i2c-bus")
    lines4 = (c_i2c / "i2c.trace").read_text("utf-8").splitlines()
    for i, line in enumerate(lines4):
        if " W 18 " in line and "p1r37=" in line:
            lines4[i] = line.replace("input=0", "input=1", 1) if "input=0" in line else line.replace(" 18 ", " 19 ", 1)
            break
    (c_i2c / "i2c.trace").write_text("\n".join(lines4) + "\n", encoding="utf-8")
    check_neg("i2c-bus-perturbed", c_i2c, "i2c.trace event #")

    # R33b B:616 (i2c.trace truncated 100 events early; prefix matches).
    c_i2c_short = _make_copy(c_dir, work_dir / "ctrl-i2c-short")
    lines_i2c = (c_i2c_short / "i2c.trace").read_text("utf-8").splitlines()
    (c_i2c_short / "i2c.trace").write_text("\n".join(lines_i2c[:-100]) + "\n", encoding="utf-8")
    check_neg("i2c-event-count-short", c_i2c_short, "i2c.trace event count differs:")

    # 21. lcd.trace bad MADCTL and zero RAMWR checks.
    c_lcd1 = _make_copy(c_dir, work_dir / "ctrl-lcd-madctl")
    (c_lcd1 / "lcd.trace").write_text(
        (c_lcd1 / "lcd.trace").read_text("utf-8") + "999999 36 48\n", encoding="utf-8"
    )
    check_neg("lcd-trace-bad-madctl", c_lcd1, "lcd.trace has unexpected MADCTL")

    c_lcd2 = _make_copy(c_dir, work_dir / "ctrl-lcd-no-ramwr")
    kept = [l for l in (c_lcd2 / "lcd.trace").read_text("utf-8").splitlines() if " 2C " not in l]
    (c_lcd2 / "lcd.trace").write_text("\n".join(kept) + "\n", encoding="utf-8")
    check_neg("lcd-trace-zero-ramwr", c_lcd2, "lcd.trace has zero RAMWR")

    c_lcd3 = _make_copy(c_dir, work_dir / "ctrl-lcd-no-madctl")
    kept_m = [l for l in (c_lcd3 / "lcd.trace").read_text("utf-8").splitlines() if not re.match(r"^\d+\s+36\b", l)]
    (c_lcd3 / "lcd.trace").write_text("\n".join(kept_m) + "\n", encoding="utf-8")
    check_neg("lcd-trace-zero-madctl", c_lcd3, "lcd.trace has zero MADCTL")

    # 22. R53 MEDIUM: spi_timing intake enforcement for production Rust records,
    #     and --allow-build-time-diff preserving scenario expect-reply on info.
    c_spi_t = _make_copy(c_dir, work_dir / "ctrl-rust-spi-timed")
    _bind_manifest_scenario(c_spi_t, scenario, rust_schema=True, spi_timing="timed")
    check_neg("manifest-rust-spi-timing-timed", c_spi_t, "manifest.json spi_timing mismatch (Rust): got 'timed' want 'zero-tick'")

    c_spi_m = _make_copy(c_dir, work_dir / "ctrl-rust-spi-missing")
    _bind_manifest_scenario(c_spi_m, scenario, rust_schema=True, spi_timing=None)
    check_neg("manifest-rust-spi-timing-missing", c_spi_m, "manifest.json spi_timing mismatch (Rust): got None want 'zero-tick'")

    scn_info_er = work_dir / "ctrl-info-er.scn"
    scn_info_er.write_text(
        scenario.read_text("utf-8").replace(
            'send "info\\r"\nrun until console-wait',
            'send "info\\r"\nrun until console-wait\nexpect-reply "WRONG\\r\\n"',
        ),
        encoding="utf-8",
    )
    ie_ref = _make_copy(c_dir, work_dir / "ctrl-info-er-ref")
    ie_cand = _make_copy(c_dir, work_dir / "ctrl-info-er-cand")
    for d in (ie_ref, ie_cand):
        _bind_manifest_scenario(d, scn_info_er)
    _resign_sums(ie_ref)
    check_neg(
        "info-expect-reply-with-allow-bt",
        ie_cand,
        "expect-reply on cmd #0:",
        ref_dir=ie_ref,
        scn=scn_info_er,
        allow_build_time_diff=True,
    )

    # 23. R53 CONTROLS: evidence existence & integrity controls (both sides missing or corrupted
    #     so each site is independently required and cannot be masked by compare_file_sets).
    ms_ref = _make_copy(c_dir, work_dir / "ctrl-no-sums-ref")
    ms_cand = _make_copy(c_dir, work_dir / "ctrl-no-sums-cand")
    (ms_ref / "SHA256SUMS").unlink()
    (ms_cand / "SHA256SUMS").unlink()
    check_neg("sha256sums-missing-both", ms_cand, "missing SHA256SUMS", ref_dir=ms_ref, resign=False)

    mf_ref = _make_copy(c_dir, work_dir / "ctrl-malformed-sums-ref")
    mf_cand = _make_copy(c_dir, work_dir / "ctrl-malformed-sums-cand")
    for d in (mf_ref, mf_cand):
        (d / "SHA256SUMS").write_text((d / "SHA256SUMS").read_text("utf-8") + "malformed_single_token\n", encoding="utf-8")
    check_neg("sha256sums-malformed-line", mf_cand, "malformed line", ref_dir=mf_ref, resign=False)

    mg_ref = _make_copy(c_dir, work_dir / "ctrl-ghost-sums-ref")
    mg_cand = _make_copy(c_dir, work_dir / "ctrl-ghost-sums-cand")
    for d in (mg_ref, mg_cand):
        (d / "SHA256SUMS").write_text((d / "SHA256SUMS").read_text("utf-8") + ("0" * 64) + "  ghost.bin\n", encoding="utf-8")
    check_neg("sha256sums-missing-referenced-file", mg_cand, "SHA256SUMS references missing file ghost.bin", ref_dir=mg_ref, resign=False)

    mev_ref = _make_copy(c_dir, work_dir / "ctrl-no-events-ref")
    mev_cand = _make_copy(c_dir, work_dir / "ctrl-no-events-cand")
    for d in (mev_ref, mev_cand):
        (d / "events.log").unlink()
    _resign_sums(mev_ref)
    check_neg("events-log-missing-both", mev_cand, "missing events.log", ref_dir=mev_ref)

    evni_cand = _make_copy(c_dir, work_dir / "ctrl-events-nonint")
    ev_orig = (evni_cand / "events.log").read_text("utf-8")
    (evni_cand / "events.log").write_text("100 summary flash_erases=abc flash_programs=0 flash_errors=0\n" + ev_orig, encoding="utf-8")
    check_neg("events-log-non-integer-flash-count", evni_cand, "events.log non-integer flash_erases=abc")

    mfb_ref = _make_copy(c_dir, work_dir / "ctrl-no-frames-ref")
    mfb_cand = _make_copy(c_dir, work_dir / "ctrl-no-frames-cand")
    for d in (mfb_ref, mfb_cand):
        for p in list(d.glob("*.rgb565")) + list(d.glob("*.ppm")):
            p.unlink()
    _resign_sums(mfb_ref)
    check_neg("framebuffers-missing-both", mfb_cand, "no *.rgb565 framebuffers found in C record", ref_dir=mfb_ref)

    mi2c_ref = _make_copy(c_dir, work_dir / "ctrl-no-i2c-ref")
    mi2c_cand = _make_copy(c_dir, work_dir / "ctrl-no-i2c-cand")
    for d in (mi2c_ref, mi2c_cand):
        (d / "i2c.trace").unlink()
    _resign_sums(mi2c_ref)
    check_neg("i2c-trace-missing-both", mi2c_cand, "missing i2c.trace in C or Rust record", ref_dir=mi2c_ref)

    mlcd_ref = _make_copy(c_dir, work_dir / "ctrl-no-lcd-ref")
    mlcd_cand = _make_copy(c_dir, work_dir / "ctrl-no-lcd-cand")
    for d in (mlcd_ref, mlcd_cand):
        (d / "lcd.trace").unlink()
    _resign_sums(mlcd_ref)
    check_neg("lcd-trace-missing-both", mlcd_cand, "missing lcd.trace in candidate record", ref_dir=mlcd_ref)

    mcon_ref = _make_copy(c_dir, work_dir / "ctrl-no-console-ref")
    mcon_cand = _make_copy(c_dir, work_dir / "ctrl-no-console-cand")
    for d in (mcon_ref, mcon_cand):
        (d / "console.bin").unlink()
    _resign_sums(mcon_ref)
    check_neg("console-bin-missing-both", mcon_cand, "missing console.bin in C or Rust record", ref_dir=mcon_ref)

    fbp_cand = _make_copy(c_dir, work_dir / "ctrl-flash-bin-asym")
    (fbp_cand / "flash.bin").unlink()
    check_neg("flash-bin-presence-differs", fbp_cand, "flash.bin presence differs")

    ftp_ref = _make_copy(c_dir, work_dir / "ctrl-flash-trace-asym-ref")
    ftp_cand = _make_copy(c_dir, work_dir / "ctrl-flash-trace-asym-cand")
    (ftp_ref / "flash.trace").write_text("100 E 0801f800\n", encoding="utf-8")
    _resign_sums(ftp_ref)
    check_neg("flash-trace-presence-differs", ftp_cand, "flash.trace presence differs", ref_dir=ftp_ref)

    # 24. R53 CONTROLS: scenario-assertion binding, shape, and column-guard controls.
    # Binary scan with expect-magnitude scan (:402).
    scn_sbin_exp = work_dir / "ctrl-sbin-exp.scn"
    scn_sbin_exp.write_text(
        scenario.read_text("utf-8").replace(
            "\nend",
            '\nsend "scan 1000000 2000000 2 135\\r"\nrun until console-wait\nexpect-magnitude scan s11=0.5 tol=1e-4\nend',
        ),
        encoding="utf-8",
    )
    sb_ref = _make_copy(sbin_ref, work_dir / "ctrl-sbin-exp-ref")
    sb_cand = _make_copy(sbin_ref, work_dir / "ctrl-sbin-exp-cand")
    for d in (sb_ref, sb_cand):
        _bind_manifest_scenario(d, scn_sbin_exp)
    _resign_sums(sb_ref)
    check_neg("expect-magnitude-on-binary-scan", sb_cand, "scan outmask=135 has no text floats", ref_dir=sb_ref, scn=scn_sbin_exp)

    # Non-float data reply with expect-magnitude data (:419).
    scn_nf_exp = work_dir / "ctrl-nf-exp.scn"
    scn_nf_exp.write_text(
        scenario.read_text("utf-8").replace(
            "\nend",
            '\nsend "data 99\\r"\nrun until console-wait\nexpect-magnitude data s=0.5 points=1 tol=1e-4\nend',
        ),
        encoding="utf-8",
    )
    nfe_ref = _make_copy(nf_ref, work_dir / "ctrl-nf-exp-ref")
    nfe_cand = _make_copy(nf_ref, work_dir / "ctrl-nf-exp-cand")
    for d in (nfe_ref, nfe_cand):
        _bind_manifest_scenario(d, scn_nf_exp)
    _resign_sums(nfe_ref)
    check_neg("expect-magnitude-on-nonfloat-data", nfe_cand, "non-float reply (", ref_dir=nfe_ref, scn=scn_nf_exp)

    # expect-magnitude data bound to scan (:493) and scan bound to data (:509).
    scn_d2s = work_dir / "ctrl-data-on-scan.scn"
    scn_d2s.write_text(
        scenario.read_text("utf-8").replace(
            "\nend",
            '\nsend "scan 1000000 2000000 2 7\\r"\nrun until console-wait\nexpect-magnitude data s=0.5 points=2 tol=1e-4\nend',
        ),
        encoding="utf-8",
    )
    d2s_ref = _make_copy(scan_ref, work_dir / "ctrl-d2s-ref")
    d2s_cand = _make_copy(scan_ref, work_dir / "ctrl-d2s-cand")
    for d in (d2s_ref, d2s_cand):
        _bind_manifest_scenario(d, scn_d2s)
    _resign_sums(d2s_ref)
    check_neg("expect-data-bound-to-scan", d2s_cand, "expect-magnitude data bound to non-data cmd", ref_dir=d2s_ref, scn=scn_d2s)

    scn_s2d = work_dir / "ctrl-scan-on-data.scn"
    scn_s2d.write_text(
        scenario.read_text("utf-8").replace("expect-magnitude data s=0.5 points=101 tol=1e-4", "expect-magnitude scan s11=0.5 tol=1e-4"),
        encoding="utf-8",
    )
    s2d_ref = _make_copy(c_dir, work_dir / "ctrl-s2d-ref")
    s2d_cand = _make_copy(c_dir, work_dir / "ctrl-s2d-cand")
    for d in (s2d_ref, s2d_cand):
        _bind_manifest_scenario(d, scn_s2d)
    _resign_sums(s2d_ref)
    check_neg("expect-scan-bound-to-data", s2d_cand, "expect-magnitude scan bound to non-scan cmd", ref_dir=s2d_ref, scn=scn_s2d)

    # expect-magnitude data row count (:496) and column count (:499) when C & Rust are equally wrong.
    scn_dpts = work_dir / "ctrl-data-wrong-pts.scn"
    scn_dpts.write_text(scenario.read_text("utf-8").replace("points=101", "points=50"), encoding="utf-8")
    dp_ref = _make_copy(c_dir, work_dir / "ctrl-dpts-ref")
    dp_cand = _make_copy(c_dir, work_dir / "ctrl-dpts-cand")
    for d in (dp_ref, dp_cand):
        _bind_manifest_scenario(d, scn_dpts)
    _resign_sums(dp_ref)
    check_neg("expect-data-wrong-points-count", dp_cand, "expected 50 rows, got 101", ref_dir=dp_ref, scn=scn_dpts)

    dc3_ref = _make_copy(c_dir, work_dir / "ctrl-dcol3-ref")
    dc3_cand = _make_copy(c_dir, work_dir / "ctrl-dcol3-cand")
    raw_dc = (dc3_ref / "console.bin").read_bytes()
    dcp = raw_dc.index(b"ch> data 0\r\n") + len(b"ch> data 0\r\n")
    dce = raw_dc.index(b"\r\n", dcp)
    blob_dc3 = raw_dc[:dce] + b" 0.000000000" + raw_dc[dce:]
    for d in (dc3_ref, dc3_cand):
        (d / "console.bin").write_bytes(blob_dc3)
    _resign_sums(dc3_ref)
    check_neg("expect-data-wrong-column-count", dc3_cand, "expected 2 columns, got 3", ref_dir=dc3_ref)

    # scan outmask lacking s11 (outmask=5) or s21 (outmask=3) (:523, :533).
    for tag, mask_i, exp_spec, want_err in (
        ("s11", 5, "s11=0.5", "s11 columns missing"),
        ("s21", 3, "s21=0.8", "s21 columns missing"),
    ):
        scn_sm = work_dir / f"ctrl-scan-miss-{tag}.scn"
        scn_sm.write_text(
            scenario.read_text("utf-8").replace(
                "\nend",
                f'\nsend "scan 1000000 2000000 2 {mask_i}\\r"\nrun until console-wait\nexpect-magnitude scan {exp_spec} tol=1e-4\nend',
            ),
            encoding="utf-8",
        )
        sm_reply = (
            f"scan 1000000 2000000 2 {mask_i}\r\n"
            "1000000 0.500000000 0.000000000 \r\n"
            "2000000 0.500000000 0.000000000 \r\n"
        ).encode("ascii") + PROMPT
        sm_ref = _make_copy(c_dir, work_dir / f"ctrl-scan-miss-{tag}-ref")
        sm_cand = _make_copy(c_dir, work_dir / f"ctrl-scan-miss-{tag}-cand")
        for d in (sm_ref, sm_cand):
            (d / "console.bin").write_bytes((d / "console.bin").read_bytes() + sm_reply)
            _bind_manifest_scenario(d, scn_sm)
        _resign_sums(sm_ref)
        check_neg(f"expect-scan-{tag}-missing-in-outmask", sm_cand, want_err, ref_dir=sm_ref, scn=scn_sm)

    # Expectation before any send (:568), expect-magnitude on non-numeric cmd (:619),
    # and expect-capture with no preceding frame (:612).
    scn_nosend = work_dir / "ctrl-exp-before-send.scn"
    scn_nosend.write_text(
        scenario.read_text("utf-8").replace('send "info\\r"', 'expect-reply ""\nsend "info\\r"'),
        encoding="utf-8",
    )
    ns_ref = _make_copy(c_dir, work_dir / "ctrl-nosend-ref")
    ns_cand = _make_copy(c_dir, work_dir / "ctrl-nosend-cand")
    for d in (ns_ref, ns_cand):
        _bind_manifest_scenario(d, scn_nosend)
    _resign_sums(ns_ref)
    check_neg("expectation-before-any-send", ns_cand, "has no preceding send", ref_dir=ns_ref, scn=scn_nosend)

    scn_nonnum = work_dir / "ctrl-exp-nonnum.scn"
    scn_nonnum.write_text(
        scenario.read_text("utf-8").replace(
            'send "sweep\\r"\nrun until console-wait',
            'send "sweep\\r"\nrun until console-wait\nexpect-magnitude data s=0.5 points=1 tol=1e-4',
        ),
        encoding="utf-8",
    )
    nn_ref = _make_copy(c_dir, work_dir / "ctrl-nonnum-ref")
    nn_cand = _make_copy(c_dir, work_dir / "ctrl-nonnum-cand")
    for d in (nn_ref, nn_cand):
        _bind_manifest_scenario(d, scn_nonnum)
    _resign_sums(nn_ref)
    check_neg("expect-magnitude-on-nonnumeric-cmd", nn_cand, "bound to non-numeric cmd", ref_dir=nn_ref, scn=scn_nonnum)

    scn_cap_nf = work_dir / "ctrl-cap-no-frame.scn"
    scn_cap_nf.write_text(
        scenario.read_text("utf-8").replace(
            "\nend",
            '\nframe nonexistent_frame\nsend "capture\\r"\nrun until console-wait\nexpect-capture\nend',
        ),
        encoding="utf-8",
    )
    cnf_ref = _make_copy(cap_ref, work_dir / "ctrl-cap-nf-ref")
    cnf_cand = _make_copy(cap_ref, work_dir / "ctrl-cap-nf-cand")
    for d in (cnf_ref, cnf_cand):
        _bind_manifest_scenario(d, scn_cap_nf)
    _resign_sums(cnf_ref)
    check_neg("expect-capture-missing-frame", cnf_cand, "missing frame nonexistent_frame.rgb565", ref_dir=cnf_ref, scn=scn_cap_nf)

    # 25. R53b findings + whole-file audit controls:
    # (a) Non-two-column data row WITHOUT expect-magnitude (exact R53b #1 repro: 3rd col differs 0.0 vs 0.1).
    scn_no_mag = work_dir / "ctrl-data-no-mag.scn"
    scn_no_mag.write_text(
        scenario.read_text("utf-8").replace("expect-magnitude data s=0.5 points=101 tol=1e-4\n", ""),
        encoding="utf-8",
    )
    dn2_ref = _make_copy(c_dir, work_dir / "ctrl-data-3col-nomag-ref")
    dn2_cand = _make_copy(c_dir, work_dir / "ctrl-data-3col-nomag-cand")
    (dn2_ref / "console.bin").write_bytes(raw_dc[:dce] + b" 0.000000000" + raw_dc[dce:])
    (dn2_cand / "console.bin").write_bytes(raw_dc[:dce] + b" 0.100000000" + raw_dc[dce:])
    for d in (dn2_ref, dn2_cand):
        _bind_manifest_scenario(d, scn_no_mag)
    _resign_sums(dn2_ref)
    check_neg("data-non-two-column-without-expect", dn2_cand, "console cmd #2 (data) row 0: expected 2 columns, got 3", ref_dir=dn2_ref, scn=scn_no_mag)

    # (b) Scan row with extra odd column WITHOUT expect-magnitude (would silently skip trailing float).
    scn_scan_nomag = work_dir / "ctrl-scan-nomag.scn"
    scn_scan_nomag.write_text(
        scenario.read_text("utf-8").replace(
            "\nend",
            '\nsend "scan 1000000 2000000 2 7\\r"\nrun until console-wait\nend',
        ),
        encoding="utf-8",
    )
    sodd_ref = _make_copy(c_dir, work_dir / "ctrl-scan-odd-ref")
    sodd_cand = _make_copy(c_dir, work_dir / "ctrl-scan-odd-cand")
    sodd_r = (
        b"scan 1000000 2000000 2 7\r\n"
        b"1000000 0.500000000 0.000000000 0.800000000 0.000000000 0.000000000 \r\n"
        b"2000000 0.500000000 0.000000000 0.800000000 0.000000000 \r\nch> "
    )
    sodd_c = sodd_r.replace(b"0.000000000 \r\n2000000", b"0.100000000 \r\n2000000", 1)
    (sodd_ref / "console.bin").write_bytes((sodd_ref / "console.bin").read_bytes() + sodd_r)
    (sodd_cand / "console.bin").write_bytes((sodd_cand / "console.bin").read_bytes() + sodd_c)
    for d in (sodd_ref, sodd_cand):
        _bind_manifest_scenario(d, scn_scan_nomag)
    _resign_sums(sodd_ref)
    check_neg("scan-wrong-width-without-expect", sodd_cand, "expected 5 columns for outmask=7, got 6", ref_dir=sodd_ref, scn=scn_scan_nomag)

    # (c) R53b #2: expect-reply and expect-capture bound to data and scan MUST NOT pass unevaluated.
    scn_er_data = work_dir / "ctrl-er-on-data.scn"
    scn_er_data.write_text(
        scenario.read_text("utf-8").replace(
            "expect-magnitude data s=0.5 points=101 tol=1e-4",
            'expect-reply "WRONG\\r\\n"',
        ),
        encoding="utf-8",
    )
    erd_ref = _make_copy(c_dir, work_dir / "ctrl-erd-ref")
    erd_cand = _make_copy(c_dir, work_dir / "ctrl-erd-cand")
    for d in (erd_ref, erd_cand):
        _bind_manifest_scenario(d, scn_er_data)
    _resign_sums(erd_ref)
    check_neg("expect-reply-on-data-mismatch", erd_cand, "expect-reply on cmd #2:", ref_dir=erd_ref, scn=scn_er_data)

    scn_er_scan = work_dir / "ctrl-er-on-scan.scn"
    scn_er_scan.write_text(
        scenario.read_text("utf-8").replace(
            "\nend",
            '\nsend "scan 1000000 2000000 2 7\\r"\nrun until console-wait\nexpect-reply "WRONG\\r\\n"\nend',
        ),
        encoding="utf-8",
    )
    ers_ref = _make_copy(scan_ref, work_dir / "ctrl-ers-ref")
    ers_cand = _make_copy(scan_ref, work_dir / "ctrl-ers-cand")
    for d in (ers_ref, ers_cand):
        _bind_manifest_scenario(d, scn_er_scan)
    _resign_sums(ers_ref)
    check_neg("expect-reply-on-scan-mismatch", ers_cand, "expect-reply on cmd #3:", ref_dir=ers_ref, scn=scn_er_scan)

    scn_ec_data = work_dir / "ctrl-ec-on-data.scn"
    scn_ec_data.write_text(
        scenario.read_text("utf-8").replace(
            "expect-magnitude data s=0.5 points=101 tol=1e-4",
            "expect-capture",
        ),
        encoding="utf-8",
    )
    ecd_ref = _make_copy(c_dir, work_dir / "ctrl-ecd-ref")
    ecd_cand = _make_copy(c_dir, work_dir / "ctrl-ecd-cand")
    for d in (ecd_ref, ecd_cand):
        _bind_manifest_scenario(d, scn_ec_data)
    _resign_sums(ecd_ref)
    check_neg("expect-capture-on-data", ecd_cand, "expect-capture bound to non-capture cmd #2 (data)", ref_dir=ecd_ref, scn=scn_ec_data)

    scn_ec_scan = work_dir / "ctrl-ec-on-scan.scn"
    scn_ec_scan.write_text(
        scenario.read_text("utf-8").replace(
            "\nend",
            '\nsend "scan 1000000 2000000 2 7\\r"\nrun until console-wait\nexpect-capture\nend',
        ),
        encoding="utf-8",
    )
    ecs_ref = _make_copy(scan_ref, work_dir / "ctrl-ecs-ref")
    ecs_cand = _make_copy(scan_ref, work_dir / "ctrl-ecs-cand")
    for d in (ecs_ref, ecs_cand):
        _bind_manifest_scenario(d, scn_ec_scan)
    _resign_sums(ecs_ref)
    check_neg("expect-capture-on-scan", ecs_cand, "expect-capture bound to non-capture cmd #3 (scan)", ref_dir=ecs_ref, scn=scn_ec_scan)

    # (d) Audit fixes: dropped Build Time line under --allow-build-time-diff, malformed scenario
    #     directives, bare LCD MADCTL (36), and non-object manifest JSON.
    c_nobt = _make_copy(c_dir, work_dir / "ctrl-info-missing-bt")
    raw_nbt = (c_nobt / "console.bin").read_bytes()
    nbt_i = raw_nbt.index(b"Build Time: ")
    nbt_e = raw_nbt.index(b"\r\n", nbt_i) + 2
    (c_nobt / "console.bin").write_bytes(raw_nbt[:nbt_i] + raw_nbt[nbt_e:])
    check_neg("info-missing-build-time-with-allow-bt", c_nobt, "(info): non-Build-Time lines differ", allow_build_time_diff=True)

    for tag, bad_line, want_msg in (
        ("send", "send unquoted\n", "malformed send directive"),
        ("expect-reply", "expect-reply unquoted\n", "malformed expect-reply directive"),
        ("expect-magnitude", "expect-magnitude data s=0.5\n", "malformed expect-magnitude directive"),
    ):
        scn_bad_d = work_dir / f"ctrl-malformed-{tag}.scn"
        scn_bad_d.write_text(scenario.read_text("utf-8").replace("\nend", "\n" + bad_line + "end", 1), encoding="utf-8")
        mb_ref = _make_copy(c_dir, work_dir / f"ctrl-malformed-{tag}-ref")
        mb_cand = _make_copy(c_dir, work_dir / f"ctrl-malformed-{tag}-cand")
        for d in (mb_ref, mb_cand):
            _bind_manifest_scenario(d, scn_bad_d)
        _resign_sums(mb_ref)
        check_neg(f"scenario-malformed-{tag}", mb_cand, want_msg, ref_dir=mb_ref, scn=scn_bad_d)

    c_lcd4 = _make_copy(c_dir, work_dir / "ctrl-lcd-bare-madctl")
    (c_lcd4 / "lcd.trace").write_text((c_lcd4 / "lcd.trace").read_text("utf-8") + "999999 36\n", encoding="utf-8")
    check_neg("lcd-trace-bare-madctl", c_lcd4, "lcd.trace has unexpected MADCTL value(s): ['<missing>']")

    c_marr = _make_copy(c_dir, work_dir / "ctrl-manifest-json-array")
    (c_marr / "manifest.json").write_text("[]\n", encoding="utf-8")
    check_neg("manifest-non-object-json", c_marr, "Rust: malformed manifest.json: expected JSON object")
    return pos_cases, neg_cases


def run_self_check_cases(
    pos_cases: list[tuple],
    neg_cases: list[tuple],
    host_sim_bin: Path | None,
    *,
    run_cap_control: bool = True,
) -> int:
    for label, ref_dir, rec_dir, scn, allow_bt in pos_cases:
        ok, errs, _ = compare_records(ref_dir, rec_dir, scenario=scn, allow_build_time_diff=allow_bt)
        if not ok:
            print(f"[self-check FAIL] {label} failed: {errs}", file=sys.stderr)
            return 1
    print(f"[self-check PASS] {pos_cases[0][0]} accepted")

    all_ok = True
    ctrl_count = 0
    for name, ref_dir, rec_dir, scn, expected_substr, allow_bt in neg_cases:
        ctrl_count += 1
        ok_n, errs_n, _ = compare_records(
            ref_dir, rec_dir, scenario=scn, allow_build_time_diff=allow_bt
        )
        matched = (not ok_n) and any(expected_substr in e for e in errs_n)
        tag = "OK-FAIL" if matched else "UNEXPECTED-PASS"
        detail = next((e for e in errs_n if expected_substr in e), errs_n[0] if errs_n else "no error")
        print(f"[control {tag}] {ctrl_count:02d}. {name}: {detail}")
        if not matched:
            all_ok = False

    if run_cap_control:
        # Runaway-loop, WFI-interrupt, delay-time, I2C/LCD trace & CDC console aborts (exit 3; R33 F3).
        ctrl_count += 1
        if host_sim_bin is None or not host_sim_bin.is_file():
            print(f"[control FAIL] {ctrl_count:02d}. sim-cap-aborts: missing --host-sim-bin", file=sys.stderr)
            all_ok = False
        else:
            proc = subprocess.run([str(host_sim_bin), "cap-control"], text=True, capture_output=True)
            out = (proc.stdout + proc.stderr).strip()
            req_msgs = (
                "loop step limit exceeded",
                "interrupt dispatch limit exceeded",
                "virtual time limit exceeded",
                "i2c trace limit exceeded",
                "lcd trace limit exceeded",
                "console buffer limit exceeded",
                "wall-clock limit exceeded",
            )
            ok_cap = proc.returncode == 3 and all(m in out for m in req_msgs)
            tag_cap = "OK-FAIL" if ok_cap else "UNEXPECTED-PASS"
            last_line = out.splitlines()[-1] if out else ""
            print(f"[control {tag_cap}] {ctrl_count:02d}. sim-cap-aborts-7x (exit={proc.returncode}): {last_line}")
            if not ok_cap:
                all_ok = False

    print(f"[self-check] {ctrl_count}/{ctrl_count} negative controls {'OK-FAIL' if all_ok else 'FAILED'}")
    return 0 if all_ok else 1


def run_self_check(
    c_dir: Path,
    scenario: Path,
    work_dir: Path,
    host_sim_bin: Path | None,
) -> int:
    try:
        pos_cases, neg_cases = build_self_check_cases(c_dir, scenario, work_dir)
    except ValueError as exc:
        print(str(exc), file=sys.stderr)
        return 2
    return run_self_check_cases(pos_cases, neg_cases, host_sim_bin, run_cap_control=True)


def main(argv: list[str]) -> int:
    ap = argparse.ArgumentParser(description="Compare T11 host-sim record against T12a C oracle record.")
    ap.add_argument("--c-dir", type=Path, required=True, help="C oracle output directory")
    ap.add_argument("--rust-dir", type=Path, help="Rust host-sim output directory")
    ap.add_argument("--scenario", type=Path, required=True, help="Scenario file (.scn) for inline expectations (required)")
    ap.add_argument("--data-tol", type=float, default=1e-5, help="Max normwise float diff vs C oracle")
    ap.add_argument("--expected-spi-timing", choices=("zero-tick", "timed"), default="zero-tick", help="Expected spi_timing for production Rust records")
    ap.add_argument("--allow-build-time-diff", action="store_true", help="Normalize only the info Build Time line (preserves all scenario assertions)")
    ap.add_argument("--json-out", type=Path, help="Optional JSON summary output path")
    ap.add_argument("--self-check", action="store_true", help="Run baseline + per-rule negative controls on synthetic records")
    ap.add_argument("--work-dir", type=Path, help="Scratch directory under ~/.cache for --self-check")
    ap.add_argument("--host-sim-bin", type=Path, help="Path to nanovna-host-sim binary for cap-control")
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
        expected_spi_timing=args.expected_spi_timing,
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
