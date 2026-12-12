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

from boot import TIMER
from headless_antenna import panel_antenna
from headless_device import LinkedF072, rom_recovery
from instrument_flash import FlashModel, checksum
from instrument_stack import REFLECTION_SELECT, SCAN_GAMMAS, scan_frequencies, scan_tone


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
        (0x7f, b"", 1), (Message.ROCKER_STATUS, b"?", 2), (Message.CAL_STATUS, b"?", 2), (Message.HELLO, b"?", 2), (Message.SWEEP, b"", 2),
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


def archived_reading(storage, count, index):
    ed, es, er, et, ex = [
        complex(*struct.unpack_from("<ff", storage, 208 + 8 * (term * count + index)))
        for term in range(5)
    ]
    reflection = SCAN_GAMMAS[0] - ed
    return reflection / (er + es * reflection), (SCAN_GAMMAS[1] - ex) * et


def check_calibrated_point(row, expected, where):
    s11_error = abs(row.s11 - expected[0])
    s21_error = abs(row.s21 - expected[1])
    assert s11_error < 0.0002 and s21_error < 0.0002, (where, row, s11_error, s21_error)
    return s11_error, s21_error


def rtc_slot_selection(image, archive, start, stop, count):
    # F072 flash layout from fixtures/storage/{constants,layout}-F072.vec.
    storage = bytearray(archive)
    slot_stride = 0x1800
    slot1 = memoryview(storage)[slot_stride:slot_stride + 4252]
    config = memoryview(storage)[5 * slot_stride:5 * slot_stride + 116]
    assert slot1 == archive[:len(slot1)]
    assert checksum(slot1) == struct.unpack_from("<I", slot1, -4)[0]
    assert checksum(config) == struct.unpack_from("<I", config, -4)[0]

    # Give slot 1 a different, valid calibration across its entire grid.
    # Ed, Es and Ex are zero. Er = Et = 2 halves S11 and doubles S21.
    slot1[208:-4] = b"".join(struct.pack("<ff", term, 0) * count for term in (0, 0, 2, 2, 0))
    struct.pack_into("<I", slot1, -4, checksum(slot1))
    disabled = bytes(storage)
    mode, = struct.unpack_from("<H", config, 20)
    backup_flag = 1 << 6
    assert not mode & backup_flag
    struct.pack_into("<H", config, 20, mode | backup_flag)
    struct.pack_into("<I", config, -4, checksum(config))
    enabled = bytes(storage)
    slot1[-4] ^= 1  # The selected slot keeps its coefficients but fails its checksum.
    bad_slot1 = bytes(storage)

    bandwidth, lever, brightness = struct.unpack_from("<HBB", config, 26)
    # The RTC slot field starts at bit 18 of BKP0R.
    word0 = count | bandwidth << 9 | 1 << 18 | lever << 22 | brightness << 25
    backup = (word0, start, stop, 0, mode | backup_flag)
    archived = [archived_reading(archive, count, i) for i in (0, count - 1)]
    scaled = (SCAN_GAMMAS[0] / 2, SCAN_GAMMAS[1] * 2)
    for endpoint in archived:
        for slot0_value, slot1_value, raw in zip(endpoint, scaled, SCAN_GAMMAS, strict=True):
            assert abs(slot0_value - slot1_value) > 0.01
            assert abs(slot0_value - raw) > 0.01 and abs(slot1_value - raw) > 0.01

    for case, saved, rtc, expected in (
        ("RTC selects slot 1", enabled, backup, (scaled, scaled)),
        ("Bad slot 1 checksum falls back to slot 0", bad_slot1, backup, archived),
        ("Disabled RTC restore uses slot 0", disabled, backup, archived),
        ("Absent RTC backup uses slot 0", enabled, None, archived),
    ):
        dev = LinkedF072(image, saved, rtc_backup=rtc)
        with NanoVNA(dev, timeout=30) as client:
            status = client.calibration_status()
            assert status.slot == (1 if case == "RTC selects slot 1" else 0), (case, status)
            assert status.last_scan is None and status.calibration_enabled, (case, status)
            rows = client.sweep(start, stop, 2)
        assert [row.frequency_hz for row in rows] == [start, stop], case
        errors = [check_calibrated_point(row, want, case)
                  for row, want in zip(rows, expected, strict=True)]
        assert bytes(dev.uc.mem_read(0x08018000, len(saved))) == saved, case
        s11_errors, s21_errors = zip(*errors)
        print(f"{case}. Maximum absolute errors S11 {max(s11_errors):.6g}, S21 {max(s21_errors):.6g}. "
              f"All {len(saved)} storage bytes preserved.")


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
            done = frames(dev.out_frames)[-1]
            actual = client.calibration_status()
            assert (actual.start_hz, actual.stop_hz, actual.points) == (start, stop, count), actual
            assert actual.slot == 0 and actual.calibration_enabled, actual
            last = actual.last_scan
            assert done.kind == Message.DONE and last.request_id == done.request_id and last.calibration_applied
            assert last.interpolated == (len(indices) != count), last
            assert not (last.electrical_delay_s11 or last.electrical_delay_s21 or last.transmission_offset)
            assert [row.frequency_hz for row in rows] == [frequencies[i] for i in indices]
            max_s11_error = max_s21_error = 0.0
            for index, row in zip(indices, rows, strict=True):
                expected = archived_reading(storage, count, index)
                s11_error, s21_error = check_calibrated_point(row, expected, index)
                if index in endpoints:
                    assert abs(row.s11 - SCAN_GAMMAS[0]) > 0.01 and abs(row.s21 - SCAN_GAMMAS[1]) > 0.01
                max_s11_error = max(max_s11_error, s11_error)
                max_s21_error = max(max_s21_error, s21_error)
            assert bytes(dev.uc.mem_read(0x08018000, len(storage))) == storage
            print(f"Saved calibration verified at {len(rows)} points. Maximum absolute errors "
                  f"S11 {max_s11_error:.6g}, S21 {max_s21_error:.6g}. Five-slot storage preserved.")
    rtc_slot_selection(image, storage, start, stop, count)
    panel_calibration(image, storage)
    panel_antenna(image, storage)


def panel_controls(dev, client):
    # A host scan selects the local grid and returns the panel to HOLD.
    check_rows(client.sweep(1_000_000, 2_000_000, 2), 1_000_000, 2_000_000, 2, SCAN_GAMMAS)
    dev.until_output()
    hold = bytes.fromhex("8260")
    run = bytes.fromhex("0364")
    assert dev.band_colors[-1] == hold, dev.band_colors

    rocker = dev.rocker_click

    dev.uc.mem_write(dev.syms["USBD1"], bytes(1))  # remove USB_ACTIVE
    before = dev.irqs
    # Contact bounce and a rolled side-plus-center gesture must do nothing.
    dev.rocker_levels(8)
    dev.rocker_wait(2)
    dev.rocker_levels(0)
    dev.rocker_wait(30)
    assert dev.band_colors[-1] == hold
    dev.rocker_levels(8)
    dev.rocker_wait(50)
    dev.rocker_levels(12)
    dev.rocker_wait(50)
    dev.rocker_levels(0)
    dev.rocker_wait(30)
    assert dev.band_colors[-1] == hold
    # The switch can chatter more times than the old raw edge queue held.
    dev.bouncing_click(3)
    assert dev.band_colors[-1] == run, "contact bounce lost RUN"
    # Drop both interrupts. The next live samples must still find the click.
    dev.rocker_levels(2, irq=False)
    dev.rocker_wait(35)
    dev.rocker_levels(0, irq=False)
    dev.rocker_wait(35)
    assert dev.band_colors[-1] == hold, "missed EXTI left RUN stuck"
    # Even a long hold acts only once, after the stable release.
    dev.rocker_levels(8)
    dev.rocker_wait(800)
    assert dev.band_colors[-1] == hold
    dev.rocker_levels(0)
    dev.rocker_wait(35)
    for _ in range(4):
        dev.until_output()
    assert dev.band_colors[-1] == run and dev.irqs > before and not dev.tx
    rocker(1)
    dev.until_output()
    stopped = dev.irqs
    dev.until_output()
    assert dev.band_colors[-1] == hold and dev.irqs == stopped and not dev.tx
    rocker(3)
    dev.until_output()
    dev.reconnect()
    check_rows(client.sweep(1_000_000, 2_000_000, 2), 1_000_000, 2_000_000, 2, SCAN_GAMMAS)
    dev.until_output()
    assert dev.band_colors[-1] == hold
    print("F072 LCD HOLD/RUN and both rocker directions passed with USB disconnected; host scan recovered.")


def panel_calibration(image, storage):
    dev = LinkedF072(image, storage)
    flash = FlashModel(0x08018000, storage)
    flash.install(dev.uc)
    client = NanoVNA(dev, timeout=30)
    start, stop, points = 1_000_000, 2_000_000, 21
    # Compare the actual LCD writes for the held SWR and frequency before and after EXIT.
    reading = bytearray()
    exchange = dev.spi.exchange
    def record_display(chip, data, receiving):
        if len(data) == 320 * 58 * 2:  # measurement area cleared before drawing the reading
            reading.clear()
            reading.extend(data)
        elif reading:
            reading.extend(data)
        return exchange(chip, data, receiving)

    dev.spi.exchange = record_display
    reference = client.sweep(start, stop, points)
    dev.until_output()
    held_reading = bytes(reading)
    assert len(held_reading) > 320 * 58 * 2
    left, push, right = 1, 2, 3

    def click(key):
        dev.rocker_click(key)

    def stimulus(channel, gamma):
        dev.tones[channel] = b"".join(struct.pack("<hh", *x) for x in scan_tone(gamma) * 2)

    dev.bouncing_click(push)
    assert client.rocker_status().calibration_menu, "contact bounce lost menu entry"
    dev.bouncing_click(left)
    dev.bouncing_click(push)
    status = client.rocker_status()
    assert not status.calibration_menu and not status.running, "contact bounce lost EXIT"
    assert status.contact_mask == 0 and status.rejected == 0
    assert status.transitions == (10, 20, 0) and status.clicks == (1, 2, 0), status
    assert dev.band_colors[-1] == bytes.fromhex("8260") and flash.storage(dev.uc) == storage
    # Center down must be visible before the release, and holding it must
    # never open a second page. A left nudge then wraps from S11 to EXIT.
    before = len(dev.spi.submissions)
    dev.rocker_levels(4)
    dev.rocker_wait(15)
    down = client.rocker_status()
    assert down.contact_mask == 4 and not down.calibration_menu
    assert [n for n, *_ in dev.spi.submissions[before:] if n > 4] == [100 * 5 * 2]
    dev.rocker_wait(800)
    assert client.rocker_status() == down
    dev.rocker_levels(0)
    dev.rocker_wait(35)
    assert client.rocker_status().calibration_menu
    before = len(dev.spi.submissions)
    dev.rocker_levels(2)
    dev.rocker_wait(35)
    dev.rocker_wait(800)
    dev.rocker_levels(0)
    dev.rocker_wait(35)
    moved = client.rocker_status()
    assert moved.clicks == (2, 3, 0) and moved.calibration_menu
    sizes = [n for n, *_ in dev.spi.submissions[before:]]
    assert sizes.count(312 * 21 * 2) == 2 and sum(sizes) < 320 * 60 * 2, sizes
    # A complete center click can land between foreground input polls while
    # the LCD is redrawing the highlight. EXIT must still return to HOLD.
    reading.clear()
    dev.rocker_levels(1 << push)
    clock = TIMER + 0x24
    dev.put(clock, dev.word(clock) + 3500)
    dev.rocker_levels(0)
    dev.rocker_wait(35)
    assert dev.band_colors[-1] == bytes.fromhex("8260"), "EXIT left calibration displayed"
    assert reading == held_reading, "EXIT lost the held reading"
    dev.spi.exchange = exchange
    assert client.calibration_status().slot == 0
    assert flash.storage(dev.uc) == storage

    click(push)
    for _ in range(4):  # right through both calibration jobs, recall and antenna to EXIT
        click(right)
    # A burst with no settled press must not manufacture a selection.
    for _ in range(3):
        dev.rocker_levels(1 << push)
        dev.rocker_levels(0)
    dev.rocker_wait(35)
    assert dev.band_colors[-1] != bytes.fromhex("8260")
    click(push)
    assert dev.band_colors[-1] == bytes.fromhex("8260")
    assert client.calibration_status().slot == 0

    click(push)
    try:
        client.sweep(start, stop, 2)
        raise AssertionError("host replaced the calibration grid")
    except DeviceError as exc:
        assert exc.code == 3
    click(push)
    click(push)  # OPEN acquired, live coefficients are now in progress
    # A separate center click stops the acquisition; previous captures survive.
    dma = dev.dma
    began = None
    def stop_during_dma():
        nonlocal began
        dma()
        now = dev.word(TIMER + 0x24)
        if began is None:
            began = now
            dev.rocker_levels(4)
        elif now - began >= 3500:
            dev.rocker_levels(0)
            dev.dma = dma
    dev.dma = stop_during_dma
    click(push)
    assert dev.dma == dma
    click(left)  # select Cancel from Retry
    click(push)
    click(push)  # Continue is initially highlighted
    click(left)
    click(push)
    click(right)
    click(push)  # Discard confirmed
    flash.check_idle()
    assert client.calibration_status().slot == 0
    assert client.sweep(start, stop, points) == reference

    for transmission in (False, True):
        click(push)
        if transmission:
            click(right)
        dev.uc.mem_write(dev.syms["USBD1"], bytes(1))
        click(push)
        stimulus(0, 0.8)
        click(push)  # open
        click(push)  # same reading is singular: must stay on SHORT
        stimulus(0, -0.8)
        click(push)
        stimulus(0, 0.0)
        click(push)
        if transmission:
            stimulus(1, 0.0)
            click(push)
            stimulus(1, 0.5)
            click(push)
        before = flash.storage(dev.uc)
        # Review an occupied destination; an extra center click must choose Back.
        for _ in range(3 if transmission else 2):
            click(left)
        click(push)
        click(push)
        assert flash.storage(dev.uc) == before
        for _ in range(3 if transmission else 2):
            click(right)
        click(push)  # review the suggested empty slot
        assert flash.storage(dev.uc) == before
        click(push)  # explicit save
        dev.reconnect()
        status = client.calibration_status()
        slot = 3 if transmission else 2
        assert status.slot == slot and status.calibration_enabled, status
        assert (status.start_hz, status.stop_hz, status.points) == (start, stop, points)
        assert bool(status.status_bits & 0x80) == transmission
        after = flash.storage(dev.uc)
        base = slot * 0x1800
        assert after[:base] == before[:base] and after[base+0x1800:] == before[base+0x1800:]
        assert before[base:base+0x1800] != after[base:base+0x1800]
        flash.check_shadow(dev.uc)
        stimulus(0, 0.4)
        stimulus(1, 0.25)
        check_rows(client.sweep(start, stop, points), start, stop, points,
                   (0.5, 0.5 if transmission else 0.25))

    # Boot from the flash that the actual save wrote, then recall slot 3 locally.
    dev = LinkedF072(image, after)
    client = NanoVNA(dev, timeout=30)
    assert client.calibration_status().slot == 0
    for key in (push, right, right, push, right, right, right, push):
        click(key)
    assert client.calibration_status().slot == 3
    stimulus(0, 0.4)
    stimulus(1, 0.25)
    check_rows(client.sweep(start, stop, points), start, stop, points, (0.5, 0.5))
    print("Rocker calibration passed EXIT, held-reading restore, cancel, BUSY, singular-standard retry, offline S11 and S11/S21 "
          "capture, confirmed save, neighbor preservation, reboot, recall and corrected traces.")


def run(image, version):
    rom_recovery(image)
    print("Reset handed off to the F072 ROM vector with both DFU magic and lever press/release.")
    dev = LinkedF072(image)
    # Before the first host request, the codec already has the CH0 route.
    assert REFLECTION_SELECT in bytes(dev.bus.sent)
    client = NanoVNA(dev, timeout=30)
    info = client.hello()
    assert (info.firmware_version, info.max_points) == (version, 101)
    status = client.calibration_status()
    assert status.slot is None and not status.calibration_enabled and status.last_scan is None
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
    assert client.calibration_status().last_scan is None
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
    panel_controls(dev, client)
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
