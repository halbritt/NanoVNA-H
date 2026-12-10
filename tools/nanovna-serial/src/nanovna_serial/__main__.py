"""Read firmware version or write a frequency sweep to CSV."""

import argparse
import csv
import sys

from .client import DEFAULT_TIMEOUT
from . import NanoVNA, NanoVNAError


def main(argv: list[str] | None = None) -> int:
    parser = argparse.ArgumentParser(prog="nanovna-serial", description=__doc__)
    parser.add_argument("--port", required=True, help="USB CDC port, such as /dev/ttyACM0 or COM3")
    parser.add_argument("--timeout", type=float, default=DEFAULT_TIMEOUT, help="Deadline per request in seconds")
    commands = parser.add_subparsers(dest="command", required=True)
    commands.add_parser("version", help="Read firmware version")
    sweep = commands.add_parser("sweep", help="Print a two-channel sweep as CSV")
    sweep.add_argument("start_hz", type=int)
    sweep.add_argument("stop_hz", type=int)
    sweep.add_argument("count", type=int)
    args = parser.parse_args(argv)
    try:
        with NanoVNA.open(args.port, timeout=args.timeout) as device:
            if args.command == "version":
                print(device.version())
            else:
                points = device.sweep(args.start_hz, args.stop_hz, args.count)
                writer = csv.writer(sys.stdout)
                writer.writerow(("frequency_hz", "s11_real", "s11_imag", "s21_real", "s21_imag"))
                writer.writerows((p.frequency_hz, p.s11.real, p.s11.imag, p.s21.real, p.s21.imag) for p in points)
    except (NanoVNAError, ValueError) as exc:
        print(f"nanovna-serial: {exc}", file=sys.stderr)
        return 1
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
