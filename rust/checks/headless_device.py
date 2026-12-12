"""SerialStream backed by the linked headless F072 ELF and modeled peripherals."""

import struct

from unicorn import Uc, UC_ARCH_ARM, UC_HOOK_CODE, UC_HOOK_MEM_READ, UC_MODE_MCLASS, UC_MODE_THUMB
from unicorn import arm_const as reg

from boot import FLASH, RAM, RTC, TIMER, elapse_sleep, load_image, run
from boundary import I2c
from spi_model import SpiDma
from instrument_stack import REFLECTION_SELECT, TRANSMISSION_SELECT, SCAN_GAMMAS, scan_tone


def rom_recovery(image):
    """Run reset through the F072 ROM-vector handoff with both entry triggers."""
    for button in (False, True):
        uc = Uc(UC_ARCH_ARM, UC_MODE_THUMB | UC_MODE_MCLASS)
        uc.ctl_set_cpu_model(reg.UC_CPU_ARM_CORTEX_M0)
        for base, size in ((FLASH, 0x20000), (RAM, 0x4000), (0x1fffc000, 0x4000),
                           (TIMER, 0x30000), (0x48000000, 0x10000), (0xe000e000, 0x2000)):
            uc.mem_map(base, size)
        load_image(uc, image)
        target = 0x1fffc900
        uc.mem_write(0x1fffc804, struct.pack("<I", target | 1))
        uc.mem_write(0x20003ff0, struct.pack("<I", 0 if button else 0xdeadbeef))
        reads = []

        def lever(machine, access, addr, size, value, user):
            machine.mem_write(addr, struct.pack("<I", 4 if not reads else 0))
            reads.append(addr)

        if button:
            uc.hook_add(UC_HOOK_MEM_READ, lever, begin=0x48000010, end=0x48000010)
        sp, reset = struct.unpack("<II", uc.mem_read(FLASH, 8))
        uc.reg_write(reg.UC_ARM_REG_SP, sp)
        uc.reg_write(reg.UC_ARM_REG_XPSR, 1 << 24)
        uc.emu_start(reset, target, count=300000)
        assert uc.reg_read(reg.UC_ARM_REG_PC) == target
        assert uc.reg_read(reg.UC_ARM_REG_MSP) == 0x20002250
        assert uc.mem_read(0x20003ff0, 4) == bytes(4)
        assert not button or len(reads) >= 2


class LinkedF072:
    """Execute the instrument between byte-queue transfers, sleeps and IRQs."""

    def __init__(self, image, saved_storage=None, *, rtc_backup=None):
        self.uc, self.syms = run(image, False, stop_at_instrument=True, saved_storage=saved_storage)
        if rtc_backup is not None:
            # run stopped at vna_rust_main, before startup reads BKP0R through BKP4R.
            self.uc.mem_write(RTC + 0x50, struct.pack("<5I", *rtc_backup))
        self.bus = I2c(self.uc, 0, addresses=(0x18, 0x60))
        self.rx = bytearray()
        self.tx = bytearray()
        self.in_frames = bytearray()
        self.out_frames = bytearray()
        self.output_limit = None
        self.closed = False
        self.audio = True
        self.swapped = False
        self.irqs = 0
        self.reconnect_at_irq = None
        self.selects = [0, 0]
        self.channel = 0
        self.sent_at = 0
        self.ready = False
        self.exception_depth = 0
        self.tones = [b"".join(struct.pack("<hh", *pair) for pair in scan_tone(g) * 2)
                      for g in SCAN_GAMMAS]
        clock = TIMER + 0x24
        self.uc.hook_add(UC_HOOK_MEM_READ, lambda *_: self.put(clock, self.word(clock) + 1),
                         begin=clock, end=clock)
        wait = self.syms["vna_wait_for_interrupt"]
        end = min(value for value in self.syms.values() if value > wait)
        code = bytes(self.uc.mem_read(wait, end - wait))
        wfi = code.index(b"\x30\xbf")
        assert code[wfi-4:wfi] == b"\xbf\xf3\x4f\x8f"
        resume = code.index(b"\x62\xb6", wfi + 2) + 2
        addresses = {self.syms[key]: key for key in (
            "chThdSleep", "chSysHalt", "ibqReadTimeout", "obqWriteTimeout", "initI2S")}
        addresses[wait + wfi] = "wfi"
        addresses[wait + resume] = "resume"
        for addr, name in addresses.items():
            self.uc.hook_add(UC_HOOK_CODE, self.boundary, name, begin=addr, end=addr)
        self.pending = None
        self.band_colors = []
        self.spi = SpiDma(self.uc, self.display_exchange)
        self.put(0x40013008, 2)  # SPI_SR.TXE
        self.until_output()
        assert self.ready and not self.tx, "firmware must boot silently"

    def display_exchange(self, chip, data, receiving):
        assert chip == "display"
        if not receiving:
            if len(data) == 320 * 30 * 2 and data == data[:2] * (320 * 30):
                self.band_colors.append(data[:2])
        return bytes(len(data))

    def word(self, addr):
        return struct.unpack("<I", self.uc.mem_read(addr, 4))[0]

    def put(self, addr, value):
        self.uc.mem_write(addr, struct.pack("<I", value & 0xffffffff))

    def finish(self, value):
        self.uc.reg_write(reg.UC_ARM_REG_R0, value)
        self.uc.reg_write(reg.UC_ARM_REG_PC, self.uc.reg_read(reg.UC_ARM_REG_LR))

    def stop(self, reason):
        self.reason = reason
        self.uc.emu_stop()

    def boundary(self, uc, pc, size, name):
        if name == "initI2S":
            self.ready = True
            self.reconnect()
        elif name == "chThdSleep":
            ticks = uc.reg_read(reg.UC_ARM_REG_R0)
            elapse_sleep(uc)
            if self.ready and ticks == 100 and not self.rx:
                self.stop("idle")
            elif self.ready and 0 < ticks <= 25 and self.audio:
                self.stop("audio")
        elif name == "ibqReadTimeout":
            assert uc.reg_read(reg.UC_ARM_REG_R3) == 0
            n = min(len(self.rx), uc.reg_read(reg.UC_ARM_REG_R2), 3)
            if n:
                uc.mem_write(uc.reg_read(reg.UC_ARM_REG_R1), bytes(self.rx[:n]))
                del self.rx[:n]
            self.finish(n)
        elif name == "obqWriteTimeout":
            n = uc.reg_read(reg.UC_ARM_REG_R2)
            if self.output_limit is not None:
                n = min(n, self.output_limit)
                self.output_limit -= n
            data = uc.mem_read(uc.reg_read(reg.UC_ARM_REG_R1), n)
            self.tx.extend(data)
            self.out_frames.extend(data)
            self.finish(n)
            if n:
                self.stop("output")
        elif name == "wfi":
            assert self.pending is None and uc.reg_read(reg.UC_ARM_REG_PRIMASK) == 1
            now, alarm = self.word(TIMER + 0x24), self.word(TIMER + 0x34)
            assert self.word(TIMER + 0xc) & 2
            if self.audio and 25 < ((alarm - now) & 0xffffffff) <= 100:
                self.pending = "audio"
                self.put(TIMER + 0x24, now + 25)
            else:
                self.pending = "timer"
                self.put(TIMER + 0x24, alarm)
                self.put(TIMER + 0x10, self.word(TIMER + 0x10) | 2)
            uc.reg_write(reg.UC_ARM_REG_PC, (pc + 2) | 1)
        elif name == "resume":
            if self.pending:
                assert uc.reg_read(reg.UC_ARM_REG_PRIMASK) == 0
                reason, self.pending = self.pending, None
                self.stop(reason)
        else:
            raise AssertionError(f"firmware halted at {pc:#x}")

    def reconnect(self):
        self.uc.mem_write(self.syms["USBD1"], b"\x04")  # USB_ACTIVE
        generation = self.syms["usb_generation"]
        self.put(generation, self.word(generation) + 1)

    def rocker_levels(self, mask, *, irq=True):
        idr = 0x48000010  # F072 GPIOA input register
        old = self.word(idr)
        self.put(idr, (old & ~0x0e) | mask)
        if not irq:
            return
        exti = 0x40010400
        rising = self.word(exti + 8)
        falling = self.word(exti + 12)
        pending = ((mask & ~old & rising) | (old & ~mask & falling)) & self.word(exti)
        for bits, vector, number in ((2, "Vector54", 5), (12, "Vector58", 6)):
            if pending & bits:
                self.put(exti + 20, pending & bits)
                self.interrupt(vector, 0, number)
                self.put(exti + 20, 0)  # PR is write-one-to-clear on the board

    def bouncing_click(self, channel):
        # Five transitions in 0.5 ms on each edge, with no foreground
        # input polls at all until the press and release have finished.
        bit = 1 << channel
        for level in (bit, 0):
            for contact in (level, bit ^ level, level, bit ^ level, level):
                self.rocker_levels(contact)
                self.put(TIMER + 0x24, self.word(TIMER + 0x24) + 10)
            if level:
                self.put(TIMER + 0x24, self.word(TIMER + 0x24) + 6500)
        self.rocker_wait(35)

    def rocker_wait(self, ms):
        self.until_output()
        clock = TIMER + 0x24
        self.put(clock, self.word(clock) + ms * 100)
        self.until_output()

    def rocker_click(self, channel):
        self.rocker_levels(1 << channel)
        self.rocker_wait(35)
        self.rocker_levels(0)
        self.rocker_wait(35)

    def interrupt(self, name, argument, irq):
        uc = self.uc
        psp = uc.reg_read(reg.UC_ARM_REG_PSP)
        depth = self.syms["__process_stack_end__"] - ((psp & ~7) - 32)
        self.exception_depth = max(self.exception_depth, depth)
        context = uc.context_save()
        uc.reg_write(reg.UC_ARM_REG_CONTROL, 0)
        uc.reg_write(reg.UC_ARM_REG_XPSR, (1 << 24) | (16 + irq))
        uc.reg_write(reg.UC_ARM_REG_MSP, self.syms["__main_stack_end__"])
        uc.reg_write(reg.UC_ARM_REG_R0, argument)
        uc.reg_write(reg.UC_ARM_REG_LR, FLASH | 1)
        uc.emu_start(self.syms[name] | 1, FLASH, count=150000)
        assert uc.reg_read(reg.UC_ARM_REG_PC) == FLASH, name
        uc.context_restore(context)

    def dma(self):
        # Discover the selected input from the real codec register writes.
        span = self.bus.sent[max(0, self.sent_at - 4):]
        self.sent_at = len(self.bus.sent)
        a, b = span.rfind(REFLECTION_SELECT), span.rfind(TRANSMISSION_SELECT)
        if max(a, b) >= 0:
            self.channel = int(b > a)
            self.selects[self.channel] += 1
        self.uc.mem_write(self.syms["audio_dma"], self.tones[self.channel ^ self.swapped])
        self.irqs += 1
        if self.irqs == self.reconnect_at_irq:
            self.reconnect()
        half = self.irqs % 2
        self.put(0x40020048, 192 if half else 96)
        self.interrupt("i2s_lld_serve_rx_interrupt", 2 if half else 4, 11)

    def until_output(self):
        for _ in range(24000):
            self.reason = None
            pc = self.uc.reg_read(reg.UC_ARM_REG_PC)
            self.uc.emu_start(pc | 1, FLASH, count=2_000_000)
            if self.reason in ("output", "idle"):
                return
            if self.reason == "audio":
                self.dma()
            elif self.reason == "timer":
                self.interrupt("chSysTimerHandlerI", 0, 15)
                self.put(TIMER + 0x10, self.word(TIMER + 0x10) & ~2)
            else:
                raise AssertionError(f"firmware stalled at {self.uc.reg_read(reg.UC_ARM_REG_PC):#x}")
        raise AssertionError("firmware exceeded the modeled acquisition budget")

    def stack_use(self):
        result = {}
        for label, name in (("PSP", "process"), ("MSP", "main")):
            base, end = [self.syms[f"__{name}_stack_{pos}__"] for pos in ("base", "end")]
            data = bytes(self.uc.mem_read(base, end - base))
            assert data.startswith(b"\x55" * 4), f"{label} guard overwritten"
            result[label] = len(data.lstrip(b"\x55"))
        return result

    def read(self, size):
        if self.closed:
            raise OSError("USB link closed")
        if not self.tx:
            self.until_output()
        n = min(size, len(self.tx), 7)
        data = bytes(self.tx[:n])
        del self.tx[:n]
        return data

    def write(self, data):
        if self.closed:
            raise OSError("USB link closed")
        self.rx.extend(data)
        self.in_frames.extend(data)
        return len(data)

    def close(self):
        self.closed = True
