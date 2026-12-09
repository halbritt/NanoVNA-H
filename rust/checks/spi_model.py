"""SPI1/DMA register model for the retained board's F072 instruction fixtures."""

from collections import deque
import struct
from unicorn import UC_HOOK_MEM_READ, UC_HOOK_MEM_WRITE

DMA = 0x40020000
RX, TX = DMA + 0x1C, DMA + 0x30
SPI = 0x40013000
GPIOB = 0x48000400


class SpiDma:
    def __init__(self, uc, exchange):
        self.uc = uc
        self.exchange = exchange
        self.pending = None
        self.hold = False
        self.selected = set()
        self.submissions = []
        self.hooks = [
            uc.hook_add(UC_HOOK_MEM_WRITE, self.control, begin=TX, end=TX),
            uc.hook_add(UC_HOOK_MEM_READ, self.progress, begin=TX + 4, end=TX + 4),
            uc.hook_add(
                UC_HOOK_MEM_WRITE, self.gpio, begin=GPIOB + 0x18, end=GPIOB + 0x28
            ),
            uc.hook_add(
                UC_HOOK_MEM_WRITE, self.clear_flags, begin=DMA + 4, end=DMA + 4
            ),
        ]

    def close(self):
        for hook in self.hooks:
            self.uc.hook_del(hook)

    def read32(self, addr):
        return int.from_bytes(self.uc.mem_read(addr, 4), "little")

    def write32(self, addr, value):
        self.uc.mem_write(addr, struct.pack("<I", value & 0xFFFF_FFFF))

    def gpio(self, uc, access, reg, size, value, arg):
        if reg not in (GPIOB + 0x18, GPIOB + 0x28):
            return
        for pin, device in ((6, "display"), (11, "sd")):
            if reg == GPIOB + 0x18 and value & (1 << pin):
                self.selected.discard(device)
            if (
                reg == GPIOB + 0x18
                and value & (1 << (pin + 16))
                or reg == GPIOB + 0x28
                and value & (1 << pin)
            ):
                self.selected.add(device)
        assert len(self.selected) <= 1

    def clear_flags(self, uc, access, addr, size, value, arg):
        self.write32(DMA, self.read32(DMA) & ~value)

    def control(self, uc, access, reg, size, value, arg):
        if not value & 1:
            self.pending = None
            return
        assert (
            self.read32(RX) & 1
            and self.read32(TX + 8) == self.read32(RX + 8) == SPI + 0x0C
        )
        n = self.read32(RX + 4)
        width = 1 << ((value >> 10) & 3)
        assert self.read32(TX + 4) * width == n
        tx, rx = self.read32(TX + 12), self.read32(RX + 12)
        self.submissions.append((n, tx, rx, width))
        self.pending = (
            tx,
            rx,
            n,
            width,
            bool(value & 128),
            bool(self.read32(RX) & 128),
        )

    def progress(self, uc, access, reg, size, value, arg):
        if self.hold or self.pending is None:
            return
        tx, rx, n, width, tx_inc, rx_inc = self.pending
        self.pending = None
        data = bytes(
            uc.mem_read(tx, n) if tx_inc else uc.mem_read(tx, width) * (n // width)
        )
        received = self.exchange(next(iter(self.selected), None), data, rx_inc)
        assert len(received) == n
        uc.mem_write(rx, received if rx_inc else received[-1:])
        self.write32(TX + 4, 0)
        self.write32(RX + 4, 0)


class SdCard:
    """SDHC command responses, single-sector data tokens and persistent FAT12 sectors."""

    def __init__(self, media, init_busy_replies=0):
        self.media = media
        self.init_busy_replies = init_busy_replies
        self.reply = deque()
        self.commands = []
        self.write_at = None
        self.stage = None
        self.reads = self.writes = self.idle_bytes = 0

    def exchange(self, selected, data, receive):
        n = len(data)
        ff = b"\xff" * n
        if selected is None:
            assert data == ff and not self.reply
            self.idle_bytes += n
            return ff
        assert selected == "sd"
        if receive:
            assert data == ff
            return bytes(self.reply.popleft() if self.reply else 0xFF for _ in range(n))
        assert not self.reply
        if self.stage == "token":
            assert data == b"\xfe"
            self.stage = "data"
        elif self.stage == "data":
            assert n == 512
            self.media[self.write_at : self.write_at + 512] = data
            self.stage = "crc"
        elif self.stage == "crc":
            assert data == b"\xff\xff"
            self.reply.append(5)
            self.stage = None
            self.writes += 1
        else:
            assert n == 6 and data[0] & 0xC0 == 0x40
            cmd = data[0] & 63
            arg = int.from_bytes(data[1:5], "big")
            self.commands.append(cmd)
            if cmd == 0:
                assert self.idle_bytes >= 10 and data[5] == 0x95
                self.reply.append(1)
            elif cmd == 8:
                assert arg == 0x1AA and data[5] == 0x87
                self.reply.extend(b"\x01\x00\x00\x01\xaa")
            elif cmd == 55:
                self.reply.append(1)
            elif cmd == 41:
                assert self.commands[-2:] == [55, 41] and arg == 1 << 30
                self.reply.append(int(self.init_busy_replies > 0))
                self.init_busy_replies = max(self.init_busy_replies - 1, 0)
            elif cmd == 58:
                self.reply.extend(b"\x00\x40\x00\x00\x00")
            elif cmd in (17, 24):
                offset = arg * 512
                assert offset + 512 <= len(self.media)
                self.reply.append(0)
                if cmd == 17:
                    self.reply.append(0xFE)
                    self.reply.extend(self.media[offset : offset + 512])
                    self.reply.extend(b"\xff\xff")
                    self.reads += 1
                else:
                    self.write_at, self.stage = offset, "token"
            else:
                raise AssertionError(f"unexpected SD command {cmd}")
        return ff
