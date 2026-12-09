"""T02 fixture generator: run the C reference oracles, write rust/fixtures.

Called by run.sh with a build directory that holds
  src/, chibios/              links to the pinned C baseline tree and its ChibiOS sources
                              (rust/checks/c-baseline, and c-baseline chibios)
  arm-F072/H.elf, H.bin       production images (H.bin hash-checked by run.sh)
  arm-F303/H4.elf, H4.bin
  arm-<T>/layout.o            arm/layout.c compiled like main.c
  host-<T>/liboracle_core.so  host build of the same C sources
  build-info.txt
and writes the fixture tree and MANIFEST.json to --out.

Which result governs is fixed per subject (docs/rust-port/VERIFICATION.md):
ARM-governed subjects are computed on the production image under Unicorn
and the host build must agree (except in the classes listed as exempt);
host-governed subjects are computed by the host build and both images must
agree; F303 gamma is governed by the exact rational reference.  Any
disagreement that is not exempt stops the generation.
"""

import argparse
import ctypes
import hashlib
import json
import os
import re
import struct
import sys
from fractions import Fraction

HERE = os.path.dirname(os.path.abspath(__file__))
ROOT = os.path.dirname(HERE)
sys.path[:0] = [HERE, os.path.join(ROOT, "arm")]

import fixture as fx      # noqa: E402
import gen_cal            # noqa: E402
import gen_fft            # noqa: E402
import models             # noqa: E402
import refmath            # noqa: E402
import verify             # noqa: E402
from armexec import ArmImage, Elf32   # noqa: E402

TARGETS = ("F072", "F303")
IMAGE = {"F072": "H", "F303": "H4"}
ACC_NAMES = ("acc_samp_s", "acc_samp_c", "acc_ref_s", "acc_ref_c")
INT32_MIN, INT32_MAX = -(1 << 31), (1 << 31) - 1
INT64_MIN, INT64_MAX = -(1 << 63), (1 << 63) - 1
U = 2.0 ** -24

ORACLES = {
    "host-c": "the C baseline compiled for x86-64 (tests/reference-c/host); governs portable integer subjects",
    "arm-image": "the unmodified production image executed under Unicorn (tests/reference-c/arm); governs float and target-specific integer subjects",
    "arm-gcc": "the production ARM compiler and flags (arm/layout.c compiled like main.c); governs struct layout",
    "exact": "exact rational arithmetic (py/refmath.py); governs F303 float subjects through the bounds in VERIFICATION.md",
    "arm-image+order": "the expected values follow the F072 compiled order (lead ruling b154e823); the target image is recorded beside them",
    "test-c+order": "test-only ARM F072 C build of pinned vna_math.c with rev_nibble corrected, executed under Unicorn; cross-checked against its compiled-order model and exact rational radix-2 DFT",
    "device": "bytes and console replies read from a real device; provenance in tests/reference-c/evidence",
}


def seed_for(subject, target):
    digest = hashlib.sha256(f"nanovna-t02:{subject}:{target}".encode()).digest()
    return int.from_bytes(digest[:8], "little")


def fail(msg):
    raise SystemExit(f"gen.py: {msg}")


# ---------------------------------------------------------------------------
# Oracle adapters
# ---------------------------------------------------------------------------

class Host:
    """ctypes view of host-<T>/liboracle_core.so."""

    def __init__(self, path, target):
        lib = ctypes.CDLL(path)
        self.lib, self.target = lib, target
        u32, i32, vp = ctypes.c_uint32, ctypes.c_int32, ctypes.c_void_p
        sig = {
            "ref_target": (ctypes.c_int, []), "ref_mxcsr": (u32, []), "ref_acc_size": (u32, []),
            "ref_points_max": (u32, []), "ref_audio_buffer_len": (u32, []),
            "ref_dsp_reset": (None, []), "ref_dsp_process": (None, [vp, u32]),
            "ref_dsp_get_acc": (None, [vp]), "ref_dsp_set_acc": (None, [vp]),
            "ref_gen_table": (None, [i32]), "ref_get_table": (None, [vp]),
            "ref_calc_gamma": (None, [vp]), "ref_sincosf": (None, [u32, vp]),
            "ref_checksum_step": (u32, [u32, vp, u32]), "ref_properties_checksum": (u32, [vp]),
            "ref_layout_names": (vp, []), "ref_layout_names_size": (u32, []),
            "ref_layout_pairs": (vp, []), "ref_layout_count": (u32, []),
            "ref_const_names": (vp, []), "ref_const_names_size": (u32, []),
            "ref_const_values": (vp, []), "ref_const_count": (u32, []),
        }
        for name, (res, args) in sig.items():
            fn = getattr(lib, name)
            fn.restype, fn.argtypes = res, args
        if lib.ref_target() != (72 if target == "F072" else 303):
            fail(f"{path} is not the {target} host build")
        mxcsr = lib.ref_mxcsr()
        # FTZ (bit 15), DAZ (bit 6) clear and round-to-nearest (bits 13-14 = 0):
        # the ARM targets neither flush subnormals nor round differently.
        if mxcsr & 0xE040:
            fail(f"host MXCSR 0x{mxcsr:04x} flushes subnormals or does not round to nearest")
        self.acc_size = lib.ref_acc_size()
        self.consts = dict(zip(self._strings(lib.ref_const_names(), lib.ref_const_names_size()),
                               self._u32s(lib.ref_const_values(), lib.ref_const_count())))
        names = self._strings(lib.ref_layout_names(), lib.ref_layout_names_size())
        pairs = self._u32s(lib.ref_layout_pairs(), 2 * lib.ref_layout_count())
        self.layout = [(n, pairs[2 * i], pairs[2 * i + 1]) for i, n in enumerate(names)]

    @staticmethod
    def _strings(ptr, size):
        raw = ctypes.string_at(ptr, size)
        return raw.rstrip(b"\0").decode("ascii").split("\0")

    @staticmethod
    def _u32s(ptr, count):
        return list(struct.unpack(f"<{count}I", ctypes.string_at(ptr, 4 * count)))

    def checksum_step(self, init, data, length):
        buf = ctypes.create_string_buffer(bytes(data) + b"\0" * 4, len(data) + 4)
        return self.lib.ref_checksum_step(init, buf, length)

    def table(self, offset):
        self.lib.ref_gen_table(offset)
        buf = (ctypes.c_int16 * 96)()
        self.lib.ref_get_table(buf)
        return list(buf)

    def accumulate(self, offset, blocks, repeat):
        self.lib.ref_gen_table(offset)
        self.lib.ref_dsp_reset()
        arrays = [(ctypes.c_int16 * len(b))(*b) for b in blocks]
        for _ in range(repeat):
            for a in arrays:
                self.lib.ref_dsp_process(a, len(a))
        out = ctypes.create_string_buffer(4 * self.acc_size)
        self.lib.ref_dsp_get_acc(out)
        return out.raw

    def gamma(self, acc_raw):
        self.lib.ref_dsp_set_acc(ctypes.create_string_buffer(acc_raw, len(acc_raw)))
        out = (ctypes.c_uint32 * 2)(0xA5A5A5A5, 0xA5A5A5A5)
        self.lib.ref_calc_gamma(out)
        return out[0], out[1]

    def sincos(self, angle_bits):
        out = (ctypes.c_uint32 * 2)()
        self.lib.ref_sincosf(angle_bits, out)
        return out[0], out[1]


class Arm:
    """Calls into one production image (armexec.ArmImage)."""

    def __init__(self, elf_path, bin_path, target):
        self.im = ArmImage(elf_path, target)
        self.target = target
        self.acc_size = 4 if target == "F072" else 8
        # The emulated flash must be exactly the pinned .bin image.
        with open(bin_path, "rb") as fh:
            image = fh.read()
        if self.im.read(0x08000000, len(image)) != image:
            fail(f"{target}: the ELF load image differs from {bin_path}")
        self.acc = []
        for name in ACC_NAMES:
            addr, size = self.im.addr(name), self.im.sym_size(name)
            if size != self.acc_size:
                fail(f"{target}: {name} has size {size}")
            self.acc.append(addr)
        self.tbl = self.im.addr("sincos_tbl")
        if self.im.sym_size("sincos_tbl") != 192:
            fail(f"{target}: sincos_tbl is not int16_t[48][2]")

    def checksum_step(self, init, data, length):
        im = self.im
        im.scratch_reset()
        p = im.alloc(bytes(data) + b"\xee" * 4, align=4)
        return im.call("properties_checksum_step", iargs=(init, p, length), result="u32", writable=[])

    def table(self, offset):
        self.im.write(self.tbl, self.im.poison(192))
        self.im.call("generate_DSP_Table", iargs=(offset,), writable=[(self.tbl, 192)],
                     must_write=[(self.tbl, 192)])
        return list(struct.unpack("<96h", self.im.read(self.tbl, 192)))

    def accumulate(self, offset, blocks, repeat):
        im = self.im
        self.table(offset)
        acc_ranges = [(a, self.acc_size) for a in self.acc]
        for a in self.acc:
            im.write(a, im.poison(self.acc_size))
        im.call("reset_dsp_accumerator", writable=acc_ranges, must_write=acc_ranges)
        im.scratch_reset()
        ptrs = [im.alloc(struct.pack(f"<{len(b)}h", *b), align=4) for b in blocks]
        for _ in range(repeat):
            for p, b in zip(ptrs, blocks):
                im.call("dsp_process", iargs=(p, len(b)), writable=acc_ranges)
        return b"".join(im.read(a, self.acc_size) for a in self.acc)

    def gamma(self, acc_raw):
        im = self.im
        s = self.acc_size
        for i, a in enumerate(self.acc):
            im.write(a, acc_raw[i * s:(i + 1) * s])
        im.scratch_reset()
        out = im.alloc(im.poison(8), align=4)      # a different poison on every call
        im.call("calculate_gamma", iargs=(out,), writable=[(out, 8)], must_write=[(out, 8)])
        return struct.unpack("<2I", im.read(out, 8))

    def sincos(self, angle_bits):
        im = self.im
        im.scratch_reset()
        ps, pc = im.alloc(im.poison(4), align=4), im.alloc(im.poison(4), align=4)
        w = [(ps, 4), (pc, 4)]
        if self.target == "F072":
            im.call("vna_sincosf", iargs=(angle_bits, ps, pc), writable=w, must_write=w)
        else:
            im.call("vna_sincosf", iargs=(ps, pc), fargs=(angle_bits,), writable=w, must_write=w)
        return struct.unpack("<I", im.read(ps, 4))[0], struct.unpack("<I", im.read(pc, 4))[0]


# ---------------------------------------------------------------------------
# Subjects
# ---------------------------------------------------------------------------

class Ctx:
    def __init__(self, build):
        self.build = build
        self.host = {t: Host(os.path.join(build, f"host-{t}", "liboracle_core.so"), t) for t in TARGETS}
        self.arm = {t: Arm(os.path.join(build, f"arm-{t}", IMAGE[t] + ".elf"),
                           os.path.join(build, f"arm-{t}", IMAGE[t] + ".bin"), t) for t in TARGETS}
        self.crosscheck = {}
        # sin_table_512 parsed from the C source, checked against both images
        self.sin_table = models.read_sin_table(os.path.join(build, "src", "vna_math.c"))
        packed = struct.pack("<129f", *self.sin_table)
        for t in TARGETS:
            if self.arm[t].im.elf.symbol_bytes("sin_table_512") != packed:
                fail(f"{t}: sin_table_512 in the image differs from the parsed source")

    def record(self, relpath, **info):
        self.crosscheck[relpath] = info


def gen_constants(ctx, t):
    f = fx.Fixture(f"storage/constants-{t}.vec", "storage.constants", t, "host-c", None,
                   ["name:str", "value:x32"],
                   notes=["integer constants of nanovna.h and hardware.h for this target"])
    for name, value in ctx.host[t].consts.items():
        f.add(name, fx.tok_x32(value))
    return f


def gen_layout(ctx, t):
    obj = Elf32(os.path.join(ctx.build, f"arm-{t}", "layout.o"))
    names = obj.symbol_bytes("refc_layout_names").rstrip(b"\0").decode("ascii").split("\0")
    count = struct.unpack("<I", obj.symbol_bytes("refc_layout_count"))[0]
    pairs = struct.unpack(f"<{2 * count}I", obj.symbol_bytes("refc_layout_pairs"))
    arm = [(n, pairs[2 * i], pairs[2 * i + 1]) for i, n in enumerate(names)]
    if arm != ctx.host[t].layout:
        diff = [(a, h) for a, h in zip(arm, ctx.host[t].layout) if a != h]
        fail(f"{t}: host struct layout differs from the ARM compiler: {diff[:4]}")
    sizes = {n: s for n, _o, s in arm}
    image = ctx.arm[t].im
    for sym, typ in (("config", "config_t"), ("current_props", "properties_t")):
        if image.sym_size(sym) != sizes[typ]:
            fail(f"{t}: image object {sym} has {image.sym_size(sym)} bytes, {typ} is {sizes[typ]}")
    f = fx.Fixture(f"storage/layout-{t}.vec", "storage.layout", t, "arm-gcc", None,
                   ["name:str", "offset:u32", "size:u32"],
                   notes=["a row without a dot is the structure itself (offset 0, sizeof)",
                          "host x86-64 layout and the image object sizes of config/current_props agree"])
    for n, o, s in arm:
        f.add(n, o, s)
    ctx.record(f.relpath, host_equal=len(arm), image_sizes_checked=["config", "current_props"])
    return f


def gen_checksum(ctx):
    seed = seed_for("storage.checksum", "both")
    rng = fx.SplitMix64(seed)
    rows = []

    def data(n):
        return bytes(rng.below(256) for _ in range(n))

    for init in (0, 1, 0x80000000, 0xFFFFFFFF, rng.next() & 0xFFFFFFFF):
        rows.append(("empty", init, 0, b""))
    for _ in range(40):
        n = 4 * rng.between(1, 16)
        rows.append(("words", rng.choice([0, rng.next() & 0xFFFFFFFF]), n, data(n)))
    for _ in range(40):
        n = rng.between(1, 63)
        while n % 4 == 0:
            n = rng.between(1, 63)
        # the padding bytes up to the word boundary are part of the input:
        # properties_checksum_step reads the last word whole
        rows.append(("tail", rng.next() & 0xFFFFFFFF, n, data((n + 3) // 4 * 4)))
    for n in (4, 8, 16, 32):
        rows.append(("carry", 0xFFFFFFFF, n, b"\xff" * n))
        rows.append(("rotate", 0x80000000, n, b"\x00" * n))
    for _ in range(8):
        rows.append(("config", 0, 112, data(112)))
    size72 = ctx.host["F072"].consts["SAVE_PROP_CONFIG_SIZE"]
    props = {t: dict((n, s) for n, _o, s in ctx.host[t].layout)["properties_t"] for t in TARGETS}
    for t in TARGETS:
        n = props[t] - 4
        rows.append((f"properties_{t}", 0, n, data(n)))
    assert size72 == 0x1800
    f = fx.Fixture("storage/checksum.vec", "storage.checksum", "both", "host-c", seed,
                   ["class:str", "init:x32", "len:u32", "data:bytes", "checksum:x32"],
                   notes=["value = ROR(value, 31) + word over ceil(len/4) little-endian words",
                          "data holds ceil(len/4)*4 bytes: the bytes after len are read too",
                          "identical on both targets; both images were run on every row"])
    for cls, init, n, d in rows:
        want = ctx.host["F072"].checksum_step(init, d, n)
        for t in TARGETS:
            for got, who in ((ctx.host[t].checksum_step(init, d, n), f"host {t}"),
                             (ctx.arm[t].checksum_step(init, d, n), f"image {t}"),
                             (models.checksum_step(init, d, n), "model")):
                if got != want:
                    fail(f"checksum {cls} len {n}: {who} 0x{got:08x} != host 0x{want:08x}")
        f.add(cls, fx.tok_x32(init), n, fx.tok_bytes(d), fx.tok_x32(want))
    ctx.record(f.relpath, images_equal=len(rows), model_equal=len(rows))
    return f


# Offsets whose F303 table (vna_sincosf contracted to vfma.f32) differs from
# the unfused evaluation in one entry.  Found by py/scan_fused_offsets.py
# over -200000..200000 at the C baseline: 149 offsets, none in the IF menu
# (4000*k).  A subset is kept as class "fused" for both targets.
FUSED_OFFSETS = (3043, 6410, 8989, 9206, 9820, 14852, 17546, 20876, 24848, 25057, 25931, 28451,
                 30230, 33267, 34447, 34986, 193751, -916, -5266, -6716, -7109, -193751)


def table_offsets(rng):
    rows = [("menu", 4000 * k) for k in range(1, 9)]
    rows += [("special", o) for o in (0, 1, -1, 2, 1000, 7000, 12345, -12000, -4000, 96000,
                                      191999, 192000, 384000, 100000, 1000000)]
    rows += [("random", rng.between(-200000, 200000)) for _ in range(24)]
    rows += [("extreme", o) for o in (INT32_MAX, INT32_MIN, INT32_MAX - 1, INT32_MIN + 1)]
    rows += [("extreme", rng.between(INT32_MIN, INT32_MAX)) for _ in range(6)]
    rows += [("fused", o) for o in FUSED_OFFSETS]
    return rows


def gen_table(ctx, t):
    seed = seed_for("dsp.table", t)
    rng = fx.SplitMix64(seed)
    oracle = "arm-image" if t == "F072" else "arm-image+order"
    f = fx.Fixture(f"dsp/table-{t}.vec", "dsp.table", t, oracle, seed,
                   ["class:str", "offset:i32", "table:i16[96]", "image_table:i16[96]", "source_table:i16[96]"],
                   notes=["generate_DSP_Table(offset): sincos_tbl[48][2] as sin0 cos0 sin1 cos1 ...",
                          "table (expected, exact): the F072 compiled order, step = (float)offset * fl(1/192000) "
                          "(GCC folds the division) and vna_sincosf without contraction; the same on both targets",
                          "image_table: this target's image; F303 contracts the two interpolations of vna_sincosf "
                          "(vfma.f32) and differs from table in class fused (offsets found by "
                          "py/scan_fused_offsets.py, none in the IF menu)",
                          "source_table: the written C order (true division), informational; equal to table "
                          "at the IF menu offsets and the 12 kHz default"])
    rows = table_offsets(rng)
    host_equal = source_differs = image_differs = 0
    for cls, off in rows:
        image = ctx.arm[t].table(off)
        host = ctx.host[t].table(off)
        if models.dsp_table(off, ctx.sin_table, fused=(t == "F303")) != image:
            fail(f"table {t} offset {off}: the Python model of the image differs from the image")
        expected = models.dsp_table(off, ctx.sin_table, fused=False)
        if t == "F072" and expected != image:
            fail(f"table F072 offset {off}: the F072 compiled order differs from the image")
        if host != expected:
            fail(f"table {t} offset {off}: the host build (no contraction) differs from the F072 order")
        # On F303 the image must differ exactly in the fused rows (they discriminate).
        if t == "F303" and (image != expected) != (cls == "fused"):
            fail(f"table F303 offset {off} ({cls}): image/F072-order agreement not as expected")
        source = models.dsp_table(off, ctx.sin_table, fused=False, divide=True)
        if (cls == "menu" or off == 12000) and source != expected:
            fail(f"table {t} offset {off}: the written order differs at an operational offset")
        host_equal += host == image
        image_differs += image != expected
        source_differs += source != expected
        f.add(cls, off, expected, image, source)
    ctx.record(f.relpath, model_of_image_equal=len(rows), host_equal_expected=len(rows),
               image_differs_from_expected=image_differs, source_differs_from_expected=source_differs)
    return f


def make_blocks(rng, kind, table, nblocks):
    """Sample buffers (96 int16: ref0 smp0 ref1 smp1 ...), integer arithmetic only."""
    out = []
    for _ in range(nblocks):
        if kind == "noise":
            b = [rng.i16() for _ in range(96)]
        elif kind == "tone":
            # ref and smp: tones at the IF built from the table itself
            ar, br = rng.between(-32768, 32767), rng.between(-32768, 32767)
            sh = rng.between(0, 12)
            as_, bs = rng.between(-32768, 32767) >> sh, rng.between(-32768, 32767) >> sh
            b = []
            for i in range(48):
                s, c = table[2 * i], table[2 * i + 1]
                ref = (ar * c - br * s) >> 15
                smp = (as_ * c - bs * s) >> 15
                b += [max(-32768, min(32767, ref + rng.between(-2, 2))),
                      max(-32768, min(32767, smp + rng.between(-2, 2)))]
        elif kind == "max":
            # full-scale samples with the sign of the table: largest block sums
            hi, lo = (32767, -32768) if rng.below(2) else (-32768, 32767)
            b = []
            for i in range(48):
                s, c = table[2 * i], table[2 * i + 1]
                b += [hi if c >= 0 else lo, hi if s >= 0 else lo]
        elif kind == "dc":
            v = rng.choice([32767, -32768, 32767, rng.i16()])
            b = [v] * 96
        elif kind == "zero":
            b = [0] * 96
        elif kind == "impulse":
            b = [0] * 96
            b[rng.below(96)] = rng.choice([32767, -32768, rng.i16()])
        else:
            raise ValueError(kind)
        out.append(b)
    return out


def accumulate_rows(rng):
    menu = [4000 * k for k in range(1, 9)]
    rows = []
    for _ in range(30):
        rows.append(("noise", rng.choice(menu + [rng.between(-200000, 200000)]), 1, "noise", rng.between(1, 3)))
    for _ in range(40):
        rows.append(("tone", rng.choice(menu), rng.choice([1, 1, 2, 4]), "tone", rng.between(1, 2)))
    for off in (0, 4000, 12000, 24000):
        rows.append(("overflow", off, rng.between(1, 3), "max", 1))
    for _ in range(6):
        rows.append(("overflow", rng.choice([0] + menu), 1, "dc", 1))
    for kind in ("tone", "noise", "max", "tone", "dc"):
        rows.append(("long", rng.choice(menu), 512, kind, 1))
    rows.append(("long", 12000, 256, "tone", 2))
    rows.append(("zero", 12000, 1, "zero", 1))
    rows.append(("zero", 0, 3, "zero", 2))
    for _ in range(5):
        rows.append(("impulse", rng.choice(menu), 1, "impulse", 1))
    for off in (INT32_MAX, INT32_MIN, 1, -1):
        rows.append(("offset", off, 1, "noise", 1))
    return rows


def gen_accumulate(ctx, t):
    seed = seed_for("dsp.accumulate", t)
    rng = fx.SplitMix64(seed)
    acc_t = "f32" if t == "F072" else "i64"
    f = fx.Fixture(f"dsp/accumulate-{t}.vec", "dsp.accumulate", t, "arm-image", seed,
                   ["class:str", "offset:i32", "repeat:u32", "nblocks:u32", "samples:i16[96*nblocks]",
                    f"acc:{acc_t}[4]"],
                   notes=["generate_DSP_Table(offset) (offsets where the table does not depend on contraction); "
                          "reset_dsp_accumerator(); then repeat times: "
                          "dsp_process(block, 96) for each of the nblocks blocks in order",
                          "samples per block: ref0 smp0 ref1 smp1 ... (capture[2i] = ref, capture[2i+1] = smp)",
                          "acc order: samp_s samp_c ref_s ref_c",
                          "F072: per-block int32 sums of (x*table)/16, wrapping, added to float accumulators"
                          if t == "F072" else
                          "F303: SMLAL into int64 accumulators, no /16"])
    rows = accumulate_rows(rng)
    for cls, off, repeat, kind, nblocks in rows:
        table = ctx.arm[t].table(off)
        if table != models.dsp_table(off, ctx.sin_table, fused=False):
            fail(f"accumulate {t} offset {off}: the image table depends on contraction; choose another offset")
        blocks = make_blocks(rng, kind, table, nblocks)
        arm = ctx.arm[t].accumulate(off, blocks, repeat)
        if ctx.host[t].accumulate(off, blocks, repeat) != arm:
            fail(f"accumulate {t} {cls}: host differs from the image")
        if t == "F072":
            vals = struct.unpack("<4I", arm)
            model = [models.bits(v) for v in models.accumulate_f072(table, blocks, repeat)]
            toks = [fx.tok_f32(v) for v in vals]
        else:
            vals = struct.unpack("<4q", arm)
            model = models.accumulate_f303(table, blocks, repeat)
            toks = [str(v) for v in vals]
        if list(vals) != list(model):
            fail(f"accumulate {t} {cls}: the Python model differs from the image")
        f.add(cls, off, repeat, nblocks, [x for b in blocks for x in b], toks)
    ctx.record(f.relpath, host_equal=len(rows), model_equal=len(rows))
    return f


# -- gamma -------------------------------------------------------------------

def rand_int_bits(rng, nbits):
    """Random integer with exactly nbits magnitude bits (nbits <= 63) and a random sign."""
    if nbits <= 0:
        return 0
    if nbits > 63:
        raise ValueError(nbits)
    v = (1 << (nbits - 1)) | rng.below(1 << (nbits - 1)) if nbits > 1 else 1
    return v if rng.below(2) else -v


def gamma_inputs(rng, maxbits):
    """(class, samp_s, samp_c, ref_s, ref_c) integer cases, |values| < 2^maxbits."""
    rows = []
    for _ in range(12):
        rows.append(("zero_ref", rand_int_bits(rng, rng.between(0, 40)), rand_int_bits(rng, rng.between(0, 40)), 0, 0))
    rows.append(("zero_ref", 0, 0, 0, 0))
    for _ in range(12):
        rows.append(("zero_samp", 0, 0, rand_int_bits(rng, rng.between(1, 40)), rand_int_bits(rng, rng.between(1, 40))))
    for _ in range(40):
        rb = rng.between(1, 44)
        r = (rand_int_bits(rng, rb), 0) if rng.below(2) else (0, rand_int_bits(rng, rb))
        rows.append(("axis_ref", rand_int_bits(rng, rng.between(0, 44)), rand_int_bits(rng, rng.between(0, 44)), *r))
    for _ in range(80):
        rows.append(("small", rng.between(-1024, 1024), rng.between(-1024, 1024),
                     rng.between(-1024, 1024), rng.between(-1024, 1024)))
    # |Gamma| stratified over 2^-40 .. 2^7 (about -240 dB .. +42 dB) with |R| up to 2^44.
    # rb >= 1 - g keeps sb = rb + g >= 1, and each sample component gets at least
    # one bit, so no row collapses to S = 0 (R12 M2; S = 0 is class zero_samp).
    for _ in range(600):
        g = rng.between(-40, 7)
        rb = rng.between(max(8, 1 - g), 44)
        sb = rb + g
        rows.append(("stratified", rand_int_bits(rng, rng.between(max(1, sb - 3), sb)),
                     rand_int_bits(rng, rng.between(max(1, sb - 3), sb)),
                     rand_int_bits(rng, rng.between(rb - 3, rb)), rand_int_bits(rng, rng.between(rb - 3, rb))))
    # cancellation: S = k*R (real Gamma) or S = j*k*R (imaginary), perturbed
    for _ in range(120):
        rb = rng.between(4, 40)
        rs, rc = rand_int_bits(rng, rb), rand_int_bits(rng, rb)
        k = rng.choice([1, -1, 2, 3, -5, 7])
        d = [rng.between(-2, 2) for _ in range(2)]
        if rng.below(2):
            rows.append(("cancel", k * rs + d[0], k * rc + d[1], rs, rc))
        else:
            rows.append(("cancel", k * rc + d[0], -k * rs + d[1], rs, rc))
    # binary32 conversion edges of the accumulators
    edges = []
    for e in range(24, min(maxbits, 63)):
        edges += [(1 << e) - 1, 1 << e, (1 << e) + 1]
    edges += [(1 << 25) + 1, (1 << 25) + 2, (1 << 25) + 3, (1 << 25) + 6, (1 << 24) + 1, (1 << 24) + 3]
    for _ in range(120):
        vals = [rng.choice(edges) * rng.choice([1, -1]) if rng.below(4) else rand_int_bits(rng, rng.between(1, 44))
                for _ in range(4)]
        rows.append(("convert", *vals))
    # accumulators of real sweeps: |acc| up to 2^45
    for _ in range(200):
        rows.append(("reachable", *(rand_int_bits(rng, rng.between(20, 45)) for _ in range(4))))
    return rows


def gen_gamma_f072(ctx):
    t = "F072"
    seed = seed_for("dsp.gamma", t)
    rng = fx.SplitMix64(seed)
    cases = []
    for cls, ss, sc, rs, rc in gamma_inputs(rng, 41):
        cases.append((cls, [models.bits(models.int_to_f32(v)) for v in (ss, sc, rs, rc)]))
    # Out of the reachable domain (the accumulators hold integer sums):
    # signed zeros, fractions, subnormals, overflow, infinities and NaNs.
    special = [0x00000000, 0x80000000, 0x00000001, 0x80000001, 0x007FFFFF, 0x00800000, 0x1F800000,
               0x5F800000, 0x5F7FFFFF, 0x7F7FFFFF, 0xFF7FFFFF, 0x7F800000, 0xFF800000, 0x7FC00000,
               0xFFC00000, 0x7F800001, 0x7FA5A5A5, 0x3F800000, 0xBF800000, 0x3F000000]
    for _ in range(150):
        cases.append(("ood_special", [rng.choice(special) if rng.below(3) else (rng.next() & 0xFFFFFFFF)
                                      for _ in range(4)]))
    for _ in range(100):
        cases.append(("ood_random", [rng.next() & 0xFFFFFFFF for _ in range(4)]))
    f = fx.Fixture("dsp/gamma-F072.vec", "dsp.gamma", t, "arm-image", seed,
                   ["class:str", "acc:f32[4]", "rule:str", "exact:f64[2]", "tol:f64", "gamma:f32[2]"],
                   notes=["acc order: samp_s samp_c ref_s ref_c (binary32 accumulators)",
                          "gamma (expected): the production F072 image (H.elf calculate_gamma 0x08009584): "
                          "fmul fmul fadd, guard, fdiv 1/rr, then products, sum and multiply by 1/rr",
                          "rule zero: +0.0 +0.0 bit for bit (ref_s = ref_c = 0); rule exact: gamma bit for bit; "
                          "rule nan_any (classes ood_*, unreachable): bit for bit, a NaN matches any NaN",
                          "exact, tol (informational on F072): S/R from the accumulator values rounded to binary64, "
                          "and B*u*|S|/|R| with B = 6.001; the image is within it on every exact row"])
    nan_rows = 0
    worst = {"image": 0.0, "host": 0.0}
    for cls, acc in cases:
        raw = struct.pack("<4I", *acc)
        arm = ctx.arm[t].gamma(raw)
        host = ctx.host[t].gamma(raw)
        m = models.gamma_f072(*(models.value(b) for b in acc))
        model = tuple(models.bits(x) for x in m)
        for who, got in (("host", host), ("model", model)):
            for a, g in zip(arm, got):
                a_nan = (a & 0x7F800000) == 0x7F800000 and a & 0x7FFFFF
                g_nan = (g & 0x7F800000) == 0x7F800000 and g & 0x7FFFFF
                if a != g and not (a_nan and g_nan):
                    fail(f"gamma F072 {cls} {acc}: {who} {got} != image {arm}")
        if any((a & 0x7F800000) == 0x7F800000 and a & 0x7FFFFF for a in arm):
            nan_rows += 1
            if not cls.startswith("ood_"):
                fail(f"gamma F072 {cls}: NaN in the reachable domain")
        vals = [models.value(b) for b in acc]
        if cls.startswith("ood_"):
            rule, e0, e1, tol = "nan_any", 0.0, 0.0, 0.0
        else:
            if any(v != int(v) or abs(v) > refmath.GAMMA_DOMAIN_MAX for v in vals):
                fail(f"gamma F072 {cls}: input outside the integer domain")
            ex = refmath.gamma_exact(*(int(v) for v in vals))
            if ex is None:
                rule, e0, e1, tol = "zero", 0.0, 0.0, 0.0
                if tuple(arm) != (0, 0):
                    fail(f"gamma F072 zero_ref: image returned {arm}")
            else:
                g0, g1, mag2 = ex
                mag = refmath.frac_sqrt_upper(mag2)
                tol = refmath.gamma_tolerance(mag, units=refmath.GAMMA_BOUND_UNITS_F072)
                rule, e0, e1 = "exact", float(g0), float(g1)
                for who, got in (("image", arm), ("host", host)):
                    for k, (gb, ek) in enumerate(zip(got, (g0, g1))):
                        gv = models.value(gb)
                        if gv != gv or gv in (float("inf"), float("-inf")):
                            fail(f"gamma F072 {cls}: {who} gamma[{k}] not finite")
                        err = abs(refmath.Fraction(gv) - ek)
                        if err > refmath.Fraction(tol):
                            fail(f"gamma F072 {cls} {acc}: {who} gamma[{k}] error {float(err):.3e} > tol {tol:.3e}")
                        if mag > 0:
                            worst[who] = max(worst[who], float(err) / (U * mag))
        f.add(cls, [fx.tok_f32(b) for b in acc], rule, [fx.tok_f64(e0), fx.tok_f64(e1)], fx.tok_f64(tol),
              [fx.tok_f32(b) for b in arm])
    ctx.record(f.relpath, host_equal=len(cases), model_equal=len(cases), nan_rows=nan_rows,
               nan_rule="NaN payloads not compared", image_within_bound=True, host_within_bound=True,
               image_worst_units=round(worst["image"], 3), host_worst_units=round(worst["host"], 3))
    return f


def gamma_f303_extremes(rng):
    big = [INT64_MAX, INT64_MIN, INT64_MIN + 1, (1 << 62), -(1 << 62), (1 << 61) + 1]
    rows = []
    for _ in range(24):
        rows.append(("extreme", *(rng.choice(big) if rng.below(2) else rand_int_bits(rng, rng.between(1, 63))
                                  for _ in range(4))))
    rows.append(("extreme", INT64_MIN, INT64_MIN, INT64_MIN, INT64_MIN))
    rows.append(("extreme", 1, -1, INT64_MIN, INT64_MIN))
    rows.append(("extreme", INT64_MAX, INT64_MAX, 1, 0))
    for _ in range(24):
        rows.append(("domain_edge", *(rand_int_bits(rng, rng.between(55, 60)) for _ in range(4))))
    edge = [1 << 60, -(1 << 60), (1 << 60) - 1, -(1 << 60) + 1]
    for _ in range(8):
        rows.append(("domain_edge", *(rng.choice(edge) for _ in range(4))))
    return rows


def gen_gamma_f303(ctx):
    t = "F303"
    seed = seed_for("dsp.gamma", t)
    rng = fx.SplitMix64(seed)
    cases = gamma_inputs(rng, 60) + gamma_f303_extremes(rng)
    f = fx.Fixture("dsp/gamma-F303.vec", "dsp.gamma", t, "exact", seed,
                   ["class:str", "acc:i64[4]", "rule:str", "exact:f64[2]", "tol:f64", "gamma:f32[2]"],
                   notes=["acc order: samp_s samp_c ref_s ref_c (int64 accumulators)",
                          "rule zero: the result must be +0.0 +0.0 bit for bit (ref_s = ref_c = 0)",
                          "rule bound: |gamma[k] - exact[k]| <= tol for k = 0, 1, with gamma[k] finite",
                          "exact: S/R (S = samp_c + j samp_s, R = ref_c + j ref_s) rounded to binary64",
                          "tol: B*u*|S|/|R| (+ 2^-149 in class extreme); B and the derivation are in VERIFICATION.md",
                          "gamma: the production F303 image (fused multiply-add); informational, the criterion is the rule"])
    worst = {"arm": 0.0, "host": 0.0}
    for cls, ss, sc, rs, rc in cases:
        raw = struct.pack("<4q", ss, sc, rs, rc)
        arm = ctx.arm[t].gamma(raw)
        host = ctx.host[t].gamma(raw)
        ex = refmath.gamma_exact(ss, sc, rs, rc)
        if ex is None:
            rule, e0, e1, tol = "zero", 0.0, 0.0, 0.0
            for who, got in (("image", arm), ("host", host)):
                if tuple(got) != (0, 0):
                    fail(f"gamma F303 zero_ref: {who} returned {got}")
        else:
            g0, g1, mag2 = ex
            mag = refmath.frac_sqrt_upper(mag2)
            extended = max(abs(ss), abs(sc), abs(rs), abs(rc)) > refmath.GAMMA_DOMAIN_MAX
            if cls in ("extreme", "domain_edge"):
                cls = "extreme" if extended else "domain_edge"   # named by domain
            elif extended:
                fail(f"gamma F303 {cls}: case outside the 2^60 domain")
            tol = refmath.gamma_tolerance(mag, extended=extended)
            rule, e0, e1 = "bound", float(g0), float(g1)
            for who, got in (("image", arm), ("host", host)):
                for k, (gb, ek) in enumerate(zip(got, (g0, g1))):
                    gv = models.value(gb)
                    if gv != gv or gv in (float("inf"), float("-inf")):
                        fail(f"gamma F303 {cls}: {who} gamma[{k}] not finite")
                    err = abs(refmath.Fraction(gv) - ek)
                    if err > refmath.Fraction(tol):
                        fail(f"gamma F303 {cls} {(ss, sc, rs, rc)}: {who} gamma[{k}] error {float(err):.3e} > tol {tol:.3e}")
                    if mag > 0:
                        worst["arm" if who == "image" else "host"] = max(
                            worst["arm" if who == "image" else "host"], float(err) / (U * mag))
        f.add(cls, [str(v) for v in (ss, sc, rs, rc)], rule, [fx.tok_f64(e0), fx.tok_f64(e1)],
              fx.tok_f64(tol), [fx.tok_f32(b) for b in arm])
    ctx.record(f.relpath, image_within_bound=len(cases), host_within_bound=len(cases),
               image_worst_units=round(worst["arm"], 3), host_worst_units=round(worst["host"], 3))
    return f


# -- vna_sincosf ---------------------------------------------------------------

def gen_sincos(ctx, t):
    seed = seed_for("math.sincos", t)
    rng = fx.SplitMix64(seed)
    cases = []
    for _ in range(200):                       # k * 2^-24 in [0, 1)
        cases.append(("unit", models.bits(rng.below(1 << 24) / (1 << 24))))
    for _ in range(60):                        # tiny angles
        cases.append(("small", rng.between(0x00000001, 0x3C800000)))
    for _ in range(80):
        cases.append(("negative", models.bits(-rng.below(1 << 24) / (1 << 24))))
    for _ in range(40):
        cases.append(("negative", models.bits(models.f32(-rng.below(1 << 30) / (1 << 20)))))
    for _ in range(60):
        cases.append(("large", models.bits(models.f32(rng.below(1 << 44) / (1 << 20)))))
    for _ in range(20):
        cases.append(("large", models.bits(float(rng.between(1 << 24, (1 << 31) - 1) & ~0xFF))))
    # octant and table-index (1/512 turn) boundaries
    for angle in [k / 8.0 for k in range(0, 9)] + [j / 512.0 for j in range(1, 512, 37)]:
        b = models.bits(angle)
        for nb in (b - 1, b, b + 1):           # the angle and its neighbours
            if nb >= 0:
                cases.append(("boundary", nb))
    cases += [("boundary", 0x80000000), ("boundary", 0x3F7FFFFF), ("boundary", 0xBF7FFFFF), ("boundary", 0xBF800000)]
    # Outside int32 range and non-finite: (int32_t)angle is undefined in C;
    # the images saturate, x86-64 returns INT32_MIN.  Host exempt.
    # 0xCF000001 (-2^31 (1 + 2^-23)): libgcc's unsigned conversion gives an
    # unsaturated negative table index there (review R25).
    for b in (0x4F000000, 0xCF000000, 0xCF000001, 0x4F800000, 0xCF800000, 0x7149F2CA, 0x7F7FFFFF,
              0xFF7FFFFF, 0x7F800000, 0xFF800000, 0x7FC00000, 0xFFC00000, 0x7F800001):
        cases.append(("ood", b))
    vcvt_differs = ("0xcf000001", "0xcf800000")   # named in the F303 note; checked against the images below
    f = fx.Fixture(f"math/sincos-{t}.vec", "math.sincos", t, "arm-image" if t == "F072" else "exact", seed,
                   ["class:str", "angle:f32", "rule:str", "oracle:str", "exact:f64[2]", "tol:f64[2]",
                    "sin:f32", "cos:f32"],
                   notes=["vna_sincosf(angle, &sin, &cos); angle in turns (1.0 = 360 degrees)",
                          "F303: both interpolations are contracted (vfma.f32): bit-exact needs fused multiply-add"
                          if t == "F303" else "F072: soft float, every operation rounded",
                          ("rule exact (F072): sin and cos bit for bit as the image (H.elf vna_sincosf), "
                           "the F072 compiled order without contraction" if t == "F072" else
                           "rule bound (F303): |sin - exact[0]| <= tol[0] and |cos - exact[1]| <= tol[1], finite"),
                          "exact: the binary32 range reduction as compiled, then exact interpolation; "
                          "tol: 1.001*u*(|exact| + |frac*d|) + 2^-149 (VERIFICATION.md)"
                          + ("; informational on F072" if t == "F072" else ""),
                          "rule nan_any (class ood: |angle| >= 2^31 or not finite): bit for bit as the oracle; "
                          "a NaN matches any NaN",
                          ("oracle image: H.elf; exact rows are judged by the image too"
                           if t == "F072" else
                           "oracle exact: rule bound; oracle image: H4.elf, for non-NaN angles above -2^31; "
                           "oracle contract: NaN or angle <= -2^31, judged by H.elf, whose libgcc conversions "
                           "(__aeabi_f2iz, __aeabi_f2uiz) the port uses on both boards (COMPAT.md, "
                           f"\"F303 float-to-integer conversion\"); H4.elf's VCVT differs at angles "
                           f"{', '.join(vcvt_differs)}"),
                          "sin, cos: this target's image, except oracle contract (H.elf)"])
    conv, fused = ("f072", False) if t == "F072" else ("vcvt", True)
    host_equal = model_equal = conv_model_equal = 0
    contract_rows, contract_differs = 0, []
    same = lambda xs, ys: all(models.same_nan_any(models.value(x), models.value(y))   # noqa: E731
                              for x, y in zip(xs, ys))
    for cls, b in cases:
        arm = ctx.arm[t].sincos(b)
        host = ctx.host[t].sincos(b)
        if host == arm:
            host_equal += 1
        elif t == "F072" and cls != "ood":
            fail(f"sincos {t} angle 0x{b:08x}: host {host} != image {arm}")
        # Every row: the model of the compiled code, with this image's
        # float-to-integer conversions, reproduces the image.
        m = models.sincosf_any(b, ctx.sin_table, fused, conv)
        if not same([models.bits(x) for x in m], arm):
            fail(f"sincos {t} angle 0x{b:08x}: the {conv} conversion model differs from the image")
        conv_model_equal += 1
        expected, oracle = arm, ("exact" if t == "F303" and cls != "ood" else "image")
        if cls != "ood":
            m = models.sincosf(models.value(b), ctx.sin_table, fused=(t == "F303"))
            if tuple(models.bits(x) for x in m) != tuple(arm):
                fail(f"sincos {t} angle 0x{b:08x}: the Python model differs from the image")
            model_equal += 1
            (es, ec), (ps, pc) = refmath.sincos_exact(models.value(b), ctx.sin_table)
            tols = (refmath.sincos_tolerance(es, ps), refmath.sincos_tolerance(ec, pc))
            for who, got in (("image", arm), ("host", host)):
                for k, (gb, ek, tk) in enumerate(zip(got, (es, ec), tols)):
                    if abs(refmath.Fraction(models.value(gb)) - ek) > refmath.Fraction(tk):
                        fail(f"sincos {t} angle 0x{b:08x}: {who} output {k} outside the bound")
            rule = "exact" if t == "F072" else "bound"
            exact, tol = [fx.tok_f64(float(es)), fx.tok_f64(float(ec))], [fx.tok_f64(x) for x in tols]
        else:
            rule, exact, tol = "nan_any", [fx.tok_f64(0.0)] * 2, [fx.tok_f64(0.0)] * 2
            if t == "F303" and verify.outside_f303_sincos_domain(b):
                # The contract (COMPAT.md): the F072 libgcc conversions on both
                # boards.  The expected values come from H.elf; the model with
                # the disassembled libgcc conversions must reproduce them fused
                # and unfused, so the bit-exact rule does not depend on contraction.
                expected, oracle = ctx.arm["F072"].sincos(b), "contract"
                for fz in (False, True):
                    mc = models.sincosf_any(b, ctx.sin_table, fz, "f072")
                    if not same([models.bits(x) for x in mc], expected):
                        fail(f"sincos F303 angle 0x{b:08x}: the F072 rule ({'fused' if fz else 'unfused'}) "
                             "differs from H.elf")
                contract_rows += 1
                if not same(expected, arm):
                    contract_differs.append(f"0x{b:08x}")
        f.add(cls, fx.tok_f32(b), rule, oracle, exact, tol, fx.tok_f32(expected[0]), fx.tok_f32(expected[1]))
    if t == "F303" and tuple(contract_differs) != vcvt_differs:
        fail(f"sincos F303: the contract rows that differ from H4.elf are {contract_differs}, "
             f"but the header note names {list(vcvt_differs)}")
    ctx.record(f.relpath, rows=len(cases), model_equal=model_equal, model_exempt_class="ood",
               conversion_model_equal=conv_model_equal, conversion_model=conv,
               contract_rows=contract_rows, contract_rows_differing_from_image=contract_differs,
               host_equal=host_equal,
               host_rule="F072: must equal except class ood" if t == "F072" else
               "F303: informational (the host does not contract)")
    return f


# -- device evidence -------------------------------------------------------------

def gen_device(ctx, out):
    """Copy the F072 storage-area readback and record what the oracle finds in it."""
    t = "F072"
    ev_dir = os.path.join(ROOT, "evidence", t)
    with open(os.path.join(ev_dir, "provenance.json"), encoding="utf-8") as fh:
        prov = json.load(fh)
    src = os.path.join(ev_dir, prov["file"])
    with open(src, "rb") as fh:
        area = fh.read()
    if hashlib.sha256(area).hexdigest() != prov["sha256"]:
        fail("device evidence does not match its recorded hash")
    c = ctx.host[t].consts
    lay = {n: (o, s) for n, o, s in ctx.host[t].layout}
    base = c["SAVE_PROP_CONFIG_ADDR"]
    if prov["flash_address"] != base or len(area) != c["SAVE_FULL_AREA_SIZE"]:
        fail("device evidence does not cover the F072 storage area")
    regions = [(f"slot{i}", base + i * c["SAVE_PROP_CONFIG_SIZE"], "properties_t", c["PROPERTIES_MAGIC"])
               for i in range(c["SAVEAREA_MAX"])]
    regions.append(("config", c["SAVE_CONFIG_ADDR"], "config_t", c["CONFIG_MAGIC"]))
    f = fx.Fixture("storage/device-F072.vec", "storage.device", t, "device", None,
                   ["region:str", "address:x32", "struct:str", "size:u32", "magic:x32",
                    "stored_checksum:x32", "computed_checksum:x32", "state:str"],
                   notes=["regions of device/F072/storage-area.bin (flash 0x%08x..0x%08x)" % (base, base + len(area)),
                          "computed_checksum: properties_checksum_step(0, region, sizeof - 4) by the host oracle",
                          "state: valid (magic and checksum match), erased (all 0xFF) or invalid",
                          "provenance: MANIFEST.json evidence and tests/reference-c/evidence/F072/provenance.json"])
    states = {}
    for name, addr, typ, magic in regions:
        size = lay[typ][1]
        blob = area[addr - base:addr - base + size]
        stored_magic = struct.unpack_from("<I", blob, 0)[0]
        stored_ck = struct.unpack_from("<I", blob, size - 4)[0]
        ck = ctx.host[t].checksum_step(0, blob, size - 4)
        if ctx.arm[t].checksum_step(0, blob, size - 4) != ck:
            fail("device checksum: image and host differ")
        full = area[addr - base:addr - base + (c["SAVE_PROP_CONFIG_SIZE"] if typ == "properties_t" else c["SAVE_CONFIG_SIZE"])]
        if full == b"\xff" * len(full):
            state = "erased"
        elif stored_magic == magic and stored_ck == ck:
            state = "valid"
        else:
            state = "invalid"
        states[name] = state
        f.add(name, fx.tok_x32(addr), typ, size, fx.tok_x32(stored_magic), fx.tok_x32(stored_ck),
              fx.tok_x32(ck), state)
    if states != prov["expected_states"]:
        fail(f"device evidence states {states} differ from provenance.json {prov['expected_states']}")
    # The area was written by the bench unit's 1.2.50 firmware, not by the
    # baseline build: check that the baseline layout reads it consistently.
    if hashlib.sha256(area[c["SAVE_CONFIG_ADDR"] - base:]).hexdigest() != prov["config_page_sha256"]:
        fail("device evidence: config page hash differs from the lead's record")
    for name, addr, typ, _magic in regions:
        if states[name] != "valid":
            continue
        span = c["SAVE_PROP_CONFIG_SIZE"] if typ == "properties_t" else c["SAVE_CONFIG_SIZE"]
        tail = area[addr - base + lay[typ][1]:addr - base + span]
        if tail != b"\xff" * len(tail):
            fail(f"device evidence {name}: bytes after the baseline sizeof are not erased")
    fields = device_fields(ctx, t, area[0:lay["properties_t"][1]],
                           area[c["SAVE_CONFIG_ADDR"] - base:c["SAVE_CONFIG_ADDR"] - base + lay["config_t"][1]],
                           prov["console_state"]["replies"])
    entries = [fx.write_binary(out, "device/F072/storage-area.bin", area, "storage.device", t, "device", prov["source"])]
    for name, (size, digest) in sorted(prov["sd_files"]["files"].items()):
        with open(os.path.join(ev_dir, "sd", name), "rb") as fh:
            data = fh.read()
        if len(data) != size or hashlib.sha256(data).hexdigest() != digest:
            fail(f"device SD file {name} does not match provenance.json")
        entries.append(fx.write_binary(out, f"device/F072/sd/{name}", data, "device.sd", t, "device",
                                       "synthetic input from the bench unit's SD card (provenance.json sd_files)"))
    return [f, fields], entries, prov


def device_fields(ctx, t, slot, cfg, replies):
    """Decode slot 0 and the config with the baseline layout and compare every
    field the console replies (recorded at capture time) state."""
    c = ctx.host[t].consts
    lay = {n: (o, s) for n, o, s in ctx.host[t].layout}
    f = fx.Fixture("storage/device-F072-fields.vec", "storage.device_fields", t, "device", None,
                   ["region:str", "field:str", "offset:u32", "size:u32", "stored:str", "console:str"],
                   notes=["fields of device/F072/storage-area.bin slot 0 and config, decoded with the baseline layout "
                          "(storage/layout-F072.vec); integers in decimal, binary32 as bits",
                          "console: the value the bench console reported at capture time (provenance.json "
                          "console_state); every row has stored == console",
                          "a check that data written by the bench unit's 1.2.50 firmware reads consistently "
                          "with the baseline layout"])
    sizes = {"properties_t": lay["properties_t"][1], "trace_t": lay["trace_t"][1], "marker_t": lay["marker_t"][1]}

    def read(blob, off, size, kind):
        raw = blob[off:off + size]
        if kind == "f32":
            return fx.tok_f32(struct.unpack("<I", raw)[0])
        return str(int.from_bytes(raw, "little"))

    def row(region, field, expect, kind="int", sub=None):
        blob, typ = (slot, "properties_t") if region == "slot0" else (cfg, "config_t")
        if sub is None:
            off, size = lay[f"{typ}.{field}"]
            name = field
        else:
            arr, idx, styp, sfield = sub
            off = lay[f"{typ}.{arr}"][0] + idx * sizes[styp] + lay[f"{styp}.{sfield}"][0]
            size = lay[f"{styp}.{sfield}"][1]
            name = f"{arr}[{idx}].{sfield}"
        got = read(blob, off, size, kind)
        want = fx.tok_f32(models.bits(models.f32(float(expect)))) if kind == "f32" else str(expect)
        if got != want:
            fail(f"device evidence {region}.{name}: stored {got} differs from the console reply {want}")
        f.add(region, name, off, size, got, want)

    f0, f1, points = (int(x) for x in replies["sweep"].split())
    row("slot0", "_frequency0", f0)
    row("slot0", "_frequency1", f1)
    row("slot0", "_sweep_points", points)
    row("slot0", "_power", int(replies["power"].split(":")[1]))
    items = ["load", "open", "short", "thru", "isoln", "Es", "Er", "Et", "cal'ed"]   # main.c:2264
    mask = sum(1 << items.index(n) for n in replies["cal"].split())
    off, size = lay["properties_t._cal_status"]
    stored = int.from_bytes(slot[off:off + size], "little")
    if stored & ((c["CALSTAT_APPLY"] << 1) - 1) != mask:   # the reply lists bits 0..8 only
        fail("device evidence: _cal_status differs from the cal reply")
    f.add("slot0", "_cal_status", off, size, str(stored), str(mask))
    types = {"LOGMAG": c["TRC_LOGMAG"], "PHASE": c["TRC_PHASE"], "SMITH": c["TRC_SMITH"]}
    for line in replies["trace"]:
        n, typ, ch, scale, refpos = line.split()
        i = int(n)
        row("slot0", None, 1, sub=("_trace", i, "trace_t", "enabled"))
        row("slot0", None, types[typ], sub=("_trace", i, "trace_t", "type"))
        row("slot0", None, {"S11": 0, "S21": 1}[ch], sub=("_trace", i, "trace_t", "channel"))
        row("slot0", None, scale, "f32", sub=("_trace", i, "trace_t", "scale"))
        row("slot0", None, refpos, "f32", sub=("_trace", i, "trace_t", "refpos"))
    m, idx, freq = (int(x) for x in replies["marker"].split())
    for k in range(c["MARKERS_MAX"]):
        row("slot0", None, int(k == m - 1), sub=("_markers", k, "marker_t", "enabled"))
    row("slot0", None, idx, sub=("_markers", m - 1, "marker_t", "index"))
    row("slot0", None, freq, sub=("_markers", m - 1, "marker_t", "frequency"))
    off, size = lay["properties_t._electrical_delay"]
    for k, key in enumerate(("edelay s11", "edelay s21")):   # float _electrical_delay[2] (nanovna.h:1080)
        got = read(slot, off + 4 * k, 4, "f32")
        want = fx.tok_f32(models.bits(models.f32(float(replies[key]))))
        if got != want:
            fail(f"device evidence: _electrical_delay[{k}] differs from the console reply")
        f.add("slot0", f"_electrical_delay[{k}]", off + 4 * k, 4, got, want)
    row("slot0", "_s21_offset", replies["s21offset"], "f32")
    row("config", "_bandwidth", int(replies["bandwidth"].split()[1]))
    row("config", "_xtal_freq", int(replies["tcxo"].split(":")[1]))
    row("config", "_harmonic_freq_threshold", int(replies["threshold"].split(":")[1]))
    row("config", "_IF_freq", 12000 if "IF:12k" in replies["info"] else -1)
    ctx.record(f.relpath, rows_equal_console=len(f.rows))
    return f


def decimal_to_f32_bits(text, strtof):
    """The binary32 nearest to a printed decimal (round to nearest even),
    computed exactly; glibc strtof must agree and consume the whole text."""
    q = Fraction(text)
    v = models.frac_to_f32(q)
    if q == 0 and text.startswith("-"):
        v = -0.0
    b = models.bits(v)
    buf = ctypes.create_string_buffer(text.encode("ascii"))
    end = ctypes.c_void_p()
    got = strtof(buf, ctypes.byref(end))
    if models.bits(got) != b or end.value - ctypes.addressof(buf) != len(text):
        fail(f"console data: glibc strtof reads {text} as 0x{models.bits(got):08x}, the exact rounding is 0x{b:08x}")
    return b


def gen_console_data(ctx, prov):
    """The bench console's frequencies, data 0 and data 1 replies
    (evidence/F072/console-data.json) as one fixture: the printed values and
    the binary32 nearest to each."""
    t = "F072"
    path = os.path.join(ROOT, "evidence", t, "console-data.json")
    with open(path, "rb") as fh:
        raw = fh.read()
    doc = json.loads(raw.decode("utf-8"))
    rep, want = doc["replies"], doc["replies_sha256"]

    def sha(s):
        return hashlib.sha256(s.encode("ascii")).hexdigest()
    if sha(rep["frequencies"]) != want["frequencies"] or any(
            [sha(r) for r in rep[k]] != want[k] for k in ("data 0", "data 1")):
        fail("console-data.json: a reply does not match its recorded sha256")
    f0, f1, points = (int(x) for x in prov["console_state"]["replies"]["sweep"].split())
    freqs = rep["frequencies"].split("\r\n")
    if len(freqs) != points or not all(re.fullmatch(r"0|[1-9][0-9]*", x) for x in freqs):
        fail(f"console-data.json: the frequencies reply is not {points} decimal lines")
    freqs = [int(x) for x in freqs]
    if (f1 - f0) % (points - 1) or freqs != [f0 + i * ((f1 - f0) // (points - 1)) for i in range(points)]:
        fail("console-data.json: the frequencies reply is not the even grid of the sweep reply")
    libc = ctypes.CDLL(None)
    strtof = libc.strtof
    strtof.restype = ctypes.c_float
    strtof.argtypes = (ctypes.c_char_p, ctypes.POINTER(ctypes.c_void_p))
    line = re.compile(r"(-?[0-9]+\.[0-9]{9}) (-?[0-9]+\.[0-9]{9})")
    f = fx.Fixture("device/F072/console-data.vec", "device.console_data", t, "device", None,
                   ["channel:u32", "read:u32", "index:u32", "frequency:u32", "re_text:str", "im_text:str",
                    "re:f32", "im:f32"],
                   notes=["the F072 bench unit's console replies (firmware 1.2.50) to frequencies, data 0 and data 1, "
                          "two reads of each data array; tests/reference-c/evidence/F072/console-data.json has the "
                          "replies and how they were recorded, and MANIFEST.json evidence repeats its provenance",
                          "channel: 0 S11 (data 0), 1 S21 (data 1); read: 0 first, 1 second (a version of the "
                          "capture script saved after the capture pauses 0.65 s between them; the interval was not "
                          "observed); index: sweep point; frequency: the frequencies reply line of that index",
                          "re_text im_text: the printed values (\"%f %f\", 9 decimals); re im: the binary32 nearest "
                          "to each printed decimal (round to nearest even, computed exactly; glibc strtof agrees "
                          "on every value)",
                          "9 decimals do not determine the floats the unit held: re im are inputs made from the "
                          "printed values, not the unit's own floats",
                          "the unit was sweeping: the two reads of one array come from different sweeps, and the "
                          "S11 and S21 reads are not simultaneous; what was connected to the ports is not recorded",
                          "settings at capture: slot 0 and config of device/F072/storage-area.bin "
                          "(storage/device-F072-fields.vec)"])
    differ = {}
    for ch, key in ((0, "data 0"), (1, "data 1")):
        parsed = []
        for rd, reply in enumerate(rep[key]):
            lines = reply.split("\r\n")
            if len(lines) != points:
                fail(f"console-data.json: {key} read {rd} has {len(lines)} lines, not {points}")
            vals = []
            for i, ln in enumerate(lines):
                m = line.fullmatch(ln)
                if not m:
                    fail(f"console-data.json: {key} read {rd} line {i} is not two %f values: {ln[:40]!r}")
                re_t, im_t = m.groups()
                b = (decimal_to_f32_bits(re_t, strtof), decimal_to_f32_bits(im_t, strtof))
                vals.append(b)
                f.add(ch, rd, i, freqs[i], re_t, im_t, fx.tok_f32(b[0]), fx.tok_f32(b[1]))
            if "\r\n".join(" ".join(r.split()[4:6]) for r in f.rows[-points:]) != reply:
                fail(f"console-data.json: the rows of {key} read {rd} do not rebuild the reply")
            parsed.append(vals)
        differ["S11" if ch == 0 else "S21"] = sum(a != b for a, b in zip(*parsed))
    ctx.record(f.relpath, strtof_equal=2 * len(f.rows), points_differing_between_reads=differ)
    entry = {k: v for k, v in doc.items() if k != "replies"}
    entry["file"] = "console-data.json"
    entry["sha256"] = hashlib.sha256(raw).hexdigest()
    return f, entry


# ---------------------------------------------------------------------------

def read_build_info(build):
    info = {}
    with open(os.path.join(build, "build-info.txt"), encoding="utf-8") as fh:
        for line in fh:
            k, v = line.rstrip("\n").split("=", 1)
            info[k] = v
    return info


def main():
    ap = argparse.ArgumentParser()
    ap.add_argument("--build", required=True)
    ap.add_argument("--out", required=True)
    ap.add_argument("--repo", required=True)
    ap.add_argument("--generator-tree", required=True)
    ap.add_argument("--command", required=True)
    ap.add_argument("--fft-full-out", help="optional directory to write the full 836-row math.fft fixtures")
    args = ap.parse_args()

    ctx = Ctx(args.build)
    info = read_build_info(args.build)
    fixtures = []
    for t in TARGETS:
        fixtures += [gen_constants(ctx, t), gen_layout(ctx, t)]
    fixtures.append(gen_checksum(ctx))
    for t in TARGETS:
        fixtures += [gen_table(ctx, t), gen_accumulate(ctx, t)]
    fixtures += [gen_gamma_f072(ctx), gen_gamma_f303(ctx)]
    for t in TARGETS:
        fixtures.append(gen_sincos(ctx, t))
    fixtures += gen_cal.generate(ctx, ROOT, seed_for, fail)
    fft_vecs, fft_prov, fft_full_sets = gen_fft.generate(
        ctx, info, seed_for, fail, full_out_dir=args.fft_full_out
    )
    fixtures += fft_vecs

    os.makedirs(args.out, exist_ok=True)
    dev_vecs, dev_bins, prov = gen_device(ctx, args.out)
    console, console_prov = gen_console_data(ctx, prov)
    fixtures += dev_vecs + [console]
    files = [fxt.write(args.out) for fxt in fixtures] + dev_bins
    for entry in files:
        if entry["path"] in ctx.crosscheck:
            entry["crosscheck"] = ctx.crosscheck[entry["path"]]
    files.sort(key=lambda e: e["path"])

    images = {}
    for t in TARGETS:
        with open(os.path.join(args.build, f"arm-{t}", IMAGE[t] + ".bin"), "rb") as fh:
            images[t] = {"file": IMAGE[t] + ".bin", "sha256": hashlib.sha256(fh.read()).hexdigest(),
                         "make": f"make TARGET={t} VERSION={info['c_version']} SOURCE_DATE_EPOCH={info['source_date_epoch']}"}
    manifest = {
        "format": fx.FORMAT,
        "c_baseline": info["c_baseline"],
        "generator": {
            "path": "tests/reference-c",
            "tree": args.generator_tree,
            "command": args.command,
            "find_commit": f"git log --format=%H --find-object={args.generator_tree} -- tests/reference-c",
        },
        "tools": {k: info[k] for k in ("arm_gcc", "host_cc", "host_cflags", "python", "requirements_sha256",
                                       "chibios_listing_sha256", "source_date_epoch")},
        "images": images,
        "oracles": ORACLES,
        "bounds": {"u": "2^-24",
                   "gamma_F303": {"B": refmath.GAMMA_BOUND_UNITS, "B_extended": refmath.GAMMA_BOUND_UNITS_EXTENDED,
                                  "domain_max": "2^60", "extended_abs": "2^-149"},
                   "gamma_F072": {"B": refmath.GAMMA_BOUND_UNITS_F072, "domain": "integer-valued, |acc| <= 2^60"},
                   "sincos": {"margin": str(refmath.SINCOS_MARGIN), "abs": "2^-149",
                              "form": "margin*u*(|exact| + |frac*d|) + abs"},
                   "cal": {"form": "running error bound of the H.elf tree (refmath.Err): each product or quotient adds "
                                   "u*(|v| + p) + tiny, each sum u*(|v| + p), each integer conversion its actual "
                                   "error; tol = bound + |exact - binary64(exact)|, rounded up",
                           "tiny": "2^-150", "unbounded": "a possible overflow, or a denominator whose bound "
                                                          "reaches its value: rule exact or nan_any"},
                   "fft": {"form": "running error bound over the radix-2 DIT butterfly tree (refmath.DyErr/Err) with "
                                   "exact SIN_TABLE binary32 twiddles: each real output bounds max of written order and "
                                   "F072 reassociated order (covering H.elf unfused and H4.elf fused); tol = e + "
                                   "|exact - binary64(exact)|, rounded up",
                           "tiny": "2^-150", "unbounded": "non-finite input or intermediate reaching binary32 overflow: "
                                                          "rule exact or nan_any"}},
        "test_builds": {"fft_F072": fft_prov},
        "full_sets": {"math.fft": fft_full_sets},
        "rust_citation": {
            "simulation_notice": "Simulation results under Unicorn (H.elf, H4.elf, and test-only H-fft.elf) are not hardware observations.",
            "math.fft": {
                "F072": {
                    "fixture": "math/fft-F072.vec",
                    "format": fx.FORMAT,
                    "per_value_rule": "rule exact (bit-exact against corrected-table compiled F072 order in out; exact and tol informational); rule nan_any for NaN outputs; informational image column omitted from committed subset (full 290-row set with image reproducible via tests/reference-c/run.sh fft-full)",
                },
                "F303": {
                    "fixture": "math/fft-F303.vec",
                    "format": fx.FORMAT,
                    "per_value_rule": "rule bound (finite and |out[k] - exact[k]| <= tol[k]); rule nan_any for NaN outputs; rule exact on non-NaN non-finite outputs (full 546-row set reproducible via tests/reference-c/run.sh fft-full)",
                },
            },
        },
        "evidence": {"device/F072": prov, "device/F072/console-data": console_prov},
        "files": files,
    }
    with open(os.path.join(args.out, "MANIFEST.json"), "w", encoding="utf-8") as fh:
        fh.write(json.dumps(manifest, indent=1, sort_keys=True) + "\n")
    with open(os.path.join(ROOT, "fixtures-README.md"), "rb") as src, \
            open(os.path.join(args.out, "README.md"), "wb") as dst:
        dst.write(src.read())
    total = sum(e["bytes"] for e in files)
    print(f"gen.py: {len(files)} fixture files, {total} bytes")


if __name__ == "__main__":
    main()
