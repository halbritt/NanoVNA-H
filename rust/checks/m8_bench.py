"""M8 bench capture helpers: offline parsers only, never a bench pass.

This script exists so the host-side parts of the M8 runbook
(docs/rust-port/HARDWARE-HANDOFF.md section 9) can be exercised
today without hardware:

- ``parse-lsusb`` / ``parse-dfu-list`` read a saved ``lsusb`` or
  ``dfu-util -l`` listing and report, as JSON, how many runtime
  (0483:5740) and ROM DFU (0483:df11) devices it names and on
  which bus/port paths. Parsing a listing proves nothing about a
  physical unit; the JSON is an artifact for the run record.
- ``stack-paint`` reads a raw SWD dump of the Embassy ``.stack``
  region (dump starts at ``__stack_base__``, 4-byte words) and
  reports the high-water mark implied by the 0x55555555 paint
  that ``__pre_init`` leaves (boards/nanovna-h4-embassy/src/lib.rs).
- ``live-enum`` looks at the host it runs on. It always exits 2:
  no bench item can pass here, because no H4 unit is bound and
  no write authorization exists. It prints what it observed and
  the named blockers, nothing more.
- ``--self-test`` runs the parsers on synthetic inputs. It is the
  only mode expected to succeed today, and it runs no bench item.
"""

import json
import re
import struct
import subprocess
import sys

PAINT = 0x55555555
RUNTIME_ID = "0483:5740"
DFU_ID = "0483:df11"
BLOCKERS = ("hw-h4-absent", "hw-rust-write-auth")

_LSUSB = re.compile(
    r"Bus\s+(?P<bus>\d+)\s+Device\s+(?P<dev>\d+):\s+ID\s+"
    r"(?P<id>[0-9a-fA-F]{4}:[0-9a-fA-F]{4})\s*(?P<name>.*)$"
)
_DFU = re.compile(
    r"\[(?P<id>[0-9a-fA-F]{4}:[0-9a-fA-F]{4})\].*?"
    r'alt=(?P<alt>\d+),\s*name="(?P<name>[^"]*)"'
    r'(?:,\s*serial="(?P<serial>[^"]*)")?'
)
_DFU_PATH = re.compile(r'path="([^"]*)"')
_GEOMETRY = re.compile(r"/0x([0-9a-fA-F]+)/(\d+)\*(\d+)([BKM]?)\s*([a-g])\s*$")


def parse_lsusb(text):
    """Return one row per 0483:5740 / 0483:df11 line in lsusb output."""
    rows = []
    for line in text.splitlines():
        m = _LSUSB.search(line)
        if not m or m.group("id").lower() not in (RUNTIME_ID, DFU_ID):
            continue
        rows.append(
            {
                "bus": m.group("bus"),
                "device": m.group("dev"),
                "id": m.group("id").lower(),
                "name": m.group("name").strip(),
                "mode": "runtime" if m.group("id").lower() == RUNTIME_ID else "dfu",
            }
        )
    return rows


def parse_dfu_list(text):
    """Return one row per DFU alternate setting in dfu-util -l output."""
    rows = []
    for line in text.splitlines():
        m = _DFU.search(line)
        if not m:
            continue
        name = m.group("name")
        geometry = None
        g = _GEOMETRY.search(name)
        if g:
            geometry = {
                "base": int(g.group(1), 16),
                "pages": int(g.group(2)),
                "page_bytes": int(g.group(3))
                * {"": 1, "B": 1, "K": 1024, "M": 1048576}[g.group(4)],
                "access": g.group(5),
            }
        rows.append(
            {
                "id": m.group("id").lower(),
                "alt": int(m.group("alt")),
                "name": name,
                "serial": m.group("serial"),
                "path": (p.group(1) if (p := _DFU_PATH.search(line)) else None),
                "geometry": geometry,
            }
        )
    return rows


def stack_high_water(dump, base):
    """High-water use of a downward-growing painted stack dump.

    ``dump`` starts at ``base`` (``__stack_base__``). Painted words
    at the low end were never touched; the first non-paint word is
    the deepest byte the stack reached. A dump with no paint left
    means the stack may have overflowed: report it, do not pass it.
    """
    if not dump or len(dump) % 4:
        raise ValueError("stack dump must be a non-empty multiple of 4 bytes")
    words = struct.unpack("<%dI" % (len(dump) // 4), dump)
    unused = 0
    for w in words:
        if w != PAINT:
            break
        unused += 1
    return {
        "base": base,
        "size_bytes": len(dump),
        "unused_bytes": unused * 4,
        "used_bytes": len(dump) - unused * 4,
        "deepest_addr": base + unused * 4,
        "paint_exhausted": unused == 0,
    }


def summarize_lsusb(rows):
    return {
        "runtime_0483_5740": sum(1 for r in rows if r["mode"] == "runtime"),
        "dfu_0483_df11": sum(1 for r in rows if r["mode"] == "dfu"),
        "devices": rows,
    }


def _blocked(observed):
    print(json.dumps({"observed": observed, "bench_items_run": 0}, indent=1))
    print(
        "m8_bench: BLOCKED - no bench item run (%s); "
        "see HARDWARE-HANDOFF.md section 9" % ", ".join(BLOCKERS),
        file=sys.stderr,
    )
    return 2


def self_test():
    lsusb = (
        "Bus 003 Device 042: ID 0483:5740 STMicroelectronics Virtual COM Port\n"
        "Bus 001 Device 002: ID 046d:c52b Logitech, Inc. Unifying Receiver\n"
        "Bus 003 Device 043: ID 0483:df11 STMicroelectronics STM Device in DFU Mode\n"
    )
    rows = parse_lsusb(lsusb)
    assert summarize_lsusb(rows)["runtime_0483_5740"] == 1, rows
    assert summarize_lsusb(rows)["dfu_0483_df11"] == 1, rows
    assert parse_lsusb("") == []
    assert parse_lsusb("Bus 001 Device 002: ID 046d:c52b other\n") == []

    dfu = (
        'Found DFU: [0483:df11] ver=2200, devnum=43, cfg=1, intf=0, '
        'path="3-5.4", alt=0, name="@Internal Flash  /0x08000000/128*02Kg", '
        'serial="357236653136"\n'
        'Found DFU: [0483:df11] ver=2200, devnum=43, cfg=1, intf=0, '
        'path="3-5.4", alt=1, name="@Option Bytes   /0x1FFFF800/01*016 e", '
        'serial="357236653136"\n'
        "Found Runtime: [0483:5740] ver=0200\n"
    )
    rows = parse_dfu_list(dfu)
    assert len(rows) == 2, rows
    assert rows[0]["path"] == "3-5.4" and rows[0]["alt"] == 0, rows[0]
    assert rows[0]["geometry"] == {
        "base": 0x08000000,
        "pages": 128,
        "page_bytes": 2048,
        "access": "g",
    }, rows[0]
    assert rows[1]["geometry"]["access"] == "e", rows[1]
    assert parse_dfu_list("no DFU devices\n") == []

    dump = struct.pack("<4I", PAINT, PAINT, 0x20000100, 0x08001234)
    hw = stack_high_water(dump, 0x20000000)
    assert hw["unused_bytes"] == 8 and hw["used_bytes"] == 8, hw
    assert hw["deepest_addr"] == 0x20000008 and not hw["paint_exhausted"], hw
    full = stack_high_water(struct.pack("<2I", 1, PAINT), 0x20000000)
    assert full["paint_exhausted"] and full["used_bytes"] == 8, full
    untouched = stack_high_water(struct.pack("<2I", PAINT, PAINT), 0x20000000)
    assert untouched["used_bytes"] == 0, untouched
    for bad in (b"", b"\x55\x55"):
        try:
            stack_high_water(bad, 0x20000000)
        except ValueError:
            pass
        else:
            raise AssertionError("short/empty dump accepted: %r" % bad)
    print("m8_bench self-test: ok (offline parsers only; no bench item run)")
    return 0


def main(argv):
    if argv == ["--self-test"]:
        return self_test()
    if len(argv) == 2 and argv[0] in ("parse-lsusb", "parse-dfu-list"):
        with open(argv[1], encoding="utf-8", errors="replace") as f:
            text = f.read()
        if argv[0] == "parse-lsusb":
            print(json.dumps(summarize_lsusb(parse_lsusb(text)), indent=1))
        else:
            print(json.dumps({"alternates": parse_dfu_list(text)}, indent=1))
        return 0
    if len(argv) in (2, 3) and argv[0] == "stack-paint":
        base = int(argv[2], 0) if len(argv) == 3 else 0x20000000
        with open(argv[1], "rb") as f:
            print(json.dumps(stack_high_water(f.read(), base), indent=1))
        return 0
    if argv == ["live-enum"]:
        observed = {"lsusb": None, "dfu_list": None}
        for key, cmd in (("lsusb", ["lsusb"]), ("dfu_list", ["dfu-util", "-l"])):
            try:
                out = subprocess.run(cmd, capture_output=True, text=True, timeout=10)
                text = out.stdout + out.stderr
                observed[key] = (
                    summarize_lsusb(parse_lsusb(text))
                    if key == "lsusb"
                    else {"alternates": parse_dfu_list(text)}
                )
            except (OSError, subprocess.TimeoutExpired) as e:
                observed[key] = {"error": "%s: %s" % (type(e).__name__, e)}
        return _blocked(observed)
    print(
        "usage: m8_bench.py --self-test | parse-lsusb FILE | "
        "parse-dfu-list FILE | stack-paint FILE [BASE] | live-enum",
        file=sys.stderr,
    )
    return _blocked({"error": "no offline parser command given"})


if __name__ == "__main__":
    sys.exit(main(sys.argv[1:]))
