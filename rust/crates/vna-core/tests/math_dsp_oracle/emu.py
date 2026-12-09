"""Call individual functions of a linked Thumb ELF under Unicorn.

Floats cross this interface as IEEE-754 bit patterns (int), so soft-float and
hard-float images are driven the same way: `call` places float arguments in
core registers for the M0 image and in s-registers for the M4F image.
"""

import struct
import subprocess
from pathlib import Path

from unicorn import UC_ARCH_ARM, UC_HOOK_CODE, UC_MODE_MCLASS, UC_MODE_THUMB, Uc
from unicorn import arm_const as arm

FLASH, FLASH_SIZE = 0x08000000, 0x80000
RAM, RAM_SIZE = 0x20000000, 0x20000
STOP = FLASH + FLASH_SIZE - 0x100
# Scratch for arguments and results, below the stack and above every image's BSS.
SCRATCH = RAM + 0x10000
STACK_TOP = RAM + RAM_SIZE

CORE_REGS = (arm.UC_ARM_REG_R0, arm.UC_ARM_REG_R1, arm.UC_ARM_REG_R2, arm.UC_ARM_REG_R3)


def symbols(elf, nm):
    """name -> (address, size) from `nm -S`."""
    table = {}
    for line in subprocess.check_output([nm, "-S", str(elf)], text=True).splitlines():
        row = line.split()
        if len(row) == 4:
            table[row[3]] = (int(row[0], 16), int(row[1], 16))
        elif len(row) == 3:
            table[row[2]] = (int(row[0], 16), 0)
    return table


def load_segments(elf):
    """(physical address, bytes) for every PT_LOAD program header of an ELF32-LE file."""
    data = Path(elf).read_bytes()
    assert data[:4] == b"\x7fELF" and data[4] == 1 and data[5] == 1, elf
    phoff, = struct.unpack_from("<I", data, 28)
    phentsize, phnum = struct.unpack_from("<HH", data, 42)
    for index in range(phnum):
        kind, offset, _vaddr, paddr, filesz = struct.unpack_from("<IIIII", data, phoff + index * phentsize)
        if kind == 1 and filesz:
            yield paddr, data[offset:offset + filesz]


class Image:
    def __init__(self, elf, core, nm):
        """core is "m0" (STM32F072) or "m4f" (STM32F303)."""
        assert core in ("m0", "m4f")
        self.hard_float = core == "m4f"
        self.symbols = symbols(elf, nm)
        uc = Uc(UC_ARCH_ARM, UC_MODE_THUMB | UC_MODE_MCLASS)
        uc.ctl_set_cpu_model(arm.UC_CPU_ARM_CORTEX_M4 if self.hard_float else arm.UC_CPU_ARM_CORTEX_M0)
        uc.mem_map(FLASH, FLASH_SIZE)
        uc.mem_map(RAM, RAM_SIZE)
        for address, blob in load_segments(elf):
            uc.mem_write(address, blob)
        if self.hard_float:
            uc.reg_write(arm.UC_ARM_REG_C1_C0_2, uc.reg_read(arm.UC_ARM_REG_C1_C0_2) | (0xF << 20))
            uc.reg_write(arm.UC_ARM_REG_FPEXC, 1 << 30)
        self.uc = uc

    def addr(self, name):
        return self.symbols[name][0]

    def write(self, address, blob):
        self.uc.mem_write(address, bytes(blob))

    def read(self, address, length):
        return bytes(self.uc.mem_read(address, length))

    def words(self, address, count):
        return list(struct.unpack("<%dI" % count, self.read(address, 4 * count)))

    def put_words(self, address, values):
        self.write(address, struct.pack("<%dI" % len(values), *[v & 0xFFFFFFFF for v in values]))

    def call(self, name, ints=(), floats=(), count=0):
        """Call `name`. Returns r0; use `fcall` for a float return value."""
        uc = self.uc
        if self.hard_float:
            for i, bits in enumerate(floats):
                uc.reg_write(arm.UC_ARM_REG_S0 + i, bits)
            core_args = tuple(ints)
        else:
            core_args = tuple(floats) + tuple(ints)
        assert len(core_args) <= 4
        for reg, value in zip(CORE_REGS, core_args):
            uc.reg_write(reg, value & 0xFFFFFFFF)
        uc.reg_write(arm.UC_ARM_REG_SP, STACK_TOP)
        uc.reg_write(arm.UC_ARM_REG_LR, STOP | 1)
        uc.emu_start(self.addr(name) | 1, STOP, count=count)
        pc = uc.reg_read(arm.UC_ARM_REG_PC)
        assert pc == STOP, f"{name} did not return (pc={pc:#x})"
        assert uc.reg_read(arm.UC_ARM_REG_SP) == STACK_TOP, f"{name} unbalanced stack"
        return uc.reg_read(arm.UC_ARM_REG_R0)

    def fcall(self, name, floats=(), ints=()):
        """Call a function that returns a float; returns its bit pattern."""
        r0 = self.call(name, ints=ints, floats=floats)
        return self.uc.reg_read(arm.UC_ARM_REG_S0) if self.hard_float else r0

    def trace(self, name, ints=(), floats=()):
        """Executed instruction addresses (in order) for one call."""
        executed = []
        hook = self.uc.hook_add(UC_HOOK_CODE, lambda _u, pc, _size, _d: executed.append(pc))
        self.uc.ctl_flush_tb()
        try:
            self.call(name, ints=ints, floats=floats)
        finally:
            self.uc.hook_del(hook)
            self.uc.ctl_flush_tb()
        return executed
