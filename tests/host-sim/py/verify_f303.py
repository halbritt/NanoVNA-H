#!/usr/bin/env python3
"""Independent F303 (NanoVNA-H4) host-sim contract verifier and controls.

Standard library only; invoke with `python3 -I -B`.

Verifies a Rust `nanovna-host-sim` bundle produced from `scenarios/S0_h4.scn`
against an independent contract derived from pinned C baseline `cb6427c`
(`nanovna.h`, `hardware.h`, `main.c`, `dsp.c`, `lcd.c`), version `4837afc`
(`1.2.50-h1`), `tests/sim-models/tone_dut.c`, and `si5351_decode`.
"""

import argparse
import hashlib
import json
import math
import os
import re
import shutil
import struct
import subprocess
import sys
import zlib
from pathlib import Path

PROMPT = b"ch> "
FIXED_FLOAT_RE = re.compile(rb"^-?(?:0|[1-9]\d*)\.\d+$")
INT_RE = re.compile(rb"^\d+$")
BUILD_TIME_RE = re.compile(rb"^Build Time: [A-Z][a-z]{2} [ 0-3]\d \d{4} - \d{2}:\d{2}:\d{2}$")
RAMRD_RE = re.compile(r"^2E x=(\d+)\.\.(\d+) y=(\d+)\.\.(\d+) px=(\d+) crc=([0-9a-f]{8})$")
FLASH_RECEIPT_RE = re.compile(
    r"^\d+ expect-flash record at=(0x[0-9a-f]+) size=(\d+) magic=(0x[0-9a-f]+) -> pass magic, checksum (0x[0-9a-f]+)$"
)
SEND_EVENT_RE = re.compile(r'^\d+ send "(.*)" -> (\d+) bytes$')
CONSOLE_WAIT_EVENT_RE = re.compile(r"^\d+ run until console-wait -> console-wait$")
EXPECT_REPLY_RECEIPT_RE = re.compile(r"^\d+ expect-reply -> pass (\d+) bytes$")
EXPECT_CAPTURE_RECEIPT_RE = re.compile(
    r"^\d+ expect-capture -> pass (\d+) bytes equal the framebuffer$"
)
SUMMARY_FLASH_RE = re.compile(
    r"^\d+ summary .* flash_erases=(\d+) flash_programs=(\d+) flash_errors=(\d+)\b"
)

# Pinned C baseline cb6427c + 4837afc H4 constants (independent of Rust crates).
H4_WIDTH = 480
H4_HEIGHT = 320
H4_FRAME_BYTES = H4_WIDTH * H4_HEIGHT * 2  # 307,200 B
S0_H4_COMMANDS = [
    b"info",
    b"sweep 10000000 12000000 401",
    b"sweep",
    b"scan 10000000 12000000 401 7",
    b"data 0",
    b"data 1",
    b"capture",
    b"save 6",
    b"saveconfig",
]
RLE8_MAGIC = 0x4D42
RLE8_BPP = 8
RLE8_COMPRESSION = 1
RLE8_PALETTE_ENTRIES = 32
RLE8_PALETTE_BYTES = RLE8_PALETTE_ENTRIES * 2
RLE8_HEADER_BYTES = 10
H4_CONFIG_PALETTE_OFFSET = 30

S0_H4_RLE8_COMMANDS = [
    b"sweep 10000000 12000000 401",
    b"scan 10000000 12000000 401 7",
    b"capture",
    b"capture 1",
    b"capture rle",
    b"pause",
    b"color 0 0x081018",
    b"color 6 0x808080",
    b"color 27 0xabcdef",
    b"capture 1",
    b"capture 1",
    b"color",
    b"saveconfig",
]
S0_H4_RLE8_COLOR_CMDS = [
    ("0", "0x081018"),
    ("6", "0x808080"),
    ("27", "0xabcdef"),
]


def c_rgb565(r: int, g: int, b: int) -> int:
    return (((g & 0x1C) << 11) | ((b & 0xF8) << 5) | (r & 0xF8) | ((g & 0xE0) >> 5)) & 0xFFFF


def c_rgbhex(rgb24: int) -> int:
    return (
        (((rgb24 & 0x001C00) << 3)
         | ((rgb24 & 0x0000F8) << 5)
         | ((rgb24 & 0xF80000) >> 16)
         | ((rgb24 & 0x00E000) >> 13))
        & 0xFFFF
    )


def c_hexrgb(pixel: int) -> int:
    return (
        (((pixel >> 3) & 0x001C00)
         | ((pixel >> 5) & 0x0000F8)
         | ((pixel << 16) & 0xF80000)
         | ((pixel << 13) & 0x00E000))
        & 0xFFFFFF
    )


# cb6427c:nanovna.h:1259-1287 LCD_DEFAULT_PALETTE (entries 27..31 are 0).
H4_DEFAULT_PALETTE = tuple(
    [
        c_rgb565(r, g, b)
        for r, g, b in (
            (0, 0, 0), (255, 255, 255), (128, 128, 128), (230, 230, 230),
            (0, 0, 0), (210, 210, 210), (255, 255, 0), (0, 255, 255),
            (0, 255, 0), (255, 0, 255), (255, 0, 0), (0, 0, 255),
            (31, 227, 0), (255, 0, 0), (128, 255, 128), (255, 255, 255),
            (128, 128, 128), (0, 0, 255), (196, 196, 196), (0, 0, 0),
            (255, 255, 255), (255, 255, 255), (96, 96, 96), (31, 227, 0),
            (255, 0, 0), (0, 0, 192), (0, 0, 0),
        )
    ]
    + [0] * 5
)
H4_DEFAULT_PALETTE_BYTES = struct.pack(f"<{RLE8_PALETTE_ENTRIES}H", *H4_DEFAULT_PALETTE)
_custom_pal = list(H4_DEFAULT_PALETTE)
for _idx_s, _rgb_s in S0_H4_RLE8_COLOR_CMDS:
    _custom_pal[int(_idx_s, 0)] = c_rgbhex(int(_rgb_s, 0))
H4_CUSTOM_PALETTE = tuple(_custom_pal)
H4_CUSTOM_PALETTE_BYTES = struct.pack(f"<{RLE8_PALETTE_ENTRIES}H", *H4_CUSTOM_PALETTE)
H4_FLASH_START = 0x0802_3800
H4_FLASH_SIZE = 116_736  # 7 * 0x4000 + 0x0800
H4_SLOT_SIZE = 0x4000
H4_SLOTS = 7
H4_CONFIG_ADDR = 0x0803_F800
H4_CONFIG_SIZE = 116
H4_CONFIG_MAGIC = 0x434F_4E56
H4_PROPS_SIZE = 16_252  # properties_t with SWEEP_POINTS_MAX=401
H4_PROPS_MAGIC = 0x434F_4E54
H4_TOUCH_CAL = (380, 665, 3600, 3450)  # cb6427c:nanovna.h:1184 (F072 is 530,795,3460,3350)
H4_DEFAULT_BRIGHTNESS = 70

H4_INFO_PREFIX = [
    b"Board: NanoVNA-H 4",
    b"2019-2026 Copyright NanoVNA.com",
    b"based on  @DiSlord @edy555 ... source",
    b"Licensed under GPL.",
    b"Version: 1.2.50-h1 [p:401, IF:12k, ADC:384k, Lcd:480x320]",
]
H4_INFO_SUFFIX = [
    b"Architecture: ARMv7E-M Core Variant: Cortex-M4F",
    b"Platform: STM32F303xC Analog & DSP",
]

# cb6427c:lcd.c ST7796S init commands expected in lcd.trace (in order).
ST7796S_INIT_CMDS = [
    "01",
    "28",
    "B0 00",
    "B1 0A",
    "B4 02",
    "B6 02 02 3B",
    "B7 C6",
    "C0 17 15",
    "C1 41",
    "C5 00 12 80",
    "36 28",
    "3A 55",
    "51 FF",
    "11",
    "29",
]

SWEEP_START_HZ = 10_000_000
SWEEP_STOP_HZ = 12_000_000
SWEEP_POINTS = 401
SWEEP_STEP_HZ = (SWEEP_STOP_HZ - SWEEP_START_HZ) // (SWEEP_POINTS - 1)  # 5,000 Hz
REFL_MAG = 0.5
TRANS_MAG = 0.8
COMPLEX_TOL = 2e-4

_RGB_R_HI = bytes(b & 0xF8 for b in range(256))
_RGB_B_LO = bytes((b << 3) & 0xF8 for b in range(256))
_RGB_G_HI = bytes((b & 0x07) << 5 for b in range(256))
_RGB_G_LO = bytes((b >> 3) & 0x1C for b in range(256))
_PPM_G_HI_MASK = bytes(b & 0xE3 for b in range(256))
_PPM_G_LO_MASK = bytes(b & 0x1C for b in range(256))


def resolve_exec_path(path: Path | str) -> str:
    """Resolve explicit paths (including ./name) or PATH-selected executables to an absolute path."""
    raw = os.fspath(path)
    if os.sep in raw or (os.altsep and os.altsep in raw):
        return os.path.abspath(raw)
    found = shutil.which(raw)
    if found is not None:
        return os.path.abspath(found)
    p = Path(raw)
    if p.is_file() and os.access(p, os.X_OK):
        return os.path.abspath(raw)
    return raw


def mutate_scenario_board_to_f072(scn_text: str) -> str:
    """Switch the scenario board header from F303 to F072 independent of whitespace/comments."""
    out, n = re.subn(r"^([ \t]*board[ \t]+)F303(?=[ \t#\r]|$)", r"\g<1>F072", scn_text, count=1, flags=re.M)
    if n != 1:
        raise ValueError("scenario missing F303 board header")
    return out


def mutate_scenario_invalid_pause_wait(scn_text: str, pause_wait_line: int | None) -> str:
    """Corrupt the parsed run-until-console-wait line following `pause` independent of formatting."""
    lines = scn_text.splitlines(keepends=True)
    if pause_wait_line is None or not (1 <= pause_wait_line <= len(lines)):
        raise ValueError(f"invalid parsed pause wait line: {pause_wait_line!r}")
    lines[pause_wait_line - 1] = "run until console-wait unexpected-token\n"
    return "".join(lines)


def mutate_scenario_omit_flash(scn_text: str, flash_record_lines: list[int]) -> str:
    """Remove all parsed expect-flash record lines independent of leading indentation/comments."""
    lines = scn_text.splitlines(keepends=True)
    drop = set(flash_record_lines)
    if not drop or any(not (1 <= ln <= len(lines)) for ln in drop):
        raise ValueError(f"invalid parsed flash record lines: {flash_record_lines!r}")
    return "".join(line for idx, line in enumerate(lines, 1) if idx not in drop)


def p_checksum(data: bytes) -> int:
    acc = 0
    for (word,) in struct.iter_unpack("<I", data):
        acc = ((((acc << 1) | (acc >> 31)) & 0xFFFFFFFF) + word) & 0xFFFFFFFF
    return acc


def rgb565_matches_ppm(rgb565: bytes, ppm: bytes, w: int, h: int) -> bool:
    header = f"P6\n{w} {h}\n255\n".encode("ascii")
    if len(rgb565) != w * h * 2 or len(ppm) != len(header) + w * h * 3:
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


def verify_sha256sums(bundle: Path, errors: list[str]) -> set[str]:
    sums_path = bundle / "SHA256SUMS"
    if not sums_path.is_file():
        errors.append("missing SHA256SUMS")
        return set()
    hashed: set[str] = set()
    for lineno, line in enumerate(sums_path.read_text("utf-8").splitlines(), 1):
        m = re.fullmatch(r"([0-9a-f]{64})  ([^/\r\n]+)", line)
        if not m:
            errors.append(f"SHA256SUMS:{lineno}: malformed line {line!r}")
            continue
        digest, name = m.group(1), m.group(2)
        if name in hashed:
            errors.append(f"SHA256SUMS:{lineno}: duplicate entry {name}")
            continue
        hashed.add(name)
        fp = bundle / name
        if not fp.is_file():
            errors.append(f"SHA256SUMS:{lineno}: missing file {name}")
            continue
        got = hashlib.sha256(fp.read_bytes()).hexdigest()
        if got != digest:
            errors.append(f"SHA256SUMS:{lineno}: hash mismatch for {name}")
    actual = {
        p.name for p in bundle.iterdir() if p.is_file() and p.name not in ("SHA256SUMS", "manifest.json")
    }
    extra = sorted(actual - hashed)
    if extra:
        errors.append(f"unhashed bundle files: {extra}")
    return hashed


def parse_console_replies(raw: bytes, cmds: list[bytes], capture_len: int, errors: list[str]) -> dict[int, bytes]:
    idx = raw.find(PROMPT)
    if idx < 0:
        errors.append("console.bin: missing initial 'ch> ' prompt")
        return {}
    pos = idx + len(PROMPT)
    replies: dict[int, bytes] = {}
    for cidx, cmd in enumerate(cmds):
        echo = cmd + b"\r\n"
        if not raw.startswith(echo, pos):
            errors.append(
                f"console.bin: cmd[{cidx}] {cmd!r} echo mismatch at byte {pos}: got {raw[pos:pos+40]!r}"
            )
            return replies
        pos += len(echo)
        if cmd == b"capture":
            if pos + capture_len + len(PROMPT) > len(raw):
                errors.append(
                    f"console.bin: capture payload truncated (need {capture_len} B + prompt at {pos}, len={len(raw)})"
                )
                return replies
            replies[cidx] = raw[pos : pos + capture_len]
            pos += capture_len
            if not raw.startswith(PROMPT, pos):
                errors.append(f"console.bin: capture not followed by 'ch> ' at byte {pos}")
                return replies
            pos += len(PROMPT)
        else:
            nxt = raw.find(PROMPT, pos)
            if nxt < 0:
                errors.append(f"console.bin: cmd[{cidx}] {cmd!r} missing terminating 'ch> ' prompt")
                return replies
            replies[cidx] = raw[pos:nxt]
            pos = nxt + len(PROMPT)
    if pos != len(raw):
        errors.append(f"console.bin: {len(raw) - pos} trailing bytes after last prompt")
    return replies


def parse_rle8_stream(
    raw: bytes,
    start: int = 0,
    *,
    expected_w: int = H4_WIDTH,
    expected_h: int = H4_HEIGHT,
) -> tuple[dict[str, object], int]:
    """Strictly parse one `capture <arg>` RLE8 stream starting at `start`."""
    if start + RLE8_HEADER_BYTES > len(raw):
        raise ValueError(f"RLE8 header truncated at byte {start} (len={len(raw)})")
    sig, w, h, bpp, comp, pal_bytes = struct.unpack_from("<HHHBBH", raw, start)
    if sig != RLE8_MAGIC:
        raise ValueError(f"RLE8 header signature 0x{sig:04x} != 0x{RLE8_MAGIC:04x}")
    if (w, h) != (expected_w, expected_h):
        raise ValueError(f"RLE8 dimensions {w}x{h} != expected {expected_w}x{expected_h}")
    if bpp != RLE8_BPP or comp != RLE8_COMPRESSION:
        raise ValueError(f"RLE8 format bpp={bpp} comp={comp} != ({RLE8_BPP}, {RLE8_COMPRESSION})")
    if pal_bytes != RLE8_PALETTE_BYTES:
        raise ValueError(f"RLE8 palette byte count {pal_bytes} != {RLE8_PALETTE_BYTES}")
    pos = start + RLE8_HEADER_BYTES
    if pos + pal_bytes > len(raw):
        raise ValueError(f"RLE8 palette truncated at byte {pos}")
    palette_bytes = raw[pos : pos + pal_bytes]
    palette_u16 = struct.unpack(f"<{RLE8_PALETTE_ENTRIES}H", palette_bytes)
    pos += pal_bytes

    row_offsets: list[int] = []
    row_lengths: list[int] = []
    row_payloads: list[bytes] = []
    row_indices: list[bytes] = []
    lit_pkts = 0
    rle_pkts = 0
    max_lit = 0
    min_rle = 999
    max_rle = 0
    for y in range(h):
        if pos + 2 > len(raw):
            raise ValueError(f"RLE8 row {y} length prefix truncated at byte {pos}")
        row_offsets.append(pos - start)
        (rlen,) = struct.unpack_from("<H", raw, pos)
        pos += 2
        if rlen == 0 or pos + rlen > len(raw):
            raise ValueError(f"RLE8 row {y} invalid/truncated length {rlen} at byte {pos}")
        row_data = raw[pos : pos + rlen]
        pos += rlen
        rp = 0
        decoded = bytearray()
        while rp < rlen:
            hdr = struct.unpack_from("<b", row_data, rp)[0]
            rp += 1
            if hdr == -128:
                raise ValueError(f"RLE8 row {y} emitted PackBits -128 NOP at row byte {rp - 1}")
            if hdr >= 0:
                n = hdr + 1
                if rp + n > rlen:
                    raise ValueError(f"RLE8 row {y} literal packet overruns row ({rp}+{n} > {rlen})")
                lit_pkts += 1
                if n > max_lit:
                    max_lit = n
                decoded.extend(row_data[rp : rp + n])
                rp += n
            else:
                n = 1 - hdr
                if rp >= rlen:
                    raise ValueError(f"RLE8 row {y} RLE packet missing repeat byte at row byte {rp}")
                rle_pkts += 1
                if n < min_rle:
                    min_rle = n
                if n > max_rle:
                    max_rle = n
                decoded.extend(bytes([row_data[rp]]) * n)
                rp += 1
        if len(decoded) != w:
            raise ValueError(f"RLE8 row {y} decoded {len(decoded)} pixels != {w}")
        if any(idx >= RLE8_PALETTE_ENTRIES for idx in decoded):
            bad = next(idx for idx in decoded if idx >= RLE8_PALETTE_ENTRIES)
            raise ValueError(f"RLE8 row {y} palette index {bad} >= {RLE8_PALETTE_ENTRIES}")
        row_lengths.append(rlen)
        row_payloads.append(row_data)
        row_indices.append(bytes(decoded))

    parsed: dict[str, object] = {
        "header": {"signature": sig, "width": w, "height": h, "bpp": bpp, "compression": comp, "palette_bytes": pal_bytes},
        "palette_bytes": palette_bytes,
        "palette_u16": palette_u16,
        "row_offsets": row_offsets,
        "row_lengths": row_lengths,
        "row_payloads": row_payloads,
        "row_indices": row_indices,
        "stream_bytes": raw[start:pos],
        "lit_packets": lit_pkts,
        "rle_packets": rle_pkts,
        "max_lit": max_lit,
        "min_rle": min_rle if rle_pkts else 0,
        "max_rle": max_rle,
    }
    return parsed, pos


def frame_to_palette_indices(frame: bytes, palette_u16: tuple[int, ...], width: int = H4_WIDTH, height: int = H4_HEIGHT) -> tuple[list[bytes], int]:
    """Map an RGB565 framebuffer to first-matching palette indices (unmapped -> 0)."""
    first_idx: dict[int, int] = {}
    for idx, color in enumerate(palette_u16):
        first_idx.setdefault(color, idx)
    row_stride = width * 2
    rows: list[bytes] = []
    unmapped = 0
    for y in range(height):
        row = bytearray(width)
        base = y * row_stride
        for x in range(width):
            (px,) = struct.unpack_from("<H", frame, base + x * 2)
            idx = first_idx.get(px)
            if idx is None:
                unmapped += 1
                idx = 0
            row[x] = idx
        rows.append(bytes(row))
    return rows, unmapped


def decode_rle8_to_rgb565(parsed: dict[str, object]) -> bytes:
    palette_u16 = parsed["palette_u16"]
    out = bytearray()
    for row in parsed["row_indices"]:
        for idx in row:
            out.extend(struct.pack("<H", palette_u16[idx]))
    return bytes(out)


def parse_console_replies_rle8(
    raw: bytes,
    cmds: list[bytes],
    raw_capture_len: int,
    errors: list[str],
    *,
    expected_w: int = H4_WIDTH,
    expected_h: int = H4_HEIGHT,
) -> dict[int, bytes]:
    idx = raw.find(PROMPT)
    if idx < 0:
        errors.append("console.bin: missing initial 'ch> ' prompt")
        return {}
    pos = idx + len(PROMPT)
    replies: dict[int, bytes] = {}
    for cidx, cmd in enumerate(cmds):
        echo = cmd + b"\r\n"
        if not raw.startswith(echo, pos):
            errors.append(
                f"console.bin: cmd[{cidx}] {cmd!r} echo mismatch at byte {pos}: got {raw[pos:pos+40]!r}"
            )
            return replies
        pos += len(echo)
        if cmd == b"capture":
            if pos + raw_capture_len + len(PROMPT) > len(raw):
                errors.append(f"console.bin: raw capture truncated at byte {pos}")
                return replies
            replies[cidx] = raw[pos : pos + raw_capture_len]
            pos += raw_capture_len
            if not raw.startswith(PROMPT, pos):
                errors.append(f"console.bin: raw capture not followed by 'ch> ' at byte {pos}")
                return replies
            pos += len(PROMPT)
        elif cmd.startswith(b"capture "):
            try:
                parsed, end_pos = parse_rle8_stream(raw, pos, expected_w=expected_w, expected_h=expected_h)
            except ValueError as exc:
                errors.append(f"console.bin: cmd[{cidx}] {cmd!r} {exc}")
                return replies
            replies[cidx] = parsed["stream_bytes"]
            pos = end_pos
            if not raw.startswith(PROMPT, pos):
                errors.append(f"console.bin: cmd[{cidx}] {cmd!r} RLE8 stream not followed by 'ch> ' at byte {pos}")
                return replies
            pos += len(PROMPT)
        else:
            nxt = raw.find(PROMPT, pos)
            if nxt < 0:
                errors.append(f"console.bin: cmd[{cidx}] {cmd!r} missing terminating 'ch> ' prompt")
                return replies
            replies[cidx] = raw[pos:nxt]
            pos = nxt + len(PROMPT)
    if pos != len(raw):
        errors.append(f"console.bin: {len(raw) - pos} trailing bytes after last prompt")
    return replies


def expected_gamma(freq_hz: int, mag: float, denom: float) -> tuple[float, float]:
    # Independent analytical contract from tests/sim-models/tone_dut.c + cb6427c:dsp.c:
    # ref[n] = A*cos(w_n), samp[n] = A*mag*cos(w_n + phi) with phi = -f_rf / denom.
    # High-side LO (LO = RF + 12 kHz) -> gamma = [mag*cos(phi), -mag*sin(phi)] = mag*exp(+j*f_rf/denom).
    phi = -float(freq_hz) / denom
    return (mag * math.cos(phi), -mag * math.sin(phi))


def check_complex_rows(
    label: str,
    reply: bytes,
    *,
    with_freq: bool,
    channels: list[tuple[str, float, float]],
    errors: list[str],
    stats: dict[str, float],
) -> None:
    lines = reply.split(b"\r\n")
    if not lines or lines[-1] != b"":
        errors.append(f"{label}: reply does not end with CRLF")
        return
    rows = lines[:-1]
    if len(rows) != SWEEP_POINTS:
        errors.append(f"{label}: expected {SWEEP_POINTS} rows, got {len(rows)}")
        return
    max_err = 0.0
    for k, row in enumerate(rows):
        expected_hz = SWEEP_START_HZ + k * SWEEP_STEP_HZ
        if with_freq:
            if not row.endswith(b" "):
                errors.append(f"{label}: row {k} missing trailing space (C scan format)")
                return
            parts = row[:-1].split(b" ")
        else:
            parts = row.split(b" ")
        want_cols = (1 if with_freq else 0) + 2 * len(channels)
        if len(parts) != want_cols:
            errors.append(f"{label}: row {k} expected {want_cols} fields, got {len(parts)}")
            return
        col = 0
        if with_freq:
            if not INT_RE.match(parts[0]):
                errors.append(f"{label}: row {k} frequency {parts[0]!r} not integer")
                return
            got_hz = int(parts[0])
            if got_hz != expected_hz:
                errors.append(f"{label}: row {k} freq {got_hz} != expected {expected_hz}")
                return
            col = 1
        for cname, mag, denom in channels:
            re_b, im_b = parts[col], parts[col + 1]
            col += 2
            if not FIXED_FLOAT_RE.match(re_b) or not FIXED_FLOAT_RE.match(im_b):
                errors.append(f"{label}: row {k} {cname} non-fixed-point ({re_b!r}, {im_b!r})")
                return
            got_re = float(re_b)
            got_im = float(im_b)
            exp_re, exp_im = expected_gamma(expected_hz, mag, denom)
            err = math.hypot(got_re - exp_re, got_im - exp_im)
            if err > max_err:
                max_err = err
            if not (err <= COMPLEX_TOL):
                errors.append(
                    f"{label}: row {k} ({expected_hz} Hz) {cname} complex error {err:.3e} > {COMPLEX_TOL:.1e} "
                    f"(got=({got_re:.6f},{got_im:.6f}), exp=({exp_re:.6f},{exp_im:.6f}))"
                )
                return
    stats[f"{label}_max_complex_err"] = max_err


def verify_bundle(
    bundle: Path,
    scenario_path: Path,
    host_sim_bin: Path,
    expected_spi_timing: str | None = None,
) -> tuple[list[str], dict[str, object]]:
    errors: list[str] = []
    stats: dict[str, object] = {}

    verify_sha256sums(bundle, errors)

    man_path = bundle / "manifest.json"
    if not man_path.is_file():
        errors.append("missing manifest.json")
        return errors, stats
    man = json.loads(man_path.read_text("utf-8"))
    scn_sha = hashlib.sha256(scenario_path.read_bytes()).hexdigest()
    if man.get("schema") != "nanovna-host-sim/1":
        errors.append(f"manifest schema {man.get('schema')!r} != 'nanovna-host-sim/1'")
    if man.get("board") != "F303":
        errors.append(f"manifest board {man.get('board')!r} != 'F303'")
    if type(man.get("exit_status")) is not int or man.get("exit_status") != 0:
        errors.append(f"manifest exit_status {man.get('exit_status')!r} != 0")
    if man.get("scenario_sha256") != scn_sha:
        errors.append(f"manifest scenario_sha256 {man.get('scenario_sha256')!r} != {scn_sha}")
    if expected_spi_timing is not None and man.get("spi_timing") != expected_spi_timing:
        errors.append(f"manifest spi_timing {man.get('spi_timing')!r} != {expected_spi_timing!r}")

    ev_lines = (bundle / "events.log").read_text("utf-8").splitlines()
    if not any(l == "0 board F303" for l in ev_lines):
        errors.append("events.log missing '0 board F303'")
    flash_receipts: list[tuple[int, int, int, int]] = []
    saw_capture_pass = False
    summary_flash: tuple[int, int, int] | None = None
    for idx, line in enumerate(ev_lines, 1):
        if not re.match(r"^\d+ ", line):
            errors.append(f"events.log:{idx}: missing numeric tick prefix")
        if " FAIL " in line or line.endswith(" FAIL") or "-> FAIL" in line:
            errors.append(f"events.log:{idx}: failure recorded: {line}")
        if " expect-flash " in line:
            fm = FLASH_RECEIPT_RE.fullmatch(line)
            if not fm:
                errors.append(f"events.log:{idx}: malformed expect-flash receipt: {line}")
            else:
                flash_receipts.append(
                    (
                        int(fm.group(1), 16),
                        int(fm.group(2), 10),
                        int(fm.group(3), 16),
                        int(fm.group(4), 16),
                    )
                )
        if f"expect-capture -> pass {H4_FRAME_BYTES} bytes equal the framebuffer" in line:
            saw_capture_pass = True
        sm = SUMMARY_FLASH_RE.match(line)
        if sm:
            summary_flash = (int(sm.group(1)), int(sm.group(2)), int(sm.group(3)))
    if not saw_capture_pass:
        errors.append(
            f"events.log missing 'expect-capture -> pass {H4_FRAME_BYTES} bytes equal the framebuffer'"
        )
    if summary_flash is None:
        errors.append("events.log missing summary flash counters")
    else:
        fl_erases, fl_programs, fl_errors = summary_flash
        if fl_errors != 0 or fl_erases < 9 or fl_programs == 0:
            errors.append(
                f"events.log summary flash counters invalid: erases={fl_erases}, programs={fl_programs}, errors={fl_errors}"
            )

    # Frames (480x320 ST7796S) + H4-only canvas coverage (x >= 320 and y >= 240).
    for fname in ("boot", "main"):
        rgb = (bundle / f"{fname}.rgb565").read_bytes()
        ppm = (bundle / f"{fname}.ppm").read_bytes()
        if len(rgb) != H4_FRAME_BYTES:
            errors.append(f"{fname}.rgb565 size {len(rgb)} != {H4_FRAME_BYTES} (480x320)")
        elif not rgb565_matches_ppm(rgb, ppm, H4_WIDTH, H4_HEIGHT):
            errors.append(f"{fname}.ppm does not match {fname}.rgb565 (480x320)")
    main_rgb = (bundle / "main.rgb565").read_bytes()
    if len(main_rgb) == H4_FRAME_BYTES:
        right_nonzero = 0
        bottom_nonzero = 0
        for y in range(H4_HEIGHT):
            row_off = y * H4_WIDTH * 2
            for x in range(H4_WIDTH):
                off = row_off + x * 2
                if main_rgb[off] != 0 or main_rgb[off + 1] != 0:
                    if x >= 320:
                        right_nonzero += 1
                    if y >= 240:
                        bottom_nonzero += 1
        stats["h4_only_right_nonzero_px"] = right_nonzero
        stats["h4_only_bottom_nonzero_px"] = bottom_nonzero
        if right_nonzero == 0 or bottom_nonzero == 0:
            errors.append(
                f"main.rgb565 did not draw into H4-only region (x>=320: {right_nonzero} px, y>=240: {bottom_nonzero} px)"
            )

    # lcd.trace: ST7796S init sequence, MADCTL=28, RAMWR reaching H4 bounds,
    # and complete ordered 320-row RAMRD readback with per-row CRC-32 parity.
    lcd_lines = (bundle / "lcd.trace").read_text("utf-8").splitlines()
    cmd_seqs: list[str] = []
    ramwr_count = 0
    ramrd_windows: list[tuple[int, int, int, int, int, int]] = []
    madctl_count = 0
    max_x = -1
    max_y = -1
    for line in lcd_lines:
        if not line or line.startswith("#"):
            continue
        parts = line.split(None, 1)
        if len(parts) != 2 or not parts[0].isdigit():
            errors.append(f"lcd.trace malformed line: {line!r}")
            break
        body = parts[1]
        cmd_seqs.append(body)
        if body.startswith("36 "):
            madctl_count += 1
            if body != "36 28":
                errors.append(f"lcd.trace unexpected MADCTL: {body!r}")
        elif body.startswith("2C "):
            ramwr_count += 1
            m = re.search(r"x=(\d+)\.\.(\d+) y=(\d+)\.\.(\d+)", body)
            if m:
                max_x = max(max_x, int(m.group(2)))
                max_y = max(max_y, int(m.group(4)))
        elif body == "2E" or body.startswith("2E "):
            rm = RAMRD_RE.fullmatch(body)
            if not rm:
                errors.append(f"lcd.trace malformed RAMRD line: {body!r}")
            else:
                ramrd_windows.append(
                    (
                        int(rm.group(1)),
                        int(rm.group(2)),
                        int(rm.group(3)),
                        int(rm.group(4)),
                        int(rm.group(5)),
                        int(rm.group(6), 16),
                    )
                )
    if madctl_count == 0 or ramwr_count == 0:
        errors.append(
            f"lcd.trace missing expected traffic (madctl={madctl_count}, ramwr={ramwr_count})"
        )
    if len(ramrd_windows) != H4_HEIGHT:
        errors.append(
            f"lcd.trace RAMRD count mismatch: expected {H4_HEIGHT} ordered rows, got {len(ramrd_windows)}"
        )
    if max_x < 320 or max_y < 240:
        errors.append(f"lcd.trace RAMWR window stayed within F072 bounds (max_x={max_x}, max_y={max_y})")
    init_idx = 0
    for seq in cmd_seqs:
        if init_idx < len(ST7796S_INIT_CMDS) and seq == ST7796S_INIT_CMDS[init_idx]:
            init_idx += 1
    if init_idx != len(ST7796S_INIT_CMDS):
        errors.append(
            f"lcd.trace missing ST7796S init command #{init_idx} ({ST7796S_INIT_CMDS[init_idx]!r})"
        )
    stats["lcd_max_window"] = [max_x, max_y]
    stats["lcd_ramwr_ops"] = ramwr_count
    stats["lcd_ramrd_ops"] = len(ramrd_windows)

    # Console framing and replies against pinned C contract.
    console_raw = (bundle / "console.bin").read_bytes()
    replies = parse_console_replies(console_raw, S0_H4_COMMANDS, H4_FRAME_BYTES, errors)
    if 0 in replies:
        info_lines = replies[0].split(b"\r\n")
        if not info_lines or info_lines[-1] != b"":
            errors.append("info reply does not end in CRLF")
        else:
            info_rows = info_lines[:-1]
            if (
                len(info_rows) != 8
                or info_rows[:5] != H4_INFO_PREFIX
                or not BUILD_TIME_RE.match(info_rows[5])
                or info_rows[6:] != H4_INFO_SUFFIX
            ):
                errors.append(f"info reply does not match pinned C H4 contract: {info_rows!r}")
    if 2 in replies and replies[2] != b"10000000 12000000 401\r\n":
        errors.append(f"sweep reply {replies[2]!r} != b'10000000 12000000 401\\r\\n'")
    if 3 in replies:
        check_complex_rows(
            "scan",
            replies[3],
            with_freq=True,
            channels=[("S11", REFL_MAG, 1e6), ("S21", TRANS_MAG, 2e6)],
            errors=errors,
            stats=stats,
        )
    if 4 in replies:
        check_complex_rows(
            "data0",
            replies[4],
            with_freq=False,
            channels=[("S11", REFL_MAG, 1e6)],
            errors=errors,
            stats=stats,
        )
    if 5 in replies:
        check_complex_rows(
            "data1",
            replies[5],
            with_freq=False,
            channels=[("S21", TRANS_MAG, 2e6)],
            errors=errors,
            stats=stats,
        )
    if 6 in replies and replies[6] != main_rgb:
        errors.append("capture reply bytes != main.rgb565 (480x320 ST7796S readback)")
    # Reconcile every ordered RAMRD window and per-row CRC-32 against main.rgb565 & capture reply.
    if len(ramrd_windows) == H4_HEIGHT and len(main_rgb) == H4_FRAME_BYTES:
        row_stride = H4_WIDTH * 2
        cap_bytes = replies.get(6)
        ramrd_verified = 0
        for row_idx, (x0, x1, y0, y1, px, crc) in enumerate(ramrd_windows):
            if (x0, x1, y0, y1, px) != (0, H4_WIDTH - 1, row_idx, row_idx, H4_WIDTH):
                errors.append(
                    f"lcd.trace RAMRD row {row_idx} geometry/order mismatch: "
                    f"got x={x0}..{x1} y={y0}..{y1} px={px}, expected x=0..{H4_WIDTH - 1} y={row_idx}..{row_idx} px={H4_WIDTH}"
                )
                break
            row_bytes = main_rgb[row_idx * row_stride : (row_idx + 1) * row_stride]
            want_crc = zlib.crc32(row_bytes) & 0xFFFFFFFF
            if crc != want_crc:
                errors.append(
                    f"lcd.trace RAMRD row {row_idx} CRC 0x{crc:08x} != main.rgb565 row CRC 0x{want_crc:08x}"
                )
                break
            if cap_bytes is not None and len(cap_bytes) == H4_FRAME_BYTES:
                cap_row = cap_bytes[row_idx * row_stride : (row_idx + 1) * row_stride]
                cap_crc = zlib.crc32(cap_row) & 0xFFFFFFFF
                if crc != cap_crc:
                    errors.append(
                        f"lcd.trace RAMRD row {row_idx} CRC 0x{crc:08x} != capture row CRC 0x{cap_crc:08x}"
                    )
                    break
            ramrd_verified += 1
        stats["lcd_ramrd_verified_rows"] = ramrd_verified
    if 7 in replies and replies[7] != b"":
        errors.append(f"save 6 reply {replies[7]!r} != b''")
    if 8 in replies and replies[8] != b"Config saved\r\n":
        errors.append(f"saveconfig reply {replies[8]!r} != b'Config saved\\r\\n'")

    # Independent Si5351 hardware register decode on i2c.trace: all 401 frequencies tuned at IF=12kHz.
    dec_out = subprocess.check_output(
        [resolve_exec_path(host_sim_bin), "decode-i2c-trace", str(bundle / "i2c.trace")],
        text=True,
    )
    tuned_freqs: set[int] = set()
    for line in dec_out.splitlines():
        m = re.search(r"rf_hz=([0-9.]+) if_hz=([0-9.-]+) mul=(\d+)/(\d+)", line)
        if not m:
            continue
        rf, iff = float(m.group(1)), float(m.group(2))
        if abs(iff - 12000.0) < 5.0:
            tuned_freqs.add(round(rf))
    expected_freqs = {SWEEP_START_HZ + k * SWEEP_STEP_HZ for k in range(SWEEP_POINTS)}
    missing_freqs = sorted(expected_freqs - tuned_freqs)
    if missing_freqs:
        errors.append(
            f"i2c.trace si5351_decode missed {len(missing_freqs)}/401 grid points (first: {missing_freqs[:5]})"
        )
    stats["si5351_matched_401_grid"] = len(expected_freqs - set(missing_freqs))

    # H4 flash layout (116,736 B = 7 x 16 KiB + 2 KiB config) & P-CHECKSUM records.
    flash = (bundle / "flash.bin").read_bytes()
    if len(flash) != H4_FLASH_SIZE:
        errors.append(f"flash.bin size {len(flash)} != {H4_FLASH_SIZE}")
    else:
        # Slots 0..5 unused and remain erased (0xFF).
        for slot in range(6):
            off = slot * H4_SLOT_SIZE
            if any(b != 0xFF for b in flash[off : off + H4_SLOT_SIZE]):
                errors.append(f"flash.bin unused slot {slot} is not erased (0xFF)")
        # Slot 6 (0x0803b800): Properties<401> (16,252 B).
        slot6_off = 6 * H4_SLOT_SIZE
        props = flash[slot6_off : slot6_off + H4_PROPS_SIZE]
        magic, f_start, f_stop = struct.unpack_from("<III", props, 0)
        (pts,) = struct.unpack_from("<H", props, 26)
        (stored_csum,) = struct.unpack_from("<I", props, H4_PROPS_SIZE - 4)
        calc_csum = p_checksum(props[:-4])
        if magic != H4_PROPS_MAGIC:
            errors.append(f"flash slot 6 magic 0x{magic:08x} != 0x{H4_PROPS_MAGIC:08x}")
        if (f_start, f_stop, pts) != (SWEEP_START_HZ, SWEEP_STOP_HZ, SWEEP_POINTS):
            errors.append(
                f"flash slot 6 grid ({f_start}, {f_stop}, {pts}) != ({SWEEP_START_HZ}, {SWEEP_STOP_HZ}, {SWEEP_POINTS})"
            )
        if stored_csum != calc_csum:
            errors.append(f"flash slot 6 checksum 0x{stored_csum:08x} != P-CHECKSUM 0x{calc_csum:08x}")
        # Config page (0x0803f800): Config (116 B) with H4 DEFAULT_TOUCH_CONFIG.
        cfg_off = H4_CONFIG_ADDR - H4_FLASH_START
        cfg = flash[cfg_off : cfg_off + H4_CONFIG_SIZE]
        c_magic, _hthr, if_freq = struct.unpack_from("<IIi", cfg, 0)
        touch_cal = struct.unpack_from("<hhhh", cfg, 12)
        brightness = cfg[29]
        (c_stored,) = struct.unpack_from("<I", cfg, H4_CONFIG_SIZE - 4)
        c_calc = p_checksum(cfg[:-4])
        if c_magic != H4_CONFIG_MAGIC:
            errors.append(f"flash config magic 0x{c_magic:08x} != 0x{H4_CONFIG_MAGIC:08x}")
        if if_freq != 12_000:
            errors.append(f"flash config if_frequency {if_freq} != 12000")
        if touch_cal != H4_TOUCH_CAL:
            errors.append(f"flash config touch_calibration {touch_cal} != H4 {H4_TOUCH_CAL}")
        if brightness != H4_DEFAULT_BRIGHTNESS:
            errors.append(f"flash config brightness {brightness} != {H4_DEFAULT_BRIGHTNESS}")
        if c_stored != c_calc:
            errors.append(f"flash config checksum 0x{c_stored:08x} != P-CHECKSUM 0x{c_calc:08x}")

        # Reconcile runner's successful expect-flash receipts in events.log with final flash.bin records.
        want_receipts = [
            ("slot 6", H4_FLASH_START + slot6_off, H4_PROPS_SIZE, H4_PROPS_MAGIC, stored_csum, calc_csum),
            ("config", H4_CONFIG_ADDR, H4_CONFIG_SIZE, H4_CONFIG_MAGIC, c_stored, c_calc),
        ]
        if len(flash_receipts) != len(want_receipts):
            errors.append(
                f"events.log expect-flash record receipts count {len(flash_receipts)} != expected {len(want_receipts)}"
            )
        else:
            for (r_label, w_addr, w_size, w_magic, f_stored, f_calc), (r_addr, r_size, r_magic, r_csum) in zip(
                want_receipts, flash_receipts
            ):
                if (r_addr, r_size, r_magic) != (w_addr, w_size, w_magic):
                    errors.append(
                        f"events.log {r_label} expect-flash receipt metadata "
                        f"(at=0x{r_addr:08x}, size={r_size}, magic=0x{r_magic:08x}) != "
                        f"(at=0x{w_addr:08x}, size={w_size}, magic=0x{w_magic:08x})"
                    )
                elif r_csum != f_stored or r_csum != f_calc:
                    errors.append(
                        f"events.log {r_label} receipt checksum 0x{r_csum:08x} contradicts "
                        f"final flash.bin (stored=0x{f_stored:08x}, P-CHECKSUM=0x{f_calc:08x})"
                    )
            stats["flash_receipts_reconciled"] = {
                "slot6": f"0x{stored_csum:08x}",
                "config": f"0x{c_stored:08x}",
            }

    return errors, stats


def rehash_bundle(bundle: Path) -> None:
    lines = []
    for p in sorted(bundle.iterdir(), key=lambda x: x.name):
        if p.is_file() and p.name not in ("SHA256SUMS", "manifest.json"):
            digest = hashlib.sha256(p.read_bytes()).hexdigest()
            lines.append(f"{digest}  {p.name}\n")
    (bundle / "SHA256SUMS").write_text("".join(lines), "utf-8")


def run_self_check(bundle: Path, scenario_path: Path, host_sim_bin: Path, work_dir: Path) -> None:
    shutil.rmtree(work_dir, ignore_errors=True)
    work_dir.mkdir(parents=True, exist_ok=True)

    # 1. Baseline F303 bundle must pass cleanly.
    base_errs, _ = verify_bundle(bundle, scenario_path, host_sim_bin)
    if base_errs:
        raise SystemExit(f"verify_f303 self-check: baseline F303 bundle failed: {base_errs}")

    # 2. Live F072-board substitution control: same S0_h4 directives on `board F072`.
    scn_text = scenario_path.read_text("utf-8")
    f072_scn = work_dir / "S0_h4_on_F072.scn"
    f072_text = scn_text.replace("board F303\n", "board F072\n", 1)
    assert f072_text != scn_text, "S0_h4.scn missing 'board F303'"
    f072_scn.write_text(f072_text, "utf-8")
    f072_dir = work_dir / "f072_ctrl_out"
    proc = subprocess.run(
        [resolve_exec_path(host_sim_bin), "run", "--spi-timing", "zero-tick", str(f072_scn), str(f072_dir)],
        capture_output=True,
        text=True,
    )
    if proc.returncode != 1:
        raise SystemExit(
            f"F072 substitution control expected exit 1, got {proc.returncode}\n{proc.stderr}"
        )
    f072_ev = (f072_dir / "events.log").read_text("utf-8")
    f072_console = (f072_dir / "console.bin").read_bytes()
    for needle in (
        "0 board F072",
        'expect-reply -> FAIL got "10000000 12000000 101\\r\\n"',
        "expect-magnitude scan -> FAIL",
        "expect-magnitude data -> FAIL 101 rows, expected 401",
        'expect-reply -> FAIL got "usage: save 0..4\\r\\n"',
        "expect-flash record at=0x0803b800 size=16252 magic=0x434f4e54 -> FAIL outside save area",
        "expect-flash record at=0x0803f800 size=116 magic=0x434f4e56 -> FAIL outside save area",
    ):
        if needle not in f072_ev:
            raise SystemExit(f"F072 substitution control missing expected rejection {needle!r} in:\n{f072_ev}")
    if b"sweep points exceeds range 101\r\n" not in f072_console:
        raise SystemExit("F072 substitution control console missing 'sweep points exceeds range 101'")
    if len((f072_dir / "main.rgb565").read_bytes()) != 320 * 240 * 2:
        raise SystemExit("F072 substitution control main.rgb565 was not 320x240")
    if len((f072_dir / "flash.bin").read_bytes()) != 32_768:
        raise SystemExit("F072 substitution control flash.bin was not 32768 B")
    # Independent verifier must also reject the F072 bundle.
    f072_errs, _ = verify_bundle(f072_dir, f072_scn, host_sim_bin)
    if len(f072_errs) < 5:
        raise SystemExit(f"F072 substitution bundle produced too few verifier errors: {f072_errs}")

    # 3. Live runner negative control: mutated S11 magnitude expectation on F303 fails with exit 1.
    bad_mag_scn = work_dir / "S0_h4_bad_mag.scn"
    bad_mag_scn.write_text(scn_text.replace("s11=0.5 ", "s11=0.6 ", 1), "utf-8")
    bad_mag_dir = work_dir / "bad_mag_out"
    p_mag = subprocess.run(
        [resolve_exec_path(host_sim_bin), "run", "--spi-timing", "zero-tick", str(bad_mag_scn), str(bad_mag_dir)],
        capture_output=True,
        text=True,
    )
    if p_mag.returncode != 1:
        raise SystemExit(f"bad-magnitude F303 control expected exit 1, got {p_mag.returncode}")

    # 4. Mutation controls against verify_f303.py itself (all properly re-hashed).
    def check_mutant(name: str, mutate_fn, expected_needle: str) -> None:
        mdir = work_dir / f"mut_{name}"
        shutil.copytree(bundle, mdir)
        mutate_fn(mdir)
        rehash_bundle(mdir)
        errs, _ = verify_bundle(mdir, scenario_path, host_sim_bin)
        if not errs or not any(expected_needle in e for e in errs):
            raise SystemExit(
                f"verify_f303 mutant {name!r} failed to trigger {expected_needle!r}; got {errs}"
            )

    def mut_f072_frame(d: Path) -> None:
        (d / "main.rgb565").write_bytes((d / "main.rgb565").read_bytes()[: 320 * 240 * 2])

    def mut_f072_touch_cal(d: Path) -> None:
        fb = bytearray((d / "flash.bin").read_bytes())
        cfg_off = H4_CONFIG_ADDR - H4_FLASH_START
        # Replace H4 touch cal (380,665,3600,3450) with F072 (530,795,3460,3350), re-seal checksum,
        # and update events.log receipt so only the touch_calibration contract check rejects it.
        struct.pack_into("<hhhh", fb, cfg_off + 12, 530, 795, 3460, 3350)
        new_csum = p_checksum(bytes(fb[cfg_off : cfg_off + H4_CONFIG_SIZE - 4]))
        struct.pack_into("<I", fb, cfg_off + H4_CONFIG_SIZE - 4, new_csum)
        (d / "flash.bin").write_bytes(bytes(fb))
        ev = (d / "events.log").read_text("utf-8")
        ev2, n = re.subn(
            r"(expect-flash record at=0x0803f800[^\n]+checksum )0x[0-9a-f]{8}",
            rf"\g<1>0x{new_csum:08x}",
            ev,
            count=1,
        )
        assert n == 1
        (d / "events.log").write_text(ev2, "utf-8")

    def mut_scan_phase_flip(d: Path) -> None:
        # Flip the imaginary sign on row 0 (10000000 Hz) while keeping |S11| == 0.5 unchanged!
        c = (d / "console.bin").read_bytes()
        m = re.search(rb"(10000000 -?\d+\.\d+ )(-?)(\d+\.\d+)", c)
        assert m, "failed to locate first scan row"
        flipped = b"" if m.group(2) == b"-" else b"-"
        c2 = c[: m.start(2)] + flipped + c[m.end(2) :]
        (d / "console.bin").write_bytes(c2)

    def mut_f072_info(d: Path) -> None:
        c = (d / "console.bin").read_bytes()
        c2 = c.replace(b"Board: NanoVNA-H 4", b"Board: NanoVNA-H  ", 1)
        assert c2 != c
        (d / "console.bin").write_bytes(c2)

    def mut_missing_last_ramrd(d: Path) -> None:
        txt = (d / "lcd.trace").read_text("utf-8")
        txt2, n = re.subn(
            r"^\d+ 2E x=0\.\.479 y=319\.\.319 px=480 crc=[0-9a-f]{8}\n",
            "",
            txt,
            count=1,
            flags=re.M,
        )
        assert n == 1
        (d / "lcd.trace").write_text(txt2, "utf-8")

    def mut_ramrd_row_order_swap(d: Path) -> None:
        lines = (d / "lcd.trace").read_text("utf-8").splitlines(keepends=True)
        i0 = next(i for i, l in enumerate(lines) if " 2E x=0..479 y=0..0 px=480 " in l)
        i1 = next(i for i, l in enumerate(lines) if " 2E x=0..479 y=1..1 px=480 " in l)
        lines[i0], lines[i1] = lines[i1], lines[i0]
        (d / "lcd.trace").write_text("".join(lines), "utf-8")

    def mut_ramrd_crc_mismatch(d: Path) -> None:
        txt = (d / "lcd.trace").read_text("utf-8")
        m = re.search(r"(\d+ 2E x=0\.\.479 y=0\.\.0 px=480 crc=)([0-9a-f]{8})", txt)
        assert m
        bad_crc = f"{int(m.group(2), 16) ^ 1:08x}"
        txt2 = txt[: m.start(2)] + bad_crc + txt[m.end(2) :]
        (d / "lcd.trace").write_text(txt2, "utf-8")

    def mut_slot6_receipt_mismatch(d: Path) -> None:
        ev = (d / "events.log").read_text("utf-8")
        ev2, n = re.subn(
            r"(expect-flash record at=0x0803b800[^\n]+checksum )0x[0-9a-f]{8}",
            r"\g<1>0x00000000",
            ev,
            count=1,
        )
        assert n == 1
        (d / "events.log").write_text(ev2, "utf-8")

    def mut_config_receipt_mismatch(d: Path) -> None:
        ev = (d / "events.log").read_text("utf-8")
        ev2, n = re.subn(
            r"(expect-flash record at=0x0803f800[^\n]+checksum )0x[0-9a-f]{8}",
            r"\g<1>0x00000000",
            ev,
            count=1,
        )
        assert n == 1
        (d / "events.log").write_text(ev2, "utf-8")

    def mut_missing_flash_receipt(d: Path) -> None:
        ev = (d / "events.log").read_text("utf-8")
        ev2, n = re.subn(
            r"^\d+ expect-flash record at=0x0803b800[^\n]+\n",
            "",
            ev,
            count=1,
            flags=re.M,
        )
        assert n == 1
        (d / "events.log").write_text(ev2, "utf-8")

    check_mutant("f072_frame_size", mut_f072_frame, "main.rgb565 size")
    check_mutant("f072_touch_cal", mut_f072_touch_cal, "touch_calibration")
    check_mutant("scan_phase_flip", mut_scan_phase_flip, "complex error")
    check_mutant("f072_info", mut_f072_info, "info reply does not match pinned C H4 contract")
    check_mutant("missing_last_ramrd", mut_missing_last_ramrd, "RAMRD count mismatch")
    check_mutant("ramrd_row_order_swap", mut_ramrd_row_order_swap, "RAMRD row 0 geometry/order mismatch")
    check_mutant("ramrd_crc_mismatch", mut_ramrd_crc_mismatch, "RAMRD row 0 CRC")
    check_mutant("slot6_receipt_mismatch", mut_slot6_receipt_mismatch, "slot 6 receipt checksum")
    check_mutant("config_receipt_mismatch", mut_config_receipt_mismatch, "config receipt checksum")
    check_mutant("missing_flash_receipt", mut_missing_flash_receipt, "expect-flash record receipts count")

    print(
        "verify_f303 self-check: PASS (baseline F303 + live F072 substitution rejection "
        "+ bad-mag F303 control + 10/10 re-hashed verifier mutation controls)"
    )


def _unescape_scenario_bytes(raw: str, lineno: int) -> bytes:
    """Decode a nanovna-scenario 1 quoted string body (matching src/scenario.rs)."""
    out = bytearray()
    i = 0
    n = len(raw)
    while i < n:
        ch = raw[i]
        if ch != "\\":
            b = ord(ch)
            if b < 0x20 or b > 0x7E:
                raise ValueError(f"line {lineno}: invalid raw byte 0x{b:02x} in quoted string")
            out.append(b)
            i += 1
            continue
        i += 1
        if i >= n:
            raise ValueError(f"line {lineno}: trailing backslash in quoted string")
        esc = raw[i]
        if esc == "r":
            out.append(0x0D)
            i += 1
        elif esc == "n":
            out.append(0x0A)
            i += 1
        elif esc == "t":
            out.append(0x09)
            i += 1
        elif esc == "\\":
            out.append(0x5C)
            i += 1
        elif esc == '"':
            out.append(0x22)
            i += 1
        elif esc == "x":
            if i + 2 >= n:
                raise ValueError(f"line {lineno}: short \\xHH escape")
            out.append(int(raw[i + 1 : i + 3], 16))
            i += 3
        else:
            raise ValueError(f"line {lineno}: unknown escape \\{esc}")
    return bytes(out)


def parse_scenario_via_runner(
    host_sim_bin: Path,
    scenario_path: Path,
) -> dict[str, object]:
    """Parse and validate a scenario file using the exact nanovna-host-sim runner grammar."""
    proc = subprocess.run(
        [resolve_exec_path(host_sim_bin), "parse-scenario", "--json", str(scenario_path)],
        capture_output=True,
        text=True,
    )
    if proc.returncode != 0:
        detail = (proc.stderr or proc.stdout).strip()
        raise ValueError(f"runner parse-scenario rejected {scenario_path.name} (exit {proc.returncode}): {detail}")
    try:
        parsed = json.loads(proc.stdout)
    except json.JSONDecodeError as exc:
        raise ValueError(f"runner parse-scenario returned invalid JSON: {exc}") from exc

    sends: list[bytes] = []
    frames: list[str] = []
    expect_replies: list[tuple[int, bytes, bytes]] = []
    expect_captures: list[int] = []
    expect_flash_records: list[tuple[int, bytes, int, int, int]] = []
    expect_flash_erased: list[tuple[int, bytes, int, int]] = []
    assertion_order: list[tuple[str, int, bytes]] = []
    pause_wait_line: int | None = None
    flash_record_lines: list[int] = []
    waited_after_send = False

    for d in parsed.get("directives", []):
        kind = d.get("kind")
        lineno = d.get("line")
        if kind == "send":
            sends.append(bytes.fromhex(d["bytes_hex"]))
            waited_after_send = False
        elif kind == "run-until-console-wait":
            if sends:
                if not waited_after_send and sends[-1] == b"pause\r" and pause_wait_line is None:
                    pause_wait_line = int(lineno)
                waited_after_send = True
        elif kind == "frame":
            frames.append(d["name"])
        elif kind == "expect-reply":
            if not sends or not waited_after_send:
                raise ValueError(f"{scenario_path.name}:{lineno}: expect-reply without preceding send + console-wait")
            expect_replies.append((len(sends) - 1, sends[-1], bytes.fromhex(d["bytes_hex"])))
            assertion_order.append(("expect-reply", len(sends) - 1, sends[-1]))
        elif kind == "expect-capture":
            if not sends or not waited_after_send:
                raise ValueError(f"{scenario_path.name}:{lineno}: expect-capture without preceding send + console-wait")
            expect_captures.append(len(sends) - 1)
            assertion_order.append(("expect-capture", len(sends) - 1, sends[-1]))
        elif kind == "expect-flash-record":
            if not sends or not waited_after_send:
                raise ValueError(
                    f"{scenario_path.name}:{lineno}: expect-flash record without preceding send + console-wait"
                )
            expect_flash_records.append(
                (len(sends) - 1, sends[-1], int(d["at"]), int(d["size"]), int(d["magic"]))
            )
            flash_record_lines.append(int(lineno))
            assertion_order.append(("expect-flash", len(sends) - 1, sends[-1]))
        elif kind == "expect-flash-erased":
            if not sends or not waited_after_send:
                raise ValueError(
                    f"{scenario_path.name}:{lineno}: expect-flash erased without preceding send + console-wait"
                )
            expect_flash_erased.append((len(sends) - 1, sends[-1], int(d["at"]), int(d["size"])))
            assertion_order.append(("expect-flash-erased", len(sends) - 1, sends[-1]))
        elif kind == "run-for":
            pass
        else:
            raise ValueError(f"{scenario_path.name}:{lineno}: unexpected directive kind {kind!r} for S0_h4_rle8")

    return {
        "scenario": parsed.get("scenario"),
        "board": parsed.get("board"),
        "refl": parsed.get("refl"),
        "trans": parsed.get("trans"),
        "sends": sends,
        "frames": frames,
        "expect_replies": expect_replies,
        "expect_captures": expect_captures,
        "expect_flash_records": expect_flash_records,
        "expect_flash_erased": expect_flash_erased,
        "assertion_order": assertion_order,
        "pause_wait_line": pause_wait_line,
        "flash_record_lines": flash_record_lines,
    }


def verify_rle8_bundle(
    bundle: Path,
    scenario_path: Path,
    host_sim_bin: Path,
    expected_spi_timing: str | None = None,
) -> tuple[list[str], dict[str, object]]:
    """Verify an `S0_h4_rle8.scn` host-sim bundle against the independent H4 RLE8 contract."""
    errors: list[str] = []
    stats: dict[str, object] = {}

    verify_sha256sums(bundle, errors)

    man_path = bundle / "manifest.json"
    if not man_path.is_file():
        errors.append("missing manifest.json")
        return errors, stats
    man = json.loads(man_path.read_text("utf-8"))
    scn_sha = hashlib.sha256(scenario_path.read_bytes()).hexdigest()
    if man.get("schema") != "nanovna-host-sim/1":
        errors.append(f"manifest schema {man.get('schema')!r} != 'nanovna-host-sim/1'")
    if man.get("board") != "F303":
        errors.append(f"manifest board {man.get('board')!r} != 'F303'")
    if type(man.get("exit_status")) is not int or man.get("exit_status") != 0:
        errors.append(f"manifest exit_status {man.get('exit_status')!r} != 0")
    if man.get("scenario_sha256") != scn_sha:
        errors.append(f"manifest scenario_sha256 {man.get('scenario_sha256')!r} != {scn_sha}")
    if expected_spi_timing is not None and man.get("spi_timing") != expected_spi_timing:
        errors.append(f"manifest spi_timing {man.get('spi_timing')!r} != {expected_spi_timing!r}")

    try:
        scn = parse_scenario_via_runner(host_sim_bin, scenario_path)
    except ValueError as exc:
        errors.append(f"scenario parse error: {exc}")
        return errors, stats

    if scn["board"] != "F303":
        errors.append(f"scenario board {scn['board']!r} != 'F303'")
    if scn["scenario"] != "S0_h4_rle8":
        errors.append(f"scenario name {scn['scenario']!r} != 'S0_h4_rle8'")
    if scn["refl"] != REFL_MAG or scn["trans"] != TRANS_MAG:
        errors.append(f"scenario dut tone ({scn['refl']}, {scn['trans']}) != ({REFL_MAG}, {TRANS_MAG})")
    if scn["frames"] != ["default", "unmapped", "custom"]:
        errors.append(f"scenario frames {scn['frames']!r} != ['default', 'unmapped', 'custom']")

    scn_sends: list[bytes] = scn["sends"]  # type: ignore[assignment]
    scn_expect_replies: list[tuple[int, bytes, bytes]] = scn["expect_replies"]  # type: ignore[assignment]
    scn_expect_captures: list[int] = scn["expect_captures"]  # type: ignore[assignment]
    scn_expect_flash_records: list[tuple[int, bytes, int, int, int]] = scn["expect_flash_records"]  # type: ignore[assignment]
    scn_expect_flash_erased: list[tuple[int, bytes, int, int]] = scn["expect_flash_erased"]  # type: ignore[assignment]
    scn_assertion_order: list[tuple[str, int, bytes]] = scn["assertion_order"]  # type: ignore[assignment]

    want_sends = [c + b"\r" for c in S0_H4_RLE8_COMMANDS]
    if scn_sends != want_sends:
        errors.append(f"scenario send sequence does not match S0_h4_rle8 contract: got {scn_sends!r}")
    if scn_expect_captures != [2]:
        errors.append(f"scenario expect-capture associations {scn_expect_captures!r} != [2]")
    required_expect_replies = [
        (5, b"pause\r", b""),
        (6, b"color 0 0x081018\r", b""),
        (7, b"color 6 0x808080\r", b""),
        (8, b"color 27 0xabcdef\r", b""),
        (12, b"saveconfig\r", b"Config saved\r\n"),
    ]
    for req_item in required_expect_replies:
        if req_item not in scn_expect_replies:
            errors.append(
                f"scenario missing required expect-reply for cmd[{req_item[0]}] {req_item[1]!r} -> {req_item[2]!r}"
            )
    required_expect_flash = [(12, b"saveconfig\r", H4_CONFIG_ADDR, H4_CONFIG_SIZE, H4_CONFIG_MAGIC)]
    if scn_expect_flash_records != required_expect_flash:
        errors.append(
            f"scenario expect-flash records {scn_expect_flash_records!r} != required {required_expect_flash!r}"
        )
    if scn_expect_flash_erased:
        errors.append(f"scenario contains unexpected expect-flash erased directives: {scn_expect_flash_erased!r}")

    ev_lines = (bundle / "events.log").read_text("utf-8").splitlines()
    if not any(l == "0 board F303" for l in ev_lines):
        errors.append("events.log missing '0 board F303'")
    observed_flash_receipts: list[tuple[int, bytes, int, int, int, int]] = []
    ev_sends: list[bytes] = []
    observed_reply_receipts: list[tuple[int, bytes, int]] = []
    observed_capture_receipts: list[tuple[int, bytes, int]] = []
    observed_assertion_order: list[tuple[str, int, bytes]] = []
    cur_send_idx = -1
    saw_wait_after_send = False
    for idx, line in enumerate(ev_lines, 1):
        if not re.match(r"^\d+ ", line):
            errors.append(f"events.log:{idx}: missing numeric tick prefix")
        if " FAIL " in line or line.endswith(" FAIL") or "-> FAIL" in line:
            errors.append(f"events.log:{idx}: failure recorded: {line}")
        body = line.partition(" ")[2]
        if body.startswith("send "):
            sm = SEND_EVENT_RE.fullmatch(line)
            if not sm:
                errors.append(f"events.log:{idx}: malformed send event: {line}")
            else:
                try:
                    sent_bytes = _unescape_scenario_bytes(sm.group(1), idx)
                except ValueError as exc:
                    errors.append(f"events.log:{idx}: invalid send escape: {exc}")
                else:
                    if len(sent_bytes) != int(sm.group(2)):
                        errors.append(
                            f"events.log:{idx}: send byte count {sm.group(2)} != len({sent_bytes!r})={len(sent_bytes)}"
                        )
                    ev_sends.append(sent_bytes)
                    cur_send_idx = len(ev_sends) - 1
                    saw_wait_after_send = False
        elif CONSOLE_WAIT_EVENT_RE.fullmatch(line):
            if cur_send_idx >= 0:
                saw_wait_after_send = True
        elif body.startswith("expect-flash"):
            fm = FLASH_RECEIPT_RE.fullmatch(line)
            if not fm:
                errors.append(f"events.log:{idx}: malformed expect-flash receipt: {line}")
            elif cur_send_idx < 0 or not saw_wait_after_send:
                errors.append(f"events.log:{idx}: expect-flash receipt not preceded by send + console-wait: {line}")
            else:
                observed_flash_receipts.append(
                    (
                        cur_send_idx,
                        ev_sends[cur_send_idx],
                        int(fm.group(1), 16),
                        int(fm.group(2), 10),
                        int(fm.group(3), 16),
                        int(fm.group(4), 16),
                    )
                )
                observed_assertion_order.append(("expect-flash", cur_send_idx, ev_sends[cur_send_idx]))
        elif body.startswith("expect-reply"):
            rm = EXPECT_REPLY_RECEIPT_RE.fullmatch(line)
            if not rm:
                errors.append(f"events.log:{idx}: malformed expect-reply receipt: {line}")
            elif cur_send_idx < 0 or not saw_wait_after_send:
                errors.append(f"events.log:{idx}: expect-reply receipt not preceded by send + console-wait: {line}")
            else:
                observed_reply_receipts.append((cur_send_idx, ev_sends[cur_send_idx], int(rm.group(1))))
                observed_assertion_order.append(("expect-reply", cur_send_idx, ev_sends[cur_send_idx]))
        elif body.startswith("expect-capture"):
            cm = EXPECT_CAPTURE_RECEIPT_RE.fullmatch(line)
            if not cm:
                errors.append(f"events.log:{idx}: malformed expect-capture receipt: {line}")
            elif cur_send_idx < 0 or not saw_wait_after_send:
                errors.append(f"events.log:{idx}: expect-capture receipt not preceded by send + console-wait: {line}")
            else:
                observed_capture_receipts.append((cur_send_idx, ev_sends[cur_send_idx], int(cm.group(1))))
                observed_assertion_order.append(("expect-capture", cur_send_idx, ev_sends[cur_send_idx]))

    if ev_sends != scn_sends:
        errors.append(f"events.log send sequence mismatch: got {len(ev_sends)} sends, expected {len(scn_sends)}")
    want_capture_receipts = [(cidx, scn_sends[cidx], H4_FRAME_BYTES) for cidx in scn_expect_captures if cidx < len(scn_sends)]
    if observed_capture_receipts != want_capture_receipts:
        errors.append(
            f"events.log expect-capture receipts mismatch: got {observed_capture_receipts!r}, "
            f"expected {want_capture_receipts!r}"
        )
    want_reply_receipts = [(cidx, send_b, len(exp_b)) for cidx, send_b, exp_b in scn_expect_replies]
    if observed_reply_receipts != want_reply_receipts:
        first_diff = next(
            (i for i, (g, w) in enumerate(zip(observed_reply_receipts, want_reply_receipts)) if g != w),
            min(len(observed_reply_receipts), len(want_reply_receipts)),
        )
        got_item = observed_reply_receipts[first_diff] if first_diff < len(observed_reply_receipts) else None
        want_item = want_reply_receipts[first_diff] if first_diff < len(want_reply_receipts) else None
        errors.append(
            f"events.log expect-reply receipts mismatch at receipt#{first_diff} "
            f"(got {len(observed_reply_receipts)}, expected {len(want_reply_receipts)}): "
            f"got={got_item!r}, expected={want_item!r}"
        )
    if observed_assertion_order != scn_assertion_order:
        first_diff = next(
            (i for i, (g, w) in enumerate(zip(observed_assertion_order, scn_assertion_order)) if g != w),
            min(len(observed_assertion_order), len(scn_assertion_order)),
        )
        got_item = observed_assertion_order[first_diff] if first_diff < len(observed_assertion_order) else None
        want_item = scn_assertion_order[first_diff] if first_diff < len(scn_assertion_order) else None
        errors.append(
            f"events.log assertion receipt order mismatch at assertion#{first_diff} "
            f"(got {len(observed_assertion_order)}, expected {len(scn_assertion_order)}): "
            f"got={got_item!r}, expected={want_item!r}"
        )
    stats["expect_reply_receipts_verified"] = len(observed_reply_receipts)
    stats["expect_flash_receipts_verified"] = len(observed_flash_receipts)

    frames: dict[str, bytes] = {}
    for fname in ("default", "unmapped", "custom"):
        rgb = (bundle / f"{fname}.rgb565").read_bytes()
        ppm = (bundle / f"{fname}.ppm").read_bytes()
        frames[fname] = rgb
        if len(rgb) != H4_FRAME_BYTES:
            errors.append(f"{fname}.rgb565 size {len(rgb)} != {H4_FRAME_BYTES}")
        elif not rgb565_matches_ppm(rgb, ppm, H4_WIDTH, H4_HEIGHT):
            errors.append(f"{fname}.ppm does not match {fname}.rgb565 (480x320)")
    if len(frames["default"]) == H4_FRAME_BYTES and frames["default"] != frames["unmapped"]:
        errors.append("unmapped.rgb565 unexpectedly changed before redraw")
    if len(frames["custom"]) == H4_FRAME_BYTES and frames["custom"] == frames["unmapped"]:
        errors.append("custom.rgb565 did not redraw after custom color change")

    # Verify lcd.trace: 5 * 320 ordered single-row RAMRD windows CRC-matched to their frames.
    lcd_lines = (bundle / "lcd.trace").read_text("utf-8").splitlines()
    ramrd_windows: list[tuple[int, int, int, int, int, int]] = []
    for line in lcd_lines:
        if not line or line.startswith("#"):
            continue
        parts = line.split(None, 1)
        if len(parts) != 2 or not parts[0].isdigit():
            errors.append(f"lcd.trace malformed line: {line!r}")
            break
        body = parts[1]
        if body.startswith("36 ") and body != "36 28":
            errors.append(f"lcd.trace unexpected MADCTL: {body!r}")
        elif body == "2E" or body.startswith("2E "):
            rm = RAMRD_RE.fullmatch(body)
            if not rm:
                errors.append(f"lcd.trace malformed RAMRD line: {body!r}")
            else:
                ramrd_windows.append(
                    (int(rm.group(1)), int(rm.group(2)), int(rm.group(3)),
                     int(rm.group(4)), int(rm.group(5)), int(rm.group(6), 16))
                )
    expected_frame_seq = ["default", "default", "default", "unmapped", "custom"]
    want_ramrd = len(expected_frame_seq) * H4_HEIGHT
    if len(ramrd_windows) != want_ramrd:
        errors.append(f"lcd.trace RAMRD count mismatch: expected {want_ramrd} ordered rows, got {len(ramrd_windows)}")
    elif all(len(frames[k]) == H4_FRAME_BYTES for k in ("default", "unmapped", "custom")):
        row_stride = H4_WIDTH * 2
        verified_rows = 0
        for cap_idx, fname in enumerate(expected_frame_seq):
            fb = frames[fname]
            for row_idx in range(H4_HEIGHT):
                x0, x1, y0, y1, px, crc = ramrd_windows[cap_idx * H4_HEIGHT + row_idx]
                if (x0, x1, y0, y1, px) != (0, H4_WIDTH - 1, row_idx, row_idx, H4_WIDTH):
                    errors.append(
                        f"lcd.trace capture#{cap_idx} RAMRD row {row_idx} geometry/order mismatch: "
                        f"got x={x0}..{x1} y={y0}..{y1} px={px}"
                    )
                    break
                want_crc = zlib.crc32(fb[row_idx * row_stride : (row_idx + 1) * row_stride]) & 0xFFFFFFFF
                if crc != want_crc:
                    errors.append(
                        f"lcd.trace capture#{cap_idx} ({fname}) RAMRD row {row_idx} CRC 0x{crc:08x} != 0x{want_crc:08x}"
                    )
                    break
                verified_rows += 1
            if errors:
                break
        stats["lcd_ramrd_verified_rows"] = verified_rows

    # Verify flash.bin effective Config.palette and checksum receipt.
    flash = (bundle / "flash.bin").read_bytes()
    flash_pal_bytes: bytes | None = None
    if len(flash) != H4_FLASH_SIZE:
        errors.append(f"flash.bin size {len(flash)} != {H4_FLASH_SIZE}")
    else:
        cfg_off = H4_CONFIG_ADDR - H4_FLASH_START
        cfg = flash[cfg_off : cfg_off + H4_CONFIG_SIZE]
        (c_magic,) = struct.unpack_from("<I", cfg, 0)
        (c_stored,) = struct.unpack_from("<I", cfg, H4_CONFIG_SIZE - 4)
        c_calc = p_checksum(cfg[:-4])
        flash_pal_bytes = cfg[H4_CONFIG_PALETTE_OFFSET : H4_CONFIG_PALETTE_OFFSET + RLE8_PALETTE_BYTES]
        if c_magic != H4_CONFIG_MAGIC:
            errors.append(f"flash config magic 0x{c_magic:08x} != 0x{H4_CONFIG_MAGIC:08x}")
        if c_stored != c_calc:
            errors.append(f"flash config checksum 0x{c_stored:08x} != P-CHECKSUM 0x{c_calc:08x}")
        if flash_pal_bytes != H4_CUSTOM_PALETTE_BYTES:
            errors.append("flash config palette bytes != expected custom H4 palette")
        want_flash_receipts = [
            (cidx, send_b, at, sz, mag, c_stored)
            for cidx, send_b, at, sz, mag in scn_expect_flash_records
        ]
        if observed_flash_receipts != want_flash_receipts:
            first_diff = next(
                (i for i, (g, w) in enumerate(zip(observed_flash_receipts, want_flash_receipts)) if g != w),
                min(len(observed_flash_receipts), len(want_flash_receipts)),
            )
            got_item = observed_flash_receipts[first_diff] if first_diff < len(observed_flash_receipts) else None
            want_item = want_flash_receipts[first_diff] if first_diff < len(want_flash_receipts) else None
            errors.append(
                f"events.log expect-flash receipts mismatch at receipt#{first_diff} "
                f"(got {len(observed_flash_receipts)}, expected {len(want_flash_receipts)}): "
                f"got={got_item!r}, expected={want_item!r}"
            )
        stats["config_checksum"] = f"0x{c_stored:08x}"

    # Verify wire-framed console replies (raw capture + 4 compressed captures + color dump).
    console_raw = (bundle / "console.bin").read_bytes()
    replies = parse_console_replies_rle8(console_raw, S0_H4_RLE8_COMMANDS, H4_FRAME_BYTES, errors)
    if 2 in replies and replies[2] != frames["default"]:
        errors.append("raw capture reply != default.rgb565")
    if 3 in replies and 4 in replies and replies[3] != replies[4]:
        errors.append("capture rle reply differs from capture 1 reply on identical default frame")

    capture_specs = [
        (3, "default", frames["default"], H4_DEFAULT_PALETTE_BYTES, False),
        (9, "unmapped", frames["unmapped"], H4_CUSTOM_PALETTE_BYTES, True),
        (10, "custom", frames["custom"], H4_CUSTOM_PALETTE_BYTES, False),
    ]
    rle_stats: dict[str, object] = {}
    for cmd_idx, label, fb, want_pal_bytes, expect_unmapped in capture_specs:
        if cmd_idx not in replies or len(fb) != H4_FRAME_BYTES:
            continue
        parsed, _ = parse_rle8_stream(replies[cmd_idx], 0)
        if parsed["palette_bytes"] != want_pal_bytes:
            errors.append(f"{label} RLE8 palette bytes != expected effective palette")
        if label in ("unmapped", "custom") and flash_pal_bytes is not None and parsed["palette_bytes"] != flash_pal_bytes:
            errors.append(f"{label} RLE8 palette bytes != flash.bin Config.palette")
        want_rows, unmapped_px = frame_to_palette_indices(fb, parsed["palette_u16"])
        if expect_unmapped and unmapped_px == 0:
            errors.append(f"{label} framebuffer unexpectedly has 0 off-palette pixels")
        if not expect_unmapped and unmapped_px != 0:
            errors.append(f"{label} framebuffer unexpectedly has {unmapped_px} off-palette pixels")
        for y, (got_row, want_row) in enumerate(zip(parsed["row_indices"], want_rows)):
            if got_row != want_row:
                x = next(i for i, (a, b) in enumerate(zip(got_row, want_row)) if a != b)
                errors.append(
                    f"{label} RLE8 decoded palette index mismatch at row {y} col {x}: got {got_row[x]}, want {want_row[x]}"
                )
                break
        if not expect_unmapped and decode_rle8_to_rgb565(parsed) != fb:
            errors.append(f"{label} RLE8 lossless RGB565 decode != {label}.rgb565")
        used = sorted({b for row in parsed["row_indices"] for b in row})
        if label == "custom" and 6 in used:
            errors.append("custom colliding palette unexpectedly emitted index 6 instead of first-match index 2")
        rle_stats[label] = {
            "bytes": len(replies[cmd_idx]),
            "unmapped_pixels": unmapped_px,
            "used_indices": used,
            "lit_packets": parsed["lit_packets"],
            "rle_packets": parsed["rle_packets"],
        }
    stats["rle8"] = rle_stats

    # Reconcile every scenario-declared expect-reply against console.bin (including empty pause/color-set & saveconfig).
    for cmd_idx, send_raw, exp_reply in scn_expect_replies:
        if cmd_idx not in replies:
            errors.append(
                f"console.bin missing reply for scenario expect-reply cmd[{cmd_idx}] {send_raw!r}"
            )
        elif replies[cmd_idx] != exp_reply:
            errors.append(
                f"console.bin cmd[{cmd_idx}] {send_raw!r} reply {replies[cmd_idx]!r} != "
                f"scenario expect-reply {exp_reply!r}"
            )
    stats["expect_replies_verified"] = len(scn_expect_replies)

    if 11 not in replies:
        errors.append("console.bin missing color command reply")
    else:
        want_color_lines = [b"usage: color {id} {rgb24}"] + [
            f" {i:2d}: 0x{c_hexrgb(c):06X}".encode("ascii") for i, c in enumerate(H4_CUSTOM_PALETTE)
        ]
        want_color = b"\r\n".join(want_color_lines) + b"\r\n"
        if replies[11] != want_color:
            errors.append("color command reply does not match expected custom 32-entry RGB24 palette")
    return errors, stats


def run_rle8_self_check(bundle: Path, scenario_path: Path, host_sim_bin: Path, work_dir: Path) -> None:
    shutil.rmtree(work_dir, ignore_errors=True)
    work_dir.mkdir(parents=True, exist_ok=True)

    base_errs, _ = verify_rle8_bundle(bundle, scenario_path, host_sim_bin)
    if base_errs:
        raise SystemExit(f"verify_f303 rle8 self-check: baseline bundle failed: {base_errs}")

    # Live F072 substitution control on S0_h4_rle8.scn.
    scn_text = scenario_path.read_text("utf-8")
    parsed_scn = parse_scenario_via_runner(host_sim_bin, scenario_path)
    f072_scn = work_dir / "S0_h4_rle8_on_F072.scn"
    f072_text = mutate_scenario_board_to_f072(scn_text)
    f072_scn.write_text(f072_text, "utf-8")
    f072_dir = work_dir / "f072_ctrl_out"
    proc = subprocess.run(
        [resolve_exec_path(host_sim_bin), "run", "--spi-timing", "zero-tick", str(f072_scn), str(f072_dir)],
        capture_output=True,
        text=True,
    )
    if proc.returncode != 1:
        raise SystemExit(f"RLE8 F072 substitution control expected exit 1, got {proc.returncode}")
    f072_errs, _ = verify_rle8_bundle(f072_dir, f072_scn, host_sim_bin)
    if len(f072_errs) < 4:
        raise SystemExit(f"RLE8 F072 substitution bundle produced too few verifier errors: {f072_errs}")

    # Re-hashed mutation controls targeting RLE8 framing, palette, PackBits indices, RAMRD, scenario, and receipts.
    def check_mut(name: str, fn, needle: str, *, custom_scn_fn=None) -> None:
        mdir = work_dir / f"mut_{name}"
        shutil.copytree(bundle, mdir)
        scn_to_use = scenario_path
        if custom_scn_fn is not None:
            scn_to_use = work_dir / f"scn_{name}.scn"
            scn_to_use.write_text(custom_scn_fn(scn_text), "utf-8")
            man_p = mdir / "manifest.json"
            man_obj = json.loads(man_p.read_text("utf-8"))
            man_obj["scenario_sha256"] = hashlib.sha256(scn_to_use.read_bytes()).hexdigest()
            man_p.write_text(json.dumps(man_obj, indent=2) + "\n", "utf-8")
        if fn is not None:
            fn(mdir)
        rehash_bundle(mdir)
        errs, _ = verify_rle8_bundle(mdir, scn_to_use, host_sim_bin)
        if not errs or not any(needle in e for e in errs):
            raise SystemExit(f"verify_f303 rle8 mutant {name!r} missed {needle!r}; got {errs}")

    def locate_capture_rle(raw: bytes, marker: bytes, occurrence: int = 0) -> int:
        pos = -1
        for _ in range(occurrence + 1):
            pos = raw.index(marker, pos + 1)
        return pos + len(marker)

    def mut_bad_magic(d: Path) -> None:
        raw = bytearray((d / "console.bin").read_bytes())
        off = locate_capture_rle(bytes(raw), b"ch> capture 1\r\n", 0)
        raw[off] ^= 1
        (d / "console.bin").write_bytes(bytes(raw))

    def mut_bad_pal_size(d: Path) -> None:
        raw = bytearray((d / "console.bin").read_bytes())
        off = locate_capture_rle(bytes(raw), b"ch> capture 1\r\n", 0)
        raw[off + 8] = 62
        (d / "console.bin").write_bytes(bytes(raw))

    def mut_pal_byte(d: Path) -> None:
        raw = bytearray((d / "console.bin").read_bytes())
        off = locate_capture_rle(bytes(raw), b"ch> capture 1\r\n", 0)
        raw[off + 10 + 12] ^= 0xFF
        (d / "console.bin").write_bytes(bytes(raw))

    def mut_capture_rle_diff(d: Path) -> None:
        raw = bytearray((d / "console.bin").read_bytes())
        off = locate_capture_rle(bytes(raw), b"ch> capture rle\r\n", 0)
        raw[off + 10 + 54] ^= 1
        (d / "console.bin").write_bytes(bytes(raw))

    def mut_row_len_corrupt(d: Path) -> None:
        raw = bytearray((d / "console.bin").read_bytes())
        off = locate_capture_rle(bytes(raw), b"ch> capture 1\r\n", 0)
        (rlen,) = struct.unpack_from("<H", raw, off + 74)
        struct.pack_into("<H", raw, off + 74, rlen + 1)
        (d / "console.bin").write_bytes(bytes(raw))

    def mut_packbits_idx(d: Path) -> None:
        raw = bytearray((d / "console.bin").read_bytes())
        off = locate_capture_rle(bytes(raw), b"ch> capture 1\r\n", 2)
        # Flip first encoded pixel value byte in row 0 (offset 74=len, 76=hdr, 77=pixel idx).
        raw[off + 77] ^= 1
        (d / "console.bin").write_bytes(bytes(raw))

    def mut_ramrd_crc(d: Path) -> None:
        lines = (d / "lcd.trace").read_text("utf-8").splitlines(keepends=True)
        seen = 0
        for idx, line in enumerate(lines):
            if " 2E x=0..479 y=0..0 px=480 crc=" in line:
                seen += 1
                if seen == 5:
                    m = re.search(r"crc=([0-9a-f]{8})", line)
                    assert m
                    bad = f"{int(m.group(1), 16) ^ 1:08x}"
                    lines[idx] = line[: m.start(1)] + bad + line[m.end(1) :]
                    break
        assert seen == 5
        (d / "lcd.trace").write_text("".join(lines), "utf-8")

    def mut_nonempty_color6_reply(d: Path) -> None:
        raw = (d / "console.bin").read_bytes()
        needle = b"ch> color 6 0x808080\r\nch> "
        assert needle in raw
        (d / "console.bin").write_bytes(raw.replace(needle, b"ch> color 6 0x808080\r\nERROR\r\nch> ", 1))

    def mut_nonempty_pause_reply(d: Path) -> None:
        raw = (d / "console.bin").read_bytes()
        needle = b"ch> pause\r\nch> "
        assert needle in raw
        (d / "console.bin").write_bytes(raw.replace(needle, b"ch> pause\r\nERROR\r\nch> ", 1))

    def mut_bad_saveconfig_reply(d: Path) -> None:
        raw = (d / "console.bin").read_bytes()
        needle = b"ch> saveconfig\r\nConfig saved\r\nch> "
        assert needle in raw
        (d / "console.bin").write_bytes(raw.replace(needle, b"ch> saveconfig\r\nConfig error\r\nch> ", 1))

    def mut_missing_empty_reply_receipts(d: Path) -> None:
        lines = (d / "events.log").read_text("utf-8").splitlines(keepends=True)
        kept = [l for l in lines if " expect-reply -> pass 0 bytes" not in l]
        assert len(lines) - len(kept) == 4
        (d / "events.log").write_text("".join(kept), "utf-8")

    def mut_misassociated_reply_receipt(d: Path) -> None:
        # Move `color 6 0x808080`'s `expect-reply -> pass 0 bytes` receipt onto `capture 1` (same total count 5).
        lines = (d / "events.log").read_text("utf-8").splitlines(keepends=True)
        c6_send = next(i for i, l in enumerate(lines) if ' send "color 6 0x808080\\r" ' in l)
        assert " expect-reply -> pass 0 bytes" in lines[c6_send + 2]
        moved = lines.pop(c6_send + 2)
        cap1_send = next(i for i, l in enumerate(lines) if ' send "capture 1\\r" ' in l)
        lines.insert(cap1_send + 2, moved)
        (d / "events.log").write_text("".join(lines), "utf-8")

    def mut_missing_color6_receipt(d: Path) -> None:
        lines = (d / "events.log").read_text("utf-8").splitlines(keepends=True)
        c6_send = next(i for i, l in enumerate(lines) if ' send "color 6 0x808080\\r" ' in l)
        assert " expect-reply -> pass 0 bytes" in lines[c6_send + 2]
        lines.pop(c6_send + 2)
        (d / "events.log").write_text("".join(lines), "utf-8")

    def mut_reply_receipt_before_wait(d: Path) -> None:
        lines = (d / "events.log").read_text("utf-8").splitlines(keepends=True)
        c6_send = next(i for i, l in enumerate(lines) if ' send "color 6 0x808080\\r" ' in l)
        assert " run until console-wait -> console-wait" in lines[c6_send + 1]
        assert " expect-reply -> pass 0 bytes" in lines[c6_send + 2]
        lines[c6_send + 1], lines[c6_send + 2] = lines[c6_send + 2], lines[c6_send + 1]
        (d / "events.log").write_text("".join(lines), "utf-8")

    def mut_wrong_saveconfig_receipt_len(d: Path) -> None:
        ev = (d / "events.log").read_text("utf-8")
        ev2, n = re.subn(r"expect-reply -> pass 14 bytes", "expect-reply -> pass 13 bytes", ev, count=1)
        assert n == 1
        (d / "events.log").write_text(ev2, "utf-8")

    def mut_missing_saveconfig_receipt(d: Path) -> None:
        lines = (d / "events.log").read_text("utf-8").splitlines(keepends=True)
        kept = [l for l in lines if " expect-reply -> pass 14 bytes" not in l]
        assert len(lines) - len(kept) == 1
        (d / "events.log").write_text("".join(kept), "utf-8")

    def mut_flash_receipt_before_save(d: Path) -> None:
        lines = (d / "events.log").read_text("utf-8").splitlines(keepends=True)
        fl_idx = next(i for i, l in enumerate(lines) if " expect-flash record " in l)
        moved = lines.pop(fl_idx)
        c27 = next(i for i, l in enumerate(lines) if ' send "color 27 0xabcdef\\r" ' in l)
        lines.insert(c27 + 3, moved)
        (d / "events.log").write_text("".join(lines), "utf-8")

    def mut_flash_receipt_before_wait(d: Path) -> None:
        lines = (d / "events.log").read_text("utf-8").splitlines(keepends=True)
        fl_idx = next(i for i, l in enumerate(lines) if " expect-flash record " in l)
        moved = lines.pop(fl_idx)
        sc_idx = next(i for i, l in enumerate(lines) if ' send "saveconfig\\r" ' in l)
        lines.insert(sc_idx + 1, moved)
        (d / "events.log").write_text("".join(lines), "utf-8")

    def scn_invalid_wait(txt: str) -> str:
        return mutate_scenario_invalid_pause_wait(txt, parsed_scn["pause_wait_line"])  # type: ignore[arg-type]

    def scn_board_f072(txt: str) -> str:
        return mutate_scenario_board_to_f072(txt)

    def scn_omit_flash(txt: str) -> str:
        return mutate_scenario_omit_flash(txt, parsed_scn["flash_record_lines"])  # type: ignore[arg-type]

    check_mut("bad_rle8_magic", mut_bad_magic, "RLE8 header signature")
    check_mut("bad_palette_size", mut_bad_pal_size, "RLE8 palette byte count")
    check_mut("palette_byte_flip", mut_pal_byte, "default RLE8 palette bytes")
    check_mut("capture_rle_arg_diff", mut_capture_rle_diff, "capture rle reply differs")
    check_mut("row_len_corrupt", mut_row_len_corrupt, "RLE8")
    check_mut("packbits_index_flip", mut_packbits_idx, "custom RLE8 decoded palette index mismatch")
    check_mut("ramrd_crc_mismatch", mut_ramrd_crc, "capture#4 (custom) RAMRD row 0 CRC")
    check_mut("nonempty_color6_reply", mut_nonempty_color6_reply, "cmd[7] b'color 6 0x808080\\r' reply")
    check_mut("nonempty_pause_reply", mut_nonempty_pause_reply, "cmd[5] b'pause\\r' reply")
    check_mut("bad_saveconfig_reply", mut_bad_saveconfig_reply, "cmd[12] b'saveconfig\\r' reply")
    check_mut("missing_empty_reply_receipts", mut_missing_empty_reply_receipts, "expect-reply receipts mismatch at receipt#0")
    check_mut("missing_color6_receipt", mut_missing_color6_receipt, "expect-reply receipts mismatch at receipt#2")
    check_mut("reply_receipt_before_wait", mut_reply_receipt_before_wait, "expect-reply receipt not preceded by send + console-wait")
    check_mut("misassociated_reply_receipt", mut_misassociated_reply_receipt, "expect-reply receipts mismatch at receipt#0")
    check_mut("wrong_saveconfig_receipt_len", mut_wrong_saveconfig_receipt_len, "expect-reply receipts mismatch at receipt#4")
    check_mut("missing_saveconfig_receipt", mut_missing_saveconfig_receipt, "expect-reply receipts mismatch at receipt#4")
    check_mut("flash_receipt_before_save", mut_flash_receipt_before_save, "expect-flash receipts mismatch at receipt#0")
    check_mut("flash_receipt_before_wait", mut_flash_receipt_before_wait, "expect-flash receipt not preceded by send + console-wait")
    check_mut("invalid_wait_syntax", None, "runner parse-scenario rejected", custom_scn_fn=scn_invalid_wait)
    check_mut("wrong_board_f072", None, "scenario board 'F072' != 'F303'", custom_scn_fn=scn_board_f072)
    check_mut("undeclared_flash_receipt", None, "scenario expect-flash records", custom_scn_fn=scn_omit_flash)

    # Positive regression checks: genuine runner-produced formatted scenario (tabs, inline comment,
    # indented expect-flash) verified via explicit relative (`./local-host-sim`) and PATH-only names.
    host_sim_abs = resolve_exec_path(host_sim_bin)
    if not os.path.isabs(host_sim_abs):
        raise SystemExit(
            f"RLE8 self-check could not resolve --host-sim-bin {host_sim_bin!r} to an absolute path"
        )
    fmt_lines = scn_text.splitlines(keepends=True)
    pw_ln = parsed_scn["pause_wait_line"]
    fl_lns = parsed_scn["flash_record_lines"]
    assert isinstance(pw_ln, int) and isinstance(fl_lns, list) and len(fl_lns) == 1
    fmt_lines[pw_ln - 1] = fmt_lines[pw_ln - 1].rstrip("\r\n") + "  # pause wait comment\n"
    fmt_lines[fl_lns[0] - 1] = "  " + fmt_lines[fl_lns[0] - 1].rstrip("\r\n") + "  # indented flash\n"
    fmt_text, n_tab = re.subn(r"^[ \t]*board[ \t]+F303\b", "board\tF303  # tab", "".join(fmt_lines), count=1, flags=re.M)
    assert n_tab == 1
    fmt_scn = work_dir / "S0_h4_rle8_formatted.scn"
    fmt_scn.write_text(fmt_text, "utf-8")
    fmt_dir = work_dir / "fmt_ctrl_out"
    p_fmt = subprocess.run(
        [host_sim_abs, "run", "--spi-timing", "zero-tick", str(fmt_scn), str(fmt_dir)],
        capture_output=True,
        text=True,
    )
    if p_fmt.returncode != 0:
        raise SystemExit(f"RLE8 formatted scenario live run failed (exit {p_fmt.returncode}): {p_fmt.stderr}")
    rel_link = work_dir / "local-host-sim"
    rel_link.symlink_to(host_sim_abs)
    p_rel = subprocess.run(
        [
            sys.executable, "-I", "-B", str(Path(__file__).resolve()),
            "--mode", "rle8", "--bundle", str(fmt_dir.resolve()),
            "--scenario", str(fmt_scn.resolve()), "--host-sim-bin", "./local-host-sim",
            "--expected-spi-timing", "zero-tick",
        ],
        cwd=work_dir,
        capture_output=True,
        text=True,
    )
    if p_rel.returncode != 0:
        raise SystemExit(f"RLE8 relative --host-sim-bin + formatted scenario check failed: {p_rel.stderr}")

    if os.environ.get("_VERIFY_F303_SKIP_PATH_PROBE") != "1":
        path_bin_dir = work_dir / "path_only_bin"
        path_cwd_dir = work_dir / "path_only_cwd"
        path_sc_dir = work_dir / "path_only_self_check"
        path_bin_dir.mkdir()
        path_cwd_dir.mkdir()
        path_only_name = "nanovna-host-sim-path-only-probe"
        (path_bin_dir / path_only_name).symlink_to(host_sim_abs)
        assert not (path_cwd_dir / path_only_name).exists()
        path_env = os.environ.copy()
        orig_path = path_env.get("PATH", "")
        path_env["PATH"] = (
            f"{path_bin_dir.resolve()}{os.pathsep}{orig_path}" if orig_path else str(path_bin_dir.resolve())
        )
        p_path_val = subprocess.run(
            [
                sys.executable, "-I", "-B", str(Path(__file__).resolve()),
                "--mode", "rle8", "--bundle", str(fmt_dir.resolve()),
                "--scenario", str(fmt_scn.resolve()), "--host-sim-bin", path_only_name,
                "--expected-spi-timing", "zero-tick",
            ],
            cwd=path_cwd_dir,
            env=path_env,
            capture_output=True,
            text=True,
        )
        if p_path_val.returncode != 0:
            raise SystemExit(
                f"RLE8 PATH-only --host-sim-bin validation check failed: {p_path_val.stderr or p_path_val.stdout}"
            )
        path_sc_env = dict(path_env, _VERIFY_F303_SKIP_PATH_PROBE="1")
        p_path_sc = subprocess.run(
            [
                sys.executable, "-I", "-B", str(Path(__file__).resolve()),
                "--mode", "rle8", "--bundle", str(bundle.resolve()),
                "--scenario", str(scenario_path.resolve()), "--host-sim-bin", path_only_name,
                "--self-check", "--work-dir", str(path_sc_dir.resolve()),
            ],
            cwd=path_cwd_dir,
            env=path_sc_env,
            capture_output=True,
            text=True,
        )
        if p_path_sc.returncode != 0:
            raise SystemExit(
                f"RLE8 PATH-only --host-sim-bin self-check failed: {p_path_sc.stderr or p_path_sc.stdout}"
            )
        child_link = path_sc_dir / "local-host-sim"
        if not child_link.is_symlink() or not os.path.isabs(os.readlink(child_link)) or not child_link.exists():
            raise SystemExit(
                f"RLE8 PATH-only self-check created invalid local-host-sim symlink: "
                f"target={os.readlink(child_link) if child_link.is_symlink() else None!r}"
            )

    print(
        "verify_f303 rle8 self-check: PASS (baseline F303 RLE8 + live F072 substitution rejection "
        "+ formatted scenario, relative-bin & PATH-only positive controls + 21/21 re-hashed RLE8 verifier mutation controls)"
    )


def main() -> int:
    ap = argparse.ArgumentParser(description=__doc__)
    ap.add_argument("--bundle", required=True, type=Path)
    ap.add_argument("--scenario", required=True, type=Path)
    ap.add_argument("--host-sim-bin", required=True, type=lambda s: Path(resolve_exec_path(s)))
    ap.add_argument("--mode", choices=("s0-h4", "rle8"), default="s0-h4")
    ap.add_argument("--expected-spi-timing", default=None)
    ap.add_argument("--json-out", type=Path, default=None)
    ap.add_argument("--self-check", action="store_true")
    ap.add_argument("--work-dir", type=Path, default=None)
    args = ap.parse_args()

    if args.self_check:
        if args.work_dir is None:
            raise SystemExit("--self-check requires --work-dir")
        if args.mode == "rle8":
            run_rle8_self_check(args.bundle, args.scenario, args.host_sim_bin, args.work_dir)
        else:
            run_self_check(args.bundle, args.scenario, args.host_sim_bin, args.work_dir)
        return 0

    if args.mode == "rle8":
        errors, stats = verify_rle8_bundle(
            args.bundle,
            args.scenario,
            args.host_sim_bin,
            expected_spi_timing=args.expected_spi_timing,
        )
    else:
        errors, stats = verify_bundle(
            args.bundle,
            args.scenario,
            args.host_sim_bin,
            expected_spi_timing=args.expected_spi_timing,
        )
    report = {"ok": not errors, "errors": errors, "stats": stats}
    if args.json_out is not None:
        args.json_out.write_text(json.dumps(report, indent=2, sort_keys=True) + "\n", "utf-8")
    if errors:
        print(f"verify_f303 ({args.mode}): FAIL ({len(errors)} error(s)):", file=sys.stderr)
        for e in errors:
            print(f"  - {e}", file=sys.stderr)
        return 1
    if args.mode == "rle8":
        rle = stats.get("rle8", {})
        print(
            "verify_f303 (rle8): PASS ("
            f"ramrd_rows={stats.get('lcd_ramrd_verified_rows')}/{5 * H4_HEIGHT}, "
            f"config={stats.get('config_checksum')}, "
            f"default_B={rle.get('default', {}).get('bytes')}, "
            f"unmapped_B={rle.get('unmapped', {}).get('bytes')}[unmapped_px={rle.get('unmapped', {}).get('unmapped_pixels')}], "
            f"custom_B={rle.get('custom', {}).get('bytes')})"
        )
    else:
        print(
            "verify_f303: PASS ("
            f"si5351={stats.get('si5351_matched_401_grid')}/401, "
            f"scan_err={stats.get('scan_max_complex_err', 0.0):.3e}, "
            f"data0_err={stats.get('data0_max_complex_err', 0.0):.3e}, "
            f"data1_err={stats.get('data1_max_complex_err', 0.0):.3e}, "
            f"lcd_max={stats.get('lcd_max_window')}, "
            f"ramrd_rows={stats.get('lcd_ramrd_verified_rows')}/{H4_HEIGHT}, "
            f"flash_receipts={stats.get('flash_receipts_reconciled')}, "
            f"h4_px_right={stats.get('h4_only_right_nonzero_px')}, "
            f"h4_px_bottom={stats.get('h4_only_bottom_nonzero_px')})"
        )
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
