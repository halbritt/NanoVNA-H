"""Execute linked F072 EABI arithmetic on common input words and measure software stack."""

import random
import sys
from unicorn import Uc, UC_ARCH_ARM, UC_MODE_MCLASS, UC_MODE_THUMB, UC_HOOK_CODE
from unicorn import arm_const as arm
from boot import FLASH, RAM, load_image, symbols


class Target:
    def __init__(self, path):
        self.uc = Uc(UC_ARCH_ARM, UC_MODE_MCLASS | UC_MODE_THUMB)
        self.uc.ctl_set_cpu_model(arm.UC_CPU_ARM_CORTEX_M0)
        self.uc.mem_map(FLASH, 0x40000)
        self.uc.mem_map(RAM, 0x4000)
        load_image(self.uc, path)
        self.syms = symbols(path)
        self.top = RAM + 0x3000
        self.low = self.top

        def observe(uc, addr, size, data):
            self.low = min(self.low, uc.reg_read(arm.UC_ARM_REG_SP))

        self.uc.hook_add(UC_HOOK_CODE, observe)

    def call(self, name, words):
        regs = (
            arm.UC_ARM_REG_R0,
            arm.UC_ARM_REG_R1,
            arm.UC_ARM_REG_R2,
            arm.UC_ARM_REG_R3,
        )
        uc = self.uc
        uc.reg_write(arm.UC_ARM_REG_XPSR, 0x01000000)
        uc.reg_write(arm.UC_ARM_REG_SP, self.top)
        uc.reg_write(arm.UC_ARM_REG_LR, FLASH | 1)
        for r, w in zip(regs, words):
            uc.reg_write(r, w)
        self.low = self.top
        uc.emu_start(self.syms["__aeabi_" + name] | 1, FLASH, count=16384)
        assert uc.reg_read(arm.UC_ARM_REG_PC) == FLASH, name
        return tuple(uc.reg_read(r) for r in regs), self.top - self.low


def run(refpath, gccpath, builtinpath):
    targets = [Target(path) for path in (refpath, gccpath, builtinpath)]
    finite = [
        0,
        0x80000000,
        1,
        0x80000001,
        0x007FFFFF,
        0x00800000,
        0x3F800000,
        0xBF800000,
        0x3F000001,
        0x7F7FFFFF,
        0xFF7FFFFF,
    ]
    rng = random.Random(0xE1)
    pairs = [(a, b) for a in finite for b in finite] + [
        (rng.randrange(0x7F800000), rng.randrange(0x7F800000)) for _ in range(80)
    ]
    for op in (
        "fadd",
        "fsub",
        "fmul",
        "fdiv",
        "fcmpeq",
        "fcmplt",
        "f2d",
        "d2f",
        "i2f",
        "ui2f",
        "f2iz",
        "f2uiz",
        "idivmod",
        "uidivmod",
        "lmul",
        "uldivmod",
        "lasr",
    ):
        maxima = [0, 0, 0]
        count = 0
        n = (
            2
            if op in ("f2d", "idivmod", "uidivmod", "lmul", "lasr")
            else 4
            if op == "uldivmod"
            else 1
        )
        for a, b in pairs:
            words = (a, b, (a >> 3) | 1, 0)
            if op == "fdiv" and b & 0x7FFFFFFF == 0:
                continue
            if op in ("idivmod", "uidivmod") and b == 0:
                continue
            if op in ("f2iz", "f2uiz") and (a & 0x7FFFFFFF) >= 0x4F000000:
                continue
            if op == "f2uiz" and a & 0x80000000:
                continue
            if op == "lasr":
                words = (a, b, a % 64, 0)
            if op == "d2f" and (b & 0x7FF00000) == 0x7FF00000:
                continue
            outputs = []
            for i, target in enumerate(targets):
                v, depth = target.call(op, words)
                maxima[i] = max(maxima[i], depth)
                outputs.append(v[:n])
            assert outputs[0] == outputs[1] == outputs[2], (op, words, outputs)
            count += 1
        print(
            f"{op:9} {count:4} comparisons; stack C/GNU/builtins {maxima[0]}/{maxima[1]}/{maxima[2]} B"
        )


if __name__ == "__main__":
    run(*sys.argv[1:])
