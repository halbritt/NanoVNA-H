"""Drive the real F072 binary handlers with the installed Python client."""

import argparse
import hashlib
import json
from pathlib import Path
import sys

from nanovna_serial import DeviceError, NanoVNA, ProtocolError
from nanovna_serial.protocol import Message, decode
from test_serial import peer_frame, peer_request


def verify(elf: Path, checks: Path, out: Path) -> None:
    sys.path.insert(0, str(checks.resolve()))
    from headless_device import LinkedF072
    from instrument_stack import SCAN_GAMMAS, expected_gamma, scan_tone

    class FragmentedLink(LinkedF072):
        fault = None

        def write(self, data):
            return super().write(data[:3])

        def read(self, size):
            if self.fault and not self.tx:
                self.until_output()
                if self.tx:
                    assert self.tx.endswith(b"\0")
                    frame = decode(bytes(self.tx[:-1]))
                    if frame.kind == Message.DATA:
                        if self.fault == "crc":
                            self.tx[:] = peer_frame(frame.kind, frame.request_id, frame.payload, corrupt_crc=True)
                        else:
                            self.tx[:] = self.tx[:7] + b"\0"
                        self.fault = None
            return super().read(size)

    start, stop, count = 10_000_000, 12_000_000, 101
    expected_hz = list(range(start, stop + 1, (stop - start) // (count - 1)))
    expected = tuple(expected_gamma(scan_tone(gamma)) for gamma in SCAN_GAMMAS)
    out.mkdir(parents=True)
    link = FragmentedLink(elf)
    failures = {}
    try:
        with NanoVNA(link, timeout=15) as device:
            info = device.hello()
            assert info.max_points == count
            points = device.sweep(start, stop, count)
            assert [point.frequency_hz for point in points] == expected_hz
            for point in points:
                assert abs(point.s11 - expected[0]) <= 2e-6 and abs(point.s21 - expected[1]) <= 2e-6, point
            assert all(link.selects), link.selects

            for fault in ("crc", "truncated"):
                link.fault = fault
                try:
                    device.sweep(start, stop, 9)
                except ProtocolError as exc:
                    assert link.fault is None
                    failures[fault] = str(exc)
                else:
                    raise AssertionError(f"Client accepted {fault} response")
                # The device can finish its earlier sweep. Leave the old frames
                # queued so the next request exercises reply ID filtering.
                for _ in range(20):
                    link.until_output()
                    if link.reason == "idle":
                        break
                else:
                    raise AssertionError("Interrupted sweep did not become idle")
                assert device.version() == info.firmware_version

            link.audio = False
            try:
                device.sweep(start, stop, 2)
            except DeviceError as exc:
                assert exc.code == 4
                failures["acquisition"] = str(exc)
            else:
                raise AssertionError("Device reported a completed sweep with stopped audio")
            link.audio = True
            assert device.sweep(start, stop, 2) == (points[0], points[-1])

        ids = [peer_request(packet)[1] for packet in link.in_frames.split(b"\0") if packet]
        assert len(ids) == len(set(ids))
        result = {
            "elf_sha256": hashlib.sha256(elf.read_bytes()).hexdigest(),
            "firmware_version": info.firmware_version,
            "count": len(points),
            "first_hz": points[0].frequency_hz,
            "last_hz": points[-1].frequency_hz,
            "s11": [points[0].s11.real, points[0].s11.imag],
            "s21": [points[0].s21.real, points[0].s21.imag],
            "requests": len(ids),
            "controls": failures,
        }
        (out / "linked.json").write_text(json.dumps(result, indent=2) + "\n")
        print(json.dumps(result, indent=2))
    finally:
        (out / "host-requests.bin").write_bytes(link.in_frames)
        (out / "device-replies.bin").write_bytes(link.out_frames)


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--elf", type=Path, required=True)
    parser.add_argument("--checks", type=Path, required=True, help="The paired firmware checkout's rust/checks")
    parser.add_argument("--artifacts", type=Path, required=True, help="A fresh scratch directory")
    args = parser.parse_args()
    verify(args.elf, args.checks, args.artifacts)
