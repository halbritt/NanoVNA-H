"""Exercise the F072 antenna pages on the linked Cortex-M0, including LCD transfers."""

import struct

from nanovna_serial import NanoVNA

from headless_device import LinkedF072
from instrument_display import DisplayRecords
from instrument_flash import checksum
from instrument_stack import scan_tone


class Screen(DisplayRecords):
    def __init__(self, dev):
        super().__init__(dev.uc, dev.syms, dev.spi)
        self.frame = bytearray(320 * 240 * 2)
        self.regions = []

    def _submit(self, *args):
        before = self.sequence
        super()._submit(*args)
        if self.sequence == before:
            return
        x, x1 = self.window[0x2A]
        y, y1 = self.window[0x2B]
        assert 0 <= x <= x1 < 320 and 0 <= y <= y1 < 240, (x, x1, y, y1)
        stride = (x1 - x + 1) * 2
        size = stride * (y1 - y + 1)
        assert len(self.pixels) <= size
        if len(self.pixels) == size:
            self.regions.append((x, y, x1, y1))
            for line in range(y, y1 + 1):
                start = (line * 320 + x) * 2
                offset = (line - y) * stride
                self.frame[start : start + stride] = self.pixels[offset : offset + stride]


def panel_antenna(image, archive, capture=None):
    # Use the archived layout and identity error terms for a known 50 ohm system.
    storage = bytearray(archive)
    slot = memoryview(storage)[:4252]
    slot[208:-4] = b"".join(struct.pack("<ff", t, 0) * 101 for t in (0, 0, 1, 1, 0))
    struct.pack_into("<I", slot, -4, checksum(slot))
    dev = LinkedF072(image, bytes(storage))
    client = NanoVNA(dev, timeout=30)
    screen = Screen(dev)
    left, push, right = 1, 2, 3

    def click(*keys):
        for key in keys:
            dev.bouncing_click(key)

    def snap(label):
        if capture:
            (capture / (label + ".rgb565")).write_bytes(screen.frame)

    def tone(gamma):
        dev.tones[0] = b"".join(struct.pack("<hh", *v) for v in scan_tone(gamma) * 2)

    def sweep(center, depth=0.06):
        for i in range(101):
            tone(complex(depth, (i - center) / 105))
            dev.until_output()

    client.sweep(14_000_000, 14_350_000, 21)
    dev.until_output()
    dev.uc.mem_write(dev.syms["USBD1"], bytes(1))
    click(push, left, left)
    snap("menu")
    click(push)
    snap("active")
    active = bytes(screen.frame)
    click(*([right] * 6))
    snap("20m")
    before = dev.selects.copy()
    tone(complex(0.06, -42 / 105))
    click(push)
    sweep(42)
    snap("live")
    assert dev.selects[0] > before[0] and dev.selects[1] == before[1]
    assert (8, 104, 37, 164) in screen.regions, screen.regions[-10:]
    assert (308, 104, 310, 164) in screen.regions
    click(push, right, right)
    snap("options")
    click(push)
    sweep(63)
    snap("overlay")
    assert bytes.fromhex("fda8") in screen.frame[104 * 640 : 165 * 640], "reference missing"
    click(push, right, push, left)
    snap("marker")
    held = bytes(screen.frame)
    for _ in range(3):
        dev.until_output()
    assert held == screen.frame
    tone(0.2 - 0.1j)
    click(push, right)
    dev.rocker_wait(100)
    snap("tune")
    # A 6x glyph silently exceeds the 4 KiB display workspace. Require the
    # large digits themselves, not just the bar and decimal point.
    for low, high in [(8, 30), (33, 70), (70, 110)]:
        assert any(
            b"\xff\xff" in screen.frame[y * 640 + low * 2 : y * 640 + high * 2] for y in range(66, 116)
        ), "missing large SWR digit"
    assert (8, 153, 307, 164) in screen.regions
    click(push, push, right, right, right, push)
    snap("open")
    tone(complex(5 / 13, -12 / 13))
    click(push)
    for _ in range(101):
        dev.until_output()
    snap("short")
    tone(complex(5 / 13, 12 / 13))
    click(push)
    for _ in range(101):
        dev.until_output()
    snap("result")
    assert any(x == 8 and y == 106 for x, y, _, _ in screen.regions)
    assert any(x == 8 and y == 151 for x, y, _, _ in screen.regions)
    click(push, push, left, left, left, push)  # six-band survey
    for i in range(6):
        sweep(20 + i * 9, 0.04 + i * 0.05)
    snap("survey")
    assert all(any(x == 8 and y == 52 + row * 27 for x, y, _, _ in screen.regions) for row in range(6))
    stopped = dev.irqs
    dev.until_output()
    assert stopped == dev.irqs
    click(right, right, left)  # interrupt the survey without waiting for all bands
    click(push, push, left, push)  # exit from live menu without changing the grid
    assert dev.band_colors[-1] == bytes.fromhex("8260")
    click(push, left, left, push)
    snap("restored")
    assert screen.frame == active
    click(left, push)
    assert dev.band_colors[-1] == bytes.fromhex("8260")
    tone(0.01)
    click(push, left, left, push, left, left, push)  # 23 cm, outside calibration
    for _ in range(101):
        dev.until_output()
    snap("flat")
    # The center of a flat sweep gets the white marker, even though every
    # sample is an equal candidate for the minimum.
    assert screen.frame[124 * 640 + 318 : 124 * 640 + 320] == b"\xff\xff"
    screen.regions.clear()
    click(push, right, right, right, push)
    snap("blocked")
    assert any(y == 32 and x == 8 for x, y, _, _ in screen.regions)
    click(left, left, left, push)  # resume

    dev.reconnect()
    assert client.rocker_status().running
    rows = client.sweep(1_000_000, 2_000_000, 9)
    dev.until_output()
    assert len(rows) == 9 and abs(rows[0].s21 - 0.25j) < 0.0001
    assert dev.band_colors[-1] == bytes.fromhex("8260")
    assert not client.rocker_status().running
    # Explicitly keep a 160 m grid. The next Active selector must show the
    # same endpoints, and repeated visits must not change the flash.
    click(push, left, left, push, right)
    selected_span = bytes(screen.frame[96 * 640 : 150 * 640])
    click(push, push, left, left, push)
    assert dev.band_colors[-1] == bytes.fromhex("8260")
    click(push, left, left, push)
    assert screen.frame[96 * 640 : 150 * 640] == selected_span
    # A failed local acquisition must stop and leave the controls usable.
    dev.audio = False
    click(push)
    dev.until_output()
    assert not client.rocker_status().running
    dev.audio = True
    click(push)
    assert client.rocker_status().running
    click(push, left, push)
    assert dev.band_colors[-1] == bytes.fromhex("8260")
    assert bytes(dev.uc.mem_read(0x08018000, len(storage))) == storage
    print(
        "F072 antenna sweep, held marker, reference, tune, coax, band survey and USB takeover passed.",
        dev.stack_use(),
    )
