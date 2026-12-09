#!/usr/bin/env python3
"""Generate flash-only Rust font, icon, and palette tables from the C sources."""

from __future__ import annotations

import argparse
import os
import shutil
import struct
import subprocess
import sys
import tempfile
from pathlib import Path

C_EMITTER = r"""
#include <stdio.h>
#include <stdint.h>
#include "nanovna.h"
#include "icons_menu.c"
#include "icons_marker.c"

#ifdef INCLUDE_FONTS
#include "fonts/Font5x7.c"
#include "fonts/Font6x10.c"
#include "fonts/Font7x11b.c"
#include "fonts/numfont16x22.c"
#endif

static void emit_blob(const char *name, const uint8_t *data, uint32_t len) {
    uint32_t nlen = 0;
    while (name[nlen]) nlen++;
    fwrite(&nlen, 4, 1, stdout);
    fwrite(name, 1, nlen, stdout);
    fwrite(&len, 4, 1, stdout);
    fwrite(data, 1, len, stdout);
}

static void emit_u32(const char *name, uint32_t val) {
    uint8_t buf[4];
    buf[0] = val & 0xff;
    buf[1] = (val >> 8) & 0xff;
    buf[2] = (val >> 16) & 0xff;
    buf[3] = (val >> 24) & 0xff;
    emit_blob(name, buf, 4);
}

int main(void) {
#ifdef INCLUDE_FONTS
    emit_blob("x5x7_bits", x5x7_bits, sizeof(x5x7_bits));
    emit_blob("x6x10_bits", x6x10_bits, sizeof(x6x10_bits));
    emit_blob("x7x11b_bits", x7x11b_bits, sizeof(x7x11b_bits));
    emit_blob("numfont16x22", numfont16x22, sizeof(numfont16x22));
    {
        static const uint16_t pal[MAX_PALETTE] = LCD_DEFAULT_PALETTE;
        emit_blob("default_palette", (const uint8_t *)pal, sizeof(pal));
    }
#endif
    emit_blob("touch_bitmap", touch_bitmap, sizeof(touch_bitmap));
    emit_blob("button_icons", button_icons, sizeof(button_icons));
    emit_blob("reference_bitmap", reference_bitmap, sizeof(reference_bitmap));
    emit_blob("marker_bitmap", marker_bitmap, sizeof(marker_bitmap));
    emit_u32("touch_mark_w", TOUCH_MARK_W);
    emit_u32("touch_mark_h", TOUCH_MARK_H);
    emit_u32("touch_mark_x", TOUCH_MARK_X);
    emit_u32("touch_mark_y", TOUCH_MARK_Y);
    emit_u32("icon_size", ICON_SIZE);
    emit_u32("icon_width", ICON_WIDTH);
    emit_u32("icon_height", ICON_HEIGHT);
    emit_u32("reference_width", REFERENCE_WIDTH);
    emit_u32("reference_height", REFERENCE_HEIGHT);
    emit_u32("reference_x_offset", REFERENCE_X_OFFSET);
    emit_u32("reference_y_offset", REFERENCE_Y_OFFSET);
    emit_u32("marker_width", MARKER_WIDTH);
    emit_u32("marker_height", MARKER_HEIGHT);
    emit_u32("marker_x_offset", X_MARKER_OFFSET);
    emit_u32("marker_y_offset", Y_MARKER_OFFSET);
    return 0;
}
"""


def c_baseline_dir(rust_dir: Path) -> Path:
    helper = rust_dir / "checks" / "c-baseline"
    out = subprocess.run([str(helper)], check=True, capture_output=True, text=True).stdout.strip()
    return Path(out)


def run_c_emitter(baseline_dir: Path, target: str, include_fonts: bool) -> dict[str, bytes]:
    cache_base = Path(os.environ.get("XDG_CACHE_HOME", os.path.expanduser("~/.cache")))
    scratch_parent = cache_base / "build" / "nanovna-rust-port"
    scratch_parent.mkdir(parents=True, exist_ok=True)
    cc = os.environ.get("CC", "cc")

    with tempfile.TemporaryDirectory(dir=scratch_parent, prefix="gen-fonts-") as tmp:
        tmp_path = Path(tmp)
        src_file = tmp_path / "emit.c"
        exe_file = tmp_path / "emit"
        src_file.write_text(C_EMITTER, encoding="utf-8")

        cmd = [
            cc,
            "-std=c11",
            "-O2",
            f"-I{baseline_dir}/tests/host/stubs",
            f"-I{baseline_dir}",
            f"-I{baseline_dir}/NANOVNA_STM32_{target}",
        ]
        if target == "F303":
            cmd.append("-DNANOVNA_F303")
        if include_fonts:
            cmd.append("-DINCLUDE_FONTS")
        cmd.extend([str(src_file), "-o", str(exe_file)])

        subprocess.run(cmd, cwd=baseline_dir, check=True)
        out = subprocess.run([str(exe_file)], cwd=baseline_dir, check=True, capture_output=True).stdout

    blobs: dict[str, bytes] = {}
    pos = 0
    while pos < len(out):
        (nlen,) = struct.unpack_from("<I", out, pos)
        pos += 4
        name = out[pos : pos + nlen].decode("ascii")
        pos += nlen
        (dlen,) = struct.unpack_from("<I", out, pos)
        pos += 4
        blobs[name] = out[pos : pos + dlen]
        pos += dlen
    return blobs


def u32_val(blobs: dict[str, bytes], key: str) -> int:
    return struct.unpack("<I", blobs[key])[0]


def format_u8_array(name: str, data: bytes, doc: str) -> str:
    lines = [f"/// {doc}", "#[rustfmt::skip]", f"pub static {name}: [u8; {len(data)}] = ["]
    for i in range(0, len(data), 16):
        chunk = ", ".join(f"0x{b:02x}" for b in data[i : i + 16])
        lines.append(f"    {chunk},")
    lines.append("];")
    return "\n".join(lines)


def format_palette(data: bytes) -> str:
    words = struct.unpack(f"<{len(data) // 2}H", data)
    lines = [
        "/// Default 32-entry RGB565 palette matching `LCD_DEFAULT_PALETTE` in `nanovna.h`.",
        "#[rustfmt::skip]",
        f"pub const DEFAULT_PALETTE: [u16; {len(words)}] = [",
    ]
    for i in range(0, len(words), 8):
        chunk = ", ".join(f"0x{w:04x}" for w in words[i : i + 8])
        lines.append(f"    {chunk},")
    lines.append("];")
    return "\n".join(lines)


def font_doc(baseline_dir: Path, label: str, rel: str) -> str:
    assert (baseline_dir / rel).exists(), f"missing baseline font source: {baseline_dir / rel}"
    return f"{label} (`{rel}`)."


def generate_rust(baseline_dir: Path) -> str:
    h_blobs = run_c_emitter(baseline_dir, "F072", include_fonts=True)
    h4_blobs = run_c_emitter(baseline_dir, "F303", include_fonts=False)

    for shared in ("touch_bitmap", "button_icons", "reference_bitmap"):
        if h_blobs[shared] != h4_blobs[shared]:
            raise RuntimeError(f"Shared icon blob {shared} differs between F072 and F303")

    parts = [
        "// @generated by rust/tools/gen-fonts.py from C font and icon sources.",
        "// Do not edit by hand. Flash-only static tables (no RAM copy).",
        "",
        format_palette(h_blobs["default_palette"]),
        "",
        "pub const FONT_START_CHAR: u8 = 0x16;",
        "pub const FONT_END_CHAR: u8 = 0x7f;",
        "",
        "pub const FONT_5X7_WIDTH: u8 = 5;",
        "pub const FONT_5X7_HEIGHT: u8 = 7;",
        "pub const FONT_5X7_STR_HEIGHT: u8 = 8;",
        format_u8_array("X5X7_BITS", h_blobs["x5x7_bits"], font_doc(baseline_dir, "5x7 font bitmap data", "fonts/Font5x7.c")),
        "",
        "pub const FONT_6X10_WIDTH: u8 = 6;",
        "pub const FONT_6X10_HEIGHT: u8 = 10;",
        "pub const FONT_6X10_STR_HEIGHT: u8 = 11;",
        format_u8_array("X6X10_BITS", h_blobs["x6x10_bits"], font_doc(baseline_dir, "6x10 font bitmap data", "fonts/Font6x10.c")),
        "",
        "pub const FONT_7X11B_WIDTH: u8 = 7;",
        "pub const FONT_7X11B_HEIGHT: u8 = 11;",
        "pub const FONT_7X11B_STR_HEIGHT: u8 = 11;",
        format_u8_array("X7X11B_BITS", h_blobs["x7x11b_bits"], font_doc(baseline_dir, "7x11 bold font bitmap data", "fonts/Font7x11b.c")),
        "",
        "pub const NUM_FONT_WIDTH: u16 = 16;",
        "pub const NUM_FONT_HEIGHT: u16 = 22;",
        format_u8_array("NUMFONT16X22", h_blobs["numfont16x22"], font_doc(baseline_dir, "16x22 numeric keypad font", "fonts/numfont16x22.c")),
        "",
        f"pub const TOUCH_MARK_W: u16 = {u32_val(h_blobs, 'touch_mark_w')};",
        f"pub const TOUCH_MARK_H: u16 = {u32_val(h_blobs, 'touch_mark_h')};",
        f"pub const TOUCH_MARK_X: u16 = {u32_val(h_blobs, 'touch_mark_x')};",
        f"pub const TOUCH_MARK_Y: u16 = {u32_val(h_blobs, 'touch_mark_y')};",
        format_u8_array("TOUCH_BITMAP", h_blobs["touch_bitmap"], "Touch calibration cross (`icons_menu.c`)."),
        "",
        f"pub const ICON_SIZE: u16 = {u32_val(h_blobs, 'icon_size')};",
        f"pub const ICON_WIDTH: u16 = {u32_val(h_blobs, 'icon_width')};",
        f"pub const ICON_HEIGHT: u16 = {u32_val(h_blobs, 'icon_height')};",
        format_u8_array("BUTTON_ICONS", h_blobs["button_icons"], "Menu button icons (`icons_menu.c`)."),
        "",
        f"pub const REFERENCE_WIDTH: u16 = {u32_val(h_blobs, 'reference_width')};",
        f"pub const REFERENCE_HEIGHT: u16 = {u32_val(h_blobs, 'reference_height')};",
        f"pub const REFERENCE_X_OFFSET: u16 = {u32_val(h_blobs, 'reference_x_offset')};",
        f"pub const REFERENCE_Y_OFFSET: u16 = {u32_val(h_blobs, 'reference_y_offset')};",
        format_u8_array("REFERENCE_BITMAP", h_blobs["reference_bitmap"], "Reference level icon (`icons_marker.c`)."),
        "",
        f"pub const MARKER_SET1_WIDTH: u16 = {u32_val(h_blobs, 'marker_width')};",
        f"pub const MARKER_SET1_HEIGHT: u16 = {u32_val(h_blobs, 'marker_height')};",
        f"pub const MARKER_SET1_X_OFFSET: u16 = {u32_val(h_blobs, 'marker_x_offset')};",
        f"pub const MARKER_SET1_Y_OFFSET: u16 = {u32_val(h_blobs, 'marker_y_offset')};",
        format_u8_array(
            "MARKER_BITMAP_SET1",
            h_blobs["marker_bitmap"],
            "H marker icon set (`_USE_MARKER_SET_ == 1`, `icons_marker.c`).",
        ),
        "",
        f"pub const MARKER_SET2_WIDTH: u16 = {u32_val(h4_blobs, 'marker_width')};",
        f"pub const MARKER_SET2_HEIGHT: u16 = {u32_val(h4_blobs, 'marker_height')};",
        f"pub const MARKER_SET2_X_OFFSET: u16 = {u32_val(h4_blobs, 'marker_x_offset')};",
        f"pub const MARKER_SET2_Y_OFFSET: u16 = {u32_val(h4_blobs, 'marker_y_offset')};",
        format_u8_array(
            "MARKER_BITMAP_SET2",
            h4_blobs["marker_bitmap"],
            "H4 marker icon set (`_USE_MARKER_SET_ == 2`, `icons_marker.c`).",
        ),
        "",
    ]
    return "\n".join(parts)


def main() -> int:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--check", action="store_true", help="Verify generated.rs matches C sources")
    args = parser.parse_args()

    rust_dir = Path(__file__).resolve().parents[1]
    out_path = rust_dir / "crates" / "vna-core" / "src" / "gfx" / "generated.rs"
    content = generate_rust(c_baseline_dir(rust_dir))

    if args.check:
        if not out_path.exists():
            print(f"missing generated file: {out_path}", file=sys.stderr)
            return 1
        existing = out_path.read_text(encoding="utf-8")
        if existing != content:
            print(f"generated file out of date: {out_path}", file=sys.stderr)
            return 1
        print(f"ok: {out_path} matches C font/icon/palette sources")
        return 0

    out_path.parent.mkdir(parents=True, exist_ok=True)
    out_path.write_text(content, encoding="utf-8")
    print(f"wrote {out_path} ({len(content)} bytes)")
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
