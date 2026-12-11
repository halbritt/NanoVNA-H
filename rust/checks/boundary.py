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


# --- Embassy H4 re-point (M4): probe ELF built with size-probe ---
# Same E5_COMMAND/E5_RESULT shape as the retained cases above, run
# on the Embassy probe image (src/probe.rs) from its reset vector
# through boot.embassy_machine. SPI cases reuse spi_model.SpiDma
# and the retained status/phase observers; ADC gets the small
# register model below. Cases 2-4/8/10 keep their retained
# meanings, 9 is DAC CH2 only (the Embassy port has no CH1 user),
# and 12-16 are the M4 analog additions. Everything else is
# printed NOT-RUN by name at the end, never silently skipped.


class AdcModel:
    """ADC1/ADC2 readiness + scripted DR values for the probe ELF."""

    bases = (0x50000000, 0x50000100)

    def __init__(self, uc, wr):
        self.script = []
        self.reads = 0
        self.isr_seed = 0
        self.hooks = []
        for base in self.bases:
            self.hooks += [
                uc.hook_add(
                    UC_HOOK_MEM_READ, self._isr, begin=base, end=base
                ),
                uc.hook_add(
                    UC_HOOK_MEM_READ, self._cr, begin=base + 8, end=base + 8
                ),
                uc.hook_add(
                    UC_HOOK_MEM_READ, self._dr, begin=base + 0x40, end=base + 0x40
                ),
            ]
        self._wr = wr

    def _isr(self, uc, access, addr, size, value, arg):
        # ADRDY | EOC always ready; isr_seed carries AWD1 for the
        # direct handler call.
        self._wr(addr, self.isr_seed | 1 | (1 << 2))

    def _cr(self, uc, access, addr, size, value, arg):
        v = int.from_bytes(uc.mem_read(addr, 4), "little")
        self._wr(addr, v & ~(1 << 31) & ~(1 << 4))  # ADCAL, ADSTP done

    def _dr(self, uc, access, addr, size, value, arg):
        self.reads += 1
        v = self.script.pop(0) if self.script else 0
        self._wr(addr, v)


def embassy_boundary(path):
    from boot import embassy_machine, embassy_run_to

    uc, syms, state, rd, wr = embassy_machine(path)
    done = []
    adc = AdcModel(uc, wr)
    # EXTI PR is write-one-to-clear; SWIER raises pending bits. A
    # shadow holds the true value because a write hook runs before
    # the CPU write lands and would otherwise be overwritten by it;
    # the read hook restores the shadow for every CPU read.
    exti_pr, exti_swier = 0x40010414, 0x40010410
    pr_shadow = {"v": 0}
    uc.hook_add(
        UC_HOOK_MEM_READ,
        lambda u, a, addr, s, v, x: wr(exti_pr, pr_shadow["v"]),
        begin=exti_pr,
        end=exti_pr,
    )
    uc.hook_add(
        UC_HOOK_MEM_WRITE,
        lambda u, a, addr, s, v, x: pr_shadow.__setitem__(
            "v", pr_shadow["v"] & ~v
        ),
        begin=exti_pr,
        end=exti_pr,
    )
    uc.hook_add(
        UC_HOOK_MEM_WRITE,
        lambda u, a, addr, s, v, x: pr_shadow.__setitem__(
            "v", pr_shadow["v"] | v
        ),
        begin=exti_swier,
        end=exti_swier,
    )
    ifcr_writes, rstr_writes = [], []
    uc.hook_add(
        UC_HOOK_MEM_WRITE,
        lambda u, a, addr, s, v, x: ifcr_writes.append(v),
        begin=0x40020004,
        end=0x40020004,
    )
    uc.hook_add(
        UC_HOOK_MEM_WRITE,
        lambda u, a, addr, s, v, x: rstr_writes.append(v),
        begin=0x4002100C,
        end=0x4002100C,
    )
    embassy_run_to(uc, syms, state, "vna_embassy_probe_ready")
    # Step over the marker (a compiler fence only) so its stop hook
    # does not refire on every case resume.
    uc.reg_write(reg.UC_ARM_REG_PC, uc.reg_read(reg.UC_ARM_REG_LR))
    done.append("probe boot: reset -> platform -> M4 drivers constructed")

    # NVIC readback at rest: CH2/3 masked by the M1 sequence (ICER
    # writes recorded by boot.embassy_machine), CH4 at P3 0x30.
    masked = 0
    for a, v in state["icer"]:
        if a == 0xE000E180:
            masked |= v
    assert masked & (1 << 12) and masked & (1 << 13), "DMA CH2/3 not masked"
    assert uc.mem_read(0xE000E400 + 14, 1)[0] == 0x30, "DMA CH4 priority != 0x30"
    assert rd(0x4002001C) & 0b1110 == 0 and rd(0x40020030) & 0b1110 == 0, (
        "SPI DMA interrupt sources enabled at rest"
    )
    done.append("NVIC at rest: CH2/3 masked, sources off, CH4 priority byte 0x30")

    saved = uc.context_save()
    regions = [(0x20000000, 0xA000), (TIMER, 0x30000), (0x48000000, 0x800),
               (0x50000000, 0x400), (0x10000000, 0x2000)]
    snapshot = [(base, bytes(uc.mem_read(base, size))) for base, size in regions]

    saved_pr = pr_shadow["v"]

    def restore():
        uc.context_restore(saved)
        for base, data in snapshot:
            uc.mem_write(base, data)
        pr_shadow["v"] = saved_pr

    uc.hook_add(
        UC_HOOK_MEM_READ,
        lambda u, a, addr, s, v, x: wr(addr, (rd(addr) + 257) & 0xFFFF_FFFF),
        begin=TIMER + 0x24,
        end=TIMER + 0x24,
    )
    uc.hook_add(
        UC_HOOK_MEM_WRITE,
        lambda u, *a: u.emu_stop(),
        begin=syms["E5_RESULT"],
        end=syms["E5_RESULT"],
    )

    def run_case(case):
        wr(TIMER + 0x24, 0xFFFF_F000)
        wr(syms["E5_RESULT"], 0)
        wr(syms["E5_COMMAND"], case)
        uc.emu_start(uc.reg_read(reg.UC_ARM_REG_PC) | 1, FLASH, count=2_000_000)
        assert rd(syms["E5_RESULT"]) == 1, (
            case,
            hex(uc.reg_read(reg.UC_ARM_REG_PC)),
        )

    def spi_case(case):
        restore()
        ifcr_writes.clear()
        rstr_writes.clear()
        wire, phases, cpu_sent = [], [], bytearray()
        box = {"tail": 0, "rx_pending": False, "latched_at": None}

        def exchange(chip, data, read):
            assert chip == "display", chip
            wire.append(data)
            if len(data) == 2048:
                box["tail"], box["rx_pending"] = 3, True
            return data.lower() if read else b"\xff" * len(data)

        dma = SpiDma(uc, exchange)
        dma.hold = case == 3
        # Seed CH4 (audio, L6) flags: SPI must never clear them.
        wr(0x40020000, rd(0x40020000) | 0xF000)

        def status(u, access, addr, size, value, arg):
            wr(addr, 2 | (128 if box["tail"] else 0)
               | (1 if box["rx_pending"] and not box["tail"] else 0))
            if box["tail"]:
                box["tail"] -= 1

        def phase(u, access, addr, size, value, arg):
            phases.append(value)
            if case in (3, 4) and value == 2:
                box["latched_at"] = rd(TIMER + 0x24)
            if value == 4:
                assert rd(TIMER + 0x24) == box["latched_at"], "faulted op waited"
                dma.hold = False
            if value == 1 and case == 10:
                assert cpu_sent == b"CC" and dma.pending
                n, source = dma.submissions[-1][:2]
                assert n == 1 and 0x20000000 <= source < 0x2000A000, (
                    "CCM tail not bounced through SRAM"
                )
                assert source == syms["vna_spi_ccm_tail"]
            elif value == 1 and case != 4:
                assert dma.selected == {"display"} and dma.pending
                assert dma.submissions[-1][:2] == (2048, syms["spi_buffer"])
                assert uc.mem_read(syms["spi_buffer"] + 2048 + 7, 1) == b"\x5a"
            else:
                assert (
                    not box["tail"]
                    and not box["rx_pending"]
                    and not rd(TX) & 1
                    and not rd(RX) & 1
                ), f"phase {value} reached before the Drop join (BSY/RXNE)"

        hooks = [
            uc.hook_add(UC_HOOK_MEM_READ, status, begin=SPI + 8, end=SPI + 8),
            uc.hook_add(
                UC_HOOK_MEM_READ,
                lambda *a: box.__setitem__("rx_pending", False),
                begin=SPI + 12,
                end=SPI + 12,
            ),
            uc.hook_add(
                UC_HOOK_MEM_WRITE,
                lambda u, a, addr, s, v, x: (
                    cpu_sent.append(v & 0xFF),
                    box.__setitem__("rx_pending", True),
                ),
                begin=SPI + 12,
                end=SPI + 12,
            ),
            uc.hook_add(
                UC_HOOK_MEM_WRITE, phase,
                begin=syms["PROBE_PHASE"], end=syms["PROBE_PHASE"],
            ),
        ]
        run_case(case)
        for h in hooks:
            uc.hook_del(h)
        assert not dma.selected, "chip select left low"
        assert not (rd(RX) | rd(TX)) & 1, "DMA channel left enabled"
        assert all(v & 0xF000 == 0 for v in ifcr_writes), (
            f"SPI cleared CH4 flags: {ifcr_writes}"
        )
        assert rd(0x40020000) & 0xF000 == 0xF000, "seeded CH4 flags disturbed"
        dma.close()
        return wire, phases, cpu_sent

    wire, phases, _ = spi_case(2)
    assert phases == [1, 2, 3] and wire == [b"\xa5" * 2048, b"\x12\x34" * 3, b"ABC"]
    done.append("SPI case 2: start_write overlap, Drop join while BSY/RXNE pending, 16-bit fill, in-place exchange")
    wire, phases, _ = spi_case(3)
    assert phases == [1, 2, 4] and wire == [b"OK"]
    assert any(v & (1 << 12) for v in rstr_writes), "timeout did not RCC-reset SPI1"
    done.append("SPI case 3: bounded timeout, fault latch, CS high, 0xFF faulted reads (in probe), SPI1 RCC reset, recovery write")
    wire, phases, _ = spi_case(4)
    assert phases == [1, 2, 4] and wire == [b"OK"]
    done.append("SPI case 4: SD-selection display misuse latches fault, no wire traffic until recovery")
    wire, phases, cpu = spi_case(10)
    assert phases == [1, 2] and cpu == b"CC" and wire == [b"M"]
    done.append("SPI case 10: CCM CPU-prefix + vna_spi_ccm_tail SRAM bounce for the final DMA byte")

    restore()
    run_case(8)
    done.append("EXTI case 8: 4-entry timestamp ring order + overflow reported before queued edges")
    # Direct vector call: EXTI1 clears only its own pending bit.
    restore()
    pr_shadow["v"] = 0b1110
    direct = uc.context_save()
    uc.reg_write(reg.UC_ARM_REG_LR, FLASH | 1)
    uc.emu_start(syms["EXTI1"] | 1, FLASH, count=6000)
    assert uc.reg_read(reg.UC_ARM_REG_PC) == FLASH
    assert pr_shadow["v"] == 0b1100, hex(pr_shadow["v"])
    uc.context_restore(direct)
    done.append("DIRECT EXTI1 vector: clears PR1 only (PR2/PR3 preserved)")

    restore()
    run_case(9)
    assert rd(0x40007414) == 0x123, hex(rd(0x40007414))
    assert rd(0x40007400) & (1 << 16), "DAC CH2 not enabled (CR EN2)"
    done.append("DAC case 9: DAC1_CH2 write masks to 12 bits (0x9123 -> DHR12R2 0x123)")

    restore()
    uc.mem_write(0x1FFFF7BA, struct.pack("<H", 1500))
    offset = struct.unpack("<h", uc.mem_read(syms["config"] + 24, 2))[0]
    adc.script = [2000, 1500] * 16
    adc.reads = 0
    run_case(12)
    expected = ((3300 * 2 * 2000) >> 12) * 1500 // 1500 + offset
    assert rd(syms["PROBE_VALUE"]) == expected == rd(syms["PROBE_VALUE2"]), (
        rd(syms["PROBE_VALUE"]),
        expected,
    )
    assert adc.reads == 32, f"VBAT cache: {adc.reads} DR reads for two calls"
    done.append(f"VBAT case 12: CH17/18 average, VREFINT_CAL formula = {expected} mV with offset {offset}, 5 s cache (32 DR reads for 2 calls)")
    restore()
    uc.mem_write(0x1FFFF7BA, struct.pack("<H", 1500))
    adc.script = [10, 1500] * 16
    run_case(13)
    assert rd(syms["PROBE_VALUE"]) == 0xFFFF_FFFF
    done.append("VBAT case 13: raw < 100 mV -> None")
    restore()
    adc.script = [0x5A5] * 16
    adc.reads = 0
    run_case(16)
    assert rd(syms["PROBE_VALUE"]) == 0x5A5 and adc.reads == 16
    assert (rd(0x50000130) >> 6) & 0x1F == 3, "touch X not on ADC2 CH3"
    done.append("Touch case 16: ADC2 CH3 single sample, 16x averaged")

    restore()
    run_case(14)
    adc2 = 0x50000100
    assert rd(adc2 + 4) & (1 << 7), "AWD1IE not armed"
    assert rd(adc2 + 0x20) == 2000 << 16, "AWD threshold window wrong"
    cfgr = rd(adc2 + 0xC)
    assert (cfgr >> 6) & 0xF == 4 and (cfgr >> 10) & 3 == 1 and cfgr & (1 << 23), (
        f"watchdog CFGR {cfgr:#x} not EXT4 rising + AWD1EN"
    )
    assert (rd(adc2 + 0x30) >> 6) & 0x1F == 4, "watchdog channel not TOUCH_Y CH4"
    tim3 = TIMER + 0x400
    assert rd(tim3 + 0x28) == 71999 and rd(tim3 + 4) == 0x20 and rd(tim3) & 1, (
        "TIM3 not 1 kHz TRGO running"
    )
    done.append("Watchdog case 14: ADC2 AWD1 armed on CH4 via TIM3 TRGO EXT4, TIM3 1 kHz running")
    adc.isr_seed = 1 << 7
    direct = uc.context_save()
    uc.reg_write(reg.UC_ARM_REG_LR, FLASH | 1)
    uc.emu_start(syms["ADC1_2"] | 1, FLASH, count=6000)
    assert uc.reg_read(reg.UC_ARM_REG_PC) == FLASH
    assert not rd(adc2 + 4) & (1 << 7), "AWD1IE not masked on IRQ"
    uc.context_restore(direct)
    adc.isr_seed = 0
    # The saved PC is the E5_RESULT store that stopped case 14;
    # step over it or run_case would re-store the stale result and
    # stop before case 15 runs.
    _pc = uc.reg_read(reg.UC_ARM_REG_PC)
    _hw = int.from_bytes(uc.mem_read(_pc, 2), "little")
    uc.reg_write(reg.UC_ARM_REG_PC, _pc + (4 if _hw >> 11 in (0b11101, 0b11110, 0b11111) else 2))
    run_case(15)
    assert rd(syms["PROBE_VALUE"]) == 3, f"touch edge not posted by ADC1_2: code={rd(syms['PROBE_VALUE'])}"
    done.append("DIRECT ADC1_2 (seeded AWD1): masks AWD1IE on IRQ and posts Touch to the EXTI ring")

    for line in done:
        print(f"embassy-boundary: PASS {line}")
    print(
        "embassy-boundary: NOT-RUN retained cases 5-7 I2C (L6 lane), "
        "case 1 SD/FatFs modal stack (stack.py --embassy, L8/M5), case 11 flash program "
        "(DIRECT in boot.py --embassy), DAC CH1 (no Embassy user), "
        "CH4 enabled-during-audio and EXTI/ADC NVIC delivery timing "
        "(no IRQ model in Unicorn; priorities read back, handlers are "
        "DIRECT calls), real DMA/ADC conversion timing (register "
        "model only)"
    )


if __name__ == "__main__":
    if len(sys.argv) == 3 and sys.argv[1] == "--embassy":
        embassy_boundary(sys.argv[2])
    else:
        execute(sys.argv[1], False)
        execute(sys.argv[2], True)
