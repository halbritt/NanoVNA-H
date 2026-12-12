"""Read instrument status or export a headless NanoVNA sweep."""

import argparse
import csv
from dataclasses import asdict
import json
import math
import sys

from .client import DEFAULT_TIMEOUT
from . import NanoVNA, NanoVNAError


def _write_s1p(points):
    lines = ["# Hz S RI R 50"]
    previous_hz = 0
    for point in points:
        if point.frequency_hz <= previous_hz:
            raise ValueError("Touchstone frequencies must be positive and strictly increasing")
        if not (math.isfinite(point.s11.real) and math.isfinite(point.s11.imag)):
            raise ValueError("Touchstone S11 must be finite")
        lines.append(f"{point.frequency_hz} {point.s11.real} {point.s11.imag}")
        previous_hz = point.frequency_hz
    print("\n".join(lines))


def main(argv: list[str] | None = None) -> int:
    parser = argparse.ArgumentParser(prog="nanovna-serial", description=__doc__)
    parser.add_argument("--port", required=True, help="USB CDC port, such as /dev/ttyACM0 or COM3")
    parser.add_argument("--timeout", type=float, default=DEFAULT_TIMEOUT, help="Deadline per request in seconds")
    commands = parser.add_subparsers(dest="command", required=True)
    commands.add_parser("version", help="Read firmware version")
    commands.add_parser("rocker-status", help="Read switch contacts and click counters as JSON")
    commands.add_parser("cal-status", help="Read the active calibration and last scan corrections as JSON")
    sweep = commands.add_parser("sweep", help="Export a sweep as CSV or one-port Touchstone")
    sweep.add_argument("--format", choices=("csv", "s1p"), default="csv")
    sweep.add_argument("start_hz", type=int)
    sweep.add_argument("stop_hz", type=int)
    sweep.add_argument("count", type=int)
    args = parser.parse_args(argv)
    try:
        with NanoVNA.open(args.port, timeout=args.timeout) as device:
            if args.command == "version":
                print(device.version())
            elif args.command == "rocker-status":
                print(json.dumps(asdict(device.rocker_status()), indent=2))
            elif args.command == "cal-status":
                print(json.dumps(asdict(device.calibration_status()), indent=2))
            else:
                points = device.sweep(args.start_hz, args.stop_hz, args.count)
                if args.format == "s1p":
                    _write_s1p(points)
                    return 0
                writer = csv.writer(sys.stdout)
                writer.writerow(("frequency_hz", "s11_real", "s11_imag", "s21_real", "s21_imag"))
                writer.writerows((p.frequency_hz, p.s11.real, p.s11.imag, p.s21.real, p.s21.imag) for p in points)
    except (NanoVNAError, ValueError) as exc:
        print(f"nanovna-serial: {exc}", file=sys.stderr)
        return 1
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
