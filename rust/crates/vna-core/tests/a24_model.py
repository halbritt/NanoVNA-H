#!/usr/bin/env python3
"""Model of storage layout A24 (src/storage/a24.rs) for tests/a24_storage.rs.

It is written from the description of the format, with struct and zlib, and
shares no code with the Rust. The test sends the start content of the 24 KiB
from 0x0801A000 and a list of completed operations. For each operation the
model prints the content of the region after it, as hexadecimal text.

Argument: the slot count. Input lines:
  start HEX          the region before the first operation
  slot N HEX         save the sealed C record HEX (4,252 B) in slot N
  config HEX         save the sealed C configuration record HEX (116 B)
  clear              remove all slots and the configuration
  sequence HEX       not an operation of the firmware: give the current
                     metadata page this sequence number, as on a device with
                     that many saves, and erase the other page
"""

import struct
import sys
import zlib

PAGE = 2048
# The slot count of the layout under test: the first argument.
SLOTS = int(sys.argv[1])
SLOT_BYTES = 2 * PAGE
METADATA = SLOTS * SLOT_BYTES
REGION = METADATA + 2 * PAGE
PREFIX, COEFFICIENTS, RECORD, CONFIG = 208, 4040, 4252, 116
HEADER, ENTRY = 32, 216
PAYLOAD = SLOTS * ENTRY + CONFIG
ABSENT = 0xFFFFFFFF
STEP_LIMIT = 10_000


def erase(image, offset, length):
    assert offset % PAGE == 0 and length % PAGE == 0
    image[offset:offset + length] = b"\xff" * length


def program(image, offset, data):
    """Program into erased flash. A zero over a zero is the allowed exception."""
    old = bytes(image[offset:offset + len(data)])
    assert old == b"\xff" * len(data) or old == data == b"\0\0", (offset, old[:8], data[:8])
    image[offset:offset + len(data)] = data


def metadata(image, page):
    """The sequence number and payload of a committed, intact metadata page."""
    at = METADATA + page * PAGE
    magic, version, length, sequence, crc, commit = struct.unpack_from("<4sHHIIH", image, at)
    payload = bytes(image[at + HEADER:at + HEADER + PAYLOAD])
    if magic != b"E8MD" or version != 1 or length != PAYLOAD or commit != 0:
        return None
    if zlib.crc32(bytes(image[at:at + 12]) + payload) != crc:
        return None
    return sequence, payload


def current(image):
    """The page with the newer sequence number, by the signed 32-bit difference."""
    pages = [metadata(image, 0), metadata(image, 1)]
    if pages[0] and pages[1]:
        newer = (pages[1][0] - pages[0][0]) & 0xFFFFFFFF
        page = 1 if 0 < newer < 0x80000000 else 0
    elif pages[0]:
        page = 0
    elif pages[1]:
        page = 1
    else:
        return None
    return page, pages[page][0], pages[page][1]


def spare(image):
    """Erase the page that is not current. Give its number, the next sequence
    number and the payload that continues."""
    found = current(image)
    if found is None:
        page, sequence, payload = 0, 1, b"\xff" * PAYLOAD
    else:
        program(image, METADATA + found[0] * PAGE + 16, b"\0\0")
        page = 1 - found[0]
        sequence = (found[1] + 1) & 0xFFFFFFFF
        if sequence == ABSENT:
            sequence = 0
        payload = found[2]
    erase(image, METADATA + page * PAGE, PAGE)
    return page, sequence, payload


def publish(image, page, sequence, payload):
    assert len(payload) == PAYLOAD
    at = METADATA + page * PAGE
    header = struct.pack("<4sHHI", b"E8MD", 1, PAYLOAD, sequence)
    header += struct.pack("<I", zlib.crc32(header + payload))
    for offset in range(0, PAYLOAD, 4):
        word = payload[offset:offset + 4]
        if word != b"\xff\xff\xff\xff":
            program(image, at + HEADER + offset, word)
    program(image, at, header)
    program(image, at + 16, b"\0\0")


def save_slot(image, slot, record):
    assert len(record) == RECORD and 0 <= slot < SLOTS
    page, sequence, payload = spare(image)
    block = slot * SLOT_BYTES
    erase(image, block, SLOT_BYTES)
    coefficients = record[PREFIX:PREFIX + COEFFICIENTS]
    tag = struct.pack("<4sHHI", b"E8CF", 1, slot, sequence)
    tag += struct.pack("<I", zlib.crc32(coefficients + tag))
    program(image, block, coefficients)
    program(image, block + COEFFICIENTS, tag)
    program(image, block + COEFFICIENTS + 16, b"\0\0")
    entry = struct.pack("<I", sequence) + record[:PREFIX] + record[PREFIX + COEFFICIENTS:]
    assert len(entry) == ENTRY
    payload = payload[:slot * ENTRY] + entry + payload[(slot + 1) * ENTRY:]
    publish(image, page, sequence, payload)


def save_config(image, config):
    assert len(config) == CONFIG
    page, sequence, payload = spare(image)
    publish(image, page, sequence, payload[:PAYLOAD - CONFIG] + config)


def clear(image):
    page, sequence, _ = spare(image)
    publish(image, page, sequence, b"\xff" * PAYLOAD)
    erase(image, METADATA + (1 - page) * PAGE, PAGE)
    erase(image, 0, METADATA)


def set_sequence(image, sequence):
    page, _, payload = current(image)
    at = METADATA + page * PAGE
    header = struct.pack("<4sHHI", b"E8MD", 1, PAYLOAD, sequence)
    image[at:at + 16] = header + struct.pack("<I", zlib.crc32(header + payload))
    erase(image, METADATA + (1 - page) * PAGE, PAGE)


def main():
    image = None
    for count, line in enumerate(sys.stdin):
        assert count < STEP_LIMIT, "too many operations"
        words = line.split()
        if not words:
            continue
        if words[0] == "start":
            image = bytearray(bytes.fromhex(words[1]))
            assert len(image) == REGION
            continue
        if words[0] == "slot":
            save_slot(image, int(words[1]), bytes.fromhex(words[2]))
        elif words[0] == "config":
            save_config(image, bytes.fromhex(words[1]))
        elif words[0] == "clear":
            clear(image)
        elif words[0] == "sequence":
            set_sequence(image, int(words[1], 16))
        else:
            raise SystemExit(f"unknown operation {words[0]}")
        print(image.hex())


if __name__ == "__main__":
    main()
