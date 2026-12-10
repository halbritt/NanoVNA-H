"""Modeled STM32F303 FLASH registers and C-oracle checks for H4 persistence.

The model covers the register contract the retained drivers use (RM0316
FLASH at 0x40022000, confirmed against the linked ELF): KEYR unlock
sequence, PER/AR/STRT page erase to 0xFF, PG halfword program stores,
SR read as idle with no errors (operations complete immediately), LOCK.
It deliberately does not model program/erase timing, endurance, option
bytes, write protection, or torn-write physics; those stay physical
qualification items. A shadow array applies hardware program semantics
(a programmed halfword can only clear bits) so a save that skips erase
or bypasses the retained driver cannot match the observed flash bytes.

Expected record bytes come from the pinned C fixtures under
rust/fixtures/storage (host-c/arm-gcc oracles), never from the Rust
encoder: constants-F303.vec fixes addresses, sizes and magics, and
layout-F303.vec fixes field offsets. The checksum is the C
properties_checksum_step recurrence (data_storage.c), as pinned by
checksum.vec.
"""

import struct
from pathlib import Path

from unicorn import UC_HOOK_MEM_READ, UC_HOOK_MEM_WRITE

FLASH_REGS = 0x40022000
KEYR, SR, CR, AR = (FLASH_REGS + offset for offset in (4, 0x0C, 0x10, 0x14))
PG, PER, STRT, LOCK = 1, 2, 0x40, 0x80
KEYS = (0x45670123, 0xCDEF89AB)
PAGE = 0x800

# Distinguishable values driven through the production console.
BAUD = 57600
THRESHOLD = 270123456
SLOT = 2
NEIGHBOR_SLOT = 5
ERASED_SLOT = 3
GRID = (10_000_000, 900_000_000, 401)
NEIGHBOR_GRID = (20_000_000, 800_000_000, 21)


def load_oracle():
    root = Path(__file__).resolve().parent.parent / "fixtures" / "storage"
    constants = {}
    for line in (root / "constants-F303.vec").read_text().splitlines():
        if line and not line.startswith("#"):
            name, value = line.split()
            constants[name] = int(value, 16)
    layout = {}
    for line in (root / "layout-F303.vec").read_text().splitlines():
        if line and not line.startswith("#"):
            name, offset, size = line.split()
            layout[name] = (int(offset), int(size))
    return constants, layout


def checksum(image):
    """C properties_checksum over all but the trailing checksum word."""
    value = 0
    for (word,) in struct.iter_unpack("<I", image[:-4]):
        value = (((value << 1) | (value >> 31)) + word) & 0xFFFFFFFF
    return value


def field(layout, record, name):
    offset, size = layout[f"{record}.{name}"]
    return offset, size


def check_config(image, constants, layout):
    size = layout["config_t"][1]
    assert len(image) == size
    magic = struct.unpack_from("<I", image, 0)[0]
    stored = struct.unpack_from("<I", image, layout["config_t.checksum"][0])[0]
    assert magic == constants["CONFIG_MAGIC"], hex(magic)
    assert checksum(image) == stored, "config checksum"
    offset, _ = field(layout, "config_t", "_harmonic_freq_threshold")
    assert struct.unpack_from("<I", image, offset)[0] == THRESHOLD
    offset, _ = field(layout, "config_t", "_serial_speed")
    assert struct.unpack_from("<I", image, offset)[0] == BAUD


def check_slot(image, constants, layout, grid):
    size = layout["properties_t"][1]
    assert len(image) == size
    magic = struct.unpack_from("<I", image, 0)[0]
    stored = struct.unpack_from("<I", image, layout["properties_t.checksum"][0])[0]
    assert magic == constants["PROPERTIES_MAGIC"], hex(magic)
    assert checksum(image) == stored, "properties checksum"
    start, stop, points = grid
    offset, _ = field(layout, "properties_t", "_frequency0")
    assert struct.unpack_from("<I", image, offset)[0] == start
    offset, _ = field(layout, "properties_t", "_frequency1")
    assert struct.unpack_from("<I", image, offset)[0] == stop
    offset, _ = field(layout, "properties_t", "_sweep_points")
    assert struct.unpack_from("<H", image, offset)[0] == points


def programmed_halfwords(*images):
    """Halfword stores vna_flash_program must issue for erased records.

    It skips halfwords already equal to the target, so on an erased
    record exactly the non-0xFFFF halfwords are stored, in address order.
    """
    expected = []
    for base, image in images:
        for index, (value,) in enumerate(struct.iter_unpack("<H", image)):
            if value != 0xFFFF:
                expected.append((base + 2 * index, value))
    return expected


class FlashModel:
    """Register-level F303 FLASH model over the Unicorn flash mapping."""

    def __init__(self, storage_start, seed):
        self.start = storage_start
        self.end = storage_start + len(seed)
        self.shadow = bytearray(seed)
        self.erases = []
        self.stores = []
        self.keys = []
        self.erase_entries = 0
        self.program_entries = 0

    def reset_counters(self):
        self.erases.clear()
        self.stores.clear()
        self.keys.clear()
        self.erase_entries = 0
        self.program_entries = 0

    @staticmethod
    def _word(uc, address):
        return int.from_bytes(uc.mem_read(address, 4), "little")

    def install(self, uc):
        def write(address, value):
            uc.mem_write(address, struct.pack("<I", value & 0xFFFFFFFF))

        write(CR, LOCK)  # Hardware reset state.
        write(SR, 0)
        write(AR, 0)

        def key(machine, access, address, size, value, arg):
            assert size == 4
            self.keys.append(value)
            if tuple(self.keys[-2:]) == KEYS:
                write(CR, self._word(machine, CR) & ~LOCK)

        def control_read(machine, access, address, size, value, arg):
            # STRT clears when the (immediate) erase finishes.
            write(CR, self._word(machine, CR) & ~STRT)

        def control_write(machine, access, address, size, value, arg):
            assert size == 4
            if value & PER and value & STRT:
                assert not value & LOCK, "erase while FLASH locked"
                page = self._word(machine, AR)
                assert self.start <= page and page + PAGE <= self.end, hex(page)
                assert page % PAGE == 0, hex(page)
                machine.mem_write(page, b"\xff" * PAGE)
                offset = page - self.start
                self.shadow[offset : offset + PAGE] = b"\xff" * PAGE
                self.erases.append(page)

        def programmed(machine, access, address, size, value, arg):
            # Any guest store into the flash mapping outside a PG window
            # is a persistence bypass and fails the scenario at once.
            assert size == 2, (hex(address), size)
            assert self._word(machine, CR) & (LOCK | PG) == PG, hex(address)
            assert self.start <= address < self.end, hex(address)
            self.stores.append((address, value))
            offset = address - self.start
            old = struct.unpack_from("<H", self.shadow, offset)[0]
            struct.pack_into("<H", self.shadow, offset, old & value)

# Program completes immediately; SR reads idle with no error flags.
        uc.hook_add(UC_HOOK_MEM_READ, lambda *_: write(SR, 0), begin=SR, end=SR)
        uc.hook_add(UC_HOOK_MEM_READ, control_read, begin=CR, end=CR)
        uc.hook_add(UC_HOOK_MEM_WRITE, key, begin=KEYR, end=KEYR)
        uc.hook_add(UC_HOOK_MEM_WRITE, control_write, begin=CR, end=CR)
        uc.hook_add(
            UC_HOOK_MEM_WRITE, programmed, begin=0x08000000, end=self.end - 1
        )

    def storage(self, uc):
        return bytes(uc.mem_read(self.start, self.end - self.start))

    def check_shadow(self, uc):
        actual = self.storage(uc)
        assert bytes(self.shadow) == actual, (
            "modeled erase/program shadow differs from observed flash bytes"
        )

    def check_idle(self):
        assert not self.erases and not self.stores and not self.keys
        assert self.erase_entries == 0 and self.program_entries == 0
