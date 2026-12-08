"""Differential test: the C firmware against vna-core, both under emulation.

Every expected value is computed by the C object code. Three comparisons:

  F072       shipped F072 firmware vs the thumbv6m probe (on compiler-builtins
             and on libgcc floats): bit-exact.
  F303 unf.  F303 firmware built with -ffp-contract=off vs the thumbv7em probe:
             bit-exact, so the only difference left from shipped C is fusion.
  F303       shipped F303 firmware vs the thumbv7em probe: the size of that
             difference. Integer results must still match exactly.

NaN results compare as a class (payloads depend on the float runtime).
"""

import argparse
import cmath
import random
import struct
import sys

from images import (ACC, BUF_A, Images, c_fft, c_get_acc, c_modff, c_process, c_read, c_set_acc,
                    c_sincosf, c_table, c_window_scale, bits, f32, is_nan, r_fft, r_get_acc,
                    r_modff, r_process, r_read, r_set_acc, r_set_table, r_sincosf, r_table)

EDGES = [
    0x00000000, 0x80000000, 0x00000001, 0x80000001, 0x007FFFFF, 0x00800000, 0x00800001,
    0x7F7FFFFF, 0xFF7FFFFF, 0x7F800000, 0xFF800000, 0x7FC00000, 0xFFC00000, 0x7F800001,
    0x3F800000, 0xBF800000, 0x3F000000, 0x40000000, 0x3F7FFFFF, 0x3F800001, 0x40490FDB,
    0x4B000000, 0x4B7FFFFF, 0x4EFFFFFF, 0x4F000000, 0xCF000000, 0x4F800000, 0xCF800000,
    0x33800000, 0xB3800000, 0x42B17218, 0xC2AEAC50, 0x3EFFFFFF, 0x3F7FFFFE,
    0xBF7FFFFF, 0x4F000001, 0x4F7FFFFF, 0xCEFFFFFF, 0xCF000001, 0x7FFFFFFF, 0xFF800001, 0xFFFFFFFF,
]

rng = random.Random(0x7404)


def any_bits():
    return rng.getrandbits(32)


def log_uniform(low=-30, high=30):
    return bits((1 if rng.random() < 0.5 else -1) * 2.0 ** rng.uniform(low, high))


def uniform(low, high):
    return bits(rng.uniform(low, high))


def samples(cases, *kinds):
    """Edge values, then `cases` values split between the given generators."""
    yield from EDGES
    for i in range(cases):
        yield kinds[i % len(kinds)]()


class Report:
    def __init__(self):
        self.rows = {}
        self.failures = []

    def row(self, name):
        return self.rows.setdefault(name, {"cases": 0, "bad": 0, "worst": {}})

    def exact(self, name, inputs, expected, got):
        row = self.row(name)
        row["cases"] += 1
        if isinstance(expected, list):
            same = len(expected) == len(got) and all(
                a == b or (is_word(a) and is_nan(a) and is_nan(b)) for a, b in zip(expected, got))
        else:
            same = expected == got or (is_word(expected) and is_nan(expected) and is_nan(got))
        if not same:
            row["bad"] += 1
            if row["bad"] <= 3:
                self.failures.append(f"{name}: input {show(inputs)}: C {show(expected)}, Rust {show(got)}")

    def worst(self, name, metric, value):
        row = self.row(name)
        row["worst"][metric] = max(row["worst"].get(metric, 0), value)

    def count(self, name):
        self.row(name)["cases"] += 1

    def finish(self):
        width = max(len(n) for n in self.rows)
        for name, row in self.rows.items():
            if row["worst"]:
                detail = ", ".join(f"max {k} {v:.3g}" for k, v in row["worst"].items())
                if row["bad"]:
                    detail += f"; {row['bad']} MISMATCH"
            else:
                detail = f"{row['bad']} MISMATCH" if row["bad"] else "exact"
            print(f"{name:<{width}}  {row['cases']:>7} cases  {detail}")
        for failure in self.failures:
            print("FAIL " + failure)
        total = sum(r["cases"] for r in self.rows.values())
        bad = sum(r["bad"] for r in self.rows.values())
        print(f"{total} comparisons, {bad} mismatches")
        return 1 if bad else 0


def is_word(value):
    return isinstance(value, int) and 0 <= value <= 0xFFFFFFFF


def show(value):
    if is_word(value):
        return f"{value:#010x}"
    if isinstance(value, (list, tuple)):
        items = [show(v) for v in value[:8]]
        return "[" + ", ".join(items) + (", ...]" if len(value) > 8 else "]")
    return repr(value)[:80]


def ulps(a, b):
    """Distance in representable values; NaN vs number counts as infinite."""
    if is_nan(a) or is_nan(b):
        return 0 if is_nan(a) and is_nan(b) else float("inf")

    def ordered(w):
        return -(w & 0x7FFFFFFF) if w >> 31 else w

    return abs(ordered(a) - ordered(b))


def check_conversions(img, report, cases):
    for x in samples(cases, any_bits, lambda: log_uniform(-2, 40)):
        for name, c_name, p_name in (("f32 to i32 (libgcc f2iz)", "__aeabi_f2iz", "p_f2iz"),
                                     ("f32 to u32 (libgcc f2uiz)", "__aeabi_f2uiz", "p_f2uiz")):
            expected = img.c0.call(c_name, floats=[x])
            for rust in (img.r0, img.r0g, img.r4):
                report.exact(name, x, expected, rust.call(p_name, ints=[x]))


def difference(metric, a, b):
    if metric == "ulp":
        return ulps(a, b)
    if is_nan(a) or is_nan(b) or a == b:
        return 0.0 if a == b or is_nan(a) and is_nan(b) else float("inf")
    return abs(f32(a) - f32(b))


# F303 C converts with `vcvt`, F072 C with libgcc; vna-core follows libgcc. They
# differ for NaN, and (unsigned conversion) for large negative values.
def nan_input(x):
    return is_nan(x)


def unary(img, report, label, c_name, p_name, values, metric="ulp", conversion_differs=None):
    def c_image(shipped, extra):
        return shipped if c_name in shipped.symbols else extra

    c0 = c_image(img.c0, img.c0x)
    c4 = c_image(img.c4, img.c4x)
    c4u = c_image(img.c4u, img.c4ux)
    for x in values:
        expected = c0.fcall(c_name, floats=[x])
        for rust in (img.r0, img.r0g):
            report.exact(f"{label} F072", x, expected, rust.call(p_name, ints=[x]))
        if conversion_differs and conversion_differs(x):
            continue
        got = img.r4.call(p_name, ints=[x])
        report.exact(f"{label} F303 unfused", x, c4u.fcall(c_name, floats=[x]), got)
        report.count(f"{label} F303")
        report.worst(f"{label} F303", f"{metric} diff", difference(metric, c4.fcall(c_name, floats=[x]), got))


def check_scalar(img, report, cases):
    positive = lambda: any_bits() & 0x7FFFFFFF
    # The F072 square root is only meaningful for positive normal inputs, but
    # its output for everything else is defined by the code and must match.
    for x in samples(cases, any_bits, positive, lambda: log_uniform() & 0x7FFFFFFF):
        expected = img.c0.fcall("vna_sqrtf", floats=[x])
        for rust in (img.r0, img.r0g, img.r4):
            report.exact("sqrtf F072", x, expected, rust.call("p_sqrtf_f072", ints=[x]))
        # IEEE square root: the F303 C is the vsqrt instruction.
        expected = img.c4x.fcall("oracle_vsqrtf", floats=[x])
        for rust in (img.r0, img.r4):
            report.exact("sqrtf F303 (vsqrt)", x, expected, rust.call("p_sqrtf_f303", ints=[x]))

    unary(img, report, "cbrtf", "vna_cbrtf", "p_cbrtf",
          samples(cases, any_bits, log_uniform, lambda: uniform(-4, 4)))
    unary(img, report, "logf", "vna_logf", "p_logf",
          samples(cases, any_bits, lambda: log_uniform() & 0x7FFFFFFF, lambda: uniform(0, 10)),
          metric="abs")
    unary(img, report, "log10f_x_10", "vna_log10f_x_10", "p_log10f_x_10",
          samples(cases, any_bits, lambda: log_uniform() & 0x7FFFFFFF, lambda: uniform(0, 10)),
          metric="abs")
    unary(img, report, "expf", "vna_expf", "p_expf",
          samples(cases, any_bits, lambda: uniform(-90, 90), lambda: uniform(-1, 1)),
          conversion_differs=nan_input)
    # The window passes z = (x/2)^2, from 0 to 13^2 / 4.
    unary(img, report, "bessel_I0_ext", "bessel_I0_ext", "p_bessel_i0_ext",
          samples(cases, lambda: uniform(0, 43), lambda: log_uniform(-10, 5) & 0x7FFFFFFF))


def check_atan2(img, report, cases):
    pairs = [(y, x) for y in EDGES[:20] for x in EDGES[:20]]
    for _ in range(cases):
        scale = rng.choice([1.0, 1e-30, 1e30, 1e-3])
        pairs.append((bits(rng.uniform(-1, 1) * scale), bits(rng.uniform(-1, 1) * scale)))
        pairs.append((any_bits(), any_bits()))
    for c_name, p_name, label in (("vna_atan2f_deg", "p_atan2f_deg", "atan2f_deg"),
                                  ("vna_atan2f", "p_atan2f", "atan2f")):
        c0 = img.c0 if c_name in img.c0.symbols else img.c0x
        c4 = img.c4 if c_name in img.c4.symbols else img.c4x
        c4u = img.c4u if c_name in img.c4u.symbols else img.c4ux
        for y, x in pairs:
            expected = c0.fcall(c_name, floats=[y, x])
            for rust in (img.r0, img.r0g):
                report.exact(f"{label} F072", (y, x), expected, rust.call(p_name, ints=[y, x]))
            got = img.r4.call(p_name, ints=[y, x])
            report.exact(f"{label} F303 unfused", (y, x), c4u.fcall(c_name, floats=[y, x]), got)
            report.count(f"{label} F303")
            report.worst(f"{label} F303", "ulp", ulps(c4.fcall(c_name, floats=[y, x]), got))


def check_sincos_modf(img, report, cases):
    near = lambda: bits(rng.randrange(-2048, 2049) / 512) + rng.randrange(-2, 3) & 0xFFFFFFFF
    values = samples(cases, any_bits, lambda: uniform(-1, 1), near, lambda: uniform(-1000, 1000),
                     lambda: log_uniform(-40, 40))
    for x in values:
        expected = c_sincosf(img.c0, x)
        for rust in (img.r0, img.r0g):
            report.exact("sincosf F072", x, expected, r_sincosf(rust, x))
        if is_nan(x) or f32(x) <= -(2.0 ** 31):  # see nan_input above
            continue
        got = r_sincosf(img.r4, x)
        report.exact("sincosf F303 unfused", x, c_sincosf(img.c4u, x), got)
        # From 2^31 turns up both sides return large meaningless values, whose
        # rounding says nothing about fusion: leave them out of this figure.
        if abs(f32(x)) < 2.0 ** 31:
            fused = c_sincosf(img.c4, x)
            report.count("sincosf F303")
            report.worst("sincosf F303", "abs diff",
                         max(difference("abs", a, b) for a, b in zip(fused, got)))

    for x in samples(cases, any_bits, lambda: uniform(-100, 100), lambda: log_uniform(-5, 30)):
        expected = c_modff(img.c0x, x)
        for rust in (img.r0, img.r0g, img.r4):
            report.exact("modff", x, expected, r_modff(rust, x))


def fft_inputs(length, trials):
    """`2 * length` float words per case."""
    yield [bits(1.0)] + [0] * (2 * length - 1)  # impulse
    yield [bits(1.0 if i % 2 == 0 else 0.0) for i in range(2 * length)]  # constant
    for trial in range(trials):
        scale = (1.0, 1e-9, 3e9, 1e-3)[trial % 4]
        yield [bits(rng.uniform(-1, 1) * scale) for _ in range(2 * length)]


def spectrum_difference(expected, got):
    """Largest difference relative to the largest output magnitude."""
    a = [f32(w) for w in expected]
    peak = max(abs(v) for v in a) or 1.0
    return max(abs(v - f32(w)) for v, w in zip(a, got)) / peak


def dft_error(words, got, inverse):
    """Largest error against a double-precision DFT, relative to its peak."""
    n = len(words) // 2
    x = [complex(f32(words[2 * i]), f32(words[2 * i + 1])) for i in range(n)]
    turn = [cmath.exp((2j if inverse else -2j) * cmath.pi * i / n) for i in range(n)]
    exact = [sum(x[i] * turn[i * k % n] for i in range(n)) for k in range(n)]
    peak = max(abs(v) for v in exact) or 1.0
    return max(abs(v - complex(f32(got[2 * k]), f32(got[2 * k + 1]))) for k, v in enumerate(exact)) / peak


# `reverse_bits` of the F072 build (vna_math.c), and a true 8-bit reversal.
F072_NIBBLE = [0x0, 0x8, 0x4, 0xC, 0x2, 0xA, 0x6, 0xE, 0x1, 0x9, 0x3, 0xB, 0x5, 0xD, 0x7, 0xF]


def reorder(words, index_of):
    """The swap loop of `fft()` on complex values."""
    pairs = [words[2 * i:2 * i + 2] for i in range(len(words) // 2)]
    for i in range(len(pairs)):
        j = index_of(i)
        if j > i:
            pairs[i], pairs[j] = pairs[j], pairs[i]
    return [w for pair in pairs for w in pair]


def check_fft(img, report, trials):
    for inverse in (False, True):
        for case, words in enumerate(fft_inputs(256, trials)):
            expected = c_fft(img.c0, words, inverse)
            for rust in (img.r0, img.r0g, img.r4):
                report.exact("fft_f072 = F072 C", (inverse, case), expected,
                             r_fft(rust, words, inverse, "p_fft256_f072"))
            # `fft` differs from F072 C only in the reordering: undo C's.
            undone = reorder(reorder(words, lambda i: F072_NIBBLE[i & 15] << 4 | F072_NIBBLE[i >> 4]),
                             lambda i: int(format(i, "08b")[::-1], 2))
            for rust in (img.r0, img.r0g):
                report.exact("fft 256 = F072 C but for its reordering", (inverse, case), expected,
                             r_fft(rust, undone, inverse))
            got = r_fft(img.r0, words, inverse)
            report.exact("fft 256 thumbv6m = thumbv7em", (inverse, case), got, r_fft(img.r4, words, inverse))
            report.count("fft 256 vs exact DFT")
            report.worst("fft 256 vs exact DFT", "error/peak", dft_error(words, got, inverse))
            report.count("F072 C fft vs exact DFT (defect)")
            report.worst("F072 C fft vs exact DFT (defect)", "error/peak", dft_error(words, expected, inverse))
        for case, words in enumerate(fft_inputs(512, trials)):
            got = r_fft(img.r4, words, inverse)
            report.exact("fft 512 F303 unfused", (inverse, case), c_fft(img.c4u, words, inverse), got)
            report.count("fft 512 F303")
            report.worst("fft 512 F303", "diff/peak", spectrum_difference(c_fft(img.c4, words, inverse), got))
            report.exact("fft 512 thumbv6m = thumbv7em", (inverse, case), got, r_fft(img.r0, words, inverse))


def check_window(img, report):
    betas = {0: 6, 1: 0, 2: 13}  # TD_WINDOW normal, minimum, maximum
    for points_f072, points_f303 in ((11, 11), (21, 51), (51, 101), (79, 201), (101, 301), (100, 401)):
        for window, beta in betas.items():
            for response in range(3):
                key = (response, beta)
                expected = c_window_scale(img.c0, response, window, points_f072)
                for rust in (img.r0, img.r0g):
                    report.exact("window scale F072", key + (points_f072,), expected,
                                 rust.call("p_window_scale", ints=[response, beta, points_f072, 256]))
                got = img.r4.call("p_window_scale", ints=[response, beta, points_f303, 512])
                report.exact("window scale F303 unfused", key + (points_f303,),
                             c_window_scale(img.c4u, response, window, points_f303), got)
                report.count("window scale F303")
                report.worst("window scale F303", "ulp",
                             ulps(c_window_scale(img.c4, response, window, points_f303), got))
    for beta in (0, 6, 13):
        for n in (11, 101, 202, 401, 802):
            for k in range(0, n, 1 if n < 202 else 7):
                expected = img.c0.fcall("kaiser_window_ext", ints=[k, n, beta])
                for rust in (img.r0, img.r0g):
                    report.exact("kaiser_window_ext F072", (k, n, beta), expected,
                                 rust.call("p_kaiser_window_ext", ints=[k, n, beta]))
                got = img.r4.call("p_kaiser_window_ext", ints=[k, n, beta])
                report.exact("kaiser_window_ext F303 unfused", (k, n, beta),
                             img.c4u.fcall("kaiser_window_ext", ints=[k, n, beta]), got)
                report.count("kaiser_window_ext F303")
                report.worst("kaiser_window_ext F303", "ulp",
                             ulps(img.c4.fcall("kaiser_window_ext", ints=[k, n, beta]), got))


MENU_OFFSETS = [4000 * n for n in range(1, 25)]
# Found by scanning 0..96000 Hz: shipped F303 C differs by 1 in one entry.
FUSED_OFFSETS = [3043, 6410, 8989, 9206, 9820, 14852, 17546, 20876]


def check_tables(img, report, cases):
    offsets = MENU_OFFSETS + FUSED_OFFSETS + [0, 1, -1, -12000, 95999, 192000, 384000, 10 ** 9,
                                              2 ** 31 - 1, -(2 ** 31)]
    offsets += [rng.randrange(-200000, 200001) for _ in range(cases // 4)]
    offsets += [rng.randrange(-(2 ** 31), 2 ** 31) for _ in range(cases // 20)]
    for offset in offsets:
        expected = c_table(img.c0, offset)
        for rust in (img.r0, img.r0g):
            report.exact("reference table F072", offset, expected, r_table(rust, offset))
        got = r_table(img.r4, offset)
        report.exact("reference table F303 unfused", offset, c_table(img.c4u, offset), got)
        fused = c_table(img.c4, offset)
        report.count("reference table F303")
        differ = [abs(a - b) for a, b in zip(struct.unpack("<96h", fused), struct.unpack("<96h", got)) if a != b]
        if abs(offset) < 2 ** 28:  # beyond this the conversions saturate
            report.worst("reference table F303", "entries differing", len(differ))
            report.worst("reference table F303", "LSB", max(differ, default=0))
        if offset in MENU_OFFSETS:
            report.exact("reference table F303, menu IF", offset, fused, got)


def block_of(kind):
    if kind == "random":
        return struct.pack("<96h", *[rng.randint(-32768, 32767) for _ in range(96)])
    if kind == "small":
        return struct.pack("<96h", *[rng.randint(-20, 20) for _ in range(96)])
    if kind == "max":
        return struct.pack("<96h", *[32767] * 96)
    if kind == "min":
        return struct.pack("<96h", *[-32768] * 96)
    return bytes(192)


def check_accumulation(img, report, sequences):
    kinds = ["random", "random", "small", "max", "min", "zero"]
    # Offset 0 gives a constant cosine: a full-scale block overflows the F072
    # 32-bit block sum, which must wrap as the C object code does.
    offsets = [12000, 0, 4000, 48000, 96000, 17546]
    for sequence in range(sequences):
        offset = offsets[sequence % len(offsets)]
        for c_image, rusts, wide, label in ((img.c0, (img.r0, img.r0g), False, "F072"),
                                            (img.c4, (img.r4,), True, "F303")):
            table = c_table(c_image, offset)
            start = [0] * 4
            if sequence % 3 == 2:
                if wide:  # near the ends of int64, to exercise wrapping
                    start = [rng.choice([-1, 1]) * (2 ** 63 - rng.randrange(1, 2 ** 40)) for _ in range(4)]
                else:
                    start = [bits(rng.uniform(-1, 1) * 1e12) for _ in range(4)]
            c_set_acc(c_image, start, wide)
            for rust in rusts:
                r_set_table(rust, table)
                r_set_acc(rust, start, wide)
            state = [r_get_acc(rust, wide) for rust in rusts]
            for step in range(rng.randrange(1, 12)):
                block = block_of(rng.choice(kinds) if sequence else "max")
                c_process(c_image, block)
                expected = c_get_acc(c_image, wide)
                for index, rust in enumerate(rusts):
                    r_set_acc(rust, state[index], wide)
                    r_process(rust, block, wide)
                    state[index] = r_get_acc(rust, wide)
                    report.exact(f"dsp_process {label}", (offset, sequence, step), expected, state[index])


def check_readout(img, report, cases):
    """calculate_gamma and fetch_amplitude{,_ref} from given accumulators."""
    special = [0, 0x80000000, bits(1.0), 0x7F800000, 0xFF800000, 0x7FC00000, 0x7F7FFFFF,
               0x00000001, bits(1e20), bits(-1e-30)]

    def floats(trial):
        kind = trial % 4
        if kind == 0:
            return [rng.choice(special) for _ in range(4)]
        if kind == 1:  # zero reference with a finite sample
            return [uniform(-1e9, 1e9), uniform(-1e9, 1e9), 0, rng.choice([0, 0x80000000])]
        if kind == 2:
            return [any_bits() for _ in range(4)]
        scale = 10.0 ** rng.uniform(0, 12)
        return [bits(rng.uniform(-1, 1) * scale) for _ in range(4)]

    def longs(trial):
        kind = trial % 4
        if kind == 0:
            return [rng.choice([0, 1, -1, 2 ** 63 - 1, -(2 ** 63)]) for _ in range(4)]
        if kind == 1:
            return [rng.randrange(-10 ** 12, 10 ** 12), rng.randrange(-10 ** 12, 10 ** 12), 0, 0]
        if kind == 2:
            return [rng.randrange(-(2 ** 63), 2 ** 63) for _ in range(4)]
        return [rng.randrange(-10 ** 13, 10 ** 13) for _ in range(4)]

    names = ("calculate_gamma", "fetch_amplitude", "fetch_amplitude_ref")

    def c_values(image, extra, values, which, wide):
        target = image if names[which] in image.symbols else extra
        c_set_acc(target, values, wide)
        return c_read(target, which)

    for trial in range(cases):
        narrow, wide = floats(trial), longs(trial)
        for which, name in enumerate(names):
            expected = c_values(img.c0, img.c0x, narrow, which, False)
            for rust in (img.r0, img.r0g):
                report.exact(f"{name} F072", narrow, expected, r_read(rust, narrow, which, False))
            got = r_read(img.r4, wide, which, True)
            report.exact(f"{name} F303 unfused", wide, c_values(img.c4u, img.c4ux, wide, which, True), got)
            fused = c_values(img.c4, img.c4x, wide, which, True)
            if which:  # no multiply-add: shipped C must match too
                report.exact(f"{name} F303", wide, fused, got)
            else:
                c = complex(f32(fused[0]), f32(fused[1]))
                r = complex(f32(got[0]), f32(got[1]))
                if is_nan(fused[0]) or is_nan(fused[1]) or abs(c) in (0.0, float("inf")):
                    report.exact(f"{name} F303", wide, fused, got)  # no relative measure
                else:
                    report.count(f"{name} F303")
                    report.worst(f"{name} F303", "|diff|/|gamma|", abs(c - r) / abs(c))


def main():
    parser = argparse.ArgumentParser(description=__doc__.split("\n")[0])
    parser.add_argument("--cases", type=int, default=2000, help="random cases per function")
    parser.add_argument("--seed", type=lambda s: int(s, 0), default=0x7404)
    args = parser.parse_args()
    rng.seed(args.seed)
    img = Images()
    report = Report()
    check_conversions(img, report, args.cases)
    check_scalar(img, report, args.cases)
    check_atan2(img, report, args.cases // 2)
    check_sincos_modf(img, report, args.cases)
    check_fft(img, report, max(4, args.cases // 200))
    check_window(img, report)
    check_tables(img, report, args.cases // 2)
    check_accumulation(img, report, max(12, args.cases // 20))
    check_readout(img, report, args.cases // 2)
    print(f"seed {args.seed:#x}, --cases {args.cases}")
    return report.finish()


if __name__ == "__main__":
    sys.exit(main())
