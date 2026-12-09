"""The six images and the C-side wrappers shared by check.py, vectors.py and e2.py."""

import os
import struct

from emu import SCRATCH, Image

OUT = os.environ["ORACLE_DIR"]
NM = os.environ["NM"]


def image(path, core):
    return Image(os.path.join(OUT, path), core, NM)


class Images:
    def __init__(self):
        self.c0 = image("F072/H.elf", "m0")  # shipped F072 firmware
        self.c0x = image("F072-extra.elf", "m0")  # functions the link removes
        self.c4 = image("F303/H4.elf", "m4f")  # shipped F303 firmware
        self.c4x = image("F303-extra.elf", "m4f")
        self.c4u = image("F303-unfused/H4.elf", "m4f")  # -ffp-contract=off
        self.c4ux = image("F303-unfused-extra.elf", "m4f")
        self.r0 = image("probe/thumbv6m-none-eabi/release/math-dsp-probe", "m0")
        # The same code on libgcc's float routines, as in the firmware.
        self.r0g = image("probe-libgcc/thumbv6m-none-eabi/release/math-dsp-probe", "m0")
        self.r4 = image("probe/thumbv7em-none-eabihf/release/math-dsp-probe", "m4f")


# Scratch addresses for pointer arguments.
BUF_A = SCRATCH
BUF_B = SCRATCH + 0x2000
BUF_C = SCRATCH + 0x4000
ACC = SCRATCH + 0x6000

ACC_NAMES = ("acc_samp_s", "acc_samp_c", "acc_ref_s", "acc_ref_c")


def f32(bits):
    return struct.unpack("<f", struct.pack("<I", bits))[0]


def bits(value):
    return struct.unpack("<I", struct.pack("<f", value))[0]


def is_nan(word):
    return (word & 0x7F800000) == 0x7F800000 and (word & 0x007FFFFF) != 0


# --- C side ------------------------------------------------------------------


def c_sincosf(img, angle):
    img.call("vna_sincosf", floats=[angle], ints=[BUF_A, BUF_A + 4])
    return img.words(BUF_A, 2)


def c_modff(img, x):
    img.put_words(BUF_A, [0xDEADBEEF])
    frac = img.fcall("vna_modff", floats=[x], ints=[BUF_A])
    return [frac, img.words(BUF_A, 1)[0]]


def c_fft(img, words, inverse):
    img.put_words(BUF_A, words)
    img.call("fft", ints=[BUF_A, 1 if inverse else 0])
    return img.words(BUF_A, len(words))


def c_window_scale(img, response, window, points):
    """window_scale as transform_domain computes it, with no channel selected."""
    mode = (response << 1) | (window << 3)  # TD_FUNC, TD_WINDOW
    props = img.addr("current_props")
    img.write(props + 24, struct.pack("<HH", mode, points))  # _mode, _sweep_points
    stale = [n for n in img.symbols if n.startswith("td_cache.")]
    img.write(img.addr(stale[0]), b"\xff\xff")
    img.call("transform_domain", ints=[0])
    name, = [n for n in img.symbols if n.startswith("window_scale.")]
    return img.words(img.addr(name), 1)[0]


def c_table(img, offset):
    img.call("generate_DSP_Table", ints=[offset & 0xFFFFFFFF])
    return img.read(img.addr("sincos_tbl"), 192)


def c_set_acc(img, values, wide):
    for name, value in zip(ACC_NAMES, values):
        img.write(img.addr(name), struct.pack("<q" if wide else "<I", value))


def c_get_acc(img, wide):
    size, fmt = (8, "<q") if wide else (4, "<I")
    return [struct.unpack(fmt, img.read(img.addr(n), size))[0] for n in ACC_NAMES]


def c_process(img, block):
    img.write(BUF_B, block)
    img.call("dsp_process", ints=[BUF_B, 96])


def c_read(img, which, name_prefix=""):
    """which: 0 calculate_gamma, 1 fetch_amplitude, 2 fetch_amplitude_ref."""
    function = ("calculate_gamma", "fetch_amplitude", "fetch_amplitude_ref")[which]
    img.call(function, ints=[BUF_A])
    return img.words(BUF_A, 2)


# --- Rust probe --------------------------------------------------------------


def r_sincosf(img, angle):
    img.call("p_sincosf", ints=[angle, BUF_A])
    return img.words(BUF_A, 2)


def r_modff(img, x):
    img.call("p_modff", ints=[x, BUF_A])
    return img.words(BUF_A, 2)


def r_fft(img, words, inverse, symbol=None):
    img.put_words(BUF_A, words)
    symbol = symbol or ("p_fft256" if len(words) == 512 else "p_fft512")
    img.call(symbol, ints=[BUF_A, 1 if inverse else 0])
    return img.words(BUF_A, len(words))


def r_table(img, offset):
    img.call("p_generate_table", ints=[offset & 0xFFFFFFFF])
    return img.read(img.addr("P_TABLE"), 192)


def r_set_table(img, table):
    img.write(img.addr("P_TABLE"), table)


def r_set_acc(img, values, wide):
    if wide:
        img.write(BUF_C, struct.pack("<4q", *values))
        img.call("p_f303_store", ints=[ACC, BUF_C])
    else:
        img.put_words(BUF_C, values)
        img.call("p_f072_store", ints=[ACC, BUF_C])


def r_get_acc(img, wide):
    if wide:
        img.call("p_f303_load", ints=[ACC, BUF_C])
        return list(struct.unpack("<4q", img.read(BUF_C, 32)))
    img.call("p_f072_load", ints=[ACC, BUF_C])
    return img.words(BUF_C, 4)


def r_process(img, block, wide):
    img.write(BUF_B, block)
    img.call("p_dsp_process_f303" if wide else "p_dsp_process_f072",
             ints=[ACC, img.addr("P_TABLE"), BUF_B])


def r_read(img, values, which, wide):
    if wide:
        img.write(BUF_C, struct.pack("<4q", *values))
    else:
        img.put_words(BUF_C, values)
    img.call("p_f303_read" if wide else "p_f072_read", ints=[BUF_C, which, BUF_A])
    return img.words(BUF_A, 2)
