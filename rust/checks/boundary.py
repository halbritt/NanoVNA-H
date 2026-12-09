"""Run the linked Rust HAL against STM32 peripheral register fixtures."""

import struct
import sys
from unicorn import UC_HOOK_CODE, UC_HOOK_MEM_READ, UC_HOOK_MEM_WRITE
from unicorn import arm_const as reg
from boot import FLASH, TIMER, run, elapse_sleep
from spi_model import RX, TX, SPI, SpiDma


class I2c:
    base = 0x40005400

    def __init__(self, uc, case, *, addresses=(0x60,)):
        self.addresses = {a << 1 for a in addresses}
        self.uc, self.case = uc, case
        self.phases, self.sent = [], bytearray()
        self.remaining = self.control = self.received = 0
        self.active = self.failing = False
        self.hooks = [
            uc.hook_add(
                UC_HOOK_MEM_WRITE, self.write, begin=self.base, end=self.base + 0x28
            ),
            uc.hook_add(
                UC_HOOK_MEM_READ,
                self.read,
                begin=self.base + 0x18,
                end=self.base + 0x24,
            ),
        ]

    def close(self):
        for hook in self.hooks:
            self.uc.hook_del(hook)

    def write(self, uc, access, addr, size, value, arg):
        off = addr - self.base
        if off == 4:
            if value & (1 << 14):  # STOP on failed transfer
                self.active = self.failing = False
                return
            count = (value >> 16) & 255
            self.control, self.remaining, self.active = value, count, True
            self.phases.append(
                (
                    bool(value & (1 << 13)),
                    bool(value & (1 << 10)),
                    count,
                    bool(value & (1 << 24)),
                    bool(value & (1 << 25)),
                )
            )
            assert value & 1023 in self.addresses
            self.failing = self.case in (6, 7) and len(self.phases) == 1
        elif off == 0x28:
            assert self.remaining > 0 and not self.failing
            self.sent.append(value & 255)
            self.remaining -= 1
        elif off == 0 and not value & 1:
            self.active = self.failing = False
        elif off == 0x1C and not self.remaining:
            self.active = False

    def read(self, uc, access, addr, size, value, arg):
        off = addr - self.base
        if off == 0x24:
            assert self.remaining and self.control & (1 << 10)
            uc.mem_write(addr, bytes([(self.received & 255) ^ 0xA5]))
            self.received += 1
            self.remaining -= 1
        if off == 0x18:
            if not self.active:
                flags = 0
            elif self.failing:
                flags = (1 << 15) | (16 if self.case == 6 else 0)
            elif self.remaining:
                flags = (1 << 15) | (4 if self.control & (1 << 10) else 2)
            elif self.control & (1 << 24):
                flags = (1 << 15) | 128
            elif self.control & (1 << 25):
                flags = 32
            else:
                flags = (1 << 15) | 64
            uc.mem_write(addr, struct.pack("<I", flags))


def check_flash_program(uc, syms, h4, word, write_word):
    # The last three halfwords stay within saved data on either layout.
    record = FLASH + (0x40000 if h4 else 0x20000) - 6
    keyr, sr, cr = 0x40022004, 0x4002200C, 0x40022010
    lock, pg = 1 << 7, 1
    keys, writes = [], []

    def key(uc, access, addr, size, value, arg):
        keys.append(value)
        if value == 0xCDEF89AB:
            assert keys[-2:] == [0x45670123, 0xCDEF89AB]
            write_word(cr, word(cr) & ~lock)

    def programmed(uc, access, addr, size, value, arg):
        assert size == 2 and word(cr) & (lock | pg) == pg
        writes.append((addr - record, value))

    uc.mem_write(record, struct.pack("<3H", 0, 0x5AA5, 0xFFFF))
    write_word(cr, lock)
    uc.hook_add(UC_HOOK_MEM_WRITE, key, begin=keyr, end=keyr)
    # Program completes immediately. Status flags are write-one-to-clear.
    uc.hook_add(UC_HOOK_MEM_READ, lambda *_: write_word(sr, 0), begin=sr, end=sr)
    uc.hook_add(UC_HOOK_MEM_WRITE, programmed, begin=FLASH, end=record + 5)
    write_word(syms["E5_COMMAND"], 11)
    uc.emu_start(uc.reg_read(reg.UC_ARM_REG_PC) | 1, FLASH, count=500_000)
    assert word(syms["E5_RESULT"]) == 1 and word(cr) & (lock | pg) == lock
    assert keys == [0x45670123, 0xCDEF89AB] * 2
    # The second request finds all three halfwords already equal.
    expected = [(4, 0x1234)] if h4 else [(0, 0), (4, 0x1234), (0, 0)]
    assert writes == expected, f"flash program stores {writes}, expected {expected}"
    assert uc.mem_read(record, 6) == struct.pack("<3H", 0, 0x5AA5, 0x1234)
    return writes


def execute(path, h4):
    uc, syms = run(path, h4)
    state = uc.context_save()
    ram = 0x20000000
    saved_ram = bytes(uc.mem_read(ram, 0xA000 if h4 else 0x4000))

    def word(addr):
        return int.from_bytes(uc.mem_read(addr, 4), "little")

    def write_word(addr, val):
        uc.mem_write(addr, struct.pack("<I", val & 0xFFFF_FFFF))

    # Raise a channel-4 audio half and both SPI DMA error flags together.
    # The MCU implements IFCR as write-one-to-clear; the audio vector may
    # acknowledge only its channel, leaving the SPI join to see the errors.
    dma = 0x40020000
    spi_errors = (1 << 7) | (1 << 11)
    flags = spi_errors | (4 << 12)
    irq = 14 if h4 else 11
    handler = word(FLASH + 4 * (16 + irq))
    writes = []

    def clear_dma(machine, access, address, size, bits, arg):
        writes.append(bits)
        write_word(dma, word(dma) & ~bits)

    clear_hook = uc.hook_add(UC_HOOK_MEM_WRITE, clear_dma, begin=dma + 4, end=dma + 4)
    write_word(dma, flags)
    write_word(dma + 0x48, 48)
    uc.reg_write(reg.UC_ARM_REG_CONTROL, 0)
    uc.reg_write(reg.UC_ARM_REG_XPSR, (1 << 24) | (16 + irq))
    uc.reg_write(reg.UC_ARM_REG_MSP, syms["__main_stack_end__"])
    uc.reg_write(reg.UC_ARM_REG_LR, FLASH | 1)
    uc.emu_start(handler, FLASH, count=6000)
    assert uc.reg_read(reg.UC_ARM_REG_PC) == FLASH and writes == [4 << 12]
    assert word(dma) == spi_errors
    uc.context_restore(state)
    uc.reg_write(reg.UC_ARM_REG_LR, FLASH | 1)
    uc.emu_start(syms["vna_spi_wait"] | 1, FLASH, count=6000)
    assert (
        uc.reg_read(reg.UC_ARM_REG_PC) == FLASH and uc.reg_read(reg.UC_ARM_REG_R0) == 2
    )
    assert not (word(dma) & spi_errors)
    uc.hook_del(clear_hook)
    uc.context_restore(state)
    uc.mem_write(ram, saved_ram)
    print(
        "Shared audio interrupt preserved both SPI DMA errors through the linked join"
    )

    if h4:
        rom = 0x1FFFD800
        rom_entry = rom + 0x100
        rom_stack = 0x20008000
        write_word(rom, rom_stack)
        write_word(rom + 4, rom_entry | 1)
        # Emulate a ROM vector, then stop at its first instruction.
        uc.reg_write(reg.UC_ARM_REG_LR, FLASH | 1)
        uc.emu_start(syms["vna_dfu"] | 1, rom_entry, count=80000)
        assert uc.reg_read(reg.UC_ARM_REG_PC) == rom_entry
        assert word(0xE000ED08) == rom and uc.reg_read(reg.UC_ARM_REG_CONTROL) == 0
        assert uc.reg_read(reg.UC_ARM_REG_MSP) == rom_stack, hex(
            uc.reg_read(reg.UC_ARM_REG_MSP)
        )
        assert uc.reg_read(reg.UC_ARM_REG_PRIMASK) == 0
        for address, mask in (
            (0x4002001C, 1),
            (0x40020030, 1),
            (0x40020044, 1),
            (0x4000381C, 1 << 10),
            (0x40013000, 1 << 6),
            (0x40005400, 1),
            (0x40013800, 1),
            (0x50000004, 0xFFFFFFFF),
            (0x50000104, 0xFFFFFFFF),
            (0x4000000C, 0xFFFFFFFF),
            (0x4000040C, 0xFFFFFFFF),
            (0x40010400, 0xFFFFFFFF),
        ):
            assert word(address) & mask == 0, hex(address)
        print(
            "H4 entered the emulated ROM with its vector stack and peripheral sources quiesced"
        )
        # DFU is terminal. Restart this virtual board for the independent bus cases.
        uc, syms = run(path, h4)
        state = uc.context_save()
        saved_ram = bytes(uc.mem_read(ram, 0xA000))

    def tick(*_):
        write_word(TIMER + 0x24, word(TIMER + 0x24) + 257)

    def resume(uc, pc, size, arg):
        elapse_sleep(uc)

    uc.hook_add(UC_HOOK_CODE, resume, begin=syms["chThdSleep"], end=syms["chThdSleep"])
    uc.hook_add(UC_HOOK_MEM_READ, tick, begin=TIMER + 0x24, end=TIMER + 0x24)
    uc.hook_add(
        UC_HOOK_MEM_WRITE,
        lambda uc, *args: uc.emu_stop(),
        begin=syms["E5_RESULT"],
        end=syms["E5_RESULT"],
    )
    for case in range(2, 11 if h4 else 10):
        uc.context_restore(state)
        uc.mem_write(ram, saved_ram)
        write_word(TIMER + 0x24, 0xFFFF_F000)
        write_word(syms["E5_COMMAND"], case)
        # Use fresh hardware state and remove each case's register observers.
        hooks = []
        phases = []
        is_spi = case <= 4 or case == 10
        if is_spi:
            wire = []
            tail = 0
            rx_pending = False
            latched_at = None
            cpu_sent = bytearray()

            def exchange(chip, data, read):
                nonlocal tail, rx_pending
                assert chip == "display"
                wire.append(data)
                if len(data) == 2048:
                    tail, rx_pending = 3, True
                return data.lower() if read else b"\xff" * len(data)

            dma = SpiDma(uc, exchange)
            dma.hold = case == 3

            def status(uc, access, addr, size, value, arg):
                nonlocal tail
                write_word(
                    addr,
                    2 | (128 if tail else 0) | (1 if rx_pending and not tail else 0),
                )
                if tail:
                    tail -= 1

            def drain(*args):
                nonlocal rx_pending
                rx_pending = False

            def cpu_byte(uc, access, addr, size, value, arg):
                nonlocal rx_pending
                cpu_sent.append(value)
                rx_pending = True

            def phase(uc, access, addr, size, value, arg):
                nonlocal latched_at
                phases.append(value)
                if case in (3, 4) and value == 2:
                    latched_at = word(TIMER + 0x24)
                if value == 4:
                    assert word(TIMER + 0x24) == latched_at
                    dma.hold = False
                if value == 1 and case == 10:
                    assert cpu_sent == b"CC" and dma.pending
                    n, source = dma.submissions[-1][:2]
                    assert n == 1 and 0x20000000 <= source < 0x2000A000
                elif value == 1 and case != 4:
                    assert dma.selected == {"display"} and dma.pending
                    assert dma.submissions[-1][:2] == (2048, syms["spi_buffer"])
                    assert uc.mem_read(syms["spi_buffer"] + 2048 + 7, 1) == b"\x5a"
                else:
                    assert (
                        not tail
                        and not rx_pending
                        and not word(TX) & 1
                        and not word(RX) & 1
                    )

            hooks.extend(
                [
                    uc.hook_add(UC_HOOK_MEM_READ, status, begin=SPI + 8, end=SPI + 8),
                    uc.hook_add(UC_HOOK_MEM_READ, drain, begin=SPI + 12, end=SPI + 12),
                    uc.hook_add(
                        UC_HOOK_MEM_WRITE, cpu_byte, begin=SPI + 12, end=SPI + 12
                    ),
                    uc.hook_add(
                        UC_HOOK_MEM_WRITE,
                        phase,
                        begin=syms["PROBE_PHASE"],
                        end=syms["PROBE_PHASE"],
                    ),
                ]
            )
        elif case <= 7:
            i2c = I2c(uc, case)
        uc.emu_start(uc.reg_read(reg.UC_ARM_REG_PC) | 1, FLASH, count=500_000)
        assert word(syms["E5_RESULT"]) == 1, (
            case,
            phases,
            hex(word(TIMER + 0x24)),
            hex(uc.reg_read(reg.UC_ARM_REG_PC)),
        )
        if is_spi:
            assert not dma.selected and not (word(RX) | word(TX)) & 1
            if case == 2:
                assert phases == [1, 2, 3] and wire == [
                    b"\xa5" * 2048,
                    b"\x12\x34" * 3,
                    b"ABC",
                ]
            if case == 3:
                assert (
                    phases == [1, 2, 4]
                    and len(dma.submissions) == 2
                    and wire == [b"OK"]
                )
            if case == 4:
                assert (
                    phases == [1, 2, 4]
                    and len(dma.submissions) == 1
                    and wire == [b"OK"]
                )
            if case == 10:
                assert phases == [1, 2] and cpu_sent == b"CC" and wire == [b"M"]
            dma.close()
        elif case == 5:
            assert i2c.phases == [
                (True, False, 255, True, False),
                (False, False, 1, False, False),
                (True, True, 255, True, False),
                (False, True, 2, False, True),
            ]
            assert i2c.sent == bytes(range(256)) and i2c.received == 257
        elif case <= 7:
            assert len(i2c.phases) == 2 and i2c.sent == b"U"
        elif case == 9:
            assert word(0x40007408) == 0xABC and word(0x40007414) == 0x123
        if 5 <= case <= 7:
            i2c.close()
        for hook in hooks:
            uc.hook_del(hook)
    uc.context_restore(state)
    uc.mem_write(ram, saved_ram)
    writes = check_flash_program(uc, syms, h4, word, write_word)
    print(f"{path.split('/')[-1]}: flash program stores (offset, value) {writes}")
    print(
        f"{path.split('/')[-1]}: scoped DMA/last wire bit/RX, timeout and latch, empty callback, RGB565 fill, repeated START, I2C reload and recovery, non-consuming input and overflow passed"
    )


if __name__ == "__main__":
    execute(sys.argv[1], False)
    execute(sys.argv[2], True)
