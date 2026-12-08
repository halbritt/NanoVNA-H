#!/usr/bin/env python3
"""Compare the port's trace values with the value functions of the F072 image.

    T08B_VALUES=/some/file cargo test -p vna-core --test t08b_frames \
        -- --ignored dump_values
    uv run --offline --with unicorn python3 f072_values.py H.elf /some/file

The image is the baseline C build (cb6427c) with its own flags, -ffast-math
included, so it shows the order of arithmetic the device computes. Each record
holds the inputs, the port's result and the math library calls the port made.
The image's value function runs under Unicorn; its math calls are answered with
the port's recorded results, and a call with other arguments is a difference.
ARM_GCC_BIN names the directory of arm-none-eabi-nm and objcopy.
"""
import collections
import math
import os
import struct
import subprocess
import sys
import tempfile

from unicorn import UC_ARCH_ARM, UC_HOOK_CODE, UC_MODE_MCLASS, UC_MODE_THUMB, Uc, UcError
from unicorn.arm_const import (UC_ARM_REG_LR, UC_ARM_REG_PC, UC_ARM_REG_R0, UC_ARM_REG_R1,
                               UC_ARM_REG_R2, UC_ARM_REG_SP)

NAMES = ["LOGMAG", "PHASE", "DELAY", "SMITH", "POLAR", "LINEAR", "SWR", "REAL", "IMAG", "R", "X",
         "Z", "ZPHASE", "G", "B", "Y", "Rp", "Xp", "Cs", "Ls", "Cp", "Lp", "Q", "Rser", "Xser",
         "Zser", "Rsh", "Xsh", "Zsh", "Qs21"]
FLASH, RAM, STOP = 0x08000000, 0x20000000, 0x0801FFF0
PROP_SWEEP_START, PROP_SWEEP_POINTS, PROP_PORT_Z = 4, 26, 172
TRACE_INFO_SIZE, TRACE_INFO_CALLBACK = 28, 24

elf, records = sys.argv[1], sys.argv[2]
arm = os.environ.get("ARM_GCC_BIN", os.path.expanduser(
    "~/.cache/toolchains/gcc-arm-none-eabi-8-2018-q4-major/bin"))

symbols = {}
for line in subprocess.run([f"{arm}/arm-none-eabi-nm", elf], capture_output=True, text=True,
                           check=True).stdout.splitlines():
    parts = line.split()
    if len(parts) == 3:
        symbols[parts[2]] = int(parts[0], 16)
with tempfile.TemporaryDirectory() as scratch:
    image_path = os.path.join(scratch, "image.bin")
    subprocess.run([f"{arm}/arm-none-eabi-objcopy", "-O", "binary", elf, image_path], check=True)
    image = open(image_path, "rb").read()

uc = Uc(UC_ARCH_ARM, UC_MODE_THUMB | UC_MODE_MCLASS)
uc.mem_map(FLASH, 0x20000)
uc.mem_map(RAM, 0x10000)
uc.mem_write(FLASH, image)

pending = collections.deque()
unexpected = []


def answer_math(uc, address, size, which):
    a, b = uc.reg_read(UC_ARM_REG_R0), uc.reg_read(UC_ARM_REG_R1)
    if not pending:
        unexpected.append(f"extra math call {which}")
        result = 0
    else:
        name, x, y, result = pending.popleft()
        same = name == which and a == x and (which != 2 or b == y)
        if not same and not (is_nan(a) and is_nan(x)):
            unexpected.append(f"math call {which}({word(a)}, {word(b)}) where the port "
                              f"called {name}({word(x)}, {word(y)})")
    uc.reg_write(UC_ARM_REG_R0, result)
    uc.reg_write(UC_ARM_REG_PC, uc.reg_read(UC_ARM_REG_LR))


def word(bits):
    return struct.unpack("<f", struct.pack("<I", bits))[0]


def is_nan(bits):
    return math.isnan(word(bits))


for which, name in enumerate(["vna_sqrtf", "vna_log10f_x_10", "vna_atan2f_deg"]):
    address = symbols[name] & ~1
    uc.hook_add(UC_HOOK_CODE, answer_math, which, address, address)


def call(address, *arguments):
    for register, value in zip((UC_ARM_REG_R0, UC_ARM_REG_R1, UC_ARM_REG_R2), arguments):
        uc.reg_write(register, value)
    uc.reg_write(UC_ARM_REG_SP, RAM + 0xFF00)
    uc.reg_write(UC_ARM_REG_LR, STOP | 1)
    uc.emu_start(address | 1, STOP, count=200000)
    if uc.reg_read(UC_ARM_REG_PC) != STOP:
        raise UcError(0)
    return uc.reg_read(UC_ARM_REG_R0)


props, measured = symbols["current_props"], symbols["measured"]
totals, differences, examples = collections.Counter(), collections.Counter(), {}
for line in open(records):
    fields = line.split()
    kind, channel, i, start, stop, points, port_z = map(int, fields[:7])
    samples = list(map(int, fields[7:13]))
    expected_by_port = int(fields[13])
    pending.clear()
    unexpected.clear()
    for entry in fields[14:]:
        pending.append(tuple(map(int, entry.split(":"))))
    uc.mem_write(props + PROP_SWEEP_START, struct.pack("<II", start, stop))
    uc.mem_write(props + PROP_SWEEP_POINTS, struct.pack("<H", points))
    uc.mem_write(props + PROP_PORT_Z, struct.pack("<I", port_z))
    row = measured + channel * 101 * 8
    for j, at in enumerate((i - 1, i, i + 1)):
        if 0 <= at < 101:
            uc.mem_write(row + at * 8, struct.pack("<II", samples[2 * j], samples[2 * j + 1]))
    call(symbols["set_frequencies"], start, stop, points)
    entry = symbols["trace_info_list"] + kind * TRACE_INFO_SIZE + TRACE_INFO_CALLBACK
    function = struct.unpack("<I", uc.mem_read(entry, 4))[0]
    image_value = call(function, i, row + i * 8)
    if pending:
        unexpected.append(f"{len(pending)} math calls of the port not made by the image")
    totals[kind] += 1
    same = image_value == expected_by_port or (is_nan(image_value) and is_nan(expected_by_port))
    if not same or unexpected:
        differences[kind] += 1
        examples.setdefault(kind, f"{NAMES[kind]} channel {channel} point {i} of {points}, "
                            f"sample ({word(samples[2])!r}, {word(samples[3])!r}), Z0 {word(port_z)}: "
                            f"image {word(image_value)!r}, port {word(expected_by_port)!r} "
                            f"{'; '.join(unexpected[:2])}")

print(f"{sum(totals.values())} values of {len(totals)} trace types; "
      f"{sum(differences.values())} differ")
for kind, count in sorted(differences.items()):
    print(f"  {NAMES[kind]}: {count} of {totals[kind]}; e.g. {examples[kind]}")
sys.exit(1 if differences else 0)
