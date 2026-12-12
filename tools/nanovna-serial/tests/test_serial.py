import csv
import io
import json
import struct
import unittest
from contextlib import redirect_stderr, redirect_stdout
from unittest.mock import patch

from nanovna_serial import (
    DeviceError, DeviceInfo, NanoVNA, ProtocolError, ResponseTimeout, SweepPoint, TransportError,
)
from nanovna_serial.__main__ import main
from nanovna_serial.protocol import MAX_ENCODED, Message, crc16, decode, encode


def peer_crc(raw):
    crc = 0xFFFF
    for byte in raw:
        crc ^= byte << 8
        for _ in range(8):
            crc = ((crc << 1) ^ (0x1021 if crc & 0x8000 else 0)) & 0xFFFF
    return crc


def peer_frame(kind, request_id, payload=b"", *, version=1, corrupt_crc=False):
    raw = struct.pack("<BBH", version, kind, request_id) + payload
    raw += struct.pack("<H", peer_crc(raw) ^ int(corrupt_crc))
    return b"".join(bytes([len(block) + 1]) + block for block in raw.split(b"\0")) + b"\0"


def peer_request(packet):
    blocks = []
    while packet:
        size = packet[0]
        if not 1 <= size <= len(packet):
            raise ValueError("incomplete request")
        blocks.append(packet[1:size])
        packet = packet[size:]
    raw = b"\0".join(blocks)
    if len(raw) < 6 or peer_crc(raw[:-2]) != int.from_bytes(raw[-2:], "little") or raw[0] != 1:
        raise ValueError("corrupt request")
    _, kind, request_id = struct.unpack_from("<BBH", raw)
    return kind, request_id, raw[4:-2]


def peer_data(request_id, first, rows):
    payload = struct.pack("<H", first) + b"".join(struct.pack("<Iffff", *row) for row in rows)
    return peer_frame(0x82, request_id, payload)


def peer_done(request_id, total):
    return peer_frame(0x83, request_id, struct.pack("<H", total))


# Distinct-channel values from the linked F072 comparison capture.
LINKED_ROWS = [(hz, 0.4999999701976776, 0.0, 0.2499999850988388, 0.0)
               for hz in range(1_000_000, 5_000_001, 1_000_000)]


class PeerStream:
    """A scripted serial peer with independently encoded responses."""

    def __init__(self, sweep=None, *, max_points=101, read_size=3, write_size=5):
        self.sweep = sweep or (lambda request_id, _: peer_data(request_id, 0, LINKED_ROWS)
                               + peer_done(request_id, len(LINKED_ROWS)))
        self.max_points = max_points
        self.read_size = read_size
        self.write_size = write_size
        self.requests = []
        self.incoming = bytearray()
        self.outgoing = bytearray()
        self.closed = False

    def read(self, size):
        count = min(size, self.read_size, len(self.incoming))
        result = bytes(self.incoming[:count])
        del self.incoming[:count]
        return result

    def write(self, data):
        data = data[:self.write_size]
        self.outgoing.extend(data)
        while 0 in self.outgoing:
            end = self.outgoing.index(0)
            packet = bytes(self.outgoing[:end])
            del self.outgoing[:end + 1]
            if not packet:
                continue
            try:
                kind, request_id, payload = peer_request(packet)
            except ValueError:
                continue
            self.requests.append((kind, request_id, payload))
            if kind == 0x01 and not payload:
                self.incoming.extend(peer_frame(0x81, request_id, struct.pack("<H", self.max_points) + b"f072-v1"))
            elif kind == 0x02 and len(payload) == 10:
                self.incoming.extend(self.sweep(request_id, struct.unpack("<IIH", payload)))
            else:
                self.incoming.extend(peer_frame(0xFF, request_id, b"\x01"))
        return len(data)

    def close(self):
        self.closed = True


class CodecTests(unittest.TestCase):
    def test_crc_check_vector_and_golden_request(self):
        self.assertEqual(crc16(b"123456789"), 0x29B1)
        self.assertEqual(peer_crc(bytes.fromhex("01010000")), 0xC544)
        self.assertEqual(encode(Message.HELLO, 0, b""), bytes.fromhex("030101010344c500"))
        frame = decode(peer_frame(0x81, 0x2300, b"\x65\0firmware")[:-1])
        self.assertEqual((frame.kind, frame.request_id, frame.payload), (0x81, 0x2300, b"\x65\0firmware"))

    def test_maximum_frame_and_cobs_limits(self):
        payload = bytes(range(186))
        packet = encode(Message.SWEEP, 0xFFFF, payload)
        self.assertEqual(len(packet), 194)
        self.assertEqual(packet, peer_frame(0x02, 0xFFFF, payload))
        self.assertEqual(decode(packet[:-1]).payload, payload)
        with self.assertRaises(ValueError):
            encode(Message.HELLO, 0, bytes(187))
        for malformed in (b"", b"\x02", b"\x02\0", b"\x01" * (MAX_ENCODED + 1)):
            with self.subTest(malformed=malformed), self.assertRaises(ProtocolError):
                decode(malformed)


class ClientTests(unittest.TestCase):
    def test_hello_and_linked_comparison_rows_with_fragmented_io(self):
        stream = PeerStream(read_size=1, write_size=2)
        with NanoVNA(stream) as device:
            self.assertEqual(device.hello(), DeviceInfo(101, "f072-v1"))
            self.assertEqual(device.version(), "f072-v1")
            points = device.sweep(1_000_000, 5_000_000, 5)
        self.assertTrue(stream.closed)
        self.assertEqual(points, tuple(SweepPoint(row[0], complex(*row[1:3]), complex(*row[3:5]))
                                       for row in LINKED_ROWS))
        self.assertEqual([kind for kind, _, _ in stream.requests], [1, 1, 2])
        self.assertEqual(stream.requests[-1][2], struct.pack("<IIH", 1_000_000, 5_000_000, 5))
        self.assertEqual(len({request_id for _, request_id, _ in stream.requests}), 3)

    def test_full_sweep_multiple_frames_and_actual_frequencies(self):
        rows = [(1_000_123 + i * 1001, 0.5, -0.125, 0.25, 0.0625) for i in range(101)]

        def sweep(request_id, _):
            return b"".join(peer_data(request_id, i, rows[i:i + 8]) for i in range(0, 101, 8)) + peer_done(request_id, 101)

        with NanoVNA(PeerStream(sweep, read_size=194)) as device:
            points = device.sweep(1_000_000, 1_200_000, 101)
        self.assertEqual(len(points), 101)
        self.assertEqual(points[0], SweepPoint(1_000_123, 0.5-0.125j, 0.25+0.0625j))
        self.assertEqual(points[-1].frequency_hz, rows[-1][0])

    def test_local_validation_and_negotiated_limit(self):
        stream = PeerStream(max_points=5)
        with NanoVNA(stream) as device:
            for args in ((0, 5, 1), (5, 4, 1), (1, 0x100000000, 1), (1, 5, 102), (1, 5, 0),
                         (True, 5, 1), (1, 5, 1.5)):
                with self.subTest(args=args), self.assertRaises(ValueError):
                    device.sweep(*args)
            self.assertFalse(stream.requests)
            with self.assertRaisesRegex(ValueError, "at most 5"):
                device.sweep(1, 5, 6)
        self.assertEqual([kind for kind, _, _ in stream.requests], [1])

    def test_sweep_rejects_invalid_coverage_and_done(self):
        row = LINKED_ROWS[:1]
        cases = {
            "gap": lambda n: peer_data(n, 1, row),
            "overlap": lambda n: peer_data(n, 0, row) + peer_data(n, 0, row),
            "too many per frame": lambda n: peer_data(n, 0, row * 9),
            "too many for request": lambda n: peer_data(n, 0, row * 3),
            "bad record size": lambda n: peer_frame(0x82, n, b"\0\0" + bytes(21)),
            "empty DATA": lambda n: peer_data(n, 0, []),
            "short DONE": lambda n: peer_frame(0x83, n, b"\x02"),
            "early DONE": lambda n: peer_data(n, 0, row) + peer_done(n, 2),
            "wrong total": lambda n: peer_data(n, 0, LINKED_ROWS[:2]) + peer_done(n, 1),
            "wrong type": lambda n: peer_frame(0x81, n, b"\x65\0version"),
        }
        for label, response in cases.items():
            with self.subTest(label=label), NanoVNA(PeerStream(lambda n, _: response(n))) as device:
                with self.assertRaises(ProtocolError):
                    device.sweep(1, 2, 2)

    def test_malformed_frames_fail_and_delimiter_allows_next_request(self):
        cases = {
            "crc": lambda n: peer_frame(0x82, n, b"\0\0" + bytes(20), corrupt_crc=True),
            "version": lambda n: peer_frame(0x82, n, b"\0\0" + bytes(20), version=2),
            "truncated": lambda n: peer_data(n, 0, LINKED_ROWS)[:8] + b"\0",
            "oversize": lambda _: b"\x01" * (MAX_ENCODED + 6) + b"\0",
        }
        for label, bad in cases.items():
            with self.subTest(label=label):
                first_id = None

                def response(n, _):
                    nonlocal first_id
                    if first_id is None:
                        first_id = n
                        return bad(n)
                    stale = [(hz, 9.0, 0.0, 8.0, 0.0) for hz, *_ in LINKED_ROWS]
                    return (peer_data(first_id, 0, stale) + peer_done(first_id, 5)
                            + peer_data(n, 0, LINKED_ROWS) + peer_done(n, 5))

                with NanoVNA(PeerStream(response, read_size=31), timeout=0.2) as device:
                    with self.assertRaises(ProtocolError):
                        device.sweep(1_000_000, 5_000_000, 5)
                    reply = device.sweep(1_000_000, 5_000_000, 5)
                    self.assertEqual(len(reply), 5)
                    self.assertEqual(reply[0].s11, complex(LINKED_ROWS[0][1], 0))

    def test_nonmatching_request_id_never_completes_sweep(self):
        def response(n, _):
            stale_id = (n - 1) & 0xFFFF
            return peer_data(stale_id, 0, LINKED_ROWS) + peer_done(stale_id, 5)

        with NanoVNA(PeerStream(response), timeout=0.05) as device:
            with self.assertRaises(ResponseTimeout):
                device.sweep(1_000_000, 5_000_000, 5)

    def test_timeout_discards_partial_frame_and_stale_responses(self):
        tail = None

        def response(n, _):
            nonlocal tail
            packet = peer_data(n, 0, LINKED_ROWS)
            if tail is None:
                tail = packet[8:] + peer_done(n, 5)
                return packet[:8]
            return tail + packet + peer_done(n, 5)

        stream = PeerStream(response, read_size=7)
        with NanoVNA(stream, timeout=0.05) as device:
            with self.assertRaises(ResponseTimeout):
                device.sweep(1_000_000, 5_000_000, 5)
            self.assertEqual([kind for kind, _, _ in stream.requests], [1, 2])
            points = device.sweep(1_000_000, 5_000_000, 5)
        self.assertEqual(len(points), 5)
        self.assertNotEqual(stream.requests[-2][1], stream.requests[-1][1])

    def test_error_after_partial_data_never_returns_a_sweep(self):
        def response(n, _):
            return peer_data(n, 0, LINKED_ROWS[:1]) + peer_frame(0xFF, n, b"\x04")

        with NanoVNA(PeerStream(response)) as device:
            with self.assertRaisesRegex(DeviceError, "acquisition failure") as exc:
                device.sweep(1_000_000, 5_000_000, 5)
            self.assertEqual(exc.exception.code, 4)
            self.assertEqual(device.version(), "f072-v1")

    def test_read_timeout_before_done_never_returns_partial_data(self):
        with NanoVNA(PeerStream(lambda n, _: peer_data(n, 0, LINKED_ROWS)), timeout=0.05) as device:
            with self.assertRaises(ResponseTimeout):
                device.sweep(1_000_000, 5_000_000, 5)

    def test_partial_write_timeout_resynchronizes_on_next_explicit_request(self):
        class WriteTimeoutPeer(PeerStream):
            def write(self, data):
                if self.outgoing and not self.requests and not getattr(self, "failed", False):
                    self.failed = True
                    raise TimeoutError("deliberate incomplete write")
                return super().write(data)

        stream = WriteTimeoutPeer(write_size=2)
        with NanoVNA(stream) as device:
            with self.assertRaises(ResponseTimeout):
                device.version()
            self.assertEqual(len(stream.requests), 0)
            self.assertEqual(device.version(), "f072-v1")
            self.assertEqual(len(stream.requests), 1)

    def test_disconnect_prevents_further_writes(self):
        stream = PeerStream()
        with patch.object(stream, "read", side_effect=OSError("unplugged")), NanoVNA(stream) as device:
            with self.assertRaisesRegex(TransportError, "unplugged"):
                device.version()
            with self.assertRaisesRegex(TransportError, "Open a new connection"):
                device.version()
            self.assertEqual(len(stream.requests), 1)
        self.assertTrue(stream.closed)

    def test_no_id_reuse_after_wrap(self):
        stream = PeerStream()
        with patch("nanovna_serial.client.secrets.randbelow", return_value=0xFFFF), NanoVNA(stream) as device:
            self.assertEqual(device.version(), "f072-v1")
            self.assertEqual(device.version(), "f072-v1")
            self.assertEqual([n for _, n, _ in stream.requests], [0xFFFF, 0])
            device._issued = 65536
            with self.assertRaisesRegex(TransportError, "request IDs"):
                device.version()
        self.assertEqual(len(stream.requests), 2)

    def test_pyserial_open_and_close_use_selected_port(self):
        stream = PeerStream()
        with patch("serial.Serial", return_value=stream) as serial:
            with NanoVNA.open("/dev/ttyACM7", timeout=0.5) as device:
                self.assertEqual(device.version(), "f072-v1")
            serial.assert_called_once_with("/dev/ttyACM7", baudrate=115200, timeout=0, write_timeout=0.5)
        self.assertTrue(stream.closed)

    def test_cli_prints_only_complete_sweep_as_csv(self):
        stdout = io.StringIO()
        with patch.object(NanoVNA, "open", return_value=NanoVNA(PeerStream())), redirect_stdout(stdout):
            self.assertEqual(main(["--port", "test", "sweep", "1000000", "5000000", "5"]), 0)
        lines = list(csv.reader(io.StringIO(stdout.getvalue())))
        self.assertEqual(lines[0], ["frequency_hz", "s11_real", "s11_imag", "s21_real", "s21_imag"])
        self.assertEqual(len(lines), 6)
        self.assertEqual(int(lines[-1][0]), 5_000_000)
        self.assertNotEqual(float(lines[-1][1]), float(lines[-1][3]))

        stdout = io.StringIO()
        stderr = io.StringIO()
        failing = NanoVNA(PeerStream(lambda n, _: peer_frame(0xFF, n, b"\x03")))
        with patch.object(NanoVNA, "open", return_value=failing), redirect_stdout(stdout), redirect_stderr(stderr):
            self.assertEqual(main(["--port", "test", "sweep", "1", "2", "2"]), 1)
        self.assertEqual(stdout.getvalue(), "")
        self.assertIn("device busy", stderr.getvalue())

    def test_s1p_uses_measured_frequency_and_complex_reflection(self):
        rows = [(1234, -0.5, 0.25, 0.75, -1.0)]
        peer = PeerStream(lambda n, _: peer_data(n, 0, rows) + peer_done(n, 1))
        stdout = io.StringIO()
        with patch.object(NanoVNA, "open", return_value=NanoVNA(peer)), redirect_stdout(stdout):
            self.assertEqual(main(["--port", "test", "sweep", "--format", "s1p", "1200", "1300", "1"]), 0)
        self.assertEqual(stdout.getvalue().splitlines(), ["# Hz S RI R 50", "1234 -0.5 0.25"])

    def test_s1p_validation_precedes_output(self):
        for hz, imag in [(100, 0), (99, 0), (101, float("nan")), (101, float("inf"))]:
            with self.subTest(hz=hz, imag=imag):
                rows = [(100, 0, 0, 1, 0), (hz, 1, imag, 1, 0)]
                peer = PeerStream(lambda n, _: peer_data(n, 0, rows) + peer_done(n, 2))
                stdout = io.StringIO()
                with patch.object(NanoVNA, "open", return_value=NanoVNA(peer)), redirect_stdout(stdout), redirect_stderr(io.StringIO()):
                    self.assertEqual(main(["--port", "test", "sweep", "100", "101", "2", "--format", "s1p"]), 1)
                self.assertEqual(stdout.getvalue(), "")

    def test_rocker_status_cli_and_invalid_snapshots(self):
        for raw, flags, valid in [(4, 2, True), (1, 0, False), (0, 3, False)]:
            with self.subTest(raw=raw, flags=flags):
                peer = PeerStream()
                device = NanoVNA(peer)
                response = struct.pack("<BB7H", raw, flags, 12, 65535, 8, 2, 3, 4, 1)
                def reply(data):
                    kind, request_id, payload = peer_request(data.strip(b"\0"))
                    self.assertEqual((kind, payload), (4, b""))
                    peer.incoming.extend(peer_frame(0x85, request_id, response))
                    return len(data)
                peer.write = reply
                if not valid:
                    with self.assertRaises(ProtocolError):
                        device.rocker_status()
                    continue
                stdout = io.StringIO()
                with patch.object(NanoVNA, "open", return_value=device), redirect_stdout(stdout):
                    self.assertEqual(main(["--port", "test", "rocker-status"]), 0)
                self.assertEqual(json.loads(stdout.getvalue()), {
                    "contact_mask": 4, "running": False, "calibration_menu": True,
                    "transitions": [12, 65535, 8], "clicks": [2, 3, 4], "rejected": 1,
                })

    def test_old_firmware_reports_status_unsupported_and_remains_usable(self):
        with NanoVNA(PeerStream()) as device:
            with self.assertRaises(DeviceError) as error:
                device.calibration_status()
            self.assertEqual(error.exception.code, 1)
            with self.assertRaises(DeviceError) as error:
                device.rocker_status()
            self.assertEqual(error.exception.code, 1)
            self.assertEqual(device.version(), "f072-v1")


if __name__ == "__main__":
    unittest.main()
