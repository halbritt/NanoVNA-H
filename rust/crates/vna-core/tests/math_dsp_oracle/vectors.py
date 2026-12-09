"""Write ../math_vectors.txt and ../dsp_vectors.txt from the C object code.

The host tests (`tests/math_golden.rs`, `tests/dsp_golden.rs`) replay them, so
`cargo test` checks vna-core without the ARM toolchain. No value comes from the
Rust code. Large inputs are generated from a seed on both sides and large outputs
are stored as FNV-1a hashes.

`--check` writes the files into a scratch directory instead and fails unless the
committed ones equal them byte for byte: the guard that they come from this build
of the C firmware and from nowhere else.
"""

import hashlib
import os
import random
import struct
import subprocess
import sys
import tempfile

from images import (BUF_A, OUT, Images, bits, c_fft, c_get_acc, c_modff, c_process, c_read,
                    c_set_acc, c_sincosf, c_table, c_window_scale)

rng = random.Random(0x60D5)
TESTS = os.path.join(os.path.dirname(os.path.abspath(__file__)), "..")

EDGES = [0x00000000, 0x80000000, 0x00000001, 0x007FFFFF, 0x00800000, 0x7F7FFFFF, 0x7F800000,
         0xFF800000, 0x7FC00000, 0xFFC00000, 0x7F800001, 0x3F800000, 0xBF800000, 0x3F000000,
         0x40000000, 0x40490FDB, 0x4EFFFFFF, 0x4F000000, 0xCF000000, 0x4F800000, 0xCF800000,
         0x3F7FFFFF, 0xBF7FFFFF, 0x4F000001, 0x4F7FFFFF, 0xCEFFFFFF, 0xCF000001, 0x7FFFFFFF,
         0xFF800001, 0xFFFFFFFF]


def uniform(low, high):
    return bits(rng.uniform(low, high))


def values(count, *kinds):
    return EDGES + [kinds[i % len(kinds)]() for i in range(count)]


def xorshift(seed):
    """The generator the Rust tests repeat."""
    state = seed
    while True:
        state ^= (state << 13) & 0xFFFFFFFF
        state ^= state >> 17
        state ^= (state << 5) & 0xFFFFFFFF
        yield state


def signal(seed, count):
    """`count` floats in [-0.5, 0.5), as bit patterns."""
    stream = xorshift(seed)
    return [bits(struct.unpack("<f", struct.pack("<I", 0x3F800000 | next(stream) >> 9))[0] - 1.5)
            for _ in range(count)]


def blocks(kind, seed, count):
    """`count` audio half buffers: 0 full scale random, 1 +full, 2 -full, 3 small."""
    stream = xorshift(seed)
    for _ in range(count):
        if kind == 0:
            sample = [(next(stream) >> 16) - 32768 for _ in range(96)]
        elif kind == 1:
            sample = [32767] * 96
        elif kind == 2:
            sample = [-32768] * 96
        else:
            sample = [(next(stream) >> 27) - 16 for _ in range(96)]
        yield struct.pack("<96h", *sample)


def fnv(data):
    h = 0xCBF29CE484222325
    for byte in data:
        h = (h ^ byte) * 0x100000001B3 & 0xFFFFFFFFFFFFFFFF
    return h


def words_hash(words):
    return fnv(struct.pack("<%dI" % len(words), *words))


F072_NIBBLE = [0x0, 0x8, 0x4, 0xC, 0x2, 0xA, 0x6, 0xE, 0x1, 0x9, 0x3, 0xB, 0x5, 0xD, 0x7, 0xF]


def swaps(words, index_of, order):
    pairs = [words[2 * i:2 * i + 2] for i in range(len(words) // 2)]
    for i in order:
        j = index_of(i)
        if j > i:
            pairs[i], pairs[j] = pairs[j], pairs[i]
    return [w for pair in pairs for w in pair]


def input_for_f072_c(words):
    """The input that makes F072 C run its butterflies on a true reversal of `words`."""
    reversed_ = swaps(words, lambda i: int(format(i, "08b")[::-1], 2), range(256))
    return swaps(reversed_, lambda i: F072_NIBBLE[i & 15] << 4 | F072_NIBBLE[i >> 4], reversed(range(256)))


def line(name, *fields):
    return " ".join([name] + ["%x" % f for f in fields])


def math_vectors(img):
    c0, c0x = img.c0, img.c0x
    out = []
    for x in values(120, lambda: rng.getrandbits(32), lambda: rng.getrandbits(31)):
        out.append(line("sqrtf_f072", x, c0.fcall("vna_sqrtf", floats=[x])))
        out.append(line("sqrtf_f303", x, img.c4x.fcall("oracle_vsqrtf", floats=[x])))
        out.append(line("f2iz", x, c0.call("__aeabi_f2iz", floats=[x])))
        out.append(line("f2uiz", x, c0.call("__aeabi_f2uiz", floats=[x])))
        out.append(line("modff", x, *c_modff(c0x, x)))
    for name, c_name, inputs in (
            ("cbrtf", "vna_cbrtf", values(120, lambda: rng.getrandbits(32), lambda: uniform(-100, 100))),
            ("logf", "vna_logf", values(120, lambda: rng.getrandbits(31), lambda: uniform(0, 10))),
            ("log10f_x_10", "vna_log10f_x_10",
             values(120, lambda: rng.getrandbits(31), lambda: uniform(0, 10))),
            ("expf", "vna_expf", values(120, lambda: uniform(-90, 90), lambda: uniform(-1, 1))),
            ("bessel_i0_ext", "bessel_I0_ext", [bits(rng.uniform(0, 43)) for _ in range(60)] + [0])):
        for x in inputs:
            out.append(line(name, x, c0.fcall(c_name, floats=[x])))
    pairs = [(y, x) for y in EDGES[:14] for x in EDGES[:14]]
    pairs += [(uniform(-1, 1), uniform(-1, 1)) for _ in range(150)]
    for y, x in pairs:
        out.append(line("atan2f_deg", y, x, c0.fcall("vna_atan2f_deg", floats=[y, x])))
        out.append(line("atan2f", y, x, c0x.fcall("vna_atan2f", floats=[y, x])))
    for a in values(250, lambda: uniform(-1, 1), lambda: bits(rng.randrange(-1024, 1025) / 512),
                    lambda: uniform(-1e4, 1e4), lambda: rng.getrandbits(32)):
        out.append(line("sincosf", a, *c_sincosf(c0, a)))
    for beta in (0, 6, 13):
        for n in (21, 101, 202, 401, 802):
            for k in (0, 1, n // 3, n // 2, n - 2, n - 1):
                out.append(line("kaiser", k, n, beta, c0.fcall("kaiser_window_ext", ints=[k, n, beta])))
    for beta, window in ((6, 0), (0, 1), (13, 2)):
        for response in range(3):
            for points in (21, 51, 101):
                out.append(line("window", response, beta, points, 256,
                                c_window_scale(c0, response, window, points)))
            for points in (101, 201, 401):
                out.append(line("window", response, beta, points, 512,
                                c_window_scale(img.c4u, response, window, points)))
    for inverse in (0, 1):
        for seed in (1, 0x1234, 0xBEEF, 0x7F7F7F7F):
            words = signal(seed, 512)
            out.append(line("fft_f072", inverse, seed, words_hash(c_fft(c0, words, inverse))))
            out.append(line("fft_256", inverse, seed,
                            words_hash(c_fft(c0, input_for_f072_c(words), inverse))))
            out.append(line("fft_512", inverse, seed,
                            words_hash(c_fft(img.c4u, signal(seed, 1024), inverse))))
    return out


MENU_OFFSETS = [4000 * n for n in range(1, 25)]


def dsp_vectors(img):
    out = []
    offsets = MENU_OFFSETS + [0, 1, 3043, 6410, 17546, 96001, 192000, -12000, -1, 10 ** 9]
    for offset in offsets:
        out.append(line("table", offset & 0xFFFFFFFF, fnv(c_table(img.c0, offset))))
        if offset in MENU_OFFSETS:
            out.append(line("table", offset & 0xFFFFFFFF, fnv(c_table(img.c4, offset))))

    for case in range(60):
        offset = [12000, 0, 4000, 48000, 96000, 13333][case % 6]
        kind = [0, 0, 1, 2, 3][case % 5]
        if case < 3:
            offset, kind = 0, 1 + case % 2  # the F072 block sum overflows i32
        seed, count = rng.randrange(1, 2 ** 32), 1 + case % 9
        for wide, image, name in ((False, img.c0, "process_f072"), (True, img.c4, "process_f303")):
            if case % 4 != 3:
                start = [0] * 4
            elif wide:
                start = [rng.choice([-1, 1]) * (2 ** 63 - rng.randrange(1, 2 ** 40)) for _ in range(4)]
            else:
                start = [uniform(-1e12, 1e12) for _ in range(4)]
            # These records test accumulation: the test builds the table itself,
            # so use offsets where F303 C's fused table is the same.
            assert c_table(image, offset) == c_table(img.c0, offset), offset
            c_set_acc(image, start, wide)
            c_table(image, offset)
            for block in blocks(kind, seed, count):
                c_process(image, block)
            end = c_get_acc(image, wide)
            mask = 2 ** 64 - 1 if wide else 0xFFFFFFFF
            out.append(line(name, offset, kind, seed, count, *[v & mask for v in start + end]))

    special = [0, 0x80000000, 0x3F800000, 0x7F800000, 0xFF800000, 0x7FC00000, 0x7F7FFFFF, 1]

    def narrow(trial):
        if trial % 3 == 0:
            return [rng.choice(special) for _ in range(4)]
        if trial % 3 == 1:
            return [uniform(-1e9, 1e9), uniform(-1e9, 1e9), 0, 0]
        return [uniform(-1e10, 1e10) for _ in range(4)]

    def wide(trial):
        if trial % 3 == 0:
            return [rng.choice([0, 1, -1, 2 ** 63 - 1, -(2 ** 63)]) for _ in range(4)]
        if trial % 3 == 1:
            return [rng.randrange(-10 ** 12, 10 ** 12), rng.randrange(-10 ** 12, 10 ** 12), 0, 0]
        return [rng.randrange(-10 ** 13, 10 ** 13) for _ in range(4)]

    def read(image, extra, state, which, is_wide):
        name = ("calculate_gamma", "fetch_amplitude", "fetch_amplitude_ref")[which]
        target = image if name in image.symbols else extra
        c_set_acc(target, state, is_wide)
        return c_read(target, which)

    for trial in range(120):
        state32, state64 = narrow(trial), wide(trial)
        for which, name in enumerate(("gamma", "amplitude", "amplitude_ref")):
            out.append(line(f"{name}_f072", *state32, *read(img.c0, img.c0x, state32, which, False)))
            # calculate_gamma is fused in shipped F303 C; the other two are not.
            image, extra = (img.c4u, img.c4ux) if which == 0 else (img.c4, img.c4x)
            out.append(line(f"{name}_f303", *[v & (2 ** 64 - 1) for v in state64],
                            *read(image, extra, state64, which, True)))
    return out


HEADER = """# Generated by tests/math_dsp_oracle/run vectors from the C firmware at
# cb6427c9c20002ebe26efd55808e50daee837bce, GCC Arm Embedded 8-2018-q4,
# executed under Unicorn. Do not edit; never derive these values from Rust.
# Fields are hexadecimal. "f303" gamma, 512-point FFT and 512 window records come
# from the F303 build with -ffp-contract=off; shipped F303 C fuses multiply-add.
"""


def identity():
    """The C objects under test, by SHA-256 with their debug sections removed:
    the objects as built name the build directory, the stripped ones do not."""
    lines = ["# C objects, SHA-256 after objcopy --strip-debug:"]
    with tempfile.TemporaryDirectory(dir=OUT) as scratch:
        stripped = os.path.join(scratch, "stripped.o")
        for build in ("F072", "F303", "F303-unfused"):
            for name in ("vna_math.o", "dsp.o"):
                subprocess.check_call([os.environ["OBJCOPY"], "--strip-debug",
                                       os.path.join(OUT, build, "obj", name), stripped])
                with open(stripped, "rb") as f:
                    lines.append(f"# {build}/{name} {hashlib.sha256(f.read()).hexdigest()}")
    return "\n".join(lines) + "\n"


def first_difference(committed, regenerated):
    """None when the files are byte for byte equal, else a line number."""
    with open(committed, "rb") as a, open(regenerated, "rb") as b:
        old, new = a.read(), b.read()
    if old == new:
        return None
    lines = zip(old.splitlines(True), new.splitlines(True))
    return next((i for i, (x, y) in enumerate(lines, 1) if x != y),
                min(len(old.splitlines()), len(new.splitlines())) + 1)


def main():
    check = sys.argv[1:] == ["--check"]
    if sys.argv[1:] and not check:
        sys.exit("usage: run vectors [--check]")
    img = Images()
    header = HEADER + identity()
    stale = False
    with tempfile.TemporaryDirectory(dir=OUT) as scratch:
        for name, make in (("math_vectors.txt", math_vectors), ("dsp_vectors.txt", dsp_vectors)):
            records = make(img)
            committed = os.path.normpath(os.path.join(TESTS, name))
            path = os.path.join(scratch, name) if check else committed
            with open(path, "w") as f:
                f.write(header + "\n".join(records) + "\n")
            if not check:
                print(f"{path}: {len(records)} records")
                continue
            line_number = first_difference(committed, path)
            if line_number is None:
                print(f"{committed}: equals the regenerated file ({len(records)} records)")
            else:
                print(f"{committed}: DIFFERS from the regenerated file at line {line_number}")
                stale = True
    if stale:
        sys.exit(1)


if __name__ == "__main__":
    main()
