"""Find the DSP table offsets at which the F303 image (vna_sincosf contracted
to vfma.f32) and the unfused host build produce different sincos_tbl entries.

Usage: scan_fused_offsets.py BUILD_DIR [LOW HIGH]   (default -200000 200000)
Prints the offsets; gen.py keeps a subset as FUSED_OFFSETS.  At the C
baseline the default range has 149 such offsets, each with one entry
differing by one.
"""
import ctypes
import os
import sys

HERE = os.path.dirname(os.path.abspath(__file__))
sys.path[:0] = [HERE, os.path.join(os.path.dirname(HERE), "arm")]

from armexec import ArmImage   # noqa: E402


def main():
    build = sys.argv[1]
    lo, hi = (int(sys.argv[2]), int(sys.argv[3])) if len(sys.argv) > 3 else (-200000, 200000)
    im = ArmImage(os.path.join(build, "arm-F303", "H4.elf"), "F303")
    host = ctypes.CDLL(os.path.join(build, "host-F303", "liboracle_core.so"))
    tbl = im.addr("sincos_tbl")
    buf = (ctypes.c_int16 * 96)()
    hits = []
    for off in range(lo, hi + 1):
        im.call("generate_DSP_Table", iargs=(off & 0xFFFFFFFF,))
        host.ref_gen_table(ctypes.c_int32(off))
        host.ref_get_table(buf)
        if im.read(tbl, 192) != bytes(buf):
            hits.append(off)
    print(f"{len(hits)} offsets in [{lo}, {hi}]:", " ".join(map(str, hits)))


if __name__ == "__main__":
    main()
