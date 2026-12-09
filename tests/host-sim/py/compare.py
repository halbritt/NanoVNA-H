#!/usr/bin/env python3
"""Mechanical comparator and negative-control suite for T11 (Rust host-sim vs T12a C oracle).

Standard library only; invoke with `python3 -I -B`.

Comparison tiers (per accepted T11 M0 plan, lead Decision 6, R33 F1/F2, R53/b/c):
  1. Independent per-bundle integrity & metadata checks (raw files differ across C and Rust):
     - SHA256SUMS: each bundle is verified against its own hashes (no malformed
       lines, missing targets, tampered files, or unhashed files), and both
       bundles must contain the same set of hashed file names.
     - manifest.json: integer exit_status == 0 (rejecting booleans) on both
       sides, scenario SHA-256 matches --scenario on both sides, and the Rust
       side must carry `schema == "nanovna-host-sim/1"` and matching
       `--expected-spi-timing` (default "zero-tick"); the surrogate C-vs-C
       exception requires BOTH the explicit `--allow-c-candidate` CLI flag AND
       the recognized `nanovna-reference-app-manifest 1` shape.
     - events.log: numeric tick prefix on every line, zero FAIL or "-> FAIL"
       lines on either side, ordered `expect-flash` `-> pass` sequence matching
       the scenario's `expect-flash` directives (with C-vs-Rust equality on
       retained `expect-flash record` checksums), and equal bus-level flash
       counts (flash_erases, flash_programs, flash_errors).
     - lcd.trace: candidate wire invariants only (numeric tick prefixes,
       non-zero RAMWR 2C, non-zero MADCTL 36, all MADCTL values 28).
  2. Cross-language byte-exact / tick-stripped-exact checks:
     - Framebuffers (*.rgb565): match scenario `frame` directives and each
       other, full-frame byte-exact.
     - Console bytes (console.bin): framed by wire format (`capture` frame
       length and binary `scan`/`scan_bin` header + payload length before
       searching for `ch> `); greeting, command count/echoes, and prompt
       completion boundaries checked against the scenario's `send` / `run until
       console-wait` directives (boot-only and unwaited tail segments still
       pass); exact non-float replies (`--allow-build-time-diff` normalizes only
       the `Build Time:` line in place on `info`).
     - flash.bin (required whenever flash_erases/flash_programs > 0 or the
       scenario establishes final expect-flash assertions, and compared
       whenever present on either side): exact board save-area extent (32768 B
       for F072, 116736 B for F303), byte-exact across C and Rust, and checked
       against every final expect-flash directive (after the last send: magic,
       stored checksum, independently recomputed P-CHECKSUM, receipt checksum,
       and erased bytes); flash.trace (if present on either side):
       numeric-tick-stripped exact.
     - i2c.trace: validated against the exact `i2c_bus.c` write and codec
       decode state machine on both sides (plus 7-bit address and >= 1 payload
       byte) and strict numeric-tick-stripped payload sequence exact, with one
       narrow exception for COMPAT.md Group 1 initial boot console-wait 4 ms
       sweep phasing (exact +400-tick pre-send boot window shift in events.log,
       1..=16 extra free-running sweep-register writes / <= 4 codec input
       selects strictly within (t_c_win, t_r_win], exact prefix and suffix
       equality around t_c_win, and byte-exact continuation of every earlier
       occurrence of the preceding sweep point inside C's free-running sweep).
  3. Stated-rule comparison:
     - Host float command replies (data, scan): exact `\r\n` line endings,
       exact single-space delimiters, exact finite fixed-point tokens matching
       C precision, exact integer frequency column and expected `scan` row
       count (`points`), normwise diff vs C oracle <= finite non-negative
       `--data-tol` (default 1e-5).
     - Scenario parsing & expectations: tokenized with the exact `nanovna-scenario 1`
       runner grammar (parity-checked against `nanovna-host-sim parse-scenario --json`);
       `expect-magnitude data|scan`, `expect-capture`, and `expect-reply` bound
       to their exact preceding submitted command and enforced uniformly across
       all commands.
     - Virtual timestamps and C two-thread scheduler counters: not compared.
  4. Out of scope: ARM codegen/ABI/libgcc floats (T12 Unicorn), retained C
     board support / ISR preemption (T16 hardware).
"""

import argparse
from decimal import Decimal, InvalidOperation, localcontext
import hashlib
import json
import math
import re
import shutil
import struct
import subprocess
import sys
from pathlib import Path

PROMPT = b"ch> "
FIXED_FLOAT_RE = re.compile(rb"^-?(?:0|[1-9]\d*)\.\d+$")
DECIMAL_FLOAT_RE = re.compile(r"^[+-]?(?:\d+(?:\.\d*)?|\.\d+)(?:[eE][+-]?\d+)?$")
INT_TOK_RE = re.compile(rb"^\d+$")
I2C_EVENT_BASE_RE = re.compile(r"^W (?P<addr>[0-7][0-9A-F])(?P<bytes>(?: [0-9A-F]{2})+)(?P<ann>(?: \| .*)?)$")
SCENARIO_NAME_RE = re.compile(r"^[A-Za-z0-9_-]{1,63}$")
FRAME_NAME_RE = re.compile(r"^[a-z0-9_]{1,63}$")
MAX_WAIT_LIMIT_TICKS = 60_000_000
FLASH_KEYS = ("flash_erases", "flash_programs", "flash_errors")
GROUP1_BOOT_SHIFT_TICKS = 400
GROUP1_MAX_EXTRA_EVENTS = 16
GROUP1_MAX_EXTRA_CHANNEL_SELECTS = 4
GROUP1_SWEEP_REGS: frozenset[tuple[str, str]] = frozenset({
    ("18", "37"),
    ("18", "3B"),
    ("60", "10"),
    ("60", "11"),
    ("60", "12"),
    ("60", "1A"),
    ("60", "22"),
    ("60", "2A"),
    ("60", "32"),
    ("60", "3A"),
    ("60", "B1"),
})

_RGB_R_HI = bytes(b & 0xF8 for b in range(256))
_RGB_B_LO = bytes((b << 3) & 0xF8 for b in range(256))
_RGB_G_HI = bytes((b & 0x07) << 5 for b in range(256))
_RGB_G_LO = bytes((b >> 3) & 0x1C for b in range(256))
_PPM_G_HI_MASK = bytes(b & 0xE3 for b in range(256))
_PPM_G_LO_MASK = bytes(b & 0x1C for b in range(256))


def _board_frame_dims(board: str) -> tuple[int, int]:
    return (480, 320) if board == "F303" else (320, 240)


def _board_flash_region(board: str) -> tuple[int, int]:
    # Matches save-area extent in hardware.h / vna-hal::board::{H, H4}:
    # F072: 0x08018000..0x08020000 (32768 B); F303: 0x08023800..0x08040000 (116736 B).
    return (0x08023800, 116_736) if board == "F303" else (0x08018000, 32_768)


def _p_checksum(data: bytes) -> int:
    # INVENTORY P-CHECKSUM rule: from 0, rotate left by 1 bit, add each little-endian u32 word.
    acc = 0
    for (word,) in struct.iter_unpack("<I", data):
        acc = ((((acc << 1) | (acc >> 31)) & 0xFFFFFFFF) + word) & 0xFFFFFFFF
    return acc


def _i2c_route_to_input(r37: int) -> int:
    # Exact replica of tests/sim-models/i2c_bus.c::route_to_input.
    in1 = (r37 >> 6) & 3
    in3 = (r37 >> 2) & 3
    if in3 and not in1:
        return 0
    if in1 and not in3:
        return 1
    return -1


def _validate_i2c_trace_events(events: list[str]) -> tuple[int, str] | None:
    """Validate events against the exact i2c_bus.c state machine (initial codec_page=0).

    Also enforces 7-bit address (00..7F) and >= 1 payload bytes (NanoVNA transfers always
    carry at least a register address byte; i2c_bus.c itself does not restrict n >= 1).
    """
    codec_page = 0
    for idx, ev in enumerate(events):
        m = I2C_EVENT_BASE_RE.fullmatch(ev)
        if m is None:
            return idx, ev
        expected_ann = ""
        if m.group("addr") == "18":
            data = [int(tok, 16) for tok in m.group("bytes").split()]
            if len(data) >= 2:
                reg0 = data[0]
                for i in range(1, len(data)):
                    reg = reg0 + (i - 1)
                    if reg == 0:
                        codec_page = data[i]
                        expected_ann += f" | page={codec_page}"
                    elif codec_page == 1 and reg == 0x37:
                        inp = _i2c_route_to_input(data[i])
                        expected_ann += f" | p1r37={data[i]:02X} input={inp}"
        if m.group("ann") != expected_ann:
            return idx, ev
    return None


def _read_utf8_text(path: Path, label: str, errors: list[str]) -> str | None:
    try:
        return path.read_bytes().decode("utf-8")
    except UnicodeDecodeError as exc:
        errors.append(f"{label}: {path.name}: invalid UTF-8 ({exc})")
        return None


def _rgb565_matches_ppm(rgb565: bytes, ppm: bytes, width: int, height: int) -> bool:
    """Bit-exact verification that a P6 PPM matches its big-endian RGB565 frame."""
    header = f"P6\n{width} {height}\n255\n".encode("ascii")
    if len(rgb565) != width * height * 2 or len(ppm) != len(header) + width * height * 3:
        return False
    if not ppm.startswith(header):
        return False
    body = ppm[len(header) :]
    hi = rgb565[0::2]
    lo = rgb565[1::2]
    pg = body[1::3]
    return (
        body[0::3] == hi.translate(_RGB_R_HI)
        and body[2::3] == lo.translate(_RGB_B_LO)
        and pg.translate(_PPM_G_HI_MASK) == hi.translate(_RGB_G_HI)
        and pg.translate(_PPM_G_LO_MASK) == lo.translate(_RGB_G_LO)
    )


def _parse_strict_float(
    raw: str | bytes,
    *,
    fixed_only: bool = False,
    non_negative: bool = False,
) -> tuple[float | None, str | None, bool]:
    """Parse one finite float using one strict grammar (returns (val, err, is_non_finite))."""
    if isinstance(raw, bytes):
        if fixed_only and not FIXED_FLOAT_RE.match(raw):
            return None, f"number format differs ({raw!r} not fixed-point)", False
        try:
            text = raw.decode("ascii")
        except UnicodeDecodeError:
            return None, f"non-ASCII number {raw!r}", False
    else:
        text = raw
        if fixed_only and not FIXED_FLOAT_RE.match(text.encode("ascii", "replace")):
            return None, f"number format differs ({raw!r} not fixed-point)", False
    if not fixed_only and not DECIMAL_FLOAT_RE.match(text):
        return None, f"invalid float {raw!r}", False
    try:
        val = float(text)
    except ValueError:
        return None, f"invalid float {raw!r}", False
    if not math.isfinite(val):
        return None, f"non-finite number {raw!r}", True
    if non_negative and val < 0.0:
        return None, f"negative value {raw!r}", False
    return val, None, False


def _validate_data_tol(data_tol: float | str) -> tuple[float, Decimal, str | None]:
    if isinstance(data_tol, str):
        val, err, _ = _parse_strict_float(data_tol, non_negative=True)
        if err is not None:
            return 0.0, Decimal(0), err
        try:
            dec = Decimal(data_tol)
        except InvalidOperation:
            return 0.0, Decimal(0), f"{data_tol!r} (invalid decimal)"
        return val, dec, None
    if isinstance(data_tol, bool) or not isinstance(data_tol, (int, float)):
        return 0.0, Decimal(0), f"{data_tol!r} (must be finite and >= 0)"
    val = float(data_tol)
    if not math.isfinite(val) or val < 0.0:
        return 0.0, Decimal(0), f"{data_tol!r} (must be finite and >= 0)"
    return val, Decimal(str(val)), None


def _complex_pair_diff(
    c0_b: bytes,
    c1_b: bytes,
    r0_b: bytes,
    r1_b: bytes,
    c0: float,
    c1: float,
    r0: float,
    r1: float,
    data_tol: float,
    tol_dec: Decimal,
) -> tuple[float, bool]:
    """Normwise complex difference, using exact Decimal arithmetic whenever float rounding could mask > tol."""
    if c0_b == r0_b and c1_b == r1_b:
        return 0.0, False
    diff = math.hypot(r0 - c0, r1 - c1)
    if (
        not math.isfinite(diff)
        or diff <= data_tol
        or max(abs(c0), abs(c1), abs(r0), abs(r1)) >= 1e9
    ):
        prec = max(64, len(c0_b) + len(r0_b) + len(c1_b) + len(r1_b) + 16)
        with localcontext() as ctx:
            ctx.prec = prec
            d0 = Decimal(r0_b.decode("ascii")) - Decimal(c0_b.decode("ascii"))
            d1 = Decimal(r1_b.decode("ascii")) - Decimal(c1_b.decode("ascii"))
            dist_sq = d0 * d0 + d1 * d1
            tol_sq = tol_dec * tol_dec
            exceeds = dist_sq > tol_sq
            exact_diff = float(dist_sq.sqrt()) if dist_sq > 0 else 0.0
        return exact_diff, exceeds
    return diff, diff > data_tol


def _parse_strict_uint(
    text: str,
    *,
    allow_hex: bool = False,
    min_val: int = 0,
    max_val: int | None = None,
) -> int | None:
    if not text:
        return None
    if allow_hex and (text.startswith("0x") or text.startswith("0X")):
        digits = text[2:]
        if not digits or not all(c in "0123456789abcdefABCDEF" for c in digits):
            return None
        norm = digits.lstrip("0") or "0"
        if len(norm) > 64:
            return None
        val = int(norm, 16)
    else:
        if not all("0" <= c <= "9" for c in text):
            return None
        norm = text.lstrip("0") or "0"
        if len(norm) > 64:
            return None
        val = int(norm, 10)
    if val < min_val or (max_val is not None and val > max_val):
        return None
    return val


def _parse_firmware_uint(text: str) -> int:
    """Match firmware common.c:my_atoui (optional '+', 0x/0o/0b or decimal, uint32 wrap, stops at non-digit)."""
    i = 0
    if i < len(text) and text[i] == "+":
        i += 1
    base = 10
    if i + 1 < len(text) and text[i] == "0":
        nxt = text[i + 1]
        if nxt == "x":
            base, i = 16, i + 2
        elif nxt == "o":
            base, i = 8, i + 2
        elif nxt == "b":
            base, i = 2, i + 2
    val = 0
    while i < len(text):
        ch = text[i]
        if "0" <= ch <= "9":
            d = ord(ch) - 48
        elif "a" <= ch <= "f":
            d = ord(ch) - 87
        elif "A" <= ch <= "F":
            d = ord(ch) - 55
        else:
            break
        if d >= base:
            break
        val = (val * base + d) & 0xFFFFFFFF
        i += 1
    return val


def _apply_terminal_echo(raw_echo: bytes) -> bytes:
    """Decode firmware terminal echo (`\\x08 \\x08\\x00` backspace erase sequences) into edited line bytes."""
    out = bytearray()
    i = 0
    n = len(raw_echo)
    while i < n:
        if raw_echo[i : i + 4] == b"\x08 \x08\x00":
            if out:
                out.pop()
            i += 4
        else:
            out.append(raw_echo[i])
            i += 1
    return bytes(out)


def _parse_firmware_console_tokens(line: bytes) -> list[str]:
    """Match firmware common.c:parse_line & vna-core input.rs:Tokens::parse (quote stripping)."""
    nul = line.find(0)
    if nul >= 0:
        line = line[:nul]
    out: list[str] = []
    i = 0
    n = len(line)
    while i < n:
        while i < n and line[i] in (0x20, 0x09):
            i += 1
        if i >= n:
            break
        if line[i] == 0x22:  # '"'
            i += 1
            start = i
            while i < n and line[i] != 0x22:
                i += 1
            out.append(line[start:i].decode("latin1"))
            if i < n:
                i += 1
        else:
            start = i
            while i < n and line[i] not in (0x20, 0x09):
                i += 1
            out.append(line[start:i].decode("latin1"))
    return out


def sha256_file(path: Path) -> str:
    return hashlib.sha256(path.read_bytes()).hexdigest()


def verify_sha256sums(rec_dir: Path, label: str, errors: list[str]) -> set[str]:
    sums_path = rec_dir / "SHA256SUMS"
    listed: set[str] = set()
    if not sums_path.is_file():
        errors.append(f"{label}: missing SHA256SUMS")
        return listed
    sums_text = _read_utf8_text(sums_path, label, errors)
    if sums_text is None:
        return listed
    for lineno, line in enumerate(sums_text.splitlines(), 1):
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


def _is_c_oracle_manifest(data: dict) -> bool:
    """True only for the recognized T12a C reference-app manifest shape."""
    return (
        data.get("format") == "nanovna-reference-app-manifest 1"
        and isinstance(data.get("scenario"), dict)
        and isinstance(data["scenario"].get("sha256"), str)
        and "scenario_sha256" not in data
        and "schema" not in data
        and "spi_timing" not in data
    )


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
    allow_c_candidate: bool = False,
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
            if not (allow_c_candidate and _is_c_oracle_manifest(data)):
                r_schema = data.get("schema")
                if r_schema != "nanovna-host-sim/1":
                    errors.append(
                        f"manifest.json schema mismatch (Rust): got {r_schema!r} want 'nanovna-host-sim/1'"
                    )
                r_spi_timing = data.get("spi_timing")
                if r_spi_timing != expected_spi_timing:
                    errors.append(
                        f"manifest.json spi_timing mismatch (Rust): got {r_spi_timing!r} want {expected_spi_timing!r}"
                    )
        if isinstance(ex, bool) or not isinstance(ex, int) or ex != 0:
            errors.append(f"manifest.json exit_status: {label} exit_status={ex!r} (must be integer 0)")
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


def _parse_firmware_int(text: str) -> int:
    """Match firmware common.c:my_atoi (optional '-', optional '+', decimal prefix)."""
    i = 0
    neg = False
    if i < len(text) and text[i] == "-":
        neg = True
        i += 1
    if i < len(text) and text[i] == "+":
        i += 1
    val = 0
    while i < len(text) and "0" <= text[i] <= "9":
        val = (val * 10 + (ord(text[i]) - 48)) & 0xFFFFFFFF
        i += 1
    if val >= 0x80000000:
        val -= 0x100000000
    return -val if neg else val


def _data_expects_numeric_rows(cmd_args: list[str]) -> bool:
    """True when firmware main.c:cmd_data emits float rows rather than usage."""
    if not cmd_args or cmd_args[0] != "data":
        return False
    if len(cmd_args) == 2:
        sel = _parse_firmware_int(cmd_args[1])
        return 0 <= sel < 7
    return True


def _format_flash_receipt(kind: str, at: int, size: int, magic: int | None = None) -> str:
    if kind == "erased":
        return f"erased@0x{at:08x}+{size}"
    return f"record@0x{at:08x}+{size}:0x{magic:08x}"


def _parse_flash_pass_receipt(rest: str) -> tuple[str | None, str | None, str | None]:
    """Validate an events.log `expect-flash ... -> pass ...` receipt's range, length & checksum."""
    left, right = rest.split(" -> pass ", 1)
    left = left.split("#", 1)[0].strip()
    ltoks = left.split()
    rtext = right.strip()
    if not ltoks:
        return None, None, f"malformed expect-flash receipt {rest!r}"
    if ltoks[0] == "erased":
        if len(ltoks) != 3:
            return None, None, f"malformed expect-flash erased receipt {rest!r}"
        at, e1 = _parse_kv_u32(ltoks[1], "at", 0)
        sz, e2 = _parse_kv_u32(ltoks[2], "size", 0)
        m = re.fullmatch(r"(\d+) bytes erased", rtext)
        if e1 or e2 or at is None or sz is None or sz == 0 or not m:
            return None, None, f"malformed expect-flash erased receipt {rest!r}"
        passed_n = _parse_strict_uint(m.group(1), min_val=1, max_val=0xFFFFFFFF)
        if passed_n != sz:
            return None, None, f"malformed expect-flash erased receipt {rest!r} (erased length {passed_n} != size {sz})"
        return _format_flash_receipt("erased", at, sz), None, None
    if ltoks[0] == "record":
        if len(ltoks) != 4:
            return None, None, f"malformed expect-flash record receipt {rest!r}"
        at, e1 = _parse_kv_u32(ltoks[1], "at", 0)
        sz, e2 = _parse_kv_u32(ltoks[2], "size", 0)
        mg, e3 = _parse_kv_u32(ltoks[3], "magic", 0)
        m = re.fullmatch(r"magic, checksum 0x([0-9a-fA-F]{8})", rtext)
        if e1 or e2 or e3 or at is None or sz is None or mg is None or (at % 4 != 0) or (sz % 4 != 0) or sz < 8 or not m:
            return None, None, f"malformed expect-flash record receipt {rest!r}"
        return _format_flash_receipt("record", at, sz, mg), f"0x{m.group(1).lower()}", None
    return None, None, f"malformed expect-flash receipt {rest!r}"


def _parse_events_log(
    path: Path, label: str, errors: list[str]
) -> tuple[dict[str, int] | None, list[str], list[str | None]]:
    if not path.is_file():
        errors.append(f"{label}: missing events.log")
        return None, [], []
    ev_text = _read_utf8_text(path, label, errors)
    if ev_text is None:
        return None, [], []
    counts: dict[str, int] | None = None
    flash_passes: list[str] = []
    flash_checksums: list[str | None] = []
    for lineno, line in enumerate(ev_text.splitlines(), 1):
        s = line.strip()
        if not s:
            continue
        parts = s.split(None, 2)
        if not INT_TOK_RE.match(parts[0].encode("ascii", "replace")):
            errors.append(f"{label}: events.log:{lineno}: malformed tick prefix {parts[0]!r}")
            continue
        if len(parts) >= 2 and parts[1] == "FAIL":
            errors.append(f"{label}: events.log contains FAIL: {line.strip()}")
        elif " -> FAIL" in line:
            errors.append(f"{label}: events.log contains directive FAIL: {line.strip()}")
        if len(parts) >= 3 and parts[1] == "expect-flash" and " -> pass " in parts[2]:
            receipt, csum, rerr = _parse_flash_pass_receipt(parts[2])
            if rerr is not None:
                errors.append(f"{label}: events.log:{lineno}: {rerr}")
            elif receipt is not None:
                flash_passes.append(receipt)
                flash_checksums.append(csum)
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
        return None, flash_passes, flash_checksums
    return counts, flash_passes, flash_checksums


def compare_events_log(
    c_dir: Path,
    r_dir: Path,
    expected_flash_ops: list[str] | None,
    errors: list[str],
    summary: dict,
) -> tuple[
    dict[str, int] | None,
    dict[str, int] | None,
    list[str],
    list[str],
    list[str | None],
    list[str | None],
]:
    cc, c_passes, c_checksums = _parse_events_log(c_dir / "events.log", "C", errors)
    rc, r_passes, r_checksums = _parse_events_log(r_dir / "events.log", "Rust", errors)
    if cc is not None and rc is not None and cc != rc:
        errors.append(f"events.log flash counts differ: C={cc} Rust={rc}")
    if expected_flash_ops is not None:
        for label, counts, passes in (("C", cc, c_passes), ("Rust", rc, r_passes)):
            if counts is not None and passes != expected_flash_ops:
                errors.append(
                    f"{label}: events.log expect-flash pass sequence {passes} != scenario {expected_flash_ops}"
                )
    if cc is not None and rc is not None and c_passes == r_passes and c_checksums != r_checksums:
        errors.append(
            f"events.log expect-flash record checksums differ: C={c_checksums} Rust={r_checksums}"
        )
    summary["events_flash"] = {"c": cc, "rust": rc}
    return cc, rc, c_passes, r_passes, c_checksums, r_checksums


def compare_framebuffers(
    c_dir: Path,
    r_dir: Path,
    expected_frames: list[str] | None,
    board: str,
    errors: list[str],
    summary: dict,
) -> None:
    c_frames = sorted(p.name for p in c_dir.glob("*.rgb565"))
    r_frames = sorted(p.name for p in r_dir.glob("*.rgb565"))
    c_ppms = sorted(p.name for p in c_dir.glob("*.ppm"))
    r_ppms = sorted(p.name for p in r_dir.glob("*.ppm"))
    want_frames = sorted(f"{n}.rgb565" for n in expected_frames) if expected_frames is not None else None
    if not c_frames:
        if want_frames is None or len(want_frames) > 0:
            errors.append("no *.rgb565 framebuffers found in C record")
            return
    if c_frames != r_frames:
        errors.append(f"framebuffer set differs: C={c_frames} Rust={r_frames}")
    elif want_frames is not None and c_frames != want_frames:
        errors.append(f"framebuffer set does not match scenario frames: got {c_frames} want {want_frames}")
    want_ppms = sorted(f"{f[:-7]}.ppm" for f in (want_frames if want_frames is not None else c_frames))
    if c_ppms != want_ppms or r_ppms != want_ppms:
        errors.append(f"framebuffer ppm set does not match frames: C={c_ppms} Rust={r_ppms} want={want_ppms}")
    width, height = _board_frame_dims(board)
    want_bytes = width * height * 2
    frame_info = {}
    for fname in c_frames:
        stem = fname[:-7]
        cp = c_dir / fname
        rp = r_dir / fname
        if not rp.is_file():
            continue
        cb = cp.read_bytes()
        rb = rp.read_bytes()
        if len(cb) != len(rb):
            errors.append(f"frame {fname}: size differs (C={len(cb)} Rust={len(rb)})")
            continue
        if len(cb) != want_bytes:
            errors.append(f"frame {fname}: invalid rgb565 size for {board} (got {len(cb)} want {want_bytes})")
            continue
        cp_ppm = c_dir / f"{stem}.ppm"
        rp_ppm = r_dir / f"{stem}.ppm"
        if cp_ppm.is_file() and rp_ppm.is_file():
            c_ppm = cp_ppm.read_bytes()
            r_ppm = rp_ppm.read_bytes()
            c_ppm_ok = _rgb565_matches_ppm(cb, c_ppm, width, height)
            r_ppm_ok = c_ppm_ok if (cb == rb and c_ppm == r_ppm) else _rgb565_matches_ppm(rb, r_ppm, width, height)
            if not c_ppm_ok or not r_ppm_ok:
                errors.append(
                    f"frame {stem}: {stem}.ppm disagrees with {stem}.rgb565 "
                    f"(C_ok={c_ppm_ok} Rust_ok={r_ppm_ok})"
                )
        if cb == rb:
            frame_info[fname] = {"status": "exact", "bytes": len(cb)}
            continue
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


def _binary_scan_wire_spec(cmd_args: list[str], board: str) -> tuple[bytes, int] | None:
    """Return (expected_4B_header, exact_wire_len) for a valid binary scan/scan_bin command."""
    if len(cmd_args) != 5 or cmd_args[0] not in ("scan", "scan_bin"):
        return None
    start = _parse_firmware_uint(cmd_args[1])
    stop = _parse_firmware_uint(cmd_args[2])
    pts = _parse_firmware_uint(cmd_args[3]) & 0xFFFF
    raw_mask = _parse_firmware_uint(cmd_args[4]) & 0xFFFF
    max_pts = 401 if board == "F303" else 101
    if start == 0 or stop == 0 or start > stop or pts == 0 or pts > max_pts:
        return None
    mask16 = ((raw_mask | 0x80) if cmd_args[0] == "scan_bin" else raw_mask) & 0xFFFF
    if not (mask16 & 0x80):
        return None
    rec_bytes = (4 if (mask16 & 1) else 0) + (8 if (mask16 & 2) else 0) + (8 if (mask16 & 4) else 0)
    hdr = struct.pack("<HH", mask16, pts)
    return hdr, 4 + pts * rec_bytes


def split_console_segments(blob: bytes, board: str = "F072") -> tuple[bytes, bool, list[tuple[bytes, bytes, bool]]]:
    """Split console.bin into (greeting, greeting_has_prompt, [(cmd, reply, has_prompt), ...]).

    Frames known binary wire payloads (`capture`, binary `scan`/`scan_bin`) by
    wire length BEFORE searching for `ch> `, so payload bytes matching the prompt
    cannot split a command reply.
    """
    idx = blob.find(PROMPT)
    if idx < 0:
        return blob, False, []
    greeting = blob[: idx + len(PROMPT)]
    pos = idx + len(PROMPT)
    segments: list[tuple[bytes, bytes, bool]] = []
    cap_lens = (307200, 153600) if board == "F303" else (153600, 307200)
    while pos < len(blob):
        eol = blob.find(b"\r\n", pos)
        if eol < 0:
            segments.append((blob[pos:], b"", False))
            break
        cmd = blob[pos:eol]
        reply_start = eol + 2
        verb = _parse_firmware_console_tokens(_apply_terminal_echo(cmd))
        if verb == ["capture"]:
            found = None
            for cap_len in cap_lens:
                end = reply_start + cap_len
                if end <= len(blob) and (end == len(blob) or blob[end : end + len(PROMPT)] == PROMPT):
                    found = end
                    break
            if found is not None:
                has_p = blob[found : found + len(PROMPT)] == PROMPT
                segments.append((cmd, blob[reply_start:found], has_p))
                pos = found + (len(PROMPT) if has_p else 0)
                continue
        bin_spec = _binary_scan_wire_spec(verb, board)
        if bin_spec is not None:
            hdr, wire_len = bin_spec
            if blob[reply_start : reply_start + 4] == hdr:
                end = reply_start + wire_len
                if end > len(blob):
                    segments.append((cmd, blob[reply_start:], False))
                    break
                if blob[end : end + len(PROMPT)] == PROMPT:
                    segments.append((cmd, blob[reply_start:end], True))
                    pos = end + len(PROMPT)
                    continue
                if end == len(blob):
                    segments.append((cmd, blob[reply_start:end], False))
                    break
                nxt = blob.find(PROMPT, end)
                if nxt < 0:
                    segments.append((cmd, blob[reply_start:], False))
                    break
                segments.append((cmd, blob[reply_start:nxt], True))
                pos = nxt + len(PROMPT)
                continue
        nxt = blob.find(PROMPT, reply_start)
        if nxt < 0:
            segments.append((cmd, blob[reply_start:], False))
            break
        segments.append((cmd, blob[reply_start:nxt], True))
        pos = nxt + len(PROMPT)
    return greeting, True, segments


def _unescape_quoted_bytes(raw: bytes, lineno: int) -> tuple[bytes | None, str | None]:
    """Decode runner-spec string escapes (\\r, \\n, \\t, \\\\, \\\", \\xHH only); no tracebacks."""
    out = bytearray()
    i = 0
    n = len(raw)
    while i < n:
        b = raw[i]
        if b != 0x5C:  # backslash
            out.append(b)
            i += 1
            continue
        i += 1
        if i >= n:
            return None, f"scenario line {lineno}: trailing backslash in string"
        c = raw[i]
        if c == ord("r"):
            out.append(0x0D)
            i += 1
        elif c == ord("n"):
            out.append(0x0A)
            i += 1
        elif c == ord("t"):
            out.append(0x09)
            i += 1
        elif c == ord("\\"):
            out.append(0x5C)
            i += 1
        elif c == ord('"'):
            out.append(0x22)
            i += 1
        elif c == ord("x"):
            if i + 2 >= n:
                return None, f"scenario line {lineno}: short \\xHH escape"
            hx = raw[i + 1 : i + 3]
            if not all(ch in b"0123456789abcdefABCDEF" for ch in hx):
                return None, f"scenario line {lineno}: bad hex escape \\x{hx.decode('ascii', 'replace')}"
            out.append(int(hx, 16))
            i += 3
        else:
            return None, f"scenario line {lineno}: unknown escape \\{chr(c)}"
    return bytes(out), None


def tokenize_scenario_line(raw_line: bytes, lineno: int) -> tuple[list[tuple[str, object]], str | None]:
    """Tokenize one `nanovna-scenario 1` line identically to C runner.c and Rust scenario.rs."""
    for b in raw_line:
        if b not in (0x09, 0x0A, 0x0D) and not (0x20 <= b <= 0x7E):
            return [], f"scenario line {lineno}: non-ASCII or control byte 0x{b:02x}"
    toks: list[tuple[str, object]] = []
    i = 0
    n = len(raw_line)
    while i < n:
        while i < n and raw_line[i] in (0x20, 0x09):
            i += 1
        if i >= n or raw_line[i] in (0x23, 0x0A, 0x0D):  # '#' or EOL
            break
        if raw_line[i] == 0x22:  # '"'
            i += 1
            buf = bytearray()
            closed = False
            while i < n:
                b = raw_line[i]
                if b == 0x22:
                    i += 1
                    closed = True
                    break
                if b == 0x5C:
                    i += 1
                    if i >= n:
                        return [], f"scenario line {lineno}: unterminated escape"
                    buf.append(0x5C)
                    buf.append(raw_line[i])
                    i += 1
                else:
                    if not (0x20 <= b <= 0x7E):
                        return [], f"scenario line {lineno}: raw control or non-ASCII byte 0x{b:02x} in string"
                    buf.append(b)
                    i += 1
            if not closed:
                return [], f"scenario line {lineno}: unterminated string"
            if i < n and raw_line[i] not in (0x20, 0x09, 0x23, 0x0A, 0x0D):
                return [], f"scenario line {lineno}: text after quoted string"
            dec, err = _unescape_quoted_bytes(bytes(buf), lineno)
            if err is not None:
                return [], err
            toks.append(("quoted", dec))
        else:
            start = i
            while i < n and raw_line[i] not in (0x20, 0x09, 0x23, 0x0A, 0x0D):
                if raw_line[i] == 0x22:
                    return [], f"scenario line {lineno}: unexpected quote inside word"
                i += 1
            toks.append(("word", raw_line[start:i].decode("ascii")))
    return toks, None


def _parse_duration_ticks(tok: str, lineno: int) -> tuple[int | None, str | None]:
    disp = tok if len(tok) <= 48 else f"{tok[:24]}...({len(tok)} chars)"
    for suffix, mult, div in (("us", 1, 10), ("ms", 100, 1), ("s", 100_000, 1)):
        if tok.endswith(suffix):
            num_s = tok[: -len(suffix)]
            v = _parse_strict_uint(num_s, min_val=1)
            if v is None:
                return None, f"scenario line {lineno}: bad duration {disp!r}"
            if div == 10 and v % 10 != 0:
                return None, f"scenario line {lineno}: duration {disp!r} is not a whole number of 10 us ticks"
            ticks = (v // div) * mult
            if ticks == 0 or ticks > MAX_WAIT_LIMIT_TICKS:
                return None, f"scenario line {lineno}: duration {disp!r} out of bounds"
            return ticks, None
    return None, f"scenario line {lineno}: duration {disp!r} missing us/ms/s suffix"


def _parse_kv_float(tok: str, key: str, lineno: int) -> tuple[float | None, str | None]:
    prefix = key + "="
    if not tok.startswith(prefix):
        return None, f"scenario line {lineno}: expected {key}=VALUE, got {tok!r}"
    val, err, _ = _parse_strict_float(tok[len(prefix) :], non_negative=True)
    if err is not None:
        return None, f"scenario line {lineno}: bad {key}= ({err})"
    return val, None


def _parse_kv_u32(tok: str, key: str, lineno: int) -> tuple[int | None, str | None]:
    prefix = key + "="
    if not tok.startswith(prefix):
        return None, f"scenario line {lineno}: expected {key}=N, got {tok!r}"
    val = _parse_strict_uint(tok[len(prefix) :], allow_hex=True, min_val=0, max_val=0xFFFFFFFF)
    if val is None:
        return None, f"scenario line {lineno}: bad u32 {tok!r}"
    return val, None


def _parse_expect_magnitude_directive(
    toks: list[tuple[str, object]],
    lineno: int,
    last_cmd_idx: int | None,
) -> tuple[dict | None, dict | None, str | None]:
    def _w(idx: int) -> str | None:
        return toks[idx][1] if idx < len(toks) and toks[idx][0] == "word" else None

    sub = _w(1)
    if sub not in ("data", "scan"):
        return None, None, f"scenario line {lineno}: malformed expect-magnitude directive: expected 'data' or 'scan'"
    if sub == "data":
        s_val: float | None = None
        pts_val: int | None = None
        tol_val: float | None = None
        for kind, tok in toks[2:]:
            if kind != "word" or not isinstance(tok, str):
                return None, None, f"scenario line {lineno}: malformed expect-magnitude directive: unexpected string"
            if tok.startswith("s="):
                if s_val is not None:
                    return None, None, f"scenario line {lineno}: malformed expect-magnitude directive: duplicate s="
                s_val, err = _parse_kv_float(tok, "s", lineno)
                if err is not None:
                    return None, None, f"scenario line {lineno}: malformed expect-magnitude directive: {err}"
            elif tok.startswith("points="):
                if pts_val is not None:
                    return None, None, f"scenario line {lineno}: malformed expect-magnitude directive: duplicate points="
                pts_val = _parse_strict_uint(tok[7:], min_val=1, max_val=100_000)
                if pts_val is None:
                    return None, None, f"scenario line {lineno}: malformed expect-magnitude directive: bad {tok!r}"
            elif tok.startswith("tol="):
                if tol_val is not None:
                    return None, None, f"scenario line {lineno}: malformed expect-magnitude directive: duplicate tol="
                tol_val, err = _parse_kv_float(tok, "tol", lineno)
                if err is not None:
                    return None, None, f"scenario line {lineno}: malformed expect-magnitude directive: {err}"
            else:
                return None, None, f"scenario line {lineno}: malformed expect-magnitude directive: unknown key {tok!r}"
        if s_val is None or pts_val is None or tol_val is None:
            return None, None, f"scenario line {lineno}: malformed expect-magnitude directive: data requires s=, points=, and tol="
        exp = {"kind": "data", "cmd_idx": last_cmd_idx, "line": lineno, "s": s_val, "points": pts_val, "tol": tol_val}
        drec = {"kind": "expect-magnitude-data", "line": lineno, "s": s_val, "points": pts_val, "tol": tol_val}
        return exp, drec, None

    s11_val: float | None = None
    s21_val: float | None = None
    tol_val = None
    for kind, tok in toks[2:]:
        if kind != "word" or not isinstance(tok, str):
            return None, None, f"scenario line {lineno}: malformed expect-magnitude directive: unexpected string"
        if tok.startswith("s11="):
            if s11_val is not None:
                return None, None, f"scenario line {lineno}: malformed expect-magnitude directive: duplicate s11="
            s11_val, err = _parse_kv_float(tok, "s11", lineno)
            if err is not None:
                return None, None, f"scenario line {lineno}: malformed expect-magnitude directive: {err}"
        elif tok.startswith("s21="):
            if s21_val is not None:
                return None, None, f"scenario line {lineno}: malformed expect-magnitude directive: duplicate s21="
            s21_val, err = _parse_kv_float(tok, "s21", lineno)
            if err is not None:
                return None, None, f"scenario line {lineno}: malformed expect-magnitude directive: {err}"
        elif tok.startswith("tol="):
            if tol_val is not None:
                return None, None, f"scenario line {lineno}: malformed expect-magnitude directive: duplicate tol="
            tol_val, err = _parse_kv_float(tok, "tol", lineno)
            if err is not None:
                return None, None, f"scenario line {lineno}: malformed expect-magnitude directive: {err}"
        else:
            return None, None, f"scenario line {lineno}: malformed expect-magnitude directive: unknown key {tok!r}"
    if tol_val is None or (s11_val is None and s21_val is None):
        return None, None, f"scenario line {lineno}: malformed expect-magnitude directive: scan requires tol= and s11= or s21="
    exp = {"kind": "scan", "cmd_idx": last_cmd_idx, "line": lineno, "tol": tol_val}
    if s11_val is not None:
        exp["s11"] = s11_val
    if s21_val is not None:
        exp["s21"] = s21_val
    drec = {"kind": "expect-magnitude-scan", "line": lineno, "s11": s11_val, "s21": s21_val, "tol": tol_val}
    return exp, drec, None


def _parse_scenario_bytes(raw_bytes: bytes) -> tuple[dict, list[str]]:
    """Parse `nanovna-scenario 1` using the exact runner lexer & grammar."""
    parse_errors: list[str] = []
    directives: list[dict] = []
    exps: list[dict] = []
    frames: list[str] = []
    seen_frames: set[str] = set()
    flash_expects: list[str] = []
    final_flash_directives: list[tuple[int, dict]] = []
    expected_cmds: list[dict] = []
    pending_line = bytearray()
    pending_echo = bytearray()
    needs_initial_prompt = False
    last_cmd_idx: int | None = None
    last_frame: str | None = None
    header_step = 0
    ended = False
    scn_name = ""
    board = "F072"
    refl = 0.0
    trans = 0.0

    has_trailing_nl = raw_bytes.endswith(b"\n")
    raw_lines = raw_bytes.split(b"\n") if raw_bytes else []
    if has_trailing_nl:
        raw_lines.pop()
    total_lines = len(raw_lines)
    for lineno, raw_line in enumerate(raw_lines, 1):
        is_terminated = (lineno < total_lines) or has_trailing_nl
        if is_terminated and raw_line.endswith(b"\r"):
            raw_line = raw_line[:-1]
        if b"\r" in raw_line:
            parse_errors.append(f"scenario line {lineno}: bare carriage return (CR) inside line")
            continue
        toks, terr = tokenize_scenario_line(raw_line, lineno)
        if terr is not None:
            parse_errors.append(terr)
            continue
        if not toks:
            continue
        if ended:
            parse_errors.append(f"scenario line {lineno}: directive after 'end'")
            continue
        if toks[0][0] != "word":
            parse_errors.append(f"scenario line {lineno}: directive cannot start with a string")
            continue
        w0 = toks[0][1]
        w1 = toks[1][1] if len(toks) > 1 and toks[1][0] == "word" else None
        w2 = toks[2][1] if len(toks) > 2 and toks[2][0] == "word" else None
        w3 = toks[3][1] if len(toks) > 3 and toks[3][0] == "word" else None
        w4 = toks[4][1] if len(toks) > 4 and toks[4][0] == "word" else None

        if header_step == 0:
            if lineno != 1 or len(toks) != 2 or w0 != "nanovna-scenario" or w1 != "1":
                parse_errors.append(f"scenario line {lineno}: first line must be 'nanovna-scenario 1'")
                continue
            header_step = 1
        elif header_step == 1:
            if len(toks) != 2 or w0 != "scenario" or w1 is None or not SCENARIO_NAME_RE.match(w1):
                parse_errors.append(f"scenario line {lineno}: expected 'scenario NAME'")
                continue
            scn_name = w1
            header_step = 2
        elif header_step == 2:
            if len(toks) != 2 or w0 != "board" or w1 not in ("F072", "F303"):
                parse_errors.append(f"scenario line {lineno}: expected 'board F072|F303'")
                continue
            board = w1
            header_step = 3
        elif header_step == 3:
            if len(toks) != 4 or w0 != "dut" or w1 != "tone" or w2 is None or w3 is None:
                parse_errors.append(f"scenario line {lineno}: expected 'dut tone refl=X trans=Y'")
                continue
            rv, rerr = _parse_kv_float(w2, "refl", lineno)
            tv, terr2 = _parse_kv_float(w3, "trans", lineno)
            if rerr is not None or terr2 is not None:
                parse_errors.append(rerr or terr2)
                continue
            refl, trans = rv, tv
            header_step = 4
        elif w0 == "end" and len(toks) == 1:
            ended = True
        elif w0 == "run" and w1 == "for" and len(toks) == 3 and w2 is not None:
            ticks, derr = _parse_duration_ticks(w2, lineno)
            if derr is not None:
                parse_errors.append(derr)
            else:
                directives.append({"kind": "run-for", "line": lineno, "ticks": ticks})
        elif w0 == "run" and w1 == "until" and w2 == "console-wait":
            if len(toks) == 3:
                limit_ticks = 6_000_000
            elif len(toks) == 5 and w3 == "limit" and w4 is not None:
                limit_ticks, derr = _parse_duration_ticks(w4, lineno)
                if derr is not None:
                    parse_errors.append(derr)
                    continue
            else:
                parse_errors.append(f"scenario line {lineno}: bad 'run until console-wait' syntax")
                continue
            needs_initial_prompt = True
            for cspec in expected_cmds:
                cspec["waited_for_prompt"] = True
            directives.append({"kind": "run-until-console-wait", "line": lineno, "limit_ticks": limit_ticks})
        elif w0 == "send":
            if len(toks) != 2 or toks[1][0] != "quoted" or not toks[1][1]:
                parse_errors.append(f"scenario line {lineno}: malformed send directive")
                continue
            final_flash_directives.clear()
            payload: bytes = toks[1][1]
            directives.append({"kind": "send", "line": lineno, "bytes_hex": payload.hex()})
            submitted_here = False
            for b in payload:
                if b in (0x08, 0x7F):
                    if pending_line:
                        pending_line.pop()
                        pending_echo.extend(b"\x08 \x08\x00")
                elif b == 0x0D:
                    needs_initial_prompt = True
                    last_cmd_idx = len(expected_cmds)
                    expected_cmds.append(
                        {
                            "cmd_bytes": bytes(pending_line),
                            "echo_bytes": bytes(pending_echo),
                            "waited_for_prompt": False,
                            "line": lineno,
                        }
                    )
                    pending_line.clear()
                    pending_echo.clear()
                    submitted_here = True
                elif b >= 0x20:
                    if len(pending_line) < 63:
                        pending_line.append(b)
                        pending_echo.append(b)
            if not submitted_here:
                last_cmd_idx = None
        elif w0 == "frame":
            if len(toks) != 2 or w1 is None or not FRAME_NAME_RE.match(w1):
                parse_errors.append(f"scenario line {lineno}: malformed frame directive")
                continue
            if w1 in seen_frames:
                parse_errors.append(f"scenario line {lineno}: repeated frame {w1!r}")
                continue
            seen_frames.add(w1)
            frames.append(w1)
            last_frame = w1
            directives.append({"kind": "frame", "line": lineno, "name": w1})
        elif w0 == "expect-capture" and len(toks) == 1:
            exps.append({"kind": "capture", "cmd_idx": last_cmd_idx, "frame": last_frame, "line": lineno})
            directives.append({"kind": "expect-capture", "line": lineno})
        elif w0 == "expect-reply":
            if len(toks) != 2 or toks[1][0] != "quoted":
                parse_errors.append(f"scenario line {lineno}: malformed expect-reply directive")
                continue
            rbytes: bytes = toks[1][1]
            exps.append({"kind": "reply", "cmd_idx": last_cmd_idx, "bytes": rbytes, "line": lineno})
            directives.append({"kind": "expect-reply", "line": lineno, "bytes_hex": rbytes.hex()})
        elif w0 == "expect-magnitude":
            exp, drec, merr = _parse_expect_magnitude_directive(toks, lineno, last_cmd_idx)
            if merr is not None:
                parse_errors.append(merr)
            else:
                exps.append(exp)
                directives.append(drec)
        elif w0 == "expect-flash" and w1 == "record" and len(toks) == 5 and w2 and w3 and w4:
            at, e1 = _parse_kv_u32(w2, "at", lineno)
            sz, e2 = _parse_kv_u32(w3, "size", lineno)
            mg, e3 = _parse_kv_u32(w4, "magic", lineno)
            if e1 or e2 or e3 or (at % 4 != 0) or (sz % 4 != 0) or sz < 8:
                parse_errors.append(e1 or e2 or e3 or f"scenario line {lineno}: bad expect-flash record alignment/size")
            else:
                f_idx = len(flash_expects)
                fdir = {"kind": "expect-flash-record", "line": lineno, "at": at, "size": sz, "magic": mg}
                flash_expects.append(_format_flash_receipt("record", at, sz, mg))
                directives.append(fdir)
                final_flash_directives.append((f_idx, fdir))
        elif w0 == "expect-flash" and w1 == "erased" and len(toks) == 4 and w2 and w3:
            at, e1 = _parse_kv_u32(w2, "at", lineno)
            sz, e2 = _parse_kv_u32(w3, "size", lineno)
            if e1 or e2 or sz == 0:
                parse_errors.append(e1 or e2 or f"scenario line {lineno}: bad expect-flash erased size")
            else:
                f_idx = len(flash_expects)
                fdir = {"kind": "expect-flash-erased", "line": lineno, "at": at, "size": sz}
                flash_expects.append(_format_flash_receipt("erased", at, sz))
                directives.append(fdir)
                final_flash_directives.append((f_idx, fdir))
        else:
            parse_errors.append(f"scenario line {lineno}: unknown or malformed directive {w0!r}")

    if header_step < 4:
        parse_errors.append("scenario: incomplete header (need nanovna-scenario 1, scenario, board, dut)")
    elif not ended:
        parse_errors.append("scenario: missing required 'end' directive")

    spec = {
        "valid": len(parse_errors) == 0,
        "scenario": scn_name,
        "board": board,
        "refl": refl,
        "trans": trans,
        "directives": directives,
        "frames": frames,
        "flash_expects": flash_expects,
        "final_flash_directives": final_flash_directives,
        "needs_initial_prompt": needs_initial_prompt,
        "expected_cmds": expected_cmds,
        "has_partial_tail": len(pending_line) > 0,
        "expectations": exps,
    }
    return spec, parse_errors


def parse_scenario(scenario_path: Path | None, errors: list[str]) -> dict:
    """Parse scenario file strictly using the runner tokenizer and grammar."""
    if scenario_path is None or not scenario_path.is_file():
        errors.append(f"missing scenario file: {scenario_path}")
        return {
            "valid": False,
            "scenario": "",
            "board": "F072",
            "refl": 0.0,
            "trans": 0.0,
            "directives": [],
            "frames": None,
            "flash_expects": None,
            "final_flash_directives": [],
            "needs_initial_prompt": False,
            "expected_cmds": [],
            "has_partial_tail": False,
            "expectations": [],
        }
    spec, parse_errors = _parse_scenario_bytes(scenario_path.read_bytes())
    for perr in parse_errors:
        errors.append(perr)
    return spec


def _parse_strict_numeric_reply(
    name: str,
    reply: bytes,
    *,
    has_freq: bool,
    allow_trailing_space: bool,
) -> tuple[bool, list[bool], list[list[bytes]], list[list[float | None]], str | None, bool]:
    """Parse a strict CRLF, single-space-delimited numeric reply (data or scan).

    Returns (trailing_crlf, row_trailing_spaces, raw_tokens, finite_floats, error_reason, is_non_finite).
    Uses `_parse_strict_float(..., fixed_only=True)` on every float token so
    scientific notation, leading `+`/`00`, and oversized non-finite tokens are
    rejected before any arithmetic.
    """
    if not reply:
        return False, [], [], [], "empty reply", False
    stripped = reply.replace(b"\r\n", b"")
    if b"\n" in stripped or b"\r" in stripped:
        return False, [], [], [], "line-ending syntax differs (bare LF/CR)", False
    trailing_crlf = reply.endswith(b"\r\n")
    lines = reply.split(b"\r\n")
    if trailing_crlf:
        lines = lines[:-1]
    rows: list[list[bytes]] = []
    vals: list[list[float | None]] = []
    row_ts: list[bool] = []
    for r_i, raw in enumerate(lines):
        if b"\t" in raw:
            return trailing_crlf, [], [], [], f"row {r_i}: delimiter/syntax differs (tab character)", False
        if not raw or raw.startswith(b" ") or b"  " in raw:
            return trailing_crlf, [], [], [], f"row {r_i}: delimiter/syntax differs (whitespace)", False
        ts = raw.endswith(b" ")
        if ts:
            if not allow_trailing_space:
                return trailing_crlf, [], [], [], f"row {r_i}: delimiter/syntax differs (trailing space)", False
            raw = raw[:-1]
            if not raw or raw.endswith(b" "):
                return trailing_crlf, [], [], [], f"row {r_i}: delimiter/syntax differs (whitespace)", False
        parts = raw.split(b" ")
        row_vals: list[float | None] = []
        for c_j, tok in enumerate(parts):
            if has_freq and c_j == 0:
                if not INT_TOK_RE.match(tok):
                    return trailing_crlf, [], [], [], f"row {r_i} col 0: frequency syntax invalid {tok!r}", False
                row_vals.append(None)
            else:
                fval, ferr, is_nf = _parse_strict_float(tok, fixed_only=True)
                if ferr is not None:
                    return trailing_crlf, [], [], [], f"row {r_i} col {c_j}: {ferr}", is_nf
                row_vals.append(fval)
        rows.append(parts)
        vals.append(row_vals)
        row_ts.append(ts)
    return trailing_crlf, row_ts, rows, vals, None, False


def _compare_numeric_reply(
    idx: int,
    name: str,
    cmd_args: list[str],
    crep: bytes,
    rrep: bytes,
    data_tol: float,
    tol_dec: Decimal,
    board: str,
    expected_data_points: int | None,
    bound_exps: list[dict],
    evaluated: set[int],
    errors: list[str],
) -> tuple[float, float]:
    scan_mask = 0
    scan_points: int | None = None
    is_scan = name in ("scan", "scan_bin")
    max_pts = 401 if board == "F303" else 101
    if is_scan:
        raw_mask = (_parse_firmware_uint(cmd_args[4]) & 0xFFFF) if len(cmd_args) >= 5 else 0
        scan_mask = ((raw_mask | 0x80) if name == "scan_bin" else raw_mask) & 0xFFFF
        if len(cmd_args) >= 4:
            s0 = _parse_firmware_uint(cmd_args[1])
            s1 = _parse_firmware_uint(cmd_args[2])
            pts = _parse_firmware_uint(cmd_args[3]) & 0xFFFF
            if s0 and s1 and s0 <= s1 and 1 <= pts <= max_pts:
                scan_points = pts
        if (scan_mask & 7) == 0 or (scan_mask & 0x80):
            bin_spec = _binary_scan_wire_spec(cmd_args, board)
            if bin_spec is not None:
                hdr, wire_len = bin_spec
                if crep[:4] != hdr or rrep[:4] != hdr or len(crep) != wire_len or len(rrep) != wire_len:
                    errors.append(
                        f"console cmd #{idx} ({name}): binary scan wire format mismatch "
                        f"(expected {wire_len}B hdr={hdr.hex()}, C={len(crep)}B Rust={len(rrep)}B)"
                    )
            if crep != rrep:
                errors.append(f"console cmd #{idx} ({name}): non-text reply differs")
            for exp in bound_exps:
                if exp["kind"] in ("data", "scan"):
                    evaluated.add(exp["_idx"])
                    errors.append(f"expect-magnitude {exp['kind']} on cmd #{idx}: scan outmask={scan_mask} has no text floats")
            return 0.0, 0.0
    must_be_numeric = _data_expects_numeric_rows(cmd_args) if name == "data" else (
        is_scan and scan_points is not None and (scan_mask & 7) != 0 and (scan_mask & 0x80) == 0
    )
    has_freq = is_scan and bool(scan_mask & 1)
    allow_ts = is_scan
    c_crlf, c_ts, crows, cvals, c_err, c_nf = _parse_strict_numeric_reply(
        name, crep, has_freq=has_freq, allow_trailing_space=allow_ts
    )
    r_crlf, r_ts, rrows, rvals, r_err, r_nf = _parse_strict_numeric_reply(
        name, rrep, has_freq=has_freq, allow_trailing_space=allow_ts
    )
    if c_nf or r_nf:
        errors.append(f"console cmd #{idx} ({name}) {c_err if c_nf else r_err}")
        for exp in bound_exps:
            if exp["kind"] in ("data", "scan"):
                evaluated.add(exp["_idx"])
        return 0.0, 0.0
    if c_err is not None:
        if must_be_numeric:
            errors.append(f"console cmd #{idx} ({name}): expected numeric reply, got {c_err}")
            for exp in bound_exps:
                if exp["kind"] in ("data", "scan"):
                    evaluated.add(exp["_idx"])
            return 0.0, 0.0
        # Invalid data/scan arguments legitimately emit usage/error text: compare exact
        # bytes and fail any expect-magnitude bound to this command.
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
    if is_scan and scan_points is not None and len(crows) != scan_points:
        errors.append(f"console cmd #{idx} (scan): expected {scan_points} rows for scan points={scan_points}, got {len(crows)}")
    if name == "data" and expected_data_points is not None and len(crows) != expected_data_points:
        errors.append(f"console cmd #{idx} (data): expected {expected_data_points} rows for current sweep points, got {len(crows)}")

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
            c0, c1 = cvals[r_i][0], cvals[r_i][1]
            r0, r1 = rvals[r_i][0], rvals[r_i][1]
            diff, exceeds = _complex_pair_diff(cr[0], cr[1], rr[0], rr[1], c0, c1, r0, r1, data_tol, tol_dec)
            max_diff = max(max_diff, diff) if math.isfinite(diff) else diff
            if exceeds:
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
                c0, c1 = cvals[r_i][p_start], cvals[r_i][p_start + 1]
                r0, r1 = rvals[r_i][p_start], rvals[r_i][p_start + 1]
                diff, exceeds = _complex_pair_diff(
                    cr[p_start], cr[p_start + 1], rr[p_start], rr[p_start + 1],
                    c0, c1, r0, r1, data_tol, tol_dec,
                )
                max_diff = max(max_diff, diff) if math.isfinite(diff) else diff
                if exceeds:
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
            if len(rrows) != exp["points"]:
                errors.append(f"console cmd #{idx} (data): expected {exp['points']} rows, got {len(rrows)}")
            for r_i, rr in enumerate(rrows):
                if len(rr) != 2:
                    break
                dev = abs(math.hypot(rvals[r_i][0], rvals[r_i][1]) - exp["s"])
                max_dev = max(max_dev, dev) if math.isfinite(dev) else dev
                if not math.isfinite(dev) or dev > exp["tol"]:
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
                    dev = abs(math.hypot(rvals[r_i][s11_cols[0]], rvals[r_i][s11_cols[1]]) - exp["s11"])
                    max_dev = max(max_dev, dev) if math.isfinite(dev) else dev
                    if not math.isfinite(dev) or dev > exp["tol"]:
                        errors.append(
                            f"console cmd #{idx} (scan) row {r_i}: |s11-{exp['s11']}|={dev:.3e} > tol {exp['tol']:.3e}"
                        )
                if "s21" in exp:
                    if s21_cols is None or s21_cols[1] >= len(rr):
                        errors.append(f"console cmd #{idx} (scan) row {r_i}: s21 columns missing")
                        break
                    dev = abs(math.hypot(rvals[r_i][s21_cols[0]], rvals[r_i][s21_cols[1]]) - exp["s21"])
                    max_dev = max(max_dev, dev) if math.isfinite(dev) else dev
                    if not math.isfinite(dev) or dev > exp["tol"]:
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
    tol_dec: Decimal,
    allow_build_time_diff: bool,
    scenario_spec: dict,
    errors: list[str],
    summary: dict,
) -> None:
    board = scenario_spec.get("board", "F072")
    expectations = scenario_spec.get("expectations", [])
    expected_cmds = scenario_spec.get("expected_cmds", [])
    scn_valid = bool(scenario_spec.get("valid", False))
    cb = (c_dir / "console.bin").read_bytes()
    rb = (r_dir / "console.bin").read_bytes()
    cg, c_gp, c_segs = split_console_segments(cb, board=board)
    rg, r_gp, r_segs = split_console_segments(rb, board=board)
    if cg != rg or c_gp != r_gp:
        errors.append(f"console greeting differs: C={cg!r} Rust={rg!r}")
    if scn_valid and scenario_spec.get("needs_initial_prompt") and (not c_gp or not r_gp):
        errors.append(f"console missing initial ch> prompt required by scenario (C={c_gp} Rust={r_gp})")
    if len(c_segs) != len(r_segs):
        errors.append(f"console command count differs: C={len(c_segs)} Rust={len(r_segs)}")
        return
    if scn_valid:
        min_cmds = sum(1 for c in expected_cmds if c["waited_for_prompt"])
        max_cmds = len(expected_cmds) + (1 if scenario_spec.get("has_partial_tail") else 0)
        if len(c_segs) < min_cmds or len(c_segs) > max_cmds:
            errors.append(
                f"console command count {len(c_segs)} outside scenario range [{min_cmds}, {max_cmds}]"
            )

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
    max_pts = 401 if board == "F303" else 101
    cap_w, cap_h = _board_frame_dims(board)
    want_capture_bytes = cap_w * cap_h * 2
    current_points: int | None = 101
    for idx, ((ccmd, crep, c_has_p), (rcmd, rrep, r_has_p)) in enumerate(zip(c_segs, r_segs)):
        if ccmd != rcmd:
            errors.append(f"console cmd #{idx}: echo differs C={ccmd!r} Rust={rcmd!r}")
            continue
        if scn_valid and idx < len(expected_cmds) and ccmd != expected_cmds[idx]["echo_bytes"]:
            errors.append(
                f"console cmd #{idx}: echo {ccmd!r} does not match scenario send {expected_cmds[idx]['echo_bytes']!r}"
            )
        verb = _parse_firmware_console_tokens(_apply_terminal_echo(ccmd))
        name = verb[0] if verb else ""
        if c_has_p != r_has_p:
            errors.append(
                f"console cmd #{idx} ({name}): trailing prompt differs (C={c_has_p} Rust={r_has_p})"
            )
        elif scn_valid and idx < len(expected_cmds) and expected_cmds[idx]["waited_for_prompt"] and not c_has_p:
            errors.append(
                f"console cmd #{idx} ({name}): missing trailing prompt required by scenario console-wait"
            )
        bound = by_cmd.get(idx, [])
        remaining: list[dict] = []
        for b in bound:
            if _evaluate_non_magnitude_exp(idx, name, rrep, r_dir, b, errors):
                evaluated.add(b["_idx"])
            else:
                remaining.append(b)
        if name in ("data", "scan", "scan_bin"):
            d_diff, d_dev = _compare_numeric_reply(
                idx, name, verb, crep, rrep, data_tol, tol_dec, board, current_points, remaining, evaluated, errors
            )
            max_float_diff = max(max_float_diff, d_diff)
            max_dut_dev = max(max_dut_dev, d_dev)
        else:
            if name == "capture" and len(verb) == 1:
                if len(crep) != want_capture_bytes or len(rrep) != want_capture_bytes:
                    errors.append(
                        f"console cmd #{idx} (capture): expected {want_capture_bytes} bytes for {board}, "
                        f"got C={len(crep)} Rust={len(rrep)}"
                    )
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
        # Track active sweep point count so unasserted `data` commands enforce exact row shape.
        if name == "sweep":
            if len(verb) == 1:
                stoks = crep.decode("ascii", "replace").strip().split()
                if len(stoks) == 3:
                    sp = _parse_strict_uint(stoks[2], min_val=1, max_val=max_pts)
                    if sp is not None:
                        current_points = sp
            elif len(verb) == 4:
                sp = _parse_firmware_uint(verb[3]) & 0xFFFF
                if 1 <= sp <= max_pts:
                    current_points = sp
        elif name in ("scan", "scan_bin") and len(verb) >= 4:
            s0 = _parse_firmware_uint(verb[1])
            s1 = _parse_firmware_uint(verb[2])
            sp = _parse_firmware_uint(verb[3]) & 0xFFFF
            if s0 and s1 and s0 <= s1 and 1 <= sp <= max_pts:
                current_points = sp
        elif name == "recall":
            current_points = None
        elif name in ("clearconfig", "reset"):
            current_points = 101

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


def _parse_ticked_lines(path: Path, label: str, errors: list[str]) -> list[tuple[int, str]]:
    text = _read_utf8_text(path, label, errors)
    if text is None:
        return []
    out: list[tuple[int, str]] = []
    for lineno, line in enumerate(text.splitlines(), 1):
        s = line.strip()
        if not s or s.startswith("#"):
            continue
        parts = s.split(None, 1)
        if len(parts) != 2 or not INT_TOK_RE.match(parts[0].encode("ascii", "replace")):
            errors.append(f"{label}: {path.name}:{lineno}: malformed tick prefix {parts[0]!r}")
            continue
        tick = int(parts[0]) if parts[0].isascii() and parts[0].isdigit() else -1
        out.append((tick, parts[1]))
    return out


def strip_tick_lines(path: Path, label: str, errors: list[str]) -> list[str]:
    return [ev for _, ev in _parse_ticked_lines(path, label, errors)]


def _parse_boot_sweep_window(events_path: Path) -> tuple[int, int] | None:
    """Return (t_boot, t_win) for the pre-send free-running sweep window in events.log."""
    if not events_path.is_file():
        return None
    try:
        ev_text = events_path.read_bytes().decode("utf-8")
    except (OSError, UnicodeDecodeError):
        return None
    t_boot: int | None = None
    t_win: int | None = None
    for line in ev_text.splitlines():
        s = line.strip()
        if not s:
            continue
        toks = s.split(None, 1)
        if len(toks) != 2 or not INT_TOK_RE.match(toks[0].encode("ascii", "replace")):
            return None
        tick = int(toks[0])
        rest = toks[1]
        if rest.split(None, 1)[0] == "send":
            break
        if t_boot is None and rest.startswith("run until console-wait") and rest.endswith(" -> console-wait"):
            t_boot = tick
        elif t_boot is not None and rest.startswith("run for ") and rest.endswith(" -> ok"):
            t_win = tick
    if t_boot is None or t_win is None or t_win <= t_boot:
        return None
    return t_boot, t_win


def _i2c_event_addr_reg(ev: str) -> tuple[str, str] | None:
    toks = ev.split()
    if len(toks) < 3 or toks[0] != "W":
        return None
    return toks[1], toks[2]


def _extract_last_sweep_point_anchor(events: list[str]) -> list[str] | None:
    """Return the final completed sweep point (synth tune writes + 1..2 codec selects)."""
    i = len(events)
    ch = 0
    while i > 0 and _i2c_event_addr_reg(events[i - 1]) == ("18", "37") and ch < 2:
        i -= 1
        ch += 1
    if ch == 0:
        return None
    synth = 0
    while i > 0:
        ar = _i2c_event_addr_reg(events[i - 1])
        if ar is None or ar == ("18", "37") or ar not in GROUP1_SWEEP_REGS:
            break
        if ar[0] == "60":
            synth += 1
        i -= 1
    if synth < 2:
        return None
    return events[i:]


def _match_group1_boot_phasing(
    c_dir: Path,
    r_dir: Path,
    c_ticked: list[tuple[int, str]],
    r_ticked: list[tuple[int, str]],
) -> int | None:
    """Accept only COMPAT.md Group 1 initial boot console-wait 4 ms sweep phasing."""
    extra = len(r_ticked) - len(c_ticked)
    if extra < 1 or extra > GROUP1_MAX_EXTRA_EVENTS:
        return None
    c_win = _parse_boot_sweep_window(c_dir / "events.log")
    r_win = _parse_boot_sweep_window(r_dir / "events.log")
    if c_win is None or r_win is None:
        return None
    t_c_boot, t_c_win = c_win
    t_r_boot, t_r_win = r_win
    if t_r_boot - t_c_boot != GROUP1_BOOT_SHIFT_TICKS:
        return None
    if t_r_win - t_c_win != GROUP1_BOOT_SHIFT_TICKS:
        return None

    k = 0
    while k < len(c_ticked) and c_ticked[k][0] <= t_c_win:
        k += 1
    if k == 0 or any(tick <= t_c_win for tick, _ in c_ticked[k:]):
        return None

    c_events = [ev for _, ev in c_ticked]
    r_events = [ev for _, ev in r_ticked]
    if c_events[:k] != r_events[:k]:
        return None
    if c_events[k:] != r_events[k + extra :]:
        return None

    r_extra = r_ticked[k : k + extra]
    if any(tick <= t_c_win or tick > t_r_win for tick, _ in r_extra):
        return None
    if any(r_extra[i][0] > r_extra[i + 1][0] for i in range(extra - 1)):
        return None
    if any(tick < t_r_win for tick, _ in r_ticked[k + extra :]):
        return None

    chan_selects = 0
    for _, ev in r_extra:
        ar = _i2c_event_addr_reg(ev)
        if ar not in GROUP1_SWEEP_REGS:
            return None
        if ar == ("18", "37"):
            chan_selects += 1
    if chan_selects > GROUP1_MAX_EXTRA_CHANNEL_SELECTS:
        return None

    anchor = _extract_last_sweep_point_anchor(c_events[:k])
    if anchor is None:
        return None
    alen = len(anchor)
    extra_events = r_events[k : k + extra]
    earlier = [
        m
        for m in range(0, k - alen)
        if c_ticked[m][0] >= t_c_boot
        and c_events[m : m + alen] == anchor
        and m + alen + extra <= k
    ]
    if not earlier:
        return None
    if any(c_events[m + alen : m + alen + extra] != extra_events for m in earlier):
        return None
    return extra


def compare_i2c_trace(c_dir: Path, r_dir: Path, errors: list[str], summary: dict) -> None:
    cp = c_dir / "i2c.trace"
    rp = r_dir / "i2c.trace"
    if not cp.is_file() or not rp.is_file():
        errors.append("missing i2c.trace in C or Rust record")
        return
    err_before = len(errors)
    c_ticked = _parse_ticked_lines(cp, "C", errors)
    r_ticked = _parse_ticked_lines(rp, "Rust", errors)
    cl = [ev for _, ev in c_ticked]
    rl = [ev for _, ev in r_ticked]
    if not cl or not rl:
        errors.append(f"i2c.trace has zero events (C={len(cl)} Rust={len(rl)})")
    for label, events in (("C", cl), ("Rust", rl)):
        bad = _validate_i2c_trace_events(events)
        if bad is not None:
            idx, ev = bad
            errors.append(f"{label}: i2c.trace event #{idx}: malformed I2C event {ev!r}")
    group1_extra: int | None = None
    if cl != rl:
        if len(errors) == err_before:
            group1_extra = _match_group1_boot_phasing(c_dir, r_dir, c_ticked, r_ticked)
        if group1_extra is None:
            if len(cl) != len(rl):
                errors.append(f"i2c.trace event count differs: C={len(cl)} Rust={len(rl)}")
            for idx, (a, b) in enumerate(zip(cl, rl)):
                if a != b:
                    errors.append(f"i2c.trace event #{idx} differs: C={a!r} Rust={b!r}")
                    break
    summary["i2c"] = {
        "c_events": len(cl),
        "rust_events": len(rl),
        "group1_boot_phasing_extra": group1_extra or 0,
    }


def compare_lcd_trace(c_dir: Path, r_dir: Path, errors: list[str], summary: dict) -> None:
    lcd_summary: dict = {}
    for label, lp in (("C", c_dir / "lcd.trace"), ("Rust", r_dir / "lcd.trace")):
        if not lp.is_file():
            errors.append(f"{label}: missing lcd.trace")
            continue
        ramwr = 0
        madctls = []
        for line in strip_tick_lines(lp, label, errors):
            toks = line.split()
            if not toks:
                continue
            if toks[0] == "2C":
                ramwr += 1
            elif toks[0] == "36":
                madctls.append(toks[1] if len(toks) >= 2 else "<missing>")
        if ramwr == 0:
            errors.append(f"{label}: lcd.trace has zero RAMWR (2C) commands")
        if not madctls:
            errors.append(f"{label}: lcd.trace has zero MADCTL (36) commands")
        bad_madctl = [m for m in madctls if m.upper() != "28"]
        if bad_madctl:
            errors.append(f"{label}: lcd.trace has unexpected MADCTL value(s): {bad_madctl}")
        lcd_summary[label.lower()] = {"ramwr_commands": ramwr, "madctl_writes": madctls}
    summary["lcd_trace"] = lcd_summary


def _check_final_flash_directive(
    img: bytes,
    board: str,
    directive: dict,
    receipt_csum: str | None,
) -> str | None:
    flash_base, flash_size = _board_flash_region(board)
    at = directive["at"]
    size = directive["size"]
    if at < flash_base or at + size > flash_base + flash_size:
        return f"final {directive['kind']} at=0x{at:08x} size={size} outside {board} save area"
    off = at - flash_base
    region = img[off : off + size]
    if directive["kind"] == "expect-flash-erased":
        if region != b"\xff" * size:
            return (
                f"flash.bin disagrees with final expect-flash erased at=0x{at:08x} size={size} "
                f"(non-0xFF byte present)"
            )
        return None
    magic = directive["magic"]
    got_magic = struct.unpack_from("<I", region, 0)[0]
    stored = struct.unpack_from("<I", region, size - 4)[0]
    calc = _p_checksum(region[:-4])
    if got_magic != magic:
        return (
            f"flash.bin disagrees with final expect-flash record at=0x{at:08x} size={size}: "
            f"magic 0x{got_magic:08x} != expected 0x{magic:08x}"
        )
    if calc != stored:
        return (
            f"flash.bin disagrees with final expect-flash record at=0x{at:08x} size={size}: "
            f"recomputed checksum 0x{calc:08x} != stored 0x{stored:08x}"
        )
    want_csum = f"0x{calc:08x}"
    if receipt_csum != want_csum:
        return (
            f"flash.bin disagrees with final expect-flash record at=0x{at:08x} size={size}: "
            f"receipt checksum {receipt_csum} != flash checksum {want_csum}"
        )
    return None


def compare_flash(
    c_dir: Path,
    r_dir: Path,
    c_counts: dict[str, int] | None,
    r_counts: dict[str, int] | None,
    board: str,
    expected_flash_ops: list[str] | None,
    final_flash_directives: list[tuple[int, dict]],
    c_passes: list[str],
    r_passes: list[str],
    c_checksums: list[str | None],
    r_checksums: list[str | None],
    errors: list[str],
    summary: dict,
) -> None:
    cf = c_dir / "flash.bin"
    rf = r_dir / "flash.bin"
    _, want_flash_bytes = _board_flash_region(board)
    flash_written = any(
        (counts or {}).get("flash_erases", 0) > 0 or (counts or {}).get("flash_programs", 0) > 0
        for counts in (c_counts, r_counts)
    )
    flash_required = flash_written or bool(final_flash_directives)
    if flash_required and (not cf.is_file() or not rf.is_file()):
        errors.append(
            f"flash.bin required when flash_erases/flash_programs > 0 or final expect-flash is present "
            f"(C={cf.is_file()} Rust={rf.is_file()})"
        )
    elif cf.is_file() or rf.is_file():
        if not cf.is_file() or not rf.is_file():
            errors.append(f"flash.bin presence differs (C={cf.is_file()} Rust={rf.is_file()})")
        else:
            cb = cf.read_bytes()
            rb = rf.read_bytes()
            final_flash_ok = True
            if len(cb) != want_flash_bytes or len(rb) != want_flash_bytes:
                final_flash_ok = False
                errors.append(
                    f"flash.bin size invalid for {board} "
                    f"(got C={len(cb)}B Rust={len(rb)}B want {want_flash_bytes}B)"
                )
            else:
                if cb != rb:
                    errors.append(f"flash.bin differs (C={len(cb)}B Rust={len(rb)}B)")
                for label, img, passes, r_csums in (
                    ("C", cb, c_passes, c_checksums),
                    ("Rust", rb, r_passes, r_checksums),
                ):
                    aligned = expected_flash_ops is not None and passes == expected_flash_ops
                    for flash_idx, fdir in final_flash_directives:
                        rcsum = r_csums[flash_idx] if (aligned and flash_idx < len(r_csums)) else None
                        ferr = _check_final_flash_directive(img, board, fdir, rcsum)
                        if ferr is not None:
                            final_flash_ok = False
                            errors.append(f"{label}: {ferr}")
            summary["flash_bin"] = {
                "status": "exact" if (len(cb) == want_flash_bytes and cb == rb and final_flash_ok) else "mismatch",
                "bytes": len(cb),
            }
    ct = c_dir / "flash.trace"
    rt = r_dir / "flash.trace"
    if ct.is_file() or rt.is_file():
        if not ct.is_file() or not rt.is_file():
            errors.append(f"flash.trace presence differs (C={ct.is_file()} Rust={rt.is_file()})")
        else:
            cl = strip_tick_lines(ct, "C", errors)
            rl = strip_tick_lines(rt, "Rust", errors)
            if cl != rl:
                errors.append(f"flash.trace differs (C={len(cl)} ops Rust={len(rl)} ops)")


def compare_records(
    c_dir: Path,
    r_dir: Path,
    scenario: Path,
    data_tol: float | str = 1e-5,
    allow_build_time_diff: bool = False,
    expected_spi_timing: str = "zero-tick",
    allow_c_candidate: bool = False,
) -> tuple[bool, list[str], dict]:
    errors: list[str] = []
    summary: dict = {}
    tol_val, tol_dec, tol_err = _validate_data_tol(data_tol)
    if tol_err is not None:
        errors.append(f"invalid data_tol: {tol_err}")

    c_files = verify_sha256sums(c_dir, "C", errors)
    r_files = verify_sha256sums(r_dir, "Rust", errors)
    compare_file_sets(c_files, r_files, errors)
    compare_manifest(
        c_dir,
        r_dir,
        scenario,
        errors,
        summary,
        expected_spi_timing=expected_spi_timing,
        allow_c_candidate=allow_c_candidate,
    )
    scenario_spec = parse_scenario(scenario, errors)
    exp_flash = scenario_spec["flash_expects"] if scenario_spec["valid"] else None
    final_flash = scenario_spec["final_flash_directives"] if scenario_spec["valid"] else []
    exp_frames = scenario_spec["frames"] if scenario_spec["valid"] else None
    board = scenario_spec.get("board", "F072")
    c_flash_counts, r_flash_counts, c_flash_passes, r_flash_passes, c_flash_csums, r_flash_csums = (
        compare_events_log(c_dir, r_dir, exp_flash, errors, summary)
    )
    compare_framebuffers(c_dir, r_dir, exp_frames, board, errors, summary)
    if (c_dir / "console.bin").is_file() and (r_dir / "console.bin").is_file():
        compare_console(c_dir, r_dir, tol_val, tol_dec, allow_build_time_diff, scenario_spec, errors, summary)
    else:
        errors.append("missing console.bin in C or Rust record")
    compare_i2c_trace(c_dir, r_dir, errors, summary)
    compare_lcd_trace(c_dir, r_dir, errors, summary)
    compare_flash(
        c_dir,
        r_dir,
        c_flash_counts,
        r_flash_counts,
        board,
        exp_flash,
        final_flash,
        c_flash_passes,
        r_flash_passes,
        c_flash_csums,
        r_flash_csums,
        errors,
        summary,
    )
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
        data.pop("format", None)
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
    pos_cases.append(("baseline synthetic copy (tick-shifted, Rust manifest schema)", c_dir, base_copy, scenario, False, False))

    # Positive control: info Build Time line difference accepted under --allow-build-time-diff
    # (also acts as the explicit --allow-c-candidate C-vs-C surrogate control).
    bt_copy = _make_copy(c_dir, work_dir / "ctrl-info-bt-ok")
    raw_bt = (bt_copy / "console.bin").read_bytes()
    bt_idx = raw_bt.index(b"Build Time: ")
    bt_eol = raw_bt.index(b"\r\n", bt_idx)
    (bt_copy / "console.bin").write_bytes(raw_bt[:bt_idx] + b"Build Time: Dec 31 2099 - 23:59:59" + raw_bt[bt_eol:])
    _resign_sums(bt_copy)
    pos_cases.append(("allow-build-time-diff positive control (explicit C-vs-C surrogate)", c_dir, bt_copy, scenario, True, True))

    def check_neg(
        name: str,
        rec: Path,
        expected_substr: str,
        *,
        ref_dir: Path = c_dir,
        scn: Path = scenario,
        resign: bool = True,
        allow_build_time_diff: bool = False,
        data_tol: float | str = 1e-5,
        expected_spi_timing: str = "zero-tick",
        allow_c_candidate: bool = True,
    ) -> None:
        if resign:
            _resign_sums(rec)
        neg_cases.append(
            (name, ref_dir, rec, scn, expected_substr, allow_build_time_diff, data_tol, expected_spi_timing, allow_c_candidate)
        )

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
    (f_ref / "flash.bin").write_bytes(b"\xff" * 32768)
    (f_cand / "flash.bin").write_bytes(b"\xff" * 32767 + b"\x00")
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
    scn_nf = work_dir / "ctrl-data-nonfloat.scn"
    scn_nf.write_text(
        scenario.read_text("utf-8").replace("\nend", '\nsend "data 99\\r"\nrun until console-wait\nend'),
        encoding="utf-8",
    )
    nf_ref = _make_copy(c_dir, work_dir / "ctrl-data-nonfloat-ref")
    nf_cand = _make_copy(c_dir, work_dir / "ctrl-data-nonfloat-cand")
    (nf_ref / "console.bin").write_bytes((nf_ref / "console.bin").read_bytes() + b"data 99\r\nusage: data [array]\r\n" + PROMPT)
    (nf_cand / "console.bin").write_bytes((nf_cand / "console.bin").read_bytes() + b"data 99\r\nusage: data [WRONG]\r\n" + PROMPT)
    for d in (nf_ref, nf_cand):
        _bind_manifest_scenario(d, scn_nf)
    _resign_sums(nf_ref)
    check_neg("data-nonfloat-error-differs", nf_cand, "(data): non-float reply differs", ref_dir=nf_ref, scn=scn_nf)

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

    # R33b B:364 (different binary scan bytes, outmask 135 = 0x80 | 7, exact 44B wire payload).
    scn_sbin = work_dir / "ctrl-scan-bin.scn"
    scn_sbin.write_text(
        scenario.read_text("utf-8").replace("\nend", '\nsend "scan 1000000 2000000 2 135\\r"\nrun until console-wait\nend'),
        encoding="utf-8",
    )
    sbin_ref = _make_copy(c_dir, work_dir / "ctrl-scan-bin-ref")
    sbin_cand = _make_copy(c_dir, work_dir / "ctrl-scan-bin-cand")
    bin_payload = bytes(range(40))
    bin_payload_bad = bin_payload[:-1] + bytes([bin_payload[-1] ^ 1])
    bin_ok = b"scan 1000000 2000000 2 135\r\n" + struct.pack("<HH", 135, 2) + bin_payload + PROMPT
    bin_bad = b"scan 1000000 2000000 2 135\r\n" + struct.pack("<HH", 135, 2) + bin_payload_bad + PROMPT
    (sbin_ref / "console.bin").write_bytes((sbin_ref / "console.bin").read_bytes() + bin_ok)
    (sbin_cand / "console.bin").write_bytes((sbin_cand / "console.bin").read_bytes() + bin_bad)
    for d in (sbin_ref, sbin_cand):
        _bind_manifest_scenario(d, scn_sbin)
    _resign_sums(sbin_ref)
    check_neg("scan-binary-differs", sbin_cand, "(scan): non-text reply differs", ref_dir=sbin_ref, scn=scn_sbin)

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

    # 20. I2C bus perturbation (valid i2c_bus.c codec write flipping payload + decoded input).
    c_i2c = _make_copy(c_dir, work_dir / "ctrl-i2c-bus")
    lines4 = (c_i2c / "i2c.trace").read_text("utf-8").splitlines()
    for i, line in enumerate(lines4):
        if " W 18 37 04 " in line and "p1r37=04 input=0" in line:
            lines4[i] = line.replace(" W 18 37 04 ", " W 18 37 40 ", 1).replace("p1r37=04 input=0", "p1r37=40 input=1", 1)
            break
    (c_i2c / "i2c.trace").write_text("\n".join(lines4) + "\n", encoding="utf-8")
    check_neg("i2c-bus-perturbed", c_i2c, "differs: C=")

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
    check_neg("lcd-trace-missing-both", mlcd_cand, "Rust: missing lcd.trace", ref_dir=mlcd_ref)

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

    # 26. R53c POSITIVE & NEGATIVE CONTROLS (A-E):
    # (A) Positive: tab-separated `send\t"sweep\r"` (Rust schema candidate MUST PASS).
    scn_tab_pos = work_dir / "ctrl-tab-send-pos.scn"
    scn_tab_pos.write_text(scenario.read_text("utf-8").replace('send "sweep', 'send\t"sweep'), encoding="utf-8")
    tab_pos_ref = _make_copy(c_dir, work_dir / "ctrl-tab-send-pos-ref")
    tab_pos_cand = _make_copy(c_dir, work_dir / "ctrl-tab-send-pos-cand")
    _bind_manifest_scenario(tab_pos_ref, scn_tab_pos)
    _bind_manifest_scenario(tab_pos_cand, scn_tab_pos, rust_schema=True)
    for d in (tab_pos_ref, tab_pos_cand):
        _resign_sums(d)
    pos_cases.append(("tab-separated send positive control (A)", tab_pos_ref, tab_pos_cand, scn_tab_pos, False, False))

    # (A) Negative: bad hex escape, unknown escape, glued text after quote, unsupported directive.
    for tag, bad_line, want_msg in (
        ("bad-hex-escape", 'send "info\\xGG"\n', "bad hex escape"),
        ("unknown-escape", 'send "info\\q"\n', "unknown escape"),
        ("glued-quote", 'send "info\\r"extra\n', "text after quoted string"),
        ("unsupported-expect-complex", "expect-complex s=0.5 tol=1e-4\n", "unknown or malformed directive 'expect-complex'"),
    ):
        scn_ax = work_dir / f"ctrl-r53c-a-{tag}.scn"
        scn_ax.write_text(scenario.read_text("utf-8").replace("\nend", "\n" + bad_line + "end", 1), encoding="utf-8")
        ax_ref = _make_copy(c_dir, work_dir / f"ctrl-r53c-a-{tag}-ref")
        ax_cand = _make_copy(c_dir, work_dir / f"ctrl-r53c-a-{tag}-cand")
        for d in (ax_ref, ax_cand):
            _bind_manifest_scenario(d, scn_ax)
        _resign_sums(ax_ref)
        check_neg(f"scenario-{tag}", ax_cand, want_msg, ref_dir=ax_ref, scn=scn_ax)

    # (B) Positive: binary scan whose 4-byte LE frequency 540960867 spells `ch> ` before `data 0` (C vs C MUST PASS).
    scn_bin_prompt = work_dir / "ctrl-bin-prompt-pos.scn"
    scn_bin_prompt.write_text(
        scenario.read_text("utf-8")
        .replace('send "data 0\\r"', 'send "scan 540960867 540960867 1 129\\r"\nrun until console-wait\nsend "data 0\\r"')
        .replace("points=101", "points=1"),
        encoding="utf-8",
    )
    bp_raw = (c_dir / "console.bin").read_bytes()
    bp_data_pos = bp_raw.index(b"data 0\r\n")
    bp_row_end = bp_raw.index(b"\r\n", bp_data_pos + len(b"data 0\r\n")) + 2
    bp_one_data = bp_raw[bp_data_pos:bp_row_end] + PROMPT
    bp_bin_seg = b"scan 540960867 540960867 1 129\r\n" + struct.pack("<HHI", 129, 1, 540960867) + PROMPT
    bp_console = bp_raw[:bp_data_pos] + bp_bin_seg + bp_one_data
    bp_ref = _make_copy(c_dir, work_dir / "ctrl-bin-prompt-pos-ref")
    bp_cand = _make_copy(c_dir, work_dir / "ctrl-bin-prompt-pos-cand")
    for d, is_r in ((bp_ref, False), (bp_cand, True)):
        (d / "console.bin").write_bytes(bp_console)
        _bind_manifest_scenario(d, scn_bin_prompt, rust_schema=is_r)
        _resign_sums(d)
    pos_cases.append(("binary scan prompt-bytes frequency positive control (B)", bp_ref, bp_cand, scn_bin_prompt, False, False))

    # (B) Negative: symmetrically truncated binary scan payload MUST fail wire format check.
    sb_trunc_ref = _make_copy(sbin_ref, work_dir / "ctrl-sbin-trunc-ref")
    sb_trunc_cand = _make_copy(sbin_ref, work_dir / "ctrl-sbin-trunc-cand")
    short_bin = b"scan 1000000 2000000 2 135\r\n" + struct.pack("<HH", 135, 2) + b"\x11\x22\x33\x44" + PROMPT
    sb_base = (c_dir / "console.bin").read_bytes() + short_bin
    for d in (sb_trunc_ref, sb_trunc_cand):
        (d / "console.bin").write_bytes(sb_base)
        _bind_manifest_scenario(d, scn_sbin)
    _resign_sums(sb_trunc_ref)
    check_neg("scan-binary-wire-truncated-both", sb_trunc_cand, "binary scan wire format mismatch", ref_dir=sb_trunc_ref, scn=scn_sbin)

    # (C) Negative: non-finite/negative --data-tol, non-finite scenario tol, oversized fixed-point -> inf,
    #     missing points=, unknown key, and reserved dict key in expect-magnitude.
    c_dtol = _make_copy(c_dir, work_dir / "ctrl-data-tol-nan")
    check_neg("cli-data-tol-nan", c_dtol, "invalid data_tol:", data_tol="nan")
    check_neg("cli-data-tol-negative", c_dtol, "invalid data_tol:", data_tol=-1e-5)

    for tag, orig, repl, want_msg in (
        ("tol-nan", "tol=1e-4", "tol=NaN", "bad tol="),
        ("missing-points", " points=101", "", "data requires s=, points=, and tol="),
        ("unknown-key", "tol=1e-4", "tol=1e-4 extra=1", "unknown key 'extra=1'"),
        ("reserved-key", "tol=1e-4", "tol=1e-4 kind=1", "unknown key 'kind=1'"),
    ):
        scn_c = work_dir / f"ctrl-r53c-c-{tag}.scn"
        scn_c.write_text(scenario.read_text("utf-8").replace(orig, repl, 1), encoding="utf-8")
        cx_ref = _make_copy(c_dir, work_dir / f"ctrl-r53c-c-{tag}-ref")
        cx_cand = _make_copy(c_dir, work_dir / f"ctrl-r53c-c-{tag}-cand")
        for d in (cx_ref, cx_cand):
            _bind_manifest_scenario(d, scn_c)
        _resign_sums(cx_ref)
        check_neg(f"scenario-{tag}", cx_cand, want_msg, ref_dir=cx_ref, scn=scn_c)

    # Oversized fixed-point tokens overflowing to inf on BOTH sides without expect-magnitude.
    inf_ref = _make_copy(c_dir, work_dir / "ctrl-data-inf-ref")
    inf_cand = _make_copy(c_dir, work_dir / "ctrl-data-inf-cand")
    inf_tok = b"1" + b"0" * 309 + b".0"
    inf_blob = raw_dc[:dcp] + inf_tok + b" 0.0\r\n" + PROMPT
    for d in (inf_ref, inf_cand):
        (d / "console.bin").write_bytes(inf_blob)
        _bind_manifest_scenario(d, scn_no_mag)
    _resign_sums(inf_ref)
    check_neg("data-oversized-nonfinite-both", inf_cand, "non-finite number", ref_dir=inf_ref, scn=scn_no_mag)

    # (D) Positive: declared boot-only scenario (no console-wait/send -> empty console passes)
    #     and interrupted unwaited tail (send without following console-wait -> missing final prompt passes).
    scn_boot_only = work_dir / "ctrl-boot-only-pos.scn"
    scn_boot_only.write_text(
        "nanovna-scenario 1\nscenario boot_only\nboard F072\ndut tone refl=0.5 trans=0.8\nrun for 300ms\nframe boot\nend\n",
        encoding="utf-8",
    )
    bo_ref = _make_copy(c_dir, work_dir / "ctrl-boot-only-ref")
    bo_cand = _make_copy(c_dir, work_dir / "ctrl-boot-only-cand")
    for d, is_r in ((bo_ref, False), (bo_cand, True)):
        (d / "main.rgb565").unlink()
        (d / "main.ppm").unlink()
        (d / "console.bin").write_bytes(b"")
        _bind_manifest_scenario(d, scn_boot_only, rust_schema=is_r)
        _resign_sums(d)
    pos_cases.append(("boot-only no-prompt positive control (D)", bo_ref, bo_cand, scn_boot_only, False, False))

    scn_tail = work_dir / "ctrl-interrupted-tail-pos.scn"
    scn_tail.write_text(
        scenario.read_text("utf-8").replace(
            'send "data 0\\r"\nrun until console-wait\nexpect-magnitude data s=0.5 points=101 tol=1e-4\n',
            'send "data 0\\r"\nrun for 10ms\n',
        ),
        encoding="utf-8",
    )
    tl_ref = _make_copy(c_dir, work_dir / "ctrl-tail-ref")
    tl_cand = _make_copy(c_dir, work_dir / "ctrl-tail-cand")
    tl_raw = (c_dir / "console.bin").read_bytes()[:-len(PROMPT)]
    for d, is_r in ((tl_ref, False), (tl_cand, True)):
        (d / "console.bin").write_bytes(tl_raw)
        _bind_manifest_scenario(d, scn_tail, rust_schema=is_r)
        _resign_sums(d)
    pos_cases.append(("unwaited tail missing final prompt positive control (D)", tl_ref, tl_cand, scn_tail, False, False))

    # (D) Negative: truncated 2-point text scan, symmetric empty console, symmetric missing final prompt,
    #     symmetric wrong command echo, missing expect-flash outcome in events.log, symmetric missing frame.
    strunc_ref = _make_copy(c_dir, work_dir / "ctrl-scan-trunc-ref")
    strunc_cand = _make_copy(c_dir, work_dir / "ctrl-scan-trunc-cand")
    strunc_seg = b"scan 1000000 2000000 2 7\r\n1000000 0.500000000 0.000000000 0.800000000 0.000000000 \r\n" + PROMPT
    for d in (strunc_ref, strunc_cand):
        (d / "console.bin").write_bytes((d / "console.bin").read_bytes() + strunc_seg)
        _bind_manifest_scenario(d, scn_scan_nomag)
    _resign_sums(strunc_ref)
    check_neg("scan-truncated-rows-both", strunc_cand, "expected 2 rows for scan points=2, got 1", ref_dir=strunc_ref, scn=scn_scan_nomag)

    ce_ref = _make_copy(c_dir, work_dir / "ctrl-empty-con-ref")
    ce_cand = _make_copy(c_dir, work_dir / "ctrl-empty-con-cand")
    for d in (ce_ref, ce_cand):
        (d / "console.bin").write_bytes(b"")
        _bind_manifest_scenario(d, scn_no_mag)
    _resign_sums(ce_ref)
    check_neg("console-empty-both-no-prompt", ce_cand, "console missing initial ch> prompt required by scenario", ref_dir=ce_ref, scn=scn_no_mag)
    check_neg("console-empty-both-cmd-count", ce_cand, "console command count 0 outside scenario range [3, 3]", ref_dir=ce_ref, scn=scn_no_mag)

    pm_ref = _make_copy(c_dir, work_dir / "ctrl-both-noprompt-ref")
    pm_cand = _make_copy(c_dir, work_dir / "ctrl-both-noprompt-cand")
    for d in (pm_ref, pm_cand):
        (d / "console.bin").write_bytes(tl_raw)
        _bind_manifest_scenario(d, scn_no_mag)
    _resign_sums(pm_ref)
    check_neg("console-both-missing-final-prompt", pm_cand, "missing trailing prompt required by scenario console-wait", ref_dir=pm_ref, scn=scn_no_mag)

    we_ref = _make_copy(c_dir, work_dir / "ctrl-wrong-echo-ref")
    we_cand = _make_copy(c_dir, work_dir / "ctrl-wrong-echo-cand")
    we_raw = (c_dir / "console.bin").read_bytes().replace(b"ch> sweep\r\n", b"ch> sweeX\r\n", 1)
    for d in (we_ref, we_cand):
        (d / "console.bin").write_bytes(we_raw)
        _bind_manifest_scenario(d, scn_no_mag)
    _resign_sums(we_ref)
    check_neg("console-wrong-echo-both", we_cand, "does not match scenario send b'sweep'", ref_dir=we_ref, scn=scn_no_mag)

    scn_ef = work_dir / "ctrl-expect-flash-missing.scn"
    scn_ef.write_text(
        scn_no_mag.read_text("utf-8").replace("\nend", "\nexpect-flash erased at=0x08018000 size=32768\nend", 1),
        encoding="utf-8",
    )
    ef_ref = _make_copy(c_dir, work_dir / "ctrl-ef-missing-ref")
    ef_cand = _make_copy(c_dir, work_dir / "ctrl-ef-missing-cand")
    for d in (ef_ref, ef_cand):
        _bind_manifest_scenario(d, scn_ef)
    _resign_sums(ef_ref)
    check_neg("events-log-missing-expect-flash-outcome", ef_cand, "events.log expect-flash pass sequence [] != scenario ['erased@0x08018000+32768']", ref_dir=ef_ref, scn=scn_ef)

    fbm_ref = _make_copy(c_dir, work_dir / "ctrl-fb-missing-declared-ref")
    fbm_cand = _make_copy(c_dir, work_dir / "ctrl-fb-missing-declared-cand")
    for d in (fbm_ref, fbm_cand):
        (d / "boot.rgb565").unlink()
        (d / "boot.ppm").unlink()
    _resign_sums(fbm_ref)
    check_neg("framebuffers-missing-declared-frame-both", fbm_cand, "framebuffer set does not match scenario frames:", ref_dir=fbm_ref)

    # (E) Negative: non-numeric tick prefix in i2c.trace and events.log, and stripped Rust manifest markers.
    c_btick = _make_copy(c_dir, work_dir / "ctrl-i2c-bad-tick")
    i2c_t = (c_btick / "i2c.trace").read_text("utf-8")
    (c_btick / "i2c.trace").write_text(re.sub(r"(?m)^\d+ (?=W )", "BAD ", i2c_t, count=1), encoding="utf-8")
    check_neg("i2c-trace-non-numeric-tick", c_btick, "Rust: i2c.trace:2: malformed tick prefix 'BAD'")

    c_evtick = _make_copy(c_dir, work_dir / "ctrl-events-bad-tick")
    (c_evtick / "events.log").write_text("BAD synthetic\n" + (c_evtick / "events.log").read_text("utf-8"), encoding="utf-8")
    check_neg("events-log-malformed-tick", c_evtick, "Rust: events.log:1: malformed tick prefix 'BAD'")

    c_rstrip = _make_copy(c_dir, work_dir / "ctrl-rust-marker-stripped")
    _bind_manifest_scenario(c_rstrip, scenario, rust_schema=True)
    ms_obj = json.loads((c_rstrip / "manifest.json").read_text("utf-8"))
    ms_obj.pop("schema", None)
    ms_obj.pop("spi_timing", None)
    (c_rstrip / "manifest.json").write_text(json.dumps(ms_obj, indent=2) + "\n", encoding="utf-8")
    check_neg("manifest-rust-stripped-markers", c_rstrip, "manifest.json schema mismatch (Rust): got None want 'nanovna-host-sim/1'")

    # 27. R53d HIGH-1 ADMISSION CONTROLS: empty observables & PPM/RGB565 disagreement.
    ei2c_ref = _make_copy(c_dir, work_dir / "ctrl-empty-i2c-ref")
    ei2c_cand = _make_copy(c_dir, work_dir / "ctrl-empty-i2c-cand")
    for d in (ei2c_ref, ei2c_cand):
        (d / "i2c.trace").write_bytes(b"")
    _resign_sums(ei2c_ref)
    check_neg("i2c-trace-empty-both", ei2c_cand, "i2c.trace has zero events", ref_dir=ei2c_ref)

    efrm_ref = _make_copy(c_dir, work_dir / "ctrl-empty-frame-ref")
    efrm_cand = _make_copy(c_dir, work_dir / "ctrl-empty-frame-cand")
    for d in (efrm_ref, efrm_cand):
        (d / "boot.rgb565").write_bytes(b"")
    _resign_sums(efrm_ref)
    check_neg("frame-empty-rgb565-both", efrm_cand, "frame boot.rgb565: invalid rgb565 size for F072", ref_dir=efrm_ref)

    ppmm_ref = _make_copy(c_dir, work_dir / "ctrl-ppm-mismatch-ref")
    ppmm_cand = _make_copy(c_dir, work_dir / "ctrl-ppm-mismatch-cand")
    raw_ppm = bytearray((c_dir / "boot.ppm").read_bytes())
    raw_ppm[-1] ^= 0x80
    for d in (ppmm_ref, ppmm_cand):
        (d / "boot.ppm").write_bytes(bytes(raw_ppm))
    _resign_sums(ppmm_ref)
    check_neg("frame-ppm-disagrees-with-rgb565", ppmm_cand, "frame boot: boot.ppm disagrees with boot.rgb565", ref_dir=ppmm_ref)

    noppm_ref = _make_copy(c_dir, work_dir / "ctrl-no-ppm-ref")
    noppm_cand = _make_copy(c_dir, work_dir / "ctrl-no-ppm-cand")
    for d in (noppm_ref, noppm_cand):
        (d / "boot.ppm").unlink()
    _resign_sums(noppm_ref)
    check_neg("frame-missing-ppm-both", noppm_cand, "framebuffer ppm set does not match frames:", ref_dir=noppm_ref)

    elcd_ref = _make_copy(c_dir, work_dir / "ctrl-empty-lcd-c-ref")
    elcd_cand = _make_copy(c_dir, work_dir / "ctrl-empty-lcd-c-cand")
    (elcd_ref / "lcd.trace").write_bytes(b"")
    _resign_sums(elcd_ref)
    check_neg("lcd-trace-empty-c", elcd_cand, "C: lcd.trace has zero RAMWR", ref_dir=elcd_ref)

    eflash_ref = _make_copy(c_dir, work_dir / "ctrl-empty-flash-bin-ref")
    eflash_cand = _make_copy(c_dir, work_dir / "ctrl-empty-flash-bin-cand")
    for d in (eflash_ref, eflash_cand):
        (d / "flash.bin").write_bytes(b"")
    _resign_sums(eflash_ref)
    check_neg("flash-bin-empty-both", eflash_cand, "flash.bin size invalid for F072 (got C=0B Rust=0B want 32768B)", ref_dir=eflash_ref)

    # 28. R53d MEDIUM-3 INTAKE CONTROLS: flash receipt validation & unasserted data/capture shape.
    scn_ef_rng = work_dir / "ctrl-ef-range.scn"
    scn_ef_rng.write_text(
        scn_no_mag.read_text("utf-8").replace("\nend", "\nexpect-flash erased at=0x08019800 size=26624\nend", 1),
        encoding="utf-8",
    )
    efr_ref = _make_copy(c_dir, work_dir / "ctrl-ef-range-ref")
    efr_cand = _make_copy(c_dir, work_dir / "ctrl-ef-range-cand")
    efr_ok_line = "134825 expect-flash erased at=0x08019800 size=26624 -> pass 26624 bytes erased\n"
    efr_sub_line = "134825 expect-flash erased at=0x08018000 size=32768 -> pass 32768 bytes erased\n"
    (efr_ref / "events.log").write_text((efr_ref / "events.log").read_text("utf-8") + efr_ok_line, encoding="utf-8")
    (efr_cand / "events.log").write_text((efr_cand / "events.log").read_text("utf-8") + efr_sub_line, encoding="utf-8")
    for d in (efr_ref, efr_cand):
        _bind_manifest_scenario(d, scn_ef_rng)
    _resign_sums(efr_ref)
    check_neg(
        "events-log-flash-substituted-receipt",
        efr_cand,
        "Rust: events.log expect-flash pass sequence ['erased@0x08018000+32768'] != scenario ['erased@0x08019800+26624']",
        ref_dir=efr_ref,
        scn=scn_ef_rng,
    )

    eflen_cand = _make_copy(efr_ref, work_dir / "ctrl-ef-bad-len-cand")
    (eflen_cand / "events.log").write_text(
        (eflen_cand / "events.log").read_text("utf-8").replace("-> pass 26624 bytes erased", "-> pass 32768 bytes erased"),
        encoding="utf-8",
    )
    check_neg(
        "events-log-flash-erased-length-mismatch",
        eflen_cand,
        "malformed expect-flash erased receipt",
        ref_dir=efr_ref,
        scn=scn_ef_rng,
    )

    dg_ref = _make_copy(c_dir, work_dir / "ctrl-data-unasserted-garbage-ref")
    dg_cand = _make_copy(c_dir, work_dir / "ctrl-data-unasserted-garbage-cand")
    dg_blob = raw_dc[:dcp] + b"garbage\r\n" + PROMPT
    for d in (dg_ref, dg_cand):
        (d / "console.bin").write_bytes(dg_blob)
        _bind_manifest_scenario(d, scn_no_mag)
    _resign_sums(dg_ref)
    check_neg("data-unasserted-garbage-both", dg_cand, "console cmd #2 (data): expected numeric reply", ref_dir=dg_ref, scn=scn_no_mag)

    de_ref = _make_copy(c_dir, work_dir / "ctrl-data-unasserted-empty-ref")
    de_cand = _make_copy(c_dir, work_dir / "ctrl-data-unasserted-empty-cand")
    de_blob = raw_dc[:dcp] + PROMPT
    for d in (de_ref, de_cand):
        (d / "console.bin").write_bytes(de_blob)
        _bind_manifest_scenario(d, scn_no_mag)
    _resign_sums(de_ref)
    check_neg("data-unasserted-empty-both", de_cand, "console cmd #2 (data): expected numeric reply, got empty reply", ref_dir=de_ref, scn=scn_no_mag)

    dr_ref = _make_copy(c_dir, work_dir / "ctrl-data-unasserted-short-rows-ref")
    dr_cand = _make_copy(c_dir, work_dir / "ctrl-data-unasserted-short-rows-cand")
    dr_blob = raw_dc[:dcp] + b"0.500000000 0.000000000\r\n" + PROMPT
    for d in (dr_ref, dr_cand):
        (d / "console.bin").write_bytes(dr_blob)
        _bind_manifest_scenario(d, scn_no_mag)
    _resign_sums(dr_ref)
    check_neg("data-unasserted-short-rows-both", dr_cand, "console cmd #2 (data): expected 101 rows for current sweep points, got 1", ref_dir=dr_ref, scn=scn_no_mag)

    scn_cap_unass = work_dir / "ctrl-cap-unasserted.scn"
    scn_cap_unass.write_text(scn_no_mag.read_text("utf-8").replace("data 0", "capture"), encoding="utf-8")
    cu_ref = _make_copy(c_dir, work_dir / "ctrl-cap-unasserted-short-ref")
    cu_cand = _make_copy(c_dir, work_dir / "ctrl-cap-unasserted-short-cand")
    cu_cut = raw_dc.index(b"data 0\r\n")
    cu_blob = raw_dc[:cu_cut] + b"capture\r\nxyz" + PROMPT
    for d in (cu_ref, cu_cand):
        (d / "console.bin").write_bytes(cu_blob)
        _bind_manifest_scenario(d, scn_cap_unass)
    _resign_sums(cu_ref)
    check_neg("capture-unasserted-short-both", cu_cand, "console cmd #2 (capture): expected 153600 bytes for F072, got C=3 Rust=3", ref_dir=cu_ref, scn=scn_cap_unass)

    # 29. R53d MEDIUM-4 FALSE-RED & EXECUTOR PARITY CONTROLS:
    # Positive: quoted scan_bin args with prompt bytes + uint16-narrowed points (65537 -> 1).
    for tag, scan_cmd_line, scan_wire_cmd in (
        (
            "quoted-scan-bin",
            'send "scan_bin \\"540960867\\" \\"540960867\\" \\"1\\" \\"1\\"\\r"',
            b'scan_bin "540960867" "540960867" "1" "1"',
        ),
        (
            "narrowed-scan-bin-points",
            'send "scan_bin 540960867 540960867 65537 1\\r"',
            b"scan_bin 540960867 540960867 65537 1",
        ),
    ):
        scn_sb = work_dir / f"ctrl-r53d-{tag}.scn"
        scn_sb.write_text(
            scenario.read_text("utf-8")
            .replace('send "data 0\\r"', scan_cmd_line + '\nrun until console-wait\nsend "data 0\\r"')
            .replace("points=101", "points=1"),
            encoding="utf-8",
        )
        sb_c_bin = bp_raw[:bp_data_pos] + scan_wire_cmd + b"\r\n" + struct.pack("<HHI", 129, 1, 540960867) + PROMPT + bp_one_data
        sb_p_ref = _make_copy(c_dir, work_dir / f"ctrl-r53d-{tag}-ref")
        sb_p_cand = _make_copy(c_dir, work_dir / f"ctrl-r53d-{tag}-cand")
        for d, is_r in ((sb_p_ref, False), (sb_p_cand, True)):
            (d / "console.bin").write_bytes(sb_c_bin)
            _bind_manifest_scenario(d, scn_sb, rust_schema=is_r)
            _resign_sums(d)
        pos_cases.append((f"{tag} positive control (R53d-4)", sb_p_ref, sb_p_cand, scn_sb, False, False))

    # Positive: terminal backspace (`sweeX\x08p\r`) and high-bit echo (`a\x80b\r`) + CRLF scenario.
    scn_term = work_dir / "ctrl-r53d-term-echo.scn"
    scn_term.write_bytes(
        scenario.read_text("utf-8")
        .replace('send "sweep\\r"', 'send "sweeX\\x08p\\r"')
        .replace("\nend", '\nsend "a\\x80b\\r"\nrun until console-wait\nend', 1)
        .replace("\n", "\r\n")
        .encode("ascii")
    )
    term_raw = (
        (c_dir / "console.bin").read_bytes()
        .replace(b"ch> sweep\r\n", b"ch> sweeX\x08 \x08\x00p\r\n", 1)
        + b"a\x80b\r\na\x80b?\r\n"
        + PROMPT
    )
    term_ref = _make_copy(c_dir, work_dir / "ctrl-r53d-term-ref")
    term_cand = _make_copy(c_dir, work_dir / "ctrl-r53d-term-cand")
    for d, is_r in ((term_ref, False), (term_cand, True)):
        (d / "console.bin").write_bytes(term_raw)
        _bind_manifest_scenario(d, scn_term, rust_schema=is_r)
        _resign_sums(d)
    pos_cases.append(("terminal backspace, high-bit echo, and CRLF positive control (R53d-4)", term_ref, term_cand, scn_term, False, False))

    # Negative: interior CR inside scenario line, leading '+' on duration and points=.
    for tag, bad_bytes, want_msg in (
        ("interior-cr", scenario.read_bytes().replace(b"run for 300ms\n", b"run for 300ms\rframe unexpected\n", 1), "bare carriage return (CR) inside line"),
        ("plus-duration", scenario.read_bytes().replace(b"run for 300ms", b"run for +300ms", 1), "bad duration '+300ms'"),
        ("plus-points", scenario.read_bytes().replace(b"points=101", b"points=+101", 1), "bad 'points=+101'"),
    ):
        scn_f4 = work_dir / f"ctrl-r53d-4-{tag}.scn"
        scn_f4.write_bytes(bad_bytes)
        f4_ref = _make_copy(c_dir, work_dir / f"ctrl-r53d-4-{tag}-ref")
        f4_cand = _make_copy(c_dir, work_dir / f"ctrl-r53d-4-{tag}-cand")
        for d in (f4_ref, f4_cand):
            _bind_manifest_scenario(d, scn_f4)
        _resign_sums(f4_ref)
        check_neg(f"scenario-{tag}", f4_cand, want_msg, ref_dir=f4_ref, scn=scn_f4)

    # 30. R53d LOW CONTROLS: 5,000-digit duration, boolean exit_status, decimals > 2^53, explicit --allow-c-candidate.
    scn_huge = work_dir / "ctrl-r53d-huge-dur.scn"
    scn_huge.write_text(scenario.read_text("utf-8").replace("run for 300ms", "run for " + "1" * 5000 + "ms", 1), encoding="utf-8")
    hd_ref = _make_copy(c_dir, work_dir / "ctrl-r53d-huge-dur-ref")
    hd_cand = _make_copy(c_dir, work_dir / "ctrl-r53d-huge-dur-cand")
    for d in (hd_ref, hd_cand):
        _bind_manifest_scenario(d, scn_huge)
    _resign_sums(hd_ref)
    check_neg("scenario-huge-5000-digit-duration", hd_cand, "scenario line 9: bad duration", ref_dir=hd_ref, scn=scn_huge)

    c_bexit = _make_copy(c_dir, work_dir / "ctrl-r53d-bool-exit")
    mf_b = json.loads((c_bexit / "manifest.json").read_text("utf-8"))
    mf_b["exit_status"] = False
    (c_bexit / "manifest.json").write_text(json.dumps(mf_b, indent=2) + "\n", encoding="utf-8")
    check_neg("manifest-exit-status-bool-false", c_bexit, "manifest.json exit_status: Rust exit_status=False")

    big_ref = _make_copy(c_dir, work_dir / "ctrl-r53d-bigdec-ref")
    big_cand = _make_copy(c_dir, work_dir / "ctrl-r53d-bigdec-cand")
    big_tail = b"0.500000000 0.000000000\r\n" * 100
    (big_ref / "console.bin").write_bytes(raw_dc[:dcp] + b"9007199254740992.0 0.0\r\n" + big_tail + PROMPT)
    (big_cand / "console.bin").write_bytes(raw_dc[:dcp] + b"9007199254740993.0 0.0\r\n" + big_tail + PROMPT)
    for d in (big_ref, big_cand):
        _bind_manifest_scenario(d, scn_no_mag)
    _resign_sums(big_ref)
    check_neg(
        "data-decimals-above-2p53-zero-tol",
        big_cand,
        "console cmd #2 (data) row 0: |Rust-C|=1.000e+00 > tol 0.000e+00",
        ref_dir=big_ref,
        scn=scn_no_mag,
        data_tol="0",
    )

    c_retype = _make_copy(c_dir, work_dir / "ctrl-r53d-retyped-c-manifest")
    check_neg(
        "manifest-c-shape-rejected-without-flag",
        c_retype,
        "manifest.json spi_timing mismatch (Rust): got None want 'timed'",
        expected_spi_timing="timed",
        allow_c_candidate=False,
    )

    # 31. R53e IMPORTED-RECORD INTAKE CONTROLS (symmetric corruption on both sides + record receipt checksum):
    for tag, bad_i2c, want_i2c_err in (
        ("invalid-grammar", b"0 not-an-i2c-event\n", "C: i2c.trace event #0: malformed I2C event 'not-an-i2c-event'"),
        ("addr-over-7bit", b"0 W 80 00\n", "C: i2c.trace event #0: malformed I2C event 'W 80 00'"),
        ("no-data-bytes", b"0 W 60\n", "C: i2c.trace event #0: malformed I2C event 'W 60'"),
        ("codec-ann-on-synth", b"0 W 60 00 01 | page=0\n", "C: i2c.trace event #0: malformed I2C event 'W 60 00 01 | page=0'"),
    ):
        bi_ref = _make_copy(c_dir, work_dir / f"ctrl-r53e-i2c-{tag}-ref")
        bi_cand = _make_copy(c_dir, work_dir / f"ctrl-r53e-i2c-{tag}-cand")
        for d in (bi_ref, bi_cand):
            (d / "i2c.trace").write_bytes(bad_i2c)
        _resign_sums(bi_ref)
        check_neg(f"i2c-trace-{tag}-both", bi_cand, want_i2c_err, ref_dir=bi_ref)

    sf_ref = _make_copy(c_dir, work_dir / "ctrl-r53e-one-byte-flash-ref")
    sf_cand = _make_copy(c_dir, work_dir / "ctrl-r53e-one-byte-flash-cand")
    for d in (sf_ref, sf_cand):
        (d / "flash.bin").write_bytes(b"\xff")
    _resign_sums(sf_ref)
    check_neg(
        "flash-bin-short-extent-both",
        sf_cand,
        "flash.bin size invalid for F072 (got C=1B Rust=1B want 32768B)",
        ref_dir=sf_ref,
    )

    def _flash_with_record(at: int, size: int, magic: int, *, fill: int = 0x11) -> tuple[bytes, int]:
        buf = bytearray(b"\xff" * 32768)
        off = at - 0x08018000
        body = struct.pack("<I", magic) + bytes([fill]) * (size - 8)
        csum = _p_checksum(body)
        buf[off : off + size] = body + struct.pack("<I", csum)
        return bytes(buf), csum

    cfg_flash_bytes, cfg_csum = _flash_with_record(0x0801F800, 116, 0x434F4E56)
    scn_ef_csum = work_dir / "ctrl-r53e-ef-csum.scn"
    scn_ef_csum.write_text(
        scn_no_mag.read_text("utf-8").replace(
            "\nend",
            "\nexpect-flash record at=0x0801f800 size=116 magic=0x434f4e56\nend",
            1,
        ),
        encoding="utf-8",
    )
    efc_ref = _make_copy(c_dir, work_dir / "ctrl-r53e-ef-csum-ref")
    efc_cand = _make_copy(c_dir, work_dir / "ctrl-r53e-ef-csum-cand")
    (efc_ref / "events.log").write_text(
        (efc_ref / "events.log").read_text("utf-8")
        + f"134825 expect-flash record at=0x0801f800 size=116 magic=0x434f4e56 -> pass magic, checksum 0x{cfg_csum:08x}\n",
        encoding="utf-8",
    )
    (efc_cand / "events.log").write_text(
        (efc_cand / "events.log").read_text("utf-8")
        + "134825 expect-flash record at=0x0801f800 size=116 magic=0x434f4e56 -> pass magic, checksum 0x00000000\n",
        encoding="utf-8",
    )
    for d in (efc_ref, efc_cand):
        (d / "flash.bin").write_bytes(cfg_flash_bytes)
        _bind_manifest_scenario(d, scn_ef_csum)
    _resign_sums(efc_ref)
    check_neg(
        "events-log-flash-record-checksum-differs",
        efc_cand,
        f"events.log expect-flash record checksums differ: C=['0x{cfg_csum:08x}'] Rust=['0x00000000']",
        ref_dir=efc_ref,
        scn=scn_ef_csum,
    )

    # 32. R53f REPAIR CONTROLS:
    # (a) Positive: intermediate overwritten expect-flash record (before a send) + final
    #     slot-0 record & erased tail matching final flash.bin.
    slot0_flash_bytes, slot0_csum = _flash_with_record(0x08018000, 4252, 0x434F4E54)
    scn_ff_ok = work_dir / "ctrl-r53f-final-flash-ok.scn"
    scn_ff_ok.write_text(
        scn_no_mag.read_text("utf-8")
        .replace(
            'send "sweep\\r"',
            'expect-flash record at=0x08019800 size=4252 magic=0x434f4e54\nsend "sweep\\r"',
            1,
        )
        .replace(
            "\nend",
            "\nexpect-flash record at=0x08018000 size=4252 magic=0x434f4e54\nexpect-flash erased at=0x08019800 size=26624\nend",
            1,
        ),
        encoding="utf-8",
    )
    ff_ev_lines = (
        "100000 expect-flash record at=0x08019800 size=4252 magic=0x434f4e54 -> pass magic, checksum 0x12345678\n"
        f"134825 expect-flash record at=0x08018000 size=4252 magic=0x434f4e54 -> pass magic, checksum 0x{slot0_csum:08x}\n"
        "134825 expect-flash erased at=0x08019800 size=26624 -> pass 26624 bytes erased\n"
    )
    ff_pos_ref = _make_copy(c_dir, work_dir / "ctrl-r53f-ff-pos-ref")
    ff_pos_cand = _make_copy(c_dir, work_dir / "ctrl-r53f-ff-pos-cand")
    for d, is_r in ((ff_pos_ref, False), (ff_pos_cand, True)):
        (d / "flash.bin").write_bytes(slot0_flash_bytes)
        (d / "events.log").write_text((d / "events.log").read_text("utf-8") + ff_ev_lines, encoding="utf-8")
        _bind_manifest_scenario(d, scn_ff_ok, rust_schema=is_r)
        _resign_sums(d)
    pos_cases.append(("final flash record + erased matches flash.bin with overwritten intermediate (R53f-2)", ff_pos_ref, ff_pos_cand, scn_ff_ok, False, False))

    # (b) Negative: both final slot-0 receipt checksums wrong while final flash.bin unchanged.
    ff_rc_ref = _make_copy(ff_pos_ref, work_dir / "ctrl-r53f-ff-both-csum-ref")
    ff_rc_cand = _make_copy(ff_pos_cand, work_dir / "ctrl-r53f-ff-both-csum-cand")
    for d in (ff_rc_ref, ff_rc_cand):
        (d / "events.log").write_text(
            (d / "events.log").read_text("utf-8").replace(f"0x{slot0_csum:08x}", "0x00000000", 1),
            encoding="utf-8",
        )
    _resign_sums(ff_rc_ref)
    check_neg(
        "flash-final-record-both-receipt-checksums-wrong",
        ff_rc_cand,
        f"C: flash.bin disagrees with final expect-flash record at=0x08018000 size=4252: receipt checksum 0x00000000 != flash checksum 0x{slot0_csum:08x}",
        ref_dir=ff_rc_ref,
        scn=scn_ff_ok,
        allow_c_candidate=False,
    )

    # (c) Negative: both full-size flash.bin images replaced with all 0xFF while final saved-slot receipt remains.
    ff_er_ref = _make_copy(ff_pos_ref, work_dir / "ctrl-r53f-ff-both-allff-ref")
    ff_er_cand = _make_copy(ff_pos_cand, work_dir / "ctrl-r53f-ff-both-allff-cand")
    for d in (ff_er_ref, ff_er_cand):
        (d / "flash.bin").write_bytes(b"\xff" * 32768)
    _resign_sums(ff_er_ref)
    check_neg(
        "flash-final-record-both-images-erased",
        ff_er_cand,
        "C: flash.bin disagrees with final expect-flash record at=0x08018000 size=4252: magic 0xffffffff != expected 0x434f4e54",
        ref_dir=ff_er_ref,
        scn=scn_ff_ok,
        allow_c_candidate=False,
    )

    # (d) Negative: both flash.bin images have valid magic & receipt == stored word, but recomputed P-CHECKSUM disagrees.
    bad_stored = bytearray(slot0_flash_bytes)
    struct.pack_into("<I", bad_stored, 4252 - 4, 0x00000000)
    ff_bs_ref = _make_copy(ff_rc_ref, work_dir / "ctrl-r53f-ff-bad-stored-ref")
    ff_bs_cand = _make_copy(ff_rc_cand, work_dir / "ctrl-r53f-ff-bad-stored-cand")
    for d in (ff_bs_ref, ff_bs_cand):
        (d / "flash.bin").write_bytes(bytes(bad_stored))
    _resign_sums(ff_bs_ref)
    check_neg(
        "flash-final-record-bad-stored-checksum-both",
        ff_bs_cand,
        f"C: flash.bin disagrees with final expect-flash record at=0x08018000 size=4252: recomputed checksum 0x{slot0_csum:08x} != stored 0x00000000",
        ref_dir=ff_bs_ref,
        scn=scn_ff_ok,
        allow_c_candidate=False,
    )

    # (e) Negative: both flash.bin images have a non-0xFF byte inside final expect-flash erased range.
    dirty_tail = bytearray(slot0_flash_bytes)
    dirty_tail[0x1800] = 0x00
    ff_dt_ref = _make_copy(ff_pos_ref, work_dir / "ctrl-r53f-ff-dirty-erased-ref")
    ff_dt_cand = _make_copy(ff_pos_cand, work_dir / "ctrl-r53f-ff-dirty-erased-cand")
    for d in (ff_dt_ref, ff_dt_cand):
        (d / "flash.bin").write_bytes(bytes(dirty_tail))
    _resign_sums(ff_dt_ref)
    check_neg(
        "flash-final-erased-written-both",
        ff_dt_cand,
        "C: flash.bin disagrees with final expect-flash erased at=0x08019800 size=26624",
        ref_dir=ff_dt_ref,
        scn=scn_ff_ok,
        allow_c_candidate=False,
    )

    # (f) Negative: final expect-flash range outside board save area, and missing flash.bin when final expect-flash exists.
    scn_ff_oob = work_dir / "ctrl-r53f-ff-oob.scn"
    scn_ff_oob.write_text(
        scn_no_mag.read_text("utf-8").replace("\nend", "\nexpect-flash erased at=0x08000000 size=2048\nend", 1),
        encoding="utf-8",
    )
    ff_oob_ref = _make_copy(c_dir, work_dir / "ctrl-r53f-ff-oob-ref")
    ff_oob_cand = _make_copy(c_dir, work_dir / "ctrl-r53f-ff-oob-cand")
    for d in (ff_oob_ref, ff_oob_cand):
        (d / "events.log").write_text(
            (d / "events.log").read_text("utf-8") + "134825 expect-flash erased at=0x08000000 size=2048 -> pass 2048 bytes erased\n",
            encoding="utf-8",
        )
        _bind_manifest_scenario(d, scn_ff_oob)
    _resign_sums(ff_oob_ref)
    check_neg(
        "flash-final-outside-save-area-both",
        ff_oob_cand,
        "C: final expect-flash-erased at=0x08000000 size=2048 outside F072 save area",
        ref_dir=ff_oob_ref,
        scn=scn_ff_oob,
    )

    ff_nf_ref = _make_copy(ff_pos_ref, work_dir / "ctrl-r53f-ff-missing-bin-ref")
    ff_nf_cand = _make_copy(ff_pos_cand, work_dir / "ctrl-r53f-ff-missing-bin-cand")
    for d in (ff_nf_ref, ff_nf_cand):
        (d / "flash.bin").unlink()
    _resign_sums(ff_nf_ref)
    check_neg(
        "flash-final-missing-flash-bin-both",
        ff_nf_cand,
        "flash.bin required when flash_erases/flash_programs > 0 or final expect-flash is present",
        ref_dir=ff_nf_ref,
        scn=scn_ff_ok,
        allow_c_candidate=False,
    )

    # (g) Negative: exact i2c_bus.c state-machine controls (1-byte payload with annotations,
    #     two page annotations in one transfer, missing mandatory page annotation, p1r37 on wrong page, wrong input decode).
    for tag, bad_i2c, want_i2c_err in (
        ("1byte-with-annotation", b"0 W 18 00 | page=1 | page=2\n", "C: i2c.trace event #0: malformed I2C event 'W 18 00 | page=1 | page=2'"),
        ("two-page-changes", b"0 W 18 00 01 | page=1 | page=2\n", "C: i2c.trace event #0: malformed I2C event 'W 18 00 01 | page=1 | page=2'"),
        ("codec-missing-page-ann", b"0 W 18 00 01\n", "C: i2c.trace event #0: malformed I2C event 'W 18 00 01'"),
        ("codec-p1r37-wrong-page", b"0 W 18 37 04 | p1r37=04 input=0\n", "C: i2c.trace event #0: malformed I2C event 'W 18 37 04 | p1r37=04 input=0'"),
        ("codec-p1r37-wrong-input", b"0 W 18 00 01 | page=1\n1 W 18 37 04 | p1r37=04 input=1\n", "C: i2c.trace event #1: malformed I2C event 'W 18 37 04 | p1r37=04 input=1'"),
    ):
        r3_ref = _make_copy(c_dir, work_dir / f"ctrl-r53f-i2c-{tag}-ref")
        r3_cand = _make_copy(c_dir, work_dir / f"ctrl-r53f-i2c-{tag}-cand")
        for d in (r3_ref, r3_cand):
            (d / "i2c.trace").write_bytes(bad_i2c)
        _resign_sums(r3_ref)
        check_neg(f"i2c-trace-{tag}-both", r3_cand, want_i2c_err, ref_dir=r3_ref)

    # (h) Negative: invalid UTF-8 byte in i2c.trace returns clean error (no UnicodeDecodeError traceback).
    utf_ref = _make_copy(c_dir, work_dir / "ctrl-r53f-i2c-bad-utf8-ref")
    utf_cand = _make_copy(c_dir, work_dir / "ctrl-r53f-i2c-bad-utf8-cand")
    for d in (utf_ref, utf_cand):
        (d / "i2c.trace").write_bytes(b"0 W 60 00\xff\n")
    _resign_sums(utf_ref)
    check_neg("i2c-trace-invalid-utf8-both", utf_cand, "C: i2c.trace: invalid UTF-8", ref_dir=utf_ref)

    # Group 1 (COMPAT.md initial boot console-wait 4 ms sweep phasing) positive & negative controls.
    def _shift_events_from(ev_text: str, min_tick: int, delta: int) -> str:
        out = []
        for ln in ev_text.splitlines():
            p = ln.split(None, 1)
            if len(p) == 2 and p[0].isdigit() and int(p[0]) >= min_tick:
                out.append(f"{int(p[0]) + delta} {p[1]}")
            else:
                out.append(ln)
        return "\n".join(out) + "\n"

    g1_c_raw = (c_dir / "i2c.trace").read_text("utf-8").splitlines()
    g1_c_ev = [ln.split(None, 1)[1] for ln in g1_c_raw if ln.strip() and not ln.startswith("#")]
    g1_c_win = _parse_boot_sweep_window(c_dir / "events.log")
    assert g1_c_win is not None
    g1_t_boot, g1_t_win = g1_c_win
    g1_anchor = _extract_last_sweep_point_anchor(g1_c_ev)
    assert g1_anchor is not None
    g1_m0 = next(
        m for m in range(0, len(g1_c_ev) - len(g1_anchor) - 15) if g1_c_ev[m : m + len(g1_anchor)] == g1_anchor
    )
    g1_next10 = g1_c_ev[g1_m0 + len(g1_anchor) : g1_m0 + len(g1_anchor) + 10]
    g1_next15 = g1_c_ev[g1_m0 + len(g1_anchor) : g1_m0 + len(g1_anchor) + 15]
    g1_extra_ticks = (134825, 134825, 134825, 134825, 134950, 135075, 135075, 135075, 135075, 135200)
    g1_extra_lines = [f"{t} {ev}" for t, ev in zip(g1_extra_ticks, g1_next10)]
    g1_base_ev = (c_dir / "events.log").read_text("utf-8")
    g1_shifted_ev = _shift_events_from(g1_base_ev, g1_t_boot, GROUP1_BOOT_SHIFT_TICKS)

    # Positive control 1: Group 1 (+10 extra sweep events in (t_c_win, t_r_win], empty suffix; turns RED if rule removed).
    g1_pos = _make_copy(c_dir, work_dir / "ctrl-group1-pos")
    (g1_pos / "events.log").write_text(g1_shifted_ev, encoding="utf-8")
    (g1_pos / "i2c.trace").write_text("\n".join(g1_c_raw + g1_extra_lines) + "\n", encoding="utf-8")
    _bind_manifest_scenario(g1_pos, scenario, rust_schema=True)
    _resign_sums(g1_pos)
    pos_cases.append(("Group 1 boot-phasing positive control (+10 sweep events)", c_dir, g1_pos, scenario, False, False))

    # Positive control 2: Group 1 with non-empty post-window suffix (like S1/S2).
    g1_suf_ref = _make_copy(c_dir, work_dir / "ctrl-group1-suffix-ref")
    g1_suf_cand = _make_copy(g1_pos, work_dir / "ctrl-group1-suffix-cand")
    g1_suf_ev = ("W 18 3B 00 00", "W 60 12 6C")
    (g1_suf_ref / "i2c.trace").write_text(
        "\n".join(g1_c_raw + [f"{g1_t_win + 25} {e}" for e in g1_suf_ev]) + "\n", encoding="utf-8"
    )
    (g1_suf_cand / "i2c.trace").write_text(
        "\n".join(g1_c_raw + g1_extra_lines + [f"{g1_t_win + 525} {e}" for e in g1_suf_ev]) + "\n", encoding="utf-8"
    )
    _resign_sums(g1_suf_ref)
    _resign_sums(g1_suf_cand)
    pos_cases.append(("Group 1 boot-phasing positive control with post-window suffix", g1_suf_ref, g1_suf_cand, scenario, False, False))

    # Group 1 negative controls: mutate exactly one guard at a time.
    g1_bad_boot = _make_copy(g1_pos, work_dir / "ctrl-group1-bad-boot-shift")
    (g1_bad_boot / "events.log").write_text(
        g1_shifted_ev.replace(f"{g1_t_boot + 400} run until console-wait", f"{g1_t_boot} run until console-wait", 1),
        encoding="utf-8",
    )
    check_neg("group1-wrong-boot-shift", g1_bad_boot, "i2c.trace event count differs:", allow_c_candidate=False)

    g1_bad_win = _make_copy(g1_pos, work_dir / "ctrl-group1-bad-win-shift")
    (g1_bad_win / "events.log").write_text(
        g1_shifted_ev.replace(f"{g1_t_win + 400} run for 1s", f"{g1_t_win + 500} run for 1s", 1),
        encoding="utf-8",
    )
    check_neg("group1-wrong-win-shift", g1_bad_win, "i2c.trace event count differs:", allow_c_candidate=False)

    g1_ns_ref = _make_copy(c_dir, work_dir / "ctrl-group1-send-before-run-ref")
    g1_ns_cand = _make_copy(g1_pos, work_dir / "ctrl-group1-send-before-run-cand")
    for d, ev_src in ((g1_ns_ref, g1_base_ev), (g1_ns_cand, g1_shifted_ev)):
        lns = ev_src.splitlines()
        ri = next(i for i, l in enumerate(lns) if " run for 1s -> ok" in l)
        si = next(i for i, l in enumerate(lns) if ' send "info\\r"' in l)
        lns.insert(ri, lns.pop(si))
        (d / "events.log").write_text("\n".join(lns) + "\n", encoding="utf-8")
    _resign_sums(g1_ns_ref)
    check_neg("group1-send-before-run-for", g1_ns_cand, "i2c.trace event count differs:", ref_dir=g1_ns_ref, allow_c_candidate=False)

    g1_tlo = _make_copy(g1_pos, work_dir / "ctrl-group1-tick-at-c-win")
    (g1_tlo / "i2c.trace").write_text(
        "\n".join(g1_c_raw + [f"{g1_t_win} {g1_next10[0]}"] + g1_extra_lines[1:]) + "\n", encoding="utf-8"
    )
    check_neg("group1-extra-tick-at-c-win", g1_tlo, "i2c.trace event count differs:", allow_c_candidate=False)

    g1_thi = _make_copy(g1_pos, work_dir / "ctrl-group1-tick-after-r-win")
    (g1_thi / "i2c.trace").write_text(
        "\n".join(g1_c_raw + g1_extra_lines[:-1] + [f"{g1_t_win + 425} {g1_next10[-1]}"]) + "\n", encoding="utf-8"
    )
    check_neg("group1-extra-tick-after-r-win", g1_thi, "i2c.trace event count differs:", allow_c_candidate=False)

    g1_nonmono = _make_copy(g1_pos, work_dir / "ctrl-group1-tick-nonmonotonic")
    nm_lines = list(g1_extra_lines)
    nm_lines[4] = f"135075 {g1_next10[4]}"
    nm_lines[5] = f"134950 {g1_next10[5]}"
    (g1_nonmono / "i2c.trace").write_text("\n".join(g1_c_raw + nm_lines) + "\n", encoding="utf-8")
    check_neg("group1-extra-tick-nonmonotonic", g1_nonmono, "i2c.trace event count differs:", allow_c_candidate=False)

    g1_s_tick = _make_copy(g1_suf_cand, work_dir / "ctrl-group1-suffix-tick-early")
    (g1_s_tick / "i2c.trace").write_text(
        "\n".join(g1_c_raw + g1_extra_lines + [f"{g1_t_win + 350} {g1_suf_ev[0]}", f"{g1_t_win + 525} {g1_suf_ev[1]}"]) + "\n",
        encoding="utf-8",
    )
    check_neg("group1-suffix-tick-before-r-win", g1_s_tick, "i2c.trace event count differs:", ref_dir=g1_suf_ref, allow_c_candidate=False)

    g1_pref = _make_copy(g1_pos, work_dir / "ctrl-group1-prefix-differs")
    pref_lines = list(g1_c_raw)
    pi = next(i for i, l in enumerate(pref_lines) if " W 60 2A " in l)
    pref_lines[pi] = pref_lines[pi][:-2] + ("00" if not pref_lines[pi].endswith("00") else "01")
    (g1_pref / "i2c.trace").write_text("\n".join(pref_lines + g1_extra_lines) + "\n", encoding="utf-8")
    check_neg("group1-prefix-differs", g1_pref, "i2c.trace event count differs:", allow_c_candidate=False)

    g1_sdiff = _make_copy(g1_suf_cand, work_dir / "ctrl-group1-suffix-differs")
    (g1_sdiff / "i2c.trace").write_text(
        "\n".join(g1_c_raw + g1_extra_lines + [f"{g1_t_win + 525} {g1_suf_ev[0]}", f"{g1_t_win + 525} W 60 12 6D"]) + "\n",
        encoding="utf-8",
    )
    check_neg("group1-suffix-differs", g1_sdiff, "i2c.trace event count differs:", ref_dir=g1_suf_ref, allow_c_candidate=False)

    g1_sadd = _make_copy(g1_suf_cand, work_dir / "ctrl-group1-suffix-extra")
    (g1_sadd / "i2c.trace").write_text(
        "\n".join(g1_c_raw + g1_extra_lines + [f"{g1_t_win + 525} {e}" for e in g1_suf_ev] + [f"{g1_t_win + 550} W 60 12 6C"]) + "\n",
        encoding="utf-8",
    )
    check_neg("group1-suffix-extra-event", g1_sadd, "i2c.trace event count differs:", ref_dir=g1_suf_ref, allow_c_candidate=False)

    g1_3pts = _make_copy(g1_pos, work_dir / "ctrl-group1-three-points")
    g1_3pts_ticks = (134825, 134825, 134825, 134825, 134900, 134950, 134950, 134950, 134950, 135025, 135100, 135100, 135100, 135100, 135200)
    (g1_3pts / "i2c.trace").write_text(
        "\n".join(g1_c_raw + [f"{t} {e}" for t, e in zip(g1_3pts_ticks, g1_next15)]) + "\n", encoding="utf-8"
    )
    check_neg("group1-three-sweep-points", g1_3pts, "i2c.trace event count differs:", allow_c_candidate=False)

    g1_alt = _make_copy(g1_pos, work_dir / "ctrl-group1-extra-payload-altered")
    alt0 = g1_extra_lines[0][:-2] + ("00" if not g1_extra_lines[0].endswith("00") else "01")
    (g1_alt / "i2c.trace").write_text("\n".join(g1_c_raw + [alt0] + g1_extra_lines[1:]) + "\n", encoding="utf-8")
    check_neg("group1-extra-payload-altered", g1_alt, "i2c.trace event count differs:", allow_c_candidate=False)

    g1_pll = _make_copy(g1_pos, work_dir / "ctrl-group1-spurious-pll-reset")
    (g1_pll / "i2c.trace").write_text(
        "\n".join(g1_c_raw + [f"{g1_t_win + 25} W 60 B1 AC"] + g1_extra_lines[1:]) + "\n", encoding="utf-8"
    )
    check_neg("group1-spurious-pll-reset", g1_pll, "i2c.trace event count differs:", allow_c_candidate=False)

    # Synthetic traces isolating >16 events cap, forbidden init reg, no prior cycle, and pre-boot-only anchor.
    g1_init_hdr = [l for l in g1_c_raw[:46]]  # comment + 0..44 (ends with codec page=1 at tick 14800)
    g1_syn_anc = [f"{g1_t_boot + 100} {e}" for e in g1_anchor]
    g1_syn_anc2 = [f"{g1_t_win - 100} {e}" for e in g1_anchor]

    g1_big_ref = _make_copy(c_dir, work_dir / "ctrl-group1-too-many-events-ref")
    g1_big_cand = _make_copy(g1_pos, work_dir / "ctrl-group1-too-many-events-cand")
    g1_17 = [f"W 60 1A 00 01 00 {i:02X} 00 00 00 00" for i in range(17)]
    g1_big_base = g1_init_hdr + g1_syn_anc + [f"{g1_t_boot + 200} {e}" for e in g1_17] + [f"{g1_t_boot + 300} {g1_anchor[-1]}"] + g1_syn_anc2
    (g1_big_ref / "i2c.trace").write_text("\n".join(g1_big_base) + "\n", encoding="utf-8")
    (g1_big_cand / "i2c.trace").write_text(
        "\n".join(g1_big_base + [f"{g1_t_win + 25} {e}" for e in g1_17]) + "\n",
        encoding="utf-8",
    )
    _resign_sums(g1_big_ref)
    check_neg("group1-too-many-events", g1_big_cand, "i2c.trace event count differs:", ref_dir=g1_big_ref, allow_c_candidate=False)

    g1_reg_ref = _make_copy(c_dir, work_dir / "ctrl-group1-forbidden-reg-ref")
    g1_reg_cand = _make_copy(g1_pos, work_dir / "ctrl-group1-forbidden-reg-cand")
    (g1_reg_ref / "i2c.trace").write_text(
        "\n".join(g1_init_hdr + g1_syn_anc + [f"{g1_t_boot + 200} W 60 03 FF"] + g1_syn_anc2) + "\n",
        encoding="utf-8",
    )
    (g1_reg_cand / "i2c.trace").write_text(
        "\n".join(g1_init_hdr + g1_syn_anc + [f"{g1_t_boot + 200} W 60 03 FF"] + g1_syn_anc2 + [f"{g1_t_win + 25} W 60 03 FF"]) + "\n",
        encoding="utf-8",
    )
    _resign_sums(g1_reg_ref)
    check_neg("group1-forbidden-init-reg", g1_reg_cand, "i2c.trace event count differs:", ref_dir=g1_reg_ref, allow_c_candidate=False)

    g1_np_ref = _make_copy(c_dir, work_dir / "ctrl-group1-no-prior-cycle-ref")
    g1_np_cand = _make_copy(g1_pos, work_dir / "ctrl-group1-no-prior-cycle-cand")
    (g1_np_ref / "i2c.trace").write_text("\n".join(g1_init_hdr + g1_syn_anc2) + "\n", encoding="utf-8")
    (g1_np_cand / "i2c.trace").write_text("\n".join(g1_init_hdr + g1_syn_anc2 + g1_extra_lines) + "\n", encoding="utf-8")
    _resign_sums(g1_np_ref)
    check_neg("group1-no-prior-sweep-cycle", g1_np_cand, "i2c.trace event count differs:", ref_dir=g1_np_ref, allow_c_candidate=False)

    g1_pb_ref = _make_copy(c_dir, work_dir / "ctrl-group1-preboot-anchor-ref")
    g1_pb_cand = _make_copy(g1_pos, work_dir / "ctrl-group1-preboot-anchor-cand")
    g1_pb_pre = [f"20000 {e}" for e in list(g1_anchor) + list(g1_next10)]
    (g1_pb_ref / "i2c.trace").write_text("\n".join(g1_init_hdr + g1_pb_pre + g1_syn_anc2) + "\n", encoding="utf-8")
    (g1_pb_cand / "i2c.trace").write_text("\n".join(g1_init_hdr + g1_pb_pre + g1_syn_anc2 + g1_extra_lines) + "\n", encoding="utf-8")
    _resign_sums(g1_pb_ref)
    check_neg("group1-anchor-only-in-preboot", g1_pb_cand, "i2c.trace event count differs:", ref_dir=g1_pb_ref, allow_c_candidate=False)

    return pos_cases, neg_cases


def _run_scenario_parser_parity(host_sim_bin: Path, work_dir: Path) -> tuple[bool, str]:
    """Verify compare.py's scenario tokenizer/parser matches Rust `nanovna-host-sim parse-scenario --json`."""
    parity_dir = work_dir / "parser-parity"
    parity_dir.mkdir(parents=True, exist_ok=True)
    valid_cases = {
        "tab_send_and_escapes": (
            "nanovna-scenario 1\nscenario tab_ok\nboard F072\ndut tone refl=0.5 trans=0.8\n"
            "run for 300ms\nframe boot\nrun until console-wait limit 10s\n"
            "send\t\"info\\r\"\nrun until console-wait\n"
            "send\t\"caf\\xc3\\xa9\\r\"\nexpect-reply \"a\\tb\\\\c\\\"d\\r\\n\"\n"
            "send \"scan 540960867 540960867 1 129\\r\"\nrun until console-wait\n"
            "expect-magnitude scan s11=0.5 s21=0.8 tol=1e-4\n"
            "expect-magnitude data s=0.5 points=1 tol=1e-4\n"
            "expect-capture\n"
            "expect-flash record at=0x0801f800 size=116 magic=0x434f4e56\n"
            "expect-flash erased at=0x08018000 size=32768\nend\n"
        ),
        "boot_only": "nanovna-scenario 1\nscenario boot\nboard F303\ndut tone refl=0 trans=1\nrun for 100ms\nend\n",
        "crlf": "nanovna-scenario 1\r\nscenario crlf_ok\r\nboard F072\r\ndut tone refl=0.5 trans=0.8\r\nrun for 100ms\r\nend\r\n",
    }
    invalid_cases = {
        "bad_hex": "nanovna-scenario 1\nscenario x\nboard F072\ndut tone refl=0.5 trans=0.8\nsend \"a\\xGG\"\nend\n",
        "unknown_escape": "nanovna-scenario 1\nscenario x\nboard F072\ndut tone refl=0.5 trans=0.8\nsend \"a\\q\"\nend\n",
        "glued_quote": "nanovna-scenario 1\nscenario x\nboard F072\ndut tone refl=0.5 trans=0.8\nsend \"a\"b\nend\n",
        "empty_send": "nanovna-scenario 1\nscenario x\nboard F072\ndut tone refl=0.5 trans=0.8\nsend \"\"\nend\n",
        "missing_points": "nanovna-scenario 1\nscenario x\nboard F072\ndut tone refl=0.5 trans=0.8\nexpect-magnitude data s=0.5 tol=1e-4\nend\n",
        "tol_nan": "nanovna-scenario 1\nscenario x\nboard F072\ndut tone refl=0.5 trans=0.8\nexpect-magnitude data s=0.5 points=1 tol=NaN\nend\n",
        "unknown_key": "nanovna-scenario 1\nscenario x\nboard F072\ndut tone refl=0.5 trans=0.8\nexpect-magnitude data s=0.5 points=1 tol=1e-4 kind=1\nend\n",
        "dup_key": "nanovna-scenario 1\nscenario x\nboard F072\ndut tone refl=0.5 trans=0.8\nexpect-magnitude data s=0.5 s=0.5 points=1 tol=1e-4\nend\n",
        "unsupported_complex": "nanovna-scenario 1\nscenario x\nboard F072\ndut tone refl=0.5 trans=0.8\nexpect-complex s=0.5 tol=1e-4\nend\n",
        "missing_end": "nanovna-scenario 1\nscenario x\nboard F072\ndut tone refl=0.5 trans=0.8\nrun for 10ms\n",
        "interior_cr": "nanovna-scenario 1\nscenario x\nboard F072\ndut tone refl=0.5 trans=0.8\nrun for 10ms\rframe unexpected\nend\n",
        "plus_duration": "nanovna-scenario 1\nscenario x\nboard F072\ndut tone refl=0.5 trans=0.8\nrun for +10ms\nend\n",
        "plus_points": "nanovna-scenario 1\nscenario x\nboard F072\ndut tone refl=0.5 trans=0.8\nexpect-magnitude data s=0.5 points=+1 tol=1e-4\nend\n",
        "plus_flash_size": "nanovna-scenario 1\nscenario x\nboard F072\ndut tone refl=0.5 trans=0.8\nexpect-flash erased at=0x08018000 size=+32768\nend\n",
        "huge_duration": "nanovna-scenario 1\nscenario x\nboard F072\ndut tone refl=0.5 trans=0.8\nrun for " + "1" * 5000 + "ms\nend\n",
    }
    for name, txt in valid_cases.items():
        p = parity_dir / f"valid_{name}.scn"
        p.write_bytes(txt.encode("ascii"))
        py_spec, py_errs = _parse_scenario_bytes(p.read_bytes())
        proc = subprocess.run([str(host_sim_bin), "parse-scenario", "--json", str(p)], text=True, capture_output=True)
        if py_errs or proc.returncode != 0:
            return False, f"valid parity case {name} failed: py={py_errs} rust_rc={proc.returncode} {proc.stderr.strip()}"
        rust_obj = json.loads(proc.stdout)
        py_obj = {k: py_spec[k] for k in ("scenario", "board", "refl", "trans", "directives")}
        if py_obj != rust_obj:
            return False, f"valid parity case {name} mismatch: py={py_obj} rust={rust_obj}"
    for name, txt in invalid_cases.items():
        p = parity_dir / f"invalid_{name}.scn"
        p.write_bytes(txt.encode("ascii"))
        _, py_errs = _parse_scenario_bytes(p.read_bytes())
        proc = subprocess.run([str(host_sim_bin), "parse-scenario", "--json", str(p)], text=True, capture_output=True)
        if not py_errs or proc.returncode == 0:
            return False, f"invalid parity case {name} disagreed: py_errs={py_errs} rust_rc={proc.returncode}"
    return True, f"Rust/Python parse-scenario parity verified ({len(valid_cases)} valid, {len(invalid_cases)} invalid)"


def run_self_check_cases(
    pos_cases: list[tuple],
    neg_cases: list[tuple],
    host_sim_bin: Path | None,
    *,
    run_cap_control: bool = True,
    work_dir: Path | None = None,
    fail_fast: bool = False,
) -> int:
    for label, ref_dir, rec_dir, scn, allow_bt, allow_c_cand in pos_cases:
        ok, errs, _ = compare_records(
            ref_dir,
            rec_dir,
            scenario=scn,
            allow_build_time_diff=allow_bt,
            allow_c_candidate=allow_c_cand,
        )
        if not ok:
            print(f"[self-check FAIL] {label} failed: {errs}", file=sys.stderr)
            return 1
    print(f"[self-check PASS] {len(pos_cases)}/{len(pos_cases)} positive controls accepted")

    all_ok = True
    ctrl_count = 0
    for name, ref_dir, rec_dir, scn, expected_substr, allow_bt, dtol, exp_spi, allow_c_cand in neg_cases:
        ctrl_count += 1
        ok_n, errs_n, _ = compare_records(
            ref_dir,
            rec_dir,
            scenario=scn,
            data_tol=dtol,
            allow_build_time_diff=allow_bt,
            expected_spi_timing=exp_spi,
            allow_c_candidate=allow_c_cand,
        )
        matched = (not ok_n) and any(expected_substr in e for e in errs_n)
        tag = "OK-FAIL" if matched else "UNEXPECTED-PASS"
        detail = next((e for e in errs_n if expected_substr in e), errs_n[0] if errs_n else "no error")
        print(f"[control {tag}] {ctrl_count:02d}. {name}: {detail}")
        if not matched:
            all_ok = False
            if fail_fast:
                return 1

    if run_cap_control:
        if host_sim_bin is not None and host_sim_bin.is_file() and work_dir is not None:
            ok_par, par_msg = _run_scenario_parser_parity(host_sim_bin, work_dir)
            print(f"[parity {'PASS' if ok_par else 'FAIL'}] {par_msg}")
            if not ok_par:
                all_ok = False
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
    return run_self_check_cases(pos_cases, neg_cases, host_sim_bin, run_cap_control=True, work_dir=work_dir)


def main(argv: list[str]) -> int:
    ap = argparse.ArgumentParser(description="Compare T11 host-sim record against T12a C oracle record.")
    ap.add_argument("--c-dir", type=Path, required=True, help="C oracle output directory")
    ap.add_argument("--rust-dir", type=Path, help="Rust host-sim output directory")
    ap.add_argument("--scenario", type=Path, required=True, help="Scenario file (.scn) for inline expectations (required)")
    ap.add_argument("--data-tol", type=str, default="1e-5", help="Max normwise float diff vs C oracle (finite >= 0)")
    ap.add_argument("--expected-spi-timing", choices=("zero-tick", "timed"), default="zero-tick", help="Expected spi_timing for production Rust records")
    ap.add_argument("--allow-c-candidate", action="store_true", help="Explicitly allow a C-oracle manifest on --rust-dir (for C-vs-C surrogate comparisons only)")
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
        allow_c_candidate=args.allow_c_candidate,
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
