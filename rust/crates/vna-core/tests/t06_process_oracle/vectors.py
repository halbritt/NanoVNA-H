"""Write ../t06_process_vectors.txt from the firmware images.

The code that runs is the image's own `sweep`, its own sweep thread (`Thread1`,
with `measurementDataSmooth` inlined in it) and its own `transform_domain`.
Calls into the hardware and the UI are replaced at their entry; the samples of a
sweep come from `calculate_gamma`. No value comes from Rust.

One image is changed, for the transforms only: in the F072 the bit-reversal
table of `fft` gets its correct entries (docs/rust-port/COMPAT.md, "F072
time-domain FFT"). The unchanged F072 image runs the same cases to show that
every one of them depends on those entries.

One line is one case, words in hexadecimal:

    sweep          points start stop delay11 delay21 offset mask samples | results
    sweep-h4-delay points start stop delay11 delay21 offset mask samples | unfused | shipped
    sweep-h4-offset points start stop offset mask                samples | shipped
    smooth         points factor arithmetic                      samples | results
    smooth-h4      points factor arithmetic                      samples | shipped
    transform      board points mode mask seed                           | hash11 hash21

`samples`, `results`, `unfused`, and `shipped` are four words a point: S11 and
S21, real and imaginary. A channel that the mask does not measure stays 0 in the
results. H `sweep`/`smooth` lines and `H` transforms come from `F072` (bit
reversal corrected in `fft` for transforms). `sweep-h4-delay` records both
`F303-unfused` (`-ffp-contract=off`) and shipped `F303`; `sweep-h4-offset` and
`smooth-h4` verify that `F303` and `F303-unfused` agree bit for bit and record
shipped `F303`.

A transform's input is `generated(seed)`, all entries of both arrays; its
results are the FNV-1a hashes of the two whole arrays after the transform.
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
       "vna_expf", "vna_cbrtf", "transform_domain", "kaiser_window_ext", "bessel_I0_ext", "fft")
# Entries 10 to 13 of the table of `reverse_bits` (vna_math.c:211): as in the
# C source, and as a bit reversal has them.
NIBBLES_C, NIBBLES = bytes([0x3, 0xB, 0x5, 0xD]), bytes([0x5, 0xD, 0x3, 0xB])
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

    def correct_table(self):
        """The bit-reversal table of the F072 `fft`."""
        table, = [name for name in self.img.symbols if name.split(".")[0] == "rev_nibble"]
        address, size = self.img.symbols[table]
        assert size == 16 and self.img.read(address + 10, 4) == NIBBLES_C
        self.img.write(address + 10, NIBBLES)

    def transform(self, points, mode, mask, seed):
        """The two whole arrays after `transform_domain`."""
        img = self.img
        base, size = img.symbols["measured"]
        count = size // 4  # words, half of them in each array
        words = generated(seed, count)
        assert len(words) == count
        img.put_words(base, words)
        self.put("current_props", self.props, "_sweep_points", "H", points)
        self.put("current_props", self.props, "_mode", "H", mode)
        img.call("transform_domain", ints=(mask,), count=LIMIT)
        return img.words(base, count // 2), img.words(base + size // 2, count // 2)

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


def h4_delay_cases(rng):
    """H4 electrical delay cases (with optional S21 offset), including H4 point counts > 101."""
    points_cycle = [2, 3, 5, 11, 102, 201, 256, 301, 401]
    masks = [7, 11, 15, 23, 26, 29, 30, 31]  # all apply EDELAY_S11 and/or EDELAY_S21
    for number in range(30):
        points = points_cycle[number] if number < len(points_cycle) else rng.choice([2, 5, 11, 102, 201, 401])
        start = rng.randrange(10_000, 2_000_000_000)
        stop = start if number % 10 == 0 else rng.randrange(start, 2_700_000_000)
        delay11 = bits(rng.choice([rng.uniform(-2e-8, 2e-8), rng.uniform(-1e-6, 1e-6), 1e-3]))
        delay21 = bits(rng.choice([rng.uniform(-2e-8, 2e-8), rng.uniform(-1e-6, 1e-6), -1e-3]))
        if number == 1:
            delay21 = 0
        if number == 2:
            delay11 = 0
        offset = bits(rng.choice([0.0, rng.uniform(-60, 60), rng.uniform(-1, 1), 200.0, -200.0]))
        mask = 31 if number == 8 else masks[number % len(masks)]
        samples = [value(rng) for _ in range(4 * points)]
        yield [points, start, stop, delay11, delay21, offset, mask], samples
    # Subnormal-before-offset regressions (channel 1 / S21) where applyEDelay subnormal rounding is scaled by applyOffset.
    yield [2, 16_777_216, 16_777_216, 0, 0x3256D19A, bits(200.0), 31], [0, 0, 0x00000002, 0x00000001, 0, 0, 0, 0]
    yield [2, 16_777_216, 16_777_216, 0, 0x322AA8CF, bits(60.0), 31], [0, 0, 0x0005B88F, 0x000915CB, 0, 0, 0, 0]


def h4_offset_cases(rng):
    """H4 S21-offset-only cases (delay11 = delay21 = 0), including H4 point counts > 101."""
    points_cycle = [2, 5, 11, 102, 201, 256, 301, 401]
    for number in range(20):
        points = points_cycle[number] if number < len(points_cycle) else rng.choice([2, 11, 102, 201, 401])
        start = rng.randrange(10_000, 2_000_000_000)
        stop = start if number % 10 == 0 else rng.randrange(start, 2_700_000_000)
        offset = bits(rng.choice([rng.uniform(-60, 60), rng.uniform(-1, 1), 200.0, -200.0]))
        mask = (CH1 | S21_OFFSET) if number % 2 == 0 else (CH0 | CH1 | S21_OFFSET)
        samples = [value(rng) for _ in range(4 * points)]
        yield [points, start, stop, offset, mask], samples


def h4_smooth_cases(rng):
    """H4 smoothing cases: crafted triples plus point counts up to 401 and factors 1..=8."""
    crafted = [(-1.0, 1e8, -1e8), (1.0, -1e8, 1e8), (-1e8, 1.0, 1e8), (1e8, -1e8, -1.0),
               (1.0, 2.0 ** -24, 2.0 ** -24), (3e-15, 3e-15, 3e-15), (1e20, 1e20, -1e20)]
    for arithmetic in (0, 1):
        for triple in crafted:
            samples = [bits(triple[i]) for i in range(3) for _ in range(4)]
            yield [3, 1, arithmetic], samples
    specs = [
        (1, 1, 0), (2, 2, 1), (3, 8, 0), (3, 8, 1),
        (102, 1, 0), (102, 2, 1), (102, 8, 0), (102, 8, 1),
        (201, 1, 1), (201, 3, 0), (201, 5, 1),
        (256, 2, 0), (256, 4, 1),
        (301, 1, 0), (301, 3, 1),
        (401, 1, 0), (401, 1, 1), (401, 2, 0), (401, 2, 1), (401, 4, 0),
    ]
    while len(specs) < 26:
        specs.append((rng.choice([5, 16, 102, 201, 401]), rng.choice([1, 2, 3, 4]), len(specs) % 2))
    for points, factor, arithmetic in specs:
        samples = [value(rng) for _ in range(4 * points)]
        yield [points, factor, arithmetic], samples


def generated(seed, count):
    """The input of a transform case: the words of both arrays, S11 first.
    Every value is a multiple of 2**-23 in [-1, 1). The seed z stands for -0.0 in
    every word."""
    if seed == "z":
        return [0x80000000] * count
    state, words = seed, []
    for _ in range(count):
        state = (state * 6364136223846793005 + 1442695040888963407) % 2 ** 64
        words.append(bits(((state >> 40) - 2 ** 23) / 2 ** 23))
    return words


def fnv(words):
    value = 0xCBF29CE484222325
    for byte in struct.pack("<%dI" % len(words), *words):
        value = (value ^ byte) * 0x100000001B3 % 2 ** 64
    return value


def transform_cases(longest, counts):
    """Points, mode and mask. The firmware keeps the window's scale between
    calls: neighbours mostly differ in one setting, which would show a value
    kept too long, and some repeat a setting, which uses the kept value."""
    # TD_FUNC in bits 1 and 2, TD_WINDOW in bits 3 and 4, also the unused codes.
    for func in range(4):
        for window in ((0, 1, 2, 3) if func % 2 == 0 else (3, 2, 1, 0)):
            yield longest, 1 | func << 1 | window << 3, 3
    yield longest, 1 | 3 << 1, 1
    for number, points in enumerate(counts):
        for func in (1, 2, 0):
            yield points, 1 | func << 1, (1, 2, 3)[(number + func) % 3]
        yield points, 1, 3


def repeat_cases(longest):
    """Every response with every window twice in a row, the second time for one
    channel: the second call finds the scale of the window in the cache of the
    firmware (td_cache), the first does not."""
    for func in range(3):  # bandpass, lowpass impulse, lowpass step
        for window in range(3):  # normal, minimum, maximum
            mode = 1 | func << 1 | window << 3
            yield longest, mode, 3
            yield longest, mode, 1 + (func + window) % 2


def negative_zero_cases(counts):
    """The lowpass responses of input that is -0.0 in every word (seed z). Output
    0 is a sum, which is -0.0 only when no +0.0 of the padding is in it. On the
    H4 from 257 points the mirror fills the whole array, so output 0 and with it
    step index 0 is -0.0; at 256 points and on the H it is +0.0. Input with any
    other imaginary part gives +0.0: a negative one turns -0.0 - (-0.0) into +0.0."""
    for points in counts:
        for func in (1, 2):
            yield points, 1 | func << 1, 3


def same(a, b):
    return all(x == y or (is_nan(x) and is_nan(y)) for x, y in zip(a, b))


def distance(a, b):
    """How far two different words are apart: the number of floats between them
    plus one, and the difference relative to the larger. None for a word that
    is not a finite number. +0.0 and -0.0 are no distance apart: (0, 0.0)."""
    if a & 0x7F800000 == 0x7F800000 or b & 0x7F800000 == 0x7F800000:
        return None
    key = lambda word: -(word & 0x7FFFFFFF) if word >> 31 else word
    x, y = (struct.unpack("<f", struct.pack("<I", word))[0] for word in (a, b))
    larger = max(abs(x), abs(y))
    return abs(key(a) - key(b)), (abs(x - y) / larger if larger else 0.0)


def check_distance():
    """distance() on words whose distance is known."""
    one = distance(0x3F800000, 0x3F800001)  # 1.0 and the next float
    assert one[0] == 1 and abs(one[1] - 2.0 ** -23) < 1e-12, one
    assert distance(0x00000000, 0x80000000) == (0, 0.0)  # +0.0 and -0.0
    assert distance(0x80000000, 0x00000000) == (0, 0.0)
    assert distance(0x00000000, 0x00000001) == (1, 1.0)  # zero and the least float
    assert distance(0x80000000, 0x00000001) == (1, 1.0)
    assert distance(0x00000001, 0x80000001) == (2, 2.0)  # across zero
    assert distance(0x7F800000, 0x7F800001) is None  # infinity and a NaN
    assert distance(0x3F800000, 0x7FC00000) is None


def main():
    check_distance()
    target = Path(sys.argv[1])
    check = "--check" in sys.argv[2:]
    for build, elf in (("F072", "H"), ("F303-unfused", "H4"), ("F303", "H4")):
        # emu and the objdump call want one name per image.
        link = OUT / (build + ".elf")
        link.unlink(missing_ok=True)
        link.symlink_to(OUT / build / (elf + ".elf"))
    f072 = Firmware("F072", "F072.elf", "m0")
    corrected = Firmware("F072", "F072.elf", "m0")
    corrected.correct_table()
    f303 = Firmware("F303-unfused", "F303-unfused.elf", "m4f")
    fused = Firmware("F303", "F303.elf", "m4f")

    lines = [
        "# Written by t06_process_oracle/run vectors from the firmware images; do not edit.",
        "# C baseline " + os.environ["BASELINE_COMMIT"],
    ]
    for firmware in (f072, f303, fused):
        code = b"".join(firmware.img.read(*firmware.img.symbols[name]) for name in RUN)
        lines.append("# %s code sha256 %s (%s)" % (firmware.name, hashlib.sha256(code).hexdigest(), " ".join(RUN)))
    rng = random.Random(0x7061636B)
    differing = {"sweep": 0, "smooth": 0}
    apart = {"sweep": [], "smooth": []}
    total = {"sweep": 0, "smooth": 0}
    for kind, cases in (("sweep", sweep_cases(rng)), ("smooth", smooth_cases(rng))):
        for head, samples in cases:
            results = getattr(f072, kind)(*head, samples)
            unfused = getattr(f303, kind)(*head, samples)
            assert same(results, unfused), (kind, head, "F072 and F303 without fused multiply-add differ")
            total[kind] += len(results)
            for a, b in zip(results, getattr(fused, kind)(*head, samples)):
                if not same([a], [b]):
                    differing[kind] += 1
                    apart[kind].append(distance(a, b))
            # The parameters in decimal, floats and samples in hexadecimal.
            floats = (3, 4, 5) if kind == "sweep" else ()
            text = [("%08x" % v) if i in floats else str(v) for i, v in enumerate(head)]
            lines.append(" ".join([kind] + text + ["%08x" % v for v in samples] + ["|"]
                                  + ["%08x" % v for v in results]))
    print("F072 and F303 without fused multiply-add give the same words.")
    # (board, image, longest sweep, point counts, point counts with -0.0 real parts)
    transforms = (("H", corrected, 101, (21, 51, 64, 100), (101,)),
                  ("H4", f303, 401, (21, 101, 201, 255, 256, 257, 301, 400), (401, 257, 256)))
    seed = 0
    fused_words = fused_total = 0

    def transform_lines(board, firmware, cases, what):
        nonlocal seed, fused_words, fused_total
        ran = defective = 0
        for points, mode, mask, negative_zero in cases:
            if not negative_zero:
                seed += 1
            name = "z" if negative_zero else seed
            s11, s21 = firmware.transform(points, mode, mask, name)
            if board == "H":
                unchanged = f072.transform(points, mode, mask, name) != (s11, s21)
                if negative_zero:
                    # All entries are equal: the wrong order of the table cannot show.
                    assert not unchanged, (points, mode, mask)
                else:
                    ran += 1
                    defective += unchanged
            else:
                other = fused.transform(points, mode, mask, name)
                fused_total += len(s11) + len(s21)
                fused_words += sum(a != b for a, b in zip(s11 + s21, other[0] + other[1]))
            lines.append("transform %s %d %d %d %s | %016x %016x" % (board, points, mode, mask, name,
                                                                   fnv(s11), fnv(s21)))
        if board == "H":
            assert defective == ran, (defective, ran)
            lines.append("# H: the unchanged F072 image differs in all %d %s" % (ran, what))
            print("H: the unchanged F072 image differs in %d of %d %s" % (defective, ran, what))

    for board, firmware, longest, counts, zeros in transforms:
        transform_lines(board, firmware, [(*case, False) for case in transform_cases(longest, counts)],
                        "transform cases")
    # After the first cases, so that their lines and seeds stay as they were.
    for board, firmware, longest, counts, zeros in transforms:
        transform_lines(board, firmware,
                        [(*case, False) for case in repeat_cases(longest)]
                        + [(*case, True) for case in negative_zero_cases(zeros)],
                        "further transform cases")
    print("shipped F303, transform: %d of %d result words differ" % (fused_words, fused_total))

    h4_rng = random.Random(0x48347631)
    h4_delay_diff = h4_delay_total = 0
    for head, samples in h4_delay_cases(h4_rng):
        unfused = f303.sweep(*head, samples)
        shipped = fused.sweep(*head, samples)
        h4_delay_total += len(unfused)
        h4_delay_diff += sum(not same([a], [b]) for a, b in zip(unfused, shipped))
        text = [("%08x" % v) if i in (3, 4, 5) else str(v) for i, v in enumerate(head)]
        lines.append(" ".join(["sweep-h4-delay"] + text + ["%08x" % v for v in samples] + ["|"]
                              + ["%08x" % v for v in unfused] + ["|"] + ["%08x" % v for v in shipped]))
    print("H4 sweep-delay: %d of %d result words differ between unfused and shipped F303" % (h4_delay_diff, h4_delay_total))

    for head, samples in h4_offset_cases(h4_rng):
        points, start, stop, offset, mask = head
        unfused = f303.sweep(points, start, stop, 0, 0, offset, mask, samples)
        shipped = fused.sweep(points, start, stop, 0, 0, offset, mask, samples)
        assert same(shipped, unfused), ("sweep-h4-offset", head, "shipped F303 and F303-unfused differ")
        text = [("%08x" % v) if i == 3 else str(v) for i, v in enumerate(head)]
        lines.append(" ".join(["sweep-h4-offset"] + text + ["%08x" % v for v in samples] + ["|"]
                              + ["%08x" % v for v in shipped]))
    print("H4 sweep-offset: shipped F303 and F303-unfused give the same words.")

    for head, samples in h4_smooth_cases(h4_rng):
        unfused = f303.smooth(*head, samples)
        shipped = fused.smooth(*head, samples)
        assert same(shipped, unfused), ("smooth-h4", head, "shipped F303 and F303-unfused differ")
        lines.append(" ".join(["smooth-h4"] + [str(v) for v in head] + ["%08x" % v for v in samples] + ["|"]
                              + ["%08x" % v for v in shipped]))
    print("H4 smooth: shipped F303 and F303-unfused give the same words.")

    text = "\n".join(lines) + "\n"
    for kind in total:
        found = apart[kind]
        words = [d for d in found if d]
        detail = ""
        if found:
            far = [d for d in words if d[0] > 1]
            detail = ": %d by one unit in the last place, %d by %s" % (
                sum(d[0] == 1 for d in words), len(far),
                "none" if not far else "%d to %d units" % (min(d[0] for d in far), max(d[0] for d in far)))
            # +0.0 against -0.0 is no distance and is counted apart.
            detail += ", %d only in the sign of zero, %d not finite" % (
                sum(d[0] == 0 for d in words), found.count(None))
            if words:
                detail += "; largest relative difference %.1e" % max(d[1] for d in words)
        print("shipped F303, %s: %d of %d result words differ%s" % (kind, differing[kind], total[kind], detail))
    if check:
        assert target.read_text() == text, "%s is not what the images give" % target
        print("%s is up to date" % target.name)
    else:
        target.write_text(text)
        print("wrote %s: %d cases" % (target.name, sum(1 for line in lines if not line.startswith("#"))))


if __name__ == "__main__":
    main()
