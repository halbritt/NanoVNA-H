#!/usr/bin/env python3
"""M7 provenance gate for the Embassy H4 release ELF.

Proves from the release link map that zero input objects come from
ChibiOS, libretained.a, usbcfg.c or retained board glue, and records
the pinned FatFs archive beside the ELF (a copy plus a SHA-256 record).

Usage: embassy-provenance.py ELF TARGET_DIR ARM_BIN
TARGET_DIR is CARGO_TARGET_DIR; the map is found under
TARGET_DIR/thumbv7em-none-eabihf/release/build/nanovna-h4-embassy-*/out/
and the FatFs archive under .../build/vna-fatfs-*/out/libfatfs.a.
Writes <ELF>.provenance and <ELF>.libfatfs.a beside the ELF.
Exits 1 with a named failure, never a silent pass.
"""
import hashlib
import re
import shutil
import subprocess
import sys
from pathlib import Path

FORBIDDEN = [
    "libretained.a",
    "/chibios/",
    "chibios",
    "usbcfg",
    "board_glue",
    "/backend/",
    "retained.rs",
    "boards/retained",
]
# Map lines that name an input object look like:
#   0x... size path/to/archive.a(member.o):(.text) or path/to/object.o:...
OBJ_RE = re.compile(r"([^\s()]+\.(?:a|o|rlib)(?:\([^)]*\))?):\(")


def fail(msg):
    print(f"embassy-provenance: FAIL {msg}", file=sys.stderr)
    return 1


def newest(paths, what):
    paths = [p for p in paths if p.is_file()]
    if not paths:
        raise SystemExit(fail(f"no {what} found"))
    return max(paths, key=lambda p: p.stat().st_mtime)


def main():
    if len(sys.argv) != 4:
        return fail("usage: embassy-provenance.py ELF TARGET_DIR ARM_BIN")
    elf, target, arm_bin = Path(sys.argv[1]), Path(sys.argv[2]), Path(sys.argv[3])
    if not elf.is_file():
        return fail(f"ELF missing: {elf}")
    rel = target / "thumbv7em-none-eabihf" / "release" / "build"
    try:
        link_map = newest(rel.glob("nanovna-h4-embassy-*/out/firmware.map"), "Embassy link map")
        fatfs = newest(rel.glob("vna-fatfs-*/out/libfatfs.a"), "libfatfs.a")
    except SystemExit as exc:
        return int(str(exc) or 1)

    text = link_map.read_text(errors="replace")
    inputs = sorted(set(OBJ_RE.findall(text)))
    if not inputs:
        return fail(f"link map {link_map} names no input objects; provenance unproven")
    offenders = [
        i for i in inputs
        if any(tok in i.lower() for tok in FORBIDDEN)
    ]
    if offenders:
        return fail(f"retained/ChibiOS objects in Embassy link map: {offenders[:10]}")
    fatfs_members = subprocess.run(
        [str(arm_bin / "arm-none-eabi-ar"), "t", str(fatfs)],
        capture_output=True, text=True,
    )
    members = sorted(fatfs_members.stdout.split()) if fatfs_members.returncode == 0 else []
    if "ff.o" not in members:
        return fail(f"FatFs archive {fatfs} does not contain ff.o (members={members})")
    # The FatFs objects must actually be Embassy link inputs. rustc
    # bundles libfatfs.a into the vna_fatfs rlib, so the map names
    # libvna_fatfs-*.rlib(ff.o) rather than libfatfs.a itself.
    if not any("vna_fatfs" in i and "(ff.o)" in i for i in inputs):
        return fail("FatFs ff.o (via vna_fatfs rlib) is not an input in the Embassy link map")

    digest = hashlib.sha256(fatfs.read_bytes()).hexdigest()
    beside = elf.with_suffix(elf.suffix + ".libfatfs.a")
    shutil.copyfile(fatfs, beside)
    record = elf.with_suffix(elf.suffix + ".provenance")
    record.write_text(
        f"elf: {elf}\nlink_map: {link_map}\ninput_objects: {len(inputs)}\n"
        f"retained_or_chibios_objects: 0\nforbidden_tokens: {','.join(FORBIDDEN)}\n"
        f"fatfs_archive: {fatfs}\nfatfs_archive_beside_elf: {beside}\n"
        f"fatfs_sha256: {digest}\nfatfs_members: {','.join(members)}\n"
    )
    print(
        f"embassy-provenance: {len(inputs)} input objects in {link_map.name}, "
        f"0 retained/ChibiOS; FatFs {digest[:12]}.. ({','.join(members)}) "
        f"recorded beside ELF as {beside.name} + {record.name}"
    )
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
