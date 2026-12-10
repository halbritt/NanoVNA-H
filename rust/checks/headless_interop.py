#!/usr/bin/env python3
"""Drive actual F072 firmware with the shared nanovna_serial Python client."""

import argparse
import binascii
import hashlib
import os
import struct
from pathlib import Path

from nanovna_serial import DeviceError, NanoVNA, ProtocolError, ResponseTimeout
from nanovna_serial.protocol import Message, SWEEP_ARGS, decode, encode

from headless_device import LinkedF072, rom_recovery
from instrument_stack import SCAN_GAMMAS, scan_frequencies


def frames(wire):
    return [decode(bytes(packet)) for packet in wire.split(b"\0") if packet]


def raw_reply(dev, data):
    dev.write(data)
    wire = bytearray()
    while part := dev.read(128):
        wire.extend(part)
    return frames(wire)


def corrupt(packet):
    packet = bytearray(packet)
    # COBS below 254 bytes: change a nonzero trailing CRC byte, keeping framing valid.
    packet[-2] ^= 2 if packet[-2] == 1 else 1
    return bytes(packet)


def check_rows(rows, start, stop, count, inputs):
    assert [r.frequency_hz for r in rows] == scan_frequencies(start, stop, count)
    for row in rows:
        assert abs(row.s11 - inputs[0]) < 0.0001, row
        assert abs(row.s21 - inputs[1]) < 0.0001, row


class DamagedReply:
    """Damage one device-generated DONE after genuine DATA has reached the client."""
    def __init__(self, dev, damage):
        self.dev, self.damage = dev, damage
        self.pending = bytearray()
        self.interrupted = False

    def write(self, data):
        if self.interrupted:
            # Deliver the old frame boundary as the interrupted link resumes.
            self.pending.extend(b"\0")
            self.interrupted = False
        return self.dev.write(data)

    def read(self, size):
        if not self.pending:
            if self.interrupted:
                raise TimeoutError("interrupted after a prefix of DONE")
            packet = bytearray()
            while not packet.endswith(b"\0"):
                part = self.dev.read(1)
                if not part:
                    assert not packet
                    return b""
                packet.extend(part)
            if self.damage and decode(bytes(packet[:-1])).kind == Message.DONE:
                if self.damage == "crc":
                    packet = corrupt(packet)
                else:
                    packet = packet[:3]
                    self.interrupted = True
                self.damage = None
            self.pending.extend(packet)
        n = min(size, len(self.pending), 5)
        part = bytes(self.pending[:n])
        del self.pending[:n]
        return part

    def close(self):
        self.dev.close()


def wire_checks(dev):
    hello = encode(Message.HELLO, 91, b"")
    header = bytes([2, 1, 91, 1])  # Unknown version with a valid CRC and COBS.
    bad_version = bytes([7]) + header + struct.pack("<H", binascii.crc_hqx(header, 0xffff)) + b"\0"
    assert 0 not in bad_version[:-1]
    for bad in (b"version\rscan_bin 600 700 1 7\r\0", hello[:3] + b"\0",
                bad_version, corrupt(hello), b"\x07\x01\0", b"\x01" * 194 + hello):
        assert not raw_reply(dev, bad)
        reply, = raw_reply(dev, hello)
        assert (reply.kind, reply.request_id) == (Message.HELLO_REPLY, 91)
    for kind, args, code in [
        (0x7f, b"", 1), (Message.HELLO, b"?", 2), (Message.SWEEP, b"", 2),
        *((Message.SWEEP, SWEEP_ARGS.pack(a, b, n), 2) for a, b, n in
          [(600, 700, 0), (600, 700, 102), (601, 600, 2),
           (599, 600, 1), (600, 2_000_000_001, 2)]),
    ]:
        reply, = raw_reply(dev, encode(kind, 92, args))
        assert (reply.kind, reply.request_id, reply.payload) == (Message.ERROR, 92, bytes([code]))
    sweep = encode(Message.SWEEP, 93, SWEEP_ARGS.pack(10_000_000, 12_000_000, 9))
    replies = raw_reply(dev, sweep + hello)
    assert [(r.kind, r.request_id) for r in replies] == [
        (Message.ERROR, 91), (Message.DATA, 93), (Message.DATA, 93), (Message.DONE, 93)]
    assert replies[0].payload == b"\x03"
    assert [struct.unpack_from("<H", r.payload)[0] for r in replies[1:]] == [0, 8, 9]
    # Short queue write: the target stops this transfer, then terminates its
    # truncated frame before the next reply. It must never issue a stale DONE.
    dev.output_limit = 5
    dev.write(sweep)
    truncated = bytearray()
    while part := dev.read(128):
        truncated.extend(part)
    assert len(truncated) == 5 and 0 not in truncated
    dev.output_limit = None
    dev.reconnect()
    dev.write(hello)
    tail = bytearray()
    while part := dev.read(128):
        tail.extend(part)
    assert tail[0] == 0 and [(r.kind, r.request_id) for r in frames(tail)] == [(Message.HELLO_REPLY, 91)]
    # The actual USB generation fence drops an unterminated old RX frame.
    assert not raw_reply(dev, hello[:3])
    dev.reconnect()
    reply, = raw_reply(dev, hello)
    assert (reply.kind, reply.request_id) == (Message.HELLO_REPLY, 91)
    # A generation change during acquisition suppresses the old response.
    dev.reconnect_at_irq = dev.irqs + 1
    assert not raw_reply(dev, sweep)
    reply, = raw_reply(dev, hello)
    assert (reply.kind, reply.request_id) == (Message.HELLO_REPLY, 91)


def saved_calibration(image, version):
    storage = (Path(__file__).resolve().parents[1] /
               "fixtures/device/F072/storage-area.bin").read_bytes()
    assert hashlib.sha256(storage).hexdigest() == "16d85628e8c0bc283b34843a737b8e22e3a59acdfb631fc8c3646182276da0a2"
    dev = LinkedF072(image, storage)
    with NanoVNA(dev, timeout=30) as client:
        assert client.version() == version
        # Both sweeps land on slot-0 grid points. Each expected reading uses
        # the archived coefficients at that index directly.
        start, stop = struct.unpack_from("<II", storage, 12)
        count, status = struct.unpack_from("<HH", storage, 34)
        assert count == 101 and status & 0x100 and not status & 0x400
        assert struct.unpack_from("<ff", storage, 156) == (0, 0)
        assert struct.unpack_from("<f", storage, 168) == (0,)
        frequencies = scan_frequencies(start, stop, count)
        endpoints = (0, count - 1)
        for indices in (endpoints, range(count)):
            rows = client.sweep(start, stop, len(indices))
            assert [row.frequency_hz for row in rows] == [frequencies[i] for i in indices]
            max_s11_error = max_s21_error = 0.0
            for index, row in zip(indices, rows, strict=True):
                ed, es, er, et, ex = [
                    complex(*struct.unpack_from("<ff", storage, 208 + 8 * (term * count + index)))
                    for term in range(5)
                ]
                reflection = SCAN_GAMMAS[0] - ed
                s11_error = abs(row.s11 - reflection / (er + es * reflection))
                s21_error = abs(row.s21 - (SCAN_GAMMAS[1] - ex) * et)
                assert s11_error < 0.0002 and s21_error < 0.0002, (index, row, s11_error, s21_error)
                if index in endpoints:
                    assert abs(row.s11 - SCAN_GAMMAS[0]) > 0.01 and abs(row.s21 - SCAN_GAMMAS[1]) > 0.01
                max_s11_error = max(max_s11_error, s11_error)
                max_s21_error = max(max_s21_error, s21_error)
            assert bytes(dev.uc.mem_read(0x08018000, len(storage))) == storage
            print(f"Saved calibration verified at {len(rows)} points. Maximum absolute errors "
                  f"S11 {max_s11_error:.6g}, S21 {max_s21_error:.6g}. Five-slot storage preserved.")


def run(image, version):
    rom_recovery(image)
    print("Reset handed off to the F072 ROM vector with both DFU magic and lever press/release.")
    dev = LinkedF072(image)
    client = NanoVNA(dev, timeout=30)
    info = client.hello()
    assert (info.firmware_version, info.max_points) == (version, 101)
    for count in (1, 9, 101):
        start, stop = 10_000_000, 12_000_037
        at = len(dev.out_frames)
        rows = client.sweep(start, stop, count)
        check_rows(rows, start, stop, count, SCAN_GAMMAS)
        reply = frames(dev.out_frames[at:])
        assert [r.kind for r in reply] == [Message.DATA]*((count+7)//8) + [Message.DONE]
        assert len({r.request_id for r in reply}) == 1
        print(f"{count} points, {len(reply)-1} DATA frames, S11 {rows[0].s11}, S21 {rows[0].s21}")
    # Exercise the published frequency limits and disprove a fixed channel ordering.
    dev.swapped = True
    check_rows(client.sweep(600, 2_000_000_000, 2), 600, 2_000_000_000, 2, SCAN_GAMMAS[::-1])
    dev.swapped = False
    wire_checks(dev)
    dev.bus.phases.clear()
    dev.bus.case = 6  # NACK the next real RF I2C transaction.
    try:
        client.sweep(1_000_000, 1_000_000, 1)
        raise AssertionError("RF NACK completed a sweep")
    except DeviceError as exc:
        assert exc.code == 4
    dev.bus.case = 0
    check_rows(client.sweep(1_000_000, 1_000_000, 1), 1_000_000, 1_000_000, 1, SCAN_GAMMAS)
    dev.audio = False
    start = len(dev.out_frames)
    try:
        client.sweep(1_000_000, 1_000_000, 1)
        raise AssertionError("stopped DMA completed a sweep")
    except DeviceError as exc:
        assert exc.code == 4
    assert [f.kind for f in frames(dev.out_frames[start:])] == [Message.ERROR]
    dev.audio = True
    check_rows(client.sweep(1_000_000, 1_000_000, 1), 1_000_000, 1_000_000, 1, SCAN_GAMMAS)
    for damage, error in (("crc", ProtocolError), ("truncate", ResponseTimeout)):
        at = len(dev.in_frames)
        path = DamagedReply(dev, damage)
        trial = NanoVNA(path, timeout=30)
        try:
            trial.sweep(1_000_000, 2_000_000, 9)
            raise AssertionError("interrupted DATA/DONE returned a completed sweep")
        except error:
            pass
        check_rows(trial.sweep(1_000_000, 2_000_000, 9), 1_000_000, 2_000_000, 9, SCAN_GAMMAS)
        sent = frames(dev.in_frames[at:])
        assert [r.kind for r in sent] == [Message.HELLO, Message.SWEEP, Message.SWEEP]
        assert len({r.request_id for r in sent}) == 3
    usage = dev.stack_use()
    assert usage["PSP"] <= 1792 and usage["MSP"] <= 640 and dev.exception_depth <= 1792
    print(f"Malformed, truncated, CRC, BUSY, RF NACK, stalled DMA, short write and reconnect checks passed. "
          f"Stack paint {usage}, observed exception depth {dev.exception_depth}, DMA IRQs {dev.irqs}.")
    client.close()
    saved_calibration(image, version)


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("image", type=Path)
    parser.add_argument("--version", default=os.environ.get("VERSION", "").strip(" ") or "1.2.50-h1",
                        help="exact expected build VERSION")
    args = parser.parse_args()
    run(args.image, args.version)
