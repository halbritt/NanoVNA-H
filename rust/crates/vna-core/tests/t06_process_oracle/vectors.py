"""Write ../t06_process_vectors.txt from the unchanged firmware images.

The code that runs is the image's own `sweep` and its own sweep thread
(`Thread1`, with `measurementDataSmooth` inlined in it). Calls into the
hardware and the UI are replaced at their entry; the samples of a sweep come
from `calculate_gamma`. No value comes from Rust.

One line is one case, words in hexadecimal:

    sweep  points start stop delay11 delay21 offset mask  samples | results
    smooth points factor arithmetic                       samples | results

`samples` and `results` are four words a point: S11 and S21, real and
imaginary. A channel that the mask does not measure stays 0 in the results.
"""

import hashlib
import os
import random
import struct
import subprocess
import sys
from pathlib import Path

from unicorn import UC_HOOK_CODE
from unicorn import arm_const as arm

HERE = Path(__file__).resolve().parent
sys.path[:0] = [str(HERE.parent / "math_dsp_oracle"), str(HERE.parent / "t08d_oracle")]
import emu  # noqa: E402  (the T04 helper)
from firmware import struct_offsets  # noqa: E402  (the T08d helper)

OUT = Path(os.environ["ORACLE_DIR"])
NM, READELF, OBJDUMP = os.environ["NM"], os.environ["READELF"], os.environ["OBJDUMP"]

CH0, CH1, EDELAY_S11, EDELAY_S21, S21_OFFSET = 1, 2, 4, 8, 16
SWEEP_ENABLE = 1
VNA_MODE_SMOOTH = 1  # bit number, nanovna.h:966
# More instructions than the longest case needs.
LIMIT = 100_000_000
# The functions whose code the vectors record. A hash of main.o would change with
# every build, which compiles the build date into it.
RUN = ("sweep", "Thread1", "applyEDelay", "arifmetic_mean", "geometry_mean", "vna_sincosf",
       "vna_expf", "vna_cbrtf")
# Calls into hardware and the UI: they return 0 at their entry.
STUBS = ("si5351_set_frequency", "tlv320aic3204_select", "lcd_set_background", "lcd_fill",
         "lcd_set_flip", "ui_init", "plot_init", "ui_process", "chThdDequeueNextI",
         "chSchRescheduleS", "request_to_redraw", "request_battery_redraw")


def bits(value):
    return struct.unpack("<I", struct.pack("<f", value))[0]


def is_nan(word):
    return word & 0x7FFFFFFF > 0x7F800000


class Firmware:
    def __init__(self, name, elf, core):
        self.name = name
        self.img = emu.Image(OUT / elf, core, NM)
        uc = self.img.uc
        # Address 0 (ChibiOS writes a thread name through a null pointer that
        # its start code, not run here, would have set), TIM2 and the GPIO ports.
        for base, size in ((0, 0x1000), (0x40000000, 0x1000), (0x48000000, 0x2000)):
            uc.mem_map(base, size)
        # The start code copies .data to RAM.
        data = (OUT / elf).read_bytes()
        phoff, = struct.unpack_from("<I", data, 28)
        phentsize, phnum = struct.unpack_from("<HH", data, 42)
        for index in range(phnum):
            kind, offset, vaddr, paddr, filesz = struct.unpack_from("<IIIII", data, phoff + index * phentsize)
            if kind == 1 and filesz and vaddr != paddr:
                uc.mem_write(vaddr, data[offset:offset + filesz])
        self.props = struct_offsets(str(OUT / elf), READELF,
                                    ["_frequency0", "_sweep_points", "_electrical_delay", "_s21_offset",
                                     "_mode", "_cal_status"])
        self.config = struct_offsets(str(OUT / elf), READELF, ["_bandwidth", "_vna_mode"])
        self.feed = []
        self.stub_sweep = False
        self.stopped = False
        for stub in STUBS:
            self.hook(self.img.addr(stub), self.leave)
        self.hook(self.img.addr("calculate_gamma"), self.gamma)
        self.hook(self.img.addr("sweep"), self.sweep_entry)
        self.hook(self.img.addr("draw_all"), self.stop)
        waits = self.wfi("sweep") + self.wfi("Thread1")
        assert waits
        for address in waits:
            self.hook(address, self.wait)

    def wfi(self, function):
        text = subprocess.check_output([OBJDUMP, "-d", "--no-show-raw-insn", "--disassemble=" + function,
                                        str(OUT / (self.name + ".elf"))], text=True)
        return [int(line.split(":")[0], 16) for line in text.splitlines() if line.rstrip().endswith("\twfi")]

    def hook(self, address, handler):
        self.img.uc.hook_add(UC_HOOK_CODE, handler, begin=address, end=address)

    def leave(self, uc, *_, value=0):
        uc.reg_write(arm.UC_ARM_REG_R0, value)
        uc.reg_write(arm.UC_ARM_REG_PC, uc.reg_read(arm.UC_ARM_REG_LR))

    def gamma(self, uc, *_):
        uc.mem_write(uc.reg_read(arm.UC_ARM_REG_R0), struct.pack("<II", *self.feed.pop(0)))
        self.leave(uc)

    def sweep_entry(self, uc, *_):
        if self.stub_sweep:
            self.leave(uc, value=1)

    def stop(self, uc, *_):
        self.stopped = True
        uc.emu_stop()

    def wait(self, uc, address, *_):
        # The audio interrupt: the blocks of the acquisition have arrived.
        uc.mem_write(self.img.addr("wait_count"), bytes(2))
        uc.reg_write(arm.UC_ARM_REG_PC, (address + 2) | 1)

    def put(self, symbol, offsets, member, form, *values):
        self.img.write(self.img.addr(symbol) + offsets[member], struct.pack("<" + form, *values))

    def measured(self, points):
        """The two arrays of `points` points, as four words a point."""
        base = self.img.addr("measured")
        half = self.img.symbols["measured"][1] // 2
        s11, s21 = self.img.words(base, 2 * points), self.img.words(base + half, 2 * points)
        return [w for i in range(points) for w in s11[2 * i:2 * i + 2] + s21[2 * i:2 * i + 2]]

    def reset(self, points, delay11=0, delay21=0, offset=0):
        self.img.write(self.img.addr("measured"), bytes(self.img.symbols["measured"][1]))
        self.put("current_props", self.props, "_sweep_points", "H", points)
        self.put("current_props", self.props, "_electrical_delay", "II", delay11, delay21)
        self.put("current_props", self.props, "_s21_offset", "I", offset)
        self.put("current_props", self.props, "_mode", "H", 0)  # frequency domain
        self.put("current_props", self.props, "_cal_status", "H", 0)

    def sweep(self, points, start, stop, delay11, delay21, offset, mask, samples):
        self.reset(points, delay11, delay21, offset)
        self.stub_sweep = False
        self.feed = []
        for i in range(points):
            s11, s21 = samples[4 * i:4 * i + 2], samples[4 * i + 2:4 * i + 4]
            self.feed += [tuple(s11)] if mask & CH0 else []
            self.feed += [tuple(s21)] if mask & CH1 else []
        self.img.call("set_frequencies", ints=(start, stop, points))
        assert self.img.call("sweep", ints=(0, mask), count=LIMIT) & 0xFF == 1
        assert not self.feed
        return self.measured(points)

    def smooth(self, points, factor, arithmetic, samples):
        img = self.img
        self.reset(points)
        base = img.addr("measured")
        half = img.symbols["measured"][1] // 2
        for i in range(points):
            img.put_words(base + 8 * i, samples[4 * i:4 * i + 2])
            img.put_words(base + half + 8 * i, samples[4 * i + 2:4 * i + 4])
        img.write(img.addr("smooth_factor"), bytes([factor]))
        self.put("config", self.config, "_vna_mode", "H", arithmetic << VNA_MODE_SMOOTH)
        img.write(img.addr("sweep_mode"), bytes([SWEEP_ENABLE]))
        img.write(img.addr("capture_flags"), bytes(1))
        self.stub_sweep = True
        self.stopped = False
        img.uc.reg_write(arm.UC_ARM_REG_SP, emu.STACK_TOP)
        img.uc.emu_start(img.addr("Thread1") | 1, emu.STOP, count=LIMIT)
        assert self.stopped
        return self.measured(points)


# Inputs.

def value(rng):
    kind = rng.randrange(20)
    if kind == 0:
        return rng.choice([0x00000000, 0x80000000, 0x3F800000, 0xBF800000, 0x7F800000, 0xFF800000, 0x7FC00000])
    if kind == 1:
        return bits(rng.uniform(-1, 1) * 10.0 ** rng.randrange(-30, 31))
    if kind == 2:
        return rng.getrandbits(32) & 0x807FFFFF  # subnormal or zero
    return bits(rng.uniform(-1.5, 1.5))


def sweep_cases(rng):
    masks = [3, 7, 11, 19, 31, 31, 31, 29, 30, 5, 26, 23, 15]
    for number in range(60):
        points = rng.randrange(2, 12)
        start = rng.randrange(10_000, 2_000_000_000)
        stop = start if number % 15 == 0 else rng.randrange(start, 2_700_000_000)
        delays = [bits(rng.choice([0.0, rng.uniform(-2e-8, 2e-8), rng.uniform(-1e-6, 1e-6), 1e-3]))
                  for _ in range(2)]
        offset = bits(rng.choice([0.0, rng.uniform(-60, 60), rng.uniform(-1, 1), 200.0, -200.0]))
        mask = masks[number % len(masks)]
        samples = [value(rng) for _ in range(4 * points)]
        yield [points, start, stop, *delays, offset, mask], samples


def smooth_cases(rng):
    # Triples on which the order of the additions decides the sign of the
    # geometric mean, and values on which the order of the arithmetic mean shows.
    crafted = [(-1.0, 1e8, -1e8), (1.0, -1e8, 1e8), (-1e8, 1.0, 1e8), (1e8, -1e8, -1.0),
               (1.0, 2.0 ** -24, 2.0 ** -24), (3e-15, 3e-15, 3e-15), (1e20, 1e20, -1e20)]
    for arithmetic in (0, 1):
        for triple in crafted:
            samples = [bits(triple[i]) for i in range(3) for _ in range(4)]
            yield [3, 1, arithmetic], samples
    for number in range(80):
        points = rng.choice([1, 2, 3, 4, 5, 7, 9, 12, 16])
        factor = rng.choice([1, 1, 2, 3, 4, 5, 8])
        arithmetic = number % 2
        samples = [value(rng) for _ in range(4 * points)]
        yield [points, factor, arithmetic], samples


def same(a, b):
    return all(x == y or (is_nan(x) and is_nan(y)) for x, y in zip(a, b))


def main():
    target = Path(sys.argv[1])
    check = "--check" in sys.argv[2:]
    for build, elf in (("F072", "H"), ("F303-unfused", "H4"), ("F303", "H4")):
        # emu and the objdump call want one name per image.
        link = OUT / (build + ".elf")
        link.unlink(missing_ok=True)
        link.symlink_to(OUT / build / (elf + ".elf"))
    f072 = Firmware("F072", "F072.elf", "m0")
    f303 = Firmware("F303-unfused", "F303-unfused.elf", "m4f")
    fused = Firmware("F303", "F303.elf", "m4f")

    lines = [
        "# Written by t06_process_oracle/run vectors from the firmware images; do not edit.",
        "# C baseline " + os.environ["BASELINE_COMMIT"],
    ]
    for firmware in (f072, f303):
        code = b"".join(firmware.img.read(*firmware.img.symbols[name]) for name in RUN)
        lines.append("# %s code sha256 %s (%s)" % (firmware.name, hashlib.sha256(code).hexdigest(), " ".join(RUN)))
    rng = random.Random(0x7061636B)
    differing = {"sweep": 0, "smooth": 0}
    total = {"sweep": 0, "smooth": 0}
    for kind, cases in (("sweep", sweep_cases(rng)), ("smooth", smooth_cases(rng))):
        for head, samples in cases:
            results = getattr(f072, kind)(*head, samples)
            unfused = getattr(f303, kind)(*head, samples)
            assert same(results, unfused), (kind, head, "F072 and F303 without fused multiply-add differ")
            total[kind] += len(results)
            differing[kind] += sum(not same([a], [b]) for a, b in zip(results, getattr(fused, kind)(*head, samples)))
            # The parameters in decimal, floats and samples in hexadecimal.
            floats = (3, 4, 5) if kind == "sweep" else ()
            text = [("%08x" % v) if i in floats else str(v) for i, v in enumerate(head)]
            lines.append(" ".join([kind] + text + ["%08x" % v for v in samples] + ["|"]
                                  + ["%08x" % v for v in results]))
    text = "\n".join(lines) + "\n"
    print("F072 and F303 without fused multiply-add give the same words.")
    for kind in total:
        print("shipped F303, %s: %d of %d result words differ" % (kind, differing[kind], total[kind]))
    if check:
        assert target.read_text() == text, "%s is not what the images give" % target
        print("%s is up to date" % target.name)
    else:
        target.write_text(text)
        print("wrote %s: %d cases" % (target.name, sum(1 for line in lines if not line.startswith("#"))))


if __name__ == "__main__":
    main()
