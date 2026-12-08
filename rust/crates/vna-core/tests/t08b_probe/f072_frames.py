#!/usr/bin/env python3
"""Compare the port's first frame of each state with the F072 image.

    usage: f072_frames.py formats H.elf DUMP
           f072_frames.py compare H.elf DUMP HOST_ORACLE.so

Run both through f072_check.sh. The image is the baseline C build (cb6427c)
with its own compiler and flags, -ffast-math included. Its draw_all runs under
Unicorn on the same configuration, properties and data, with the display and
board calls intercepted: every cell sent, screen fill, panel text and the
battery bitmap must equal what the port drew, in order.

The math library and the formatter belong to other tasks, so both sides use
the same ones: `formats` writes what the image's formatter prints for every
call the port made (DUMP.calls), for the port to draw with; `compare` gives
the image the host library's math, which the port also calls. ARM_GCC_BIN
names the directory of the arm-none-eabi tools.
"""
import ctypes
import os
import struct
import subprocess
import sys
import tempfile

from unicorn import UC_ARCH_ARM, UC_HOOK_CODE, UC_MODE_MCLASS, UC_MODE_THUMB, Uc
from unicorn.arm_const import (UC_ARM_REG_LR, UC_ARM_REG_PC, UC_ARM_REG_R0, UC_ARM_REG_R1,
                               UC_ARM_REG_R2, UC_ARM_REG_R3, UC_ARM_REG_SP)

FLASH, RAM, STOP = 0x08000000, 0x20000000, 0x0801FFF0
RAM_USED = 0x4000  # F072: 16 KiB
CONFIG, PROPS, MEASURED = 116, 4252, 101 * 2 * 2 * 4
OP_CELL, OP_FILL, OP_TEXT, OP_BITMAP, OP_BACKUP = 1, 2, 3, 4, 5
# BACKUP, PLOT and ALL, as the test's boot step requests.
BOOT_REQUESTS = 1024 | 1 | 512 | 256 | 16 | 8 | 2
NAMES = ["LOGMAG", "PHASE", "DELAY", "SMITH", "POLAR", "LINEAR", "SWR", "REAL", "IMAG", "R", "X",
         "Z", "ZPHASE", "G", "B", "Y", "Rp", "Xp", "Cs", "Ls", "Cp", "Lp", "Q", "Rser", "Xser",
         "Zser", "Rsh", "Xsh", "Zsh", "Qs21"]

mode, elf, dump = sys.argv[1], sys.argv[2], sys.argv[3]
arm = os.environ.get("ARM_GCC_BIN", os.path.expanduser(
    "~/.cache/toolchains/gcc-arm-none-eabi-8-2018-q4-major/bin"))


def tool(name, *arguments):
    return subprocess.run([f"{arm}/arm-none-eabi-{name}", *arguments], capture_output=True,
                          text=True, check=True).stdout


symbols = {}
for line in tool("nm", elf).splitlines():
    parts = line.split()
    if len(parts) == 3:
        symbols[parts[2]] = int(parts[0], 16)
data_section = next(line.split() for line in tool("objdump", "-h", elf).splitlines()
                    if line.split()[1:2] == [".data"])
data_size, data_vma, data_lma = (int(x, 16) for x in data_section[2:5])
with tempfile.TemporaryDirectory() as scratch:
    path = os.path.join(scratch, "image.bin")
    tool("objcopy", "-O", "binary", elf, path)
    image = open(path, "rb").read()
initial_data = image[data_lma - FLASH:data_lma - FLASH + data_size]

uc = Uc(UC_ARCH_ARM, UC_MODE_THUMB | UC_MODE_MCLASS)
uc.mem_map(FLASH, 0x20000)
uc.mem_map(RAM, 0x10000)
uc.mem_write(FLASH, image)

drawn = []  # The image's operations, each a list of words.
state = {"vbat": 0, "small": 0}


def register(number):
    return uc.reg_read((UC_ARM_REG_R0, UC_ARM_REG_R1, UC_ARM_REG_R2, UC_ARM_REG_R3)[number])


def half(name):
    return struct.unpack("<H", uc.mem_read(symbols[name], 2))[0]


def returns(value=None):
    if value is not None:
        uc.reg_write(UC_ARM_REG_R0, value & 0xFFFFFFFF)
    uc.reg_write(UC_ARM_REG_PC, uc.reg_read(UC_ARM_REG_LR))


def on_cell(*_):
    x, y, w, h = (register(i) for i in range(4))
    pixels = struct.unpack(f"<{w * h}H", uc.mem_read(symbols["spi_buffer"], 2 * w * h))
    drawn.append([OP_CELL, x, y, w, h, *pixels])
    returns()


def on_fill(*_):
    drawn.append([OP_FILL, *(register(i) for i in range(4)), half("background_color")])
    returns()


def on_font(*_):
    state["small"] = int(register(0) == 0)  # FONT_SMALL; the call still runs.


def on_printf(*_):
    drawn.append([OP_TEXT, register(0), register(1), half("foreground_color"),
                  half("background_color"), state["small"], 0])


def on_put(*_):
    drawn[-1].append(register(1) & 0xFF)
    drawn[-1][6] += 1
    returns(0)


def on_bitmap(*_):
    x, y, w, h = (register(i) for i in range(4))
    pointer = struct.unpack("<I", uc.mem_read(uc.reg_read(UC_ARM_REG_SP), 4))[0]
    n = h * ((w + 7) // 8)
    drawn.append([OP_BITMAP, x, y, w, h, half("foreground_color"), half("background_color"), n,
                  *uc.mem_read(pointer, n)])
    returns()


# An empty put function for a stream built in RAM, hooked to collect.
PUT = FLASH + 0x1F000
uc.mem_write(PUT, b"\x70\x47")
formatted = []


def on_stream_put(*_):
    formatted.append(register(1) & 0xFF)
    returns(0)


def image_format(separator, pattern, arguments):
    """chvprintf_lcd of the image into a stream, with an AAPCS va_list."""
    stream, table, text, block, strings = (RAM + 0x8000 + o for o in (0, 16, 64, 256, 1024))
    uc.mem_write(stream, struct.pack("<I", table))
    uc.mem_write(table, struct.pack("<IIII", 0, 0, PUT | 1, 0))
    uc.mem_write(text, pattern + b"\0")
    at = block
    for kind, value in arguments:
        if kind == "f":
            at = (at + 7) & ~7
            uc.mem_write(at, struct.pack("<d", struct.unpack("<f", struct.pack("<I", value))[0]))
            at += 8
        elif kind == "s":
            uc.mem_write(strings, value + b"\0")
            uc.mem_write(at, struct.pack("<I", strings))
            strings += len(value) + 1
            at += 4
        else:
            uc.mem_write(at, struct.pack("<I", value))
            at += 4
    uc.mem_write(symbols["config"] + 20, struct.pack("<H", separator << 8))  # VNA_MODE_SEPARATOR
    formatted.clear()
    call("chvprintf_lcd", stream, text, block)
    return uc.reg_read(UC_ARM_REG_R0), bytes(formatted)


HOOKS = {
    "lcd_get_cell_buffer": lambda *_: returns(symbols["spi_buffer"]),
    "lcd_bulk_continue": on_cell,
    "lcd_bulk": on_cell,
    "lcd_bulk_finish": lambda *_: returns(),
    "lcd_fill": on_fill,
    "lcd_set_font": on_font,
    "lcd_printf": on_printf,
    "lcd_put": on_put,
    "lcd_blitBitmap": on_bitmap,
    "adc_vbat_read": lambda *_: returns(state["vbat"]),
    "update_backup_data": lambda *_: (drawn.append([OP_BACKUP]), returns()),
}
for name, hook in HOOKS.items():
    address = symbols[name] & ~1
    uc.hook_add(UC_HOOK_CODE, hook, begin=address, end=address)
uc.hook_add(UC_HOOK_CODE, on_stream_put, begin=PUT, end=PUT)


def call(name, *arguments):
    for i, value in enumerate(arguments):
        uc.reg_write((UC_ARM_REG_R0, UC_ARM_REG_R1, UC_ARM_REG_R2)[i], value)
    uc.reg_write(UC_ARM_REG_SP, RAM + 0xFF00)
    uc.reg_write(UC_ARM_REG_LR, STOP | 1)
    uc.emu_start(symbols[name] | 1, STOP, count=200_000_000)
    assert uc.reg_read(UC_ARM_REG_PC) == STOP, f"{name} did not return"


def describe(words):
    if words is None:
        return "(nothing)"
    if words[0] == OP_CELL:
        return f"cell x={words[1]} y={words[2]} w={words[3]} h={words[4]}"
    if words[0] == OP_TEXT:
        return f"text x={words[1]} y={words[2]} fg={words[3]:04x} {bytes(words[7:])!r}"
    return f"operation {words}"


def split(words):
    at = 0
    while at < len(words):
        op = words[at]
        length = {OP_CELL: lambda: 5 + words[at + 3] * words[at + 4], OP_FILL: lambda: 6,
                  OP_TEXT: lambda: 7 + words[at + 6], OP_BITMAP: lambda: 8 + words[at + 7],
                  OP_BACKUP: lambda: 1}[op]()
        yield list(words[at:at + length])
        at += length


if mode == "formats":
    results = []
    for line in open(dump + ".calls").read().splitlines():
        fields = line.split(" ")
        separator, pattern = int(fields[0]), bytes.fromhex(fields[1])
        arguments = [(f[0], bytes.fromhex(f[1:]) if f[0] == "s" else int(f[1:], 16))
                     for f in fields[2:]]
        count, text = image_format(separator, pattern, arguments)
        results.append(f"{line}\t{count} {text.hex()}")
    open(dump + ".formats", "w").write("\n".join(results) + "\n")
    print(f"{len(results)} formatter calls through the image")
    sys.exit(0)

host = ctypes.CDLL(sys.argv[4])
for name, symbol, arguments in (("t08b_sqrtf", "vna_sqrtf", 1),
                                ("t08b_log10f_x_10", "vna_log10f_x_10", 1),
                                ("t08b_atan2f_deg", "vna_atan2f_deg", 2)):
    function = getattr(host, name)
    function.argtypes = [ctypes.c_float] * arguments
    function.restype = ctypes.c_float

    # Unicorn passes four arguments, the last one its (unused) user data.
    def math_hook(uc, address, size, data, function=function, arguments=arguments):
        inputs = [struct.unpack("<f", struct.pack("<I", register(i)))[0] for i in range(arguments)]
        returns(struct.unpack("<I", struct.pack("<f", function(*inputs)))[0])

    address = symbols[symbol] & ~1
    uc.hook_add(UC_HOOK_CODE, math_hook, begin=address, end=address)

content = open(dump, "rb").read()
at, number, different, cells, pixels = 0, 0, [], 0, 0
limit = int(os.environ.get("T08B_STATES", "0"))
while at < len(content) and not (limit and number == limit):
    smooth, slot, vbat = struct.unpack_from("<HHh", content, at)
    at += 6
    config, props, measured = (content[at:at + CONFIG], content[at + CONFIG:at + CONFIG + PROPS],
                               content[at + CONFIG + PROPS:at + CONFIG + PROPS + MEASURED])
    at += CONFIG + PROPS + MEASURED
    (length,) = struct.unpack_from("<I", content, at)
    at += 4
    port = list(split(struct.unpack_from(f"<{length}H", content, at)))
    at += 2 * length
    if number == 0 and os.environ.get("T08B_CORRUPT"):  # the negative control
        next(op for op in port if op[0] == OP_CELL)[5] ^= 1

    uc.mem_write(RAM, bytes(RAM_USED))
    uc.mem_write(data_vma, initial_data)
    uc.mem_write(symbols["config"], config)
    uc.mem_write(symbols["current_props"], props)
    uc.mem_write(symbols["measured"], measured)
    uc.mem_write(symbols["lastsaveid"], struct.pack("<H", slot))
    uc.mem_write(symbols["smooth_factor"], struct.pack("<B", smooth))
    state.update(vbat=vbat, small=0)
    drawn.clear()
    start, stop = struct.unpack_from("<II", props, 4)
    (points,) = struct.unpack_from("<H", props, 26)
    call("set_frequencies", start, stop, points)
    call("update_grid", start, stop)
    call("request_to_redraw", BOOT_REQUESTS)
    call("draw_all")

    cells += sum(op[0] == OP_CELL for op in port)
    pixels += sum(op[3] * op[4] for op in port if op[0] == OP_CELL)
    if drawn != port:
        index = next((i for i, (a, b) in enumerate(zip(drawn, port)) if a != b),
                     min(len(drawn), len(port)))
        a = drawn[index] if index < len(drawn) else None
        b = port[index] if index < len(port) else None
        detail = ""
        if a and b and a[0] == b[0] == OP_CELL and a[:5] == b[:5]:
            wrong = [(i % a[3], i // a[3], a[5 + i], b[5 + i])
                     for i in range(a[3] * a[4]) if a[5 + i] != b[5 + i]]
            detail = f"; {len(wrong)} pixels, first (x, y, image, port) {wrong[:4]}"
        differing_cells = sum(x != y for x, y in zip(drawn, port)) + abs(len(drawn) - len(port))
        traces = [(NAMES[props[40 + 12 * t + 1]], props[40 + 12 * t + 3]) for t in range(4)
                  if props[40 + 12 * t]]
        sweep_mode = struct.unpack_from("<H", props, 24)[0]
        different.append(f"state {number}: {differing_cells} operations differ; first {index}: "
                         f"image {describe(a)}, port {describe(b)}{detail}; "
                         f"traces {traces} mode {sweep_mode:04x}")
    number += 1

print(f"{number} states, {cells} cells, {pixels} pixels; {len(different)} states differ")
for line in different[: int(os.environ.get("T08B_SHOW", "12"))]:
    print(" ", line)
sys.exit(1 if different else 0)
