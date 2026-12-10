# NanoVNA-H serial client

This package controls the headless Rust F072 over its USB CDC ACM framed
binary v1 interface. Select the port assigned by your operating system
and keep it exclusive to the client during a session.

From the repository root, with Python 3.10 or later in a virtual environment:

```sh
python -m pip install ./tools/nanovna-serial
nanovna-serial --port /dev/ttyACM0 version
nanovna-serial --port /dev/ttyACM0 sweep 1000000 5000000 101 > sweep.csv
```

Use the corresponding port on your system, for example `COM3` on Windows.
The `--timeout` option sets the per-request deadline in seconds.

```python
from nanovna_serial import NanoVNA

with NanoVNA.open("/dev/ttyACM0", timeout=10) as device:
    info = device.hello()
    print(info.firmware_version, info.max_points)
    for point in device.sweep(1_000_000, 5_000_000, min(info.max_points, 51)):
        print(point.frequency_hz, point.s11, point.s21)
```

`NanoVNA(stream)` accepts an already open serial-like object for offline
tests. It takes ownership of the object, which provides `read(size)` returning
up to that many bytes, `write(data)` returning the accepted byte count, and
`close()`. Provide nonblocking or individually bounded I/O; an empty read
means no bytes are currently available.

A sweep returns a tuple of points only after the matching completion frame
and all requested indices arrive. Each point includes the device-reported
integer frequency and complex S11 and S21. The stream may fragment or combine
frames arbitrarily. The client checks COBS framing, CRC, protocol version,
request ID, payload sizes and index coverage.

Invalid frames and incomplete operations raise an exception. A subsequent
explicit request gets a new ID and ignores older valid replies. Recovery from
malformed traffic proceeds at the next delimiter. If the peer omitted that
delimiter, the next frame's delimiter may be needed to establish alignment.
The client never automatically resends an interrupted operation. After a
transport disconnect, close the client and explicitly reopen the port.

Run the offline tests from this directory with:

```sh
PYTHONPATH=src python -B -m unittest discover -s tests -v
```

To check both sides together under Unicorn 2.1.4, use a linked F072
headless instrument and the `rust/checks` directory from its firmware
checkout. From this package directory:

```sh
PYTHONPATH=src "$BOOT_PYTHON" -B tests/linked_f072.py \
  --elf "$HEADLESS_ELF" --checks "$DEVICE_CHECKS" --artifacts "$SCRATCH_DIR"
```

The linked check uses modeled USB queues and distinct I²S stimuli to
verify a 101-point sweep, partial I/O, CRC and truncation rejection,
device acquisition failure, and recovery with fresh request IDs.
