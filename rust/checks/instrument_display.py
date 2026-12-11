"""Compare remote display records byte-for-byte with the linked panel's SPI writes."""

import struct
from unicorn import UC_HOOK_CODE, UC_HOOK_MEM_WRITE, arm_const as reg

GPIOB = 0x48000400
LCD_CD_PIN = 7  # PB7, spi.rs LCD_CD (retained vna_spi_dc pad)


class DisplayRecords:
    def __init__(self, uc, symbols, spi, embassy=False):
        self.spi = spi
        self.data = False
        self.command = 0
        self.window = {}
        self.pixels = bytearray()
        self.fill = False
        self.pending = []
        self.counts = {b"fill": 0, b"bulk": 0}
        self.compared = 0
        self.sequence = 0
        self.last_region = None

        def set_data(machine, pc, size, arg):
            self.data = bool(machine.reg_read(reg.UC_ARM_REG_R0))

        def submit(machine, pc, size, arg):
            src, dst, count, fill = (machine.reg_read(r) for r in (
                reg.UC_ARM_REG_R0, reg.UC_ARM_REG_R1, reg.UC_ARM_REG_R2, reg.UC_ARM_REG_R3))
            self._submit(machine, src, dst, count, fill)

        if embassy:
            # Embassy points for the same two observations: DC is the
            # PB7 pad written through GPIOB BSRR by set_display_data
            # (spi.rs set_pad), and submissions enter Spi1Dma::begin
            # (self, tx, rx, n, fill) with fill as the stack argument.
            def set_data_pin(machine, access, addr, size, value, arg):
                if value & (1 << LCD_CD_PIN):
                    self.data = True
                elif value & (1 << (LCD_CD_PIN + 16)):
                    self.data = False

            def submit_embassy(machine, pc, size, arg):
                sp = machine.reg_read(reg.UC_ARM_REG_SP)
                fill = int.from_bytes(machine.mem_read(sp, 4), "little")
                self._submit(machine,
                             machine.reg_read(reg.UC_ARM_REG_R1),
                             machine.reg_read(reg.UC_ARM_REG_R2),
                             machine.reg_read(reg.UC_ARM_REG_R3),
                             fill)

            uc.hook_add(UC_HOOK_MEM_WRITE, set_data_pin,
                        begin=GPIOB + 0x18, end=GPIOB + 0x18)
            begin, = [a for n, a in symbols.items()
                      if "7Spi1Dma5begin" in n]
            uc.hook_add(UC_HOOK_CODE, submit_embassy, begin=begin, end=begin)
            return
        for name, fn in (("vna_spi_dc", set_data), ("vna_spi_begin", submit)):
            address = symbols[name]
            uc.hook_add(UC_HOOK_CODE, fn, begin=address, end=address)

    def _submit(self, machine, src, dst, count, fill):
        if "display" not in self.spi.selected:
            return
        if not count or dst:
            return
        data = bytes(machine.mem_read(src, count)) if src else (
            (fill & 0xffff).to_bytes(2, "big") * ((count + 1) // 2))[:count]
        if not self.data:
            self.command = data[0]
            if self.command == 0x2c:
                self.pixels.clear()
            return
        if self.command in (0x2a, 0x2b):
            self.window[self.command] = struct.unpack(">HH", data)
        elif self.command == 0x2c:
            self.fill = not src
            self.pixels.extend(data)
            self.sequence += 1

    def observe(self, data):
        if self.pending:
            expected = self.pending.pop(0)
            assert data == expected, ("LCD bytes", len(data), len(expected),
                                     data[:24].hex(), expected[:24].hex())
            self.compared += len(data)
            return True
        if len(data) != 14 or data[:6] not in (b"fill\r\n", b"bulk\r\n"):
            return False
        x, x1 = self.window[0x2a]
        y, y1 = self.window[0x2b]
        width, height = x1 - x + 1, y1 - y + 1
        kind = b"fill" if self.fill else b"bulk"
        assert self.last_region != self.sequence, "duplicate region for one LCD submission"
        self.last_region = self.sequence
        assert data == kind + b"\r\n" + struct.pack("<HHHH", x, y, width, height), (
            data.hex(), kind, x, y, width, height)
        assert len(self.pixels) == width * height * 2, (x, y, width, height, len(self.pixels))
        payload = bytes(self.pixels[:2] if self.fill else self.pixels)
        self.pending = [payload, b"ch> \r\n"]
        self.counts[kind] += 1
        self.compared += len(data)
        return True

    def verify(self):
        assert not self.pending and all(self.counts.values()), self.counts
        return self.counts[b"fill"], self.counts[b"bulk"], self.compared
