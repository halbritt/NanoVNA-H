"""Run the linked reset handler and one TIM2 wake against scripted register responses."""
import os
from pathlib import Path
import struct
import subprocess
import tempfile
import sys

from unicorn import Uc, UC_ARCH_ARM, UC_MODE_THUMB, UC_MODE_MCLASS, UC_HOOK_CODE, UC_HOOK_MEM_READ
from unicorn.arm_const import (
    UC_ARM_REG_LR, UC_ARM_REG_SP, UC_ARM_REG_XPSR, UC_CPU_ARM_CORTEX_M0, UC_CPU_ARM_CORTEX_M4,
)

FLASH = 0x08000000
RAM = 0x20000000
TIM2 = 0x40000000
RCC = 0x40021000


def run(path, cpu, stack, irq, cfgr, cfgr2, cfgr3, latency, prescaler):
    machine = Uc(UC_ARCH_ARM, UC_MODE_THUMB | UC_MODE_MCLASS)
    machine.ctl_set_cpu_model(cpu)
    for base, size in ((FLASH, 256 * 1024), (RAM, 40 * 1024), (TIM2, 4096),
                       (RCC, 8192), (0xe000e000, 4096)):
        machine.mem_map(base, size)
    machine.mem_write(RAM, b'\xa5' * (40 * 1024))
    tools = Path(os.environ.get('ARM_GCC_BIN', Path.home() / '.cache/toolchains/gcc-arm-none-eabi-8-2018-q4-major/bin'))
    symbols = subprocess.check_output([tools / 'arm-none-eabi-nm', '-P', path], text=True)
    heartbeat, = [int(line.split()[2], 16) for line in symbols.splitlines() if line.startswith('BOOT_HEARTBEAT ')]
    with tempfile.TemporaryDirectory(dir=Path(path).parent) as scratch:
        image = Path(scratch) / 'app.bin'
        subprocess.run([tools / 'arm-none-eabi-objcopy', '-O', 'binary', path, image], check=True)
        machine.mem_write(FLASH, image.read_bytes())

    def read(address):
        return int.from_bytes(machine.mem_read(address, 4), 'little')

    def write(address, value):
        machine.mem_write(address, struct.pack('<I', value))

    def clocks(uc, access, address, size, value, user_data):
        v = read(address)
        if address == RCC:
            # HSIRDY, HSERDY and PLLRDY follow their respective enables.
            enables = 1 | (1 << 16) | (1 << 24)
            write(address, (v & ~(enables << 1)) | ((v & enables) << 1))
        elif address == RCC + 4:
            write(address, (v & ~12) | ((v & 3) << 2))
        elif address == RCC + 0x34:
            write(address, v | ((v & (1 << 16)) << 1))

    sleep_pc = []

    def observe_wfe(uc, address, size, user_data):
        if bytes(uc.mem_read(address, 2)) == b'\x20\xbf':
            sleep_pc.append(address)
            uc.emu_stop()

    machine.hook_add(UC_HOOK_MEM_READ, clocks, begin=RCC, end=RCC + 0x34)
    machine.hook_add(UC_HOOK_CODE, observe_wfe)
    assert read(FLASH) == RAM + stack
    machine.reg_write(UC_ARM_REG_SP, read(FLASH))
    machine.reg_write(UC_ARM_REG_XPSR, 1 << 24)
    machine.emu_start(read(FLASH + 4), FLASH, count=100_000)
    assert len(sleep_pc) == 1, 'reset did not reach scheduler WFE'
    assert (read(RCC + 4), read(RCC + 0x2c), read(RCC + 0x30)) == (cfgr, cfgr2, cfgr3)
    assert read(0x40022000) == latency
    assert read(TIM2 + 0x28) == prescaler and read(TIM2 + 0x34) == 1000
    assert read(heartbeat) == 0

    # Call the linked vector with saved thread registers. Peripheral timing and
    # hardware exception entry/return are outside this reset/scheduler smoke test.
    thread = machine.context_save()
    write(TIM2 + 0x24, 1000)
    machine.reg_write(UC_ARM_REG_LR, FLASH | 1)
    machine.emu_start(read(FLASH + 4 * (16 + irq)), FLASH, count=20_000)
    machine.context_restore(thread)
    machine.emu_start((sleep_pc[0] + 2) | 1, FLASH, count=20_000)
    assert len(sleep_pc) == 2 and read(heartbeat) == 1
    print(f'{path}: reset, C clock tree, 1 MHz timer, scheduler and first 1000 us pulse passed')


if __name__ == '__main__':
    # Register values and timer clocks are independent of Rust: pinned baseline
    # H.elf/H4.elf stm32_clock_init and the documented TIM2 APB multipliers.
    run(sys.argv[1], UC_CPU_ARM_CORTEX_M0, 2048, 15, 0x0728000a, 0, 0x10, 0x11, 47)
    run(sys.argv[2], UC_CPU_ARM_CORTEX_M4, 4096, 28, 0x071d040a, 0x2110, 0x30, 0x12, 71)
