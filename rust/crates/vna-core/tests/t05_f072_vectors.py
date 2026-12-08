#!/usr/bin/env python3
"""Extract t05_f072_vectors.inc from the linked cb6427c9 F072 H.elf.

Build the pinned H.elf as in docs/rust-port/BASELINE.md, then run with
Unicorn 2.1.4:

    python3 rust/crates/vna-core/tests/t05_f072_vectors.py /path/to/H.elf

The script prints Rust fixture declarations. It uses the ELF symbol table
and loads the verified flash image extracted from that ELF. Every expected
word comes from the emulated C code.
"""

import argparse
import hashlib
from pathlib import Path
import struct
import subprocess
from tempfile import TemporaryDirectory

from unicorn import Uc, UC_ARCH_ARM, UC_MODE_MCLASS, UC_MODE_THUMB
from unicorn import arm_const as arm


FLASH = 0x08000000
RAM = 0x20000000
RAM_END = RAM + 0x4000
RETURN_PC = FLASH + 0x3FF00
FIRMWARE_HASH = "87858bc2ef8eb3e6d0f6618e4d4baaa6a2cf094024c75bd107204ce4a09c52ca"
POINTS = 101
TERMS_OFFSET = 208
ROW_BYTES = POINTS * 8
START, STOP, ACTIVE_POINTS, HARMONIC = 10_000, 30_657, 21, 20_200


class Firmware:
    def __init__(self, elf, arm_bin):
        rows = subprocess.check_output([arm_bin / "arm-none-eabi-nm", elf], text=True)
        self.symbols = {
            name: int(address, 16)
            for line in rows.splitlines()
            if len(fields := line.split()) == 3
            for address, _, name in [fields]
        }
        with TemporaryDirectory(prefix="t05-vectors-", dir=elf.parent) as scratch:
            binary = Path(scratch) / "H.bin"
            subprocess.run(
                [arm_bin / "arm-none-eabi-objcopy", "-O", "binary", elf, binary],
                check=True,
            )
            flash = binary.read_bytes()
        if hashlib.sha256(flash).hexdigest() != FIRMWARE_HASH:
            raise ValueError("H.elf flash does not match the pinned F072 build")
        self.cpu = Uc(UC_ARCH_ARM, UC_MODE_THUMB | UC_MODE_MCLASS)
        self.cpu.ctl_set_cpu_model(arm.UC_CPU_ARM_CORTEX_M0)
        self.cpu.mem_map(FLASH, 0x40000)
        self.cpu.mem_map(RAM, RAM_END - RAM)
        self.cpu.mem_write(FLASH, flash)
        self.props = self.symbols["current_props"]

        # The baseline's active_band points at a band descriptor whose first
        # field points at the harmonic configuration.
        band_config = RAM + 0x250
        band = band_config + 24
        self.cpu.mem_write(band_config, struct.pack("<I", HARMONIC) + bytes(20))
        self.cpu.mem_write(band, struct.pack("<IB", band_config, 2))
        self.cpu.mem_write(self.symbols["active_band"], struct.pack("<I", band))
        assert self.call("si5351_get_harmonic_lvl", HARMONIC) == 0
        assert self.call("si5351_get_harmonic_lvl", HARMONIC + 1) == 1

    def call(self, name, *args):
        self.cpu.reg_write(arm.UC_ARM_REG_SP, RAM_END)
        self.cpu.reg_write(arm.UC_ARM_REG_LR, RETURN_PC | 1)
        registers = [arm.UC_ARM_REG_R0, arm.UC_ARM_REG_R1, arm.UC_ARM_REG_R2]
        for register, value in zip(registers, args):
            self.cpu.reg_write(register, value)
        self.cpu.emu_start(self.symbols[name] | 1, RETURN_PC, count=1_000_000)
        assert self.cpu.reg_read(arm.UC_ARM_REG_PC) == RETURN_PC
        assert self.cpu.reg_read(arm.UC_ARM_REG_SP) == RAM_END
        return self.cpu.reg_read(arm.UC_ARM_REG_R0)

    def set_properties(self, status):
        # Offsets audited against the C layout on F072. Cal points/status
        # are the adjacent halfwords at 34/36.
        self.cpu.mem_write(self.props, bytes(4252))
        self.cpu.mem_write(self.props + 4, struct.pack("<4I", START, STOP, START, STOP))
        self.cpu.mem_write(self.props + 26, struct.pack("<H", ACTIVE_POINTS))
        self.cpu.mem_write(self.props + 34, struct.pack("<2H", ACTIVE_POINTS, status))

    def fill_row(self, row, data):
        assert len(data) == ROW_BYTES
        self.cpu.mem_write(self.props + TERMS_OFFSET + ROW_BYTES * row, data)

    def solve(self, status, standards):
        self.set_properties(status)
        for row, value in enumerate(standards):
            if status & (1 << row):
                self.fill_row(row, value * POINTS)
        self.call("cal_done")
        return b"".join(
            self.cpu.mem_read(self.props + TERMS_OFFSET + ROW_BYTES * row, 8)
            for row in range(5)
        )

    def crossing(self):
        # Valid solved terms, deliberately curved over a calibration grid,
        # so choosing the other band changes the extrapolated answer.
        self.set_properties(0x1F1)
        for row in range(5):
            samples = (
                struct.pack("<2f", (13 * row + i * i - 11) / 1024,
                            (7 * row - 3 * i * i) / 2048)
                for i in range(POINTS)
            )
            self.fill_row(row, b"".join(samples))
        output = RAM + 0x100
        for frequency in (20_050, 20_201):
            self.call("cal_interpolate", 0xFFFFFFFF, frequency, output)
            yield self.cpu.mem_read(output, 40)

    def correct(self, terms, samples, enhanced):
        # sweep has inlined apply_CH0 and apply_CH1. At their entry SP+56
        # contains four sample words, followed by the ten error-term words.
        # r8 holds the address of current_props.
        stack = RAM_END - 0x100
        self.cpu.mem_write(stack + 56, samples + terms)
        self.cpu.mem_write(self.props + 36, struct.pack("<H", enhanced << 10))
        self.cpu.reg_write(arm.UC_ARM_REG_SP, stack)
        self.cpu.reg_write(arm.UC_ARM_REG_R8, self.props)
        for start, stop in [(0x08006B62, 0x08006C30), (0x08006CC0, 0x08006DAE)]:
            self.cpu.emu_start(start | 1, stop, count=10_000)
            assert self.cpu.reg_read(arm.UC_ARM_REG_PC) == stop
        return self.cpu.mem_read(stack + 56, 16)


def emit(name, raw):
    rows = list(struct.iter_unpack("<2I", raw))
    print(f"\nconst {name}: [[u32; 2]; {len(rows)}] = [")
    for real, imag in rows:
        print(f"    [0x{real >> 16:04x}_{real & 0xffff:04x}, "
              f"0x{imag >> 16:04x}_{imag & 0xffff:04x}],")
    print("];")


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("elf", type=Path)
    parser.add_argument(
        "--arm-bin",
        type=Path,
        default=Path.home() / ".cache/toolchains/gcc-arm-none-eabi-8-2018-q4-major/bin",
    )
    args = parser.parse_args()
    firmware = Firmware(args.elf.resolve(), args.arm_bin)
    standards = [
        struct.pack("<2f", *pair)
        for pair in [(0.018, -0.003), (0.882, 0.09), (-0.835, -0.137),
                     (0.943, 0.114), (-0.017, 0.006)]
    ]
    samples = struct.pack("<4f", 0.31, -0.239, 0.636, 0.018)
    terms = firmware.solve(0x1F, standards)
    print("// Generated by t05_f072_vectors.py from the pinned F072 H.elf.")
    emit("F072_STANDARDS", b"".join(standards))
    emit("F072_TERMS", terms)
    emit("F072_MEASURED", samples)
    emit("F072_ENHANCED", firmware.correct(terms, samples, 1))
    emit("F072_UNENHANCED", firmware.correct(terms, samples, 0))
    # Load is present to exercise complex subtraction. With Open and no
    # Short, C takes the open_only branch when solving reflection tracking.
    emit("F072_OPEN_ONLY", firmware.solve(0x03, standards))
    for name, values in zip(("F072_BELOW_HARMONIC", "F072_ABOVE_HARMONIC"), firmware.crossing()):
        emit(name, values)


if __name__ == "__main__":
    main()
