"""Run the linked Rust HAL against STM32 SPI/DMA and I²C register fixtures."""

import struct
import sys
from unicorn import UC_HOOK_CODE, UC_HOOK_MEM_READ, UC_HOOK_MEM_WRITE
from unicorn import arm_const as reg
from boot import FLASH, TIMER, run, elapse_sleep
from spi_model import RX, TX, SPI, SpiDma


class I2c:
    base = 0x40005400

    def __init__(self, uc, case):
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
            assert (value & 1023) == 0xC0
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


def execute(path, h4):
    uc, syms = run(path, h4)
    state = uc.context_save()
    ram = 0x20000000
    saved_ram = bytes(uc.mem_read(ram, 0xA000 if h4 else 0x4000))

    def word(addr):
        return int.from_bytes(uc.mem_read(addr, 4), "little")

    def write_word(addr, val):
        uc.mem_write(addr, struct.pack("<I", val & 0xFFFF_FFFF))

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
    print(
        f"{path.split('/')[-1]}: scoped DMA/last wire bit/RX, timeout and latch, empty callback, RGB565 fill, repeated START, I2C reload and recovery, non-consuming input and overflow passed"
    )


if __name__ == "__main__":
    execute(sys.argv[1], False)
    execute(sys.argv[2], True)
