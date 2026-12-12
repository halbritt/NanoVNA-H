"""Synchronous USB CDC client for the headless F072 NanoVNA."""

from dataclasses import dataclass
import math
import operator
import secrets
from threading import Lock
from time import monotonic, sleep
from typing import Protocol

from .protocol import (
    CAL_STATUS_FIELDS, MAX_DATA_POINTS, MAX_ENCODED, MAX_POINTS, POINT, ROCKER_STATUS_FIELDS, SWEEP_ARGS, U16,
    Frame, Message, NanoVNAError, ProtocolError, decode, encode,
)

DEFAULT_TIMEOUT = 10.0
_POLL_DELAY = 0.002
_REQUEST_IDS = 1 << 16
_DEVICE_ERRORS = {
    1: "unsupported operation",
    2: "invalid arguments",
    3: "device busy",
    4: "acquisition failure",
}


class SerialStream(Protocol):
    """A byte stream with nonblocking or individually bounded I/O."""

    def read(self, size: int) -> bytes: ...

    def write(self, data: bytes) -> int: ...

    def close(self) -> None: ...


class TransportError(NanoVNAError):
    """The serial connection is unusable and must be reopened."""


class ResponseTimeout(TimeoutError, NanoVNAError):
    """An operation exceeded its I/O deadline."""


class DeviceError(NanoVNAError):
    def __init__(self, code: int):
        self.code = code
        super().__init__(f"Device error {code}: {_DEVICE_ERRORS[code]}")


@dataclass(frozen=True, slots=True)
class DeviceInfo:
    max_points: int
    firmware_version: str


@dataclass(frozen=True, slots=True)
class ScanCorrections:
    request_id: int
    calibration_applied: bool
    interpolated: bool
    electrical_delay_s11: bool
    electrical_delay_s21: bool
    transmission_offset: bool


@dataclass(frozen=True, slots=True)
class RockerStatus:
    """Raw PA1..3 levels and wrapping counters in left, center, right order."""
    contact_mask: int
    running: bool
    calibration_menu: bool
    transitions: tuple[int, int, int]
    clicks: tuple[int, int, int]
    rejected: int


@dataclass(frozen=True, slots=True)
class CalibrationStatus:
    slot: int | None
    status_bits: int
    calibration_enabled: bool
    start_hz: int
    stop_hz: int
    points: int
    last_scan: ScanCorrections | None


@dataclass(frozen=True, slots=True)
class SweepPoint:
    frequency_hz: int
    s11: complex
    s21: complex


def _finite_timeout(value: float) -> float:
    if isinstance(value, bool) or not math.isfinite(value) or value <= 0:
        raise ValueError("timeout must be positive and finite")
    return float(value)


def _integer(value: int, name: str) -> int:
    try:
        if not isinstance(value, bool):
            return operator.index(value)
    except TypeError:
        pass
    raise ValueError(f"{name} must be an integer")


def _remaining(deadline: float, phase: str) -> float:
    remaining = deadline - monotonic()
    if remaining <= 0:
        raise ResponseTimeout(f"Timed out {phase}")
    return remaining


class NanoVNA:
    """Own a serial stream and serialize operations on a single connection."""

    def __init__(self, stream: SerialStream, *, timeout: float = DEFAULT_TIMEOUT):
        self._timeout = _finite_timeout(timeout)
        self._stream = stream
        self._write = self._stream_write
        self._lock = Lock()
        self._closed = False
        self._broken = False
        self._next_id = secrets.randbelow(_REQUEST_IDS)
        self._issued = 0
        self._info: DeviceInfo | None = None
        self._incoming = bytearray()
        self._discard_to_delimiter = False
        self._write_delimiter = False

    @classmethod
    def open(cls, port: str, *, timeout: float = DEFAULT_TIMEOUT) -> "NanoVNA":
        """Open the explicitly selected USB CDC port via pySerial."""
        import serial

        timeout = _finite_timeout(timeout)
        if not port:
            raise ValueError("A serial port is required")
        try:
            stream = serial.Serial(port, baudrate=115200, timeout=0, write_timeout=timeout)
        except OSError as exc:
            raise TransportError(f"Could not open serial port {port!r}: {exc}") from exc
        client = cls(stream, timeout=timeout)

        def write(data: bytes, remaining: float) -> int:
            stream.write_timeout = remaining
            try:
                return stream.write(data)
            except serial.SerialTimeoutException as exc:
                raise TimeoutError("Serial write timed out") from exc

        client._write = write
        return client

    def __enter__(self) -> "NanoVNA":
        return self

    def __exit__(self, *_exc) -> None:
        self.close()

    def close(self) -> None:
        with self._lock:
            if self._closed:
                return
            self._closed = True
            try:
                self._stream.close()
            except OSError as exc:
                raise TransportError(f"Could not close serial port: {exc}") from exc

    def hello(self) -> DeviceInfo:
        """Read the device's sweep limit and firmware version."""
        with self._lock:
            return self._hello()

    def rocker_status(self) -> RockerStatus:
        """Read the rocker without leaving the calibration menu."""
        with self._lock:
            request_id, deadline = self._request(Message.ROCKER_STATUS)
            frame = self._response(request_id, deadline)
            if frame.kind != Message.ROCKER_STATUS_REPLY or len(frame.payload) != ROCKER_STATUS_FIELDS.size:
                raise ProtocolError("Invalid ROCKER_STATUS_REPLY")
            raw, flags, *counts = ROCKER_STATUS_FIELDS.unpack(frame.payload)
            if raw & ~0x0E or flags not in (0, 1, 2):
                raise ProtocolError("Invalid rocker state")
            return RockerStatus(raw, bool(flags & 1), bool(flags & 2), tuple(counts[:3]),
                                tuple(counts[3:6]), counts[6])

    def calibration_status(self) -> CalibrationStatus:
        """Read the loaded calibration and corrections used for the latest scan."""
        with self._lock:
            request_id, deadline = self._request(Message.CAL_STATUS)
            frame = self._response(request_id, deadline)
            if frame.kind != Message.CAL_STATUS_REPLY or len(frame.payload) != CAL_STATUS_FIELDS.size:
                raise ProtocolError("Invalid CAL_STATUS_REPLY")
            slot, bits, start, stop, points, scan_id, mask = CAL_STATUS_FIELDS.unpack(frame.payload)
            # On an unusable interpolation grid the sweep keeps identity error terms.
            valid_grid = 1 <= points <= MAX_POINTS and start <= stop
            applied = bool(mask & 0x20) and valid_grid
            scan = ScanCorrections(
                request_id=scan_id, calibration_applied=applied, interpolated=applied and bool(mask & 0x40),
                electrical_delay_s11=bool(mask & 0x04), electrical_delay_s21=bool(mask & 0x08),
                transmission_offset=bool(mask & 0x10),
            ) if mask else None
            return CalibrationStatus(None if slot == 0xFFFF else slot, bits, bool(bits & 0x100),
                                     start, stop, points, scan)

    def version(self) -> str:
        return self.hello().firmware_version

    def sweep(self, start_hz: int, stop_hz: int, count: int) -> tuple[SweepPoint, ...]:
        """Collect a complete two-channel sweep using the reported frequencies."""
        start_hz = _integer(start_hz, "start_hz")
        stop_hz = _integer(stop_hz, "stop_hz")
        count = _integer(count, "count")
        if not 1 <= start_hz <= stop_hz <= 0xFFFFFFFF:
            raise ValueError("Frequencies must be ordered positive u32 values in Hz")
        if not 1 <= count <= MAX_POINTS:
            raise ValueError(f"count must be between 1 and {MAX_POINTS}")
        with self._lock:
            info = self._info if self._info is not None else self._hello()
            if count > info.max_points:
                raise ValueError(f"Device supports at most {info.max_points} points")
            args = SWEEP_ARGS.pack(start_hz, stop_hz, count)
            request_id, deadline = self._request(Message.SWEEP, args)
            points: list[SweepPoint] = []
            while True:
                frame = self._response(request_id, deadline)
                if frame.kind == Message.DONE:
                    if len(frame.payload) != U16.size:
                        raise ProtocolError("Invalid DONE length")
                    (total,) = U16.unpack(frame.payload)
                    if total != count or len(points) != total:
                        raise ProtocolError("DONE does not cover the requested points")
                    return tuple(points)
                if frame.kind != Message.DATA:
                    raise ProtocolError(f"Unexpected sweep response type {frame.kind:#04x}")
                self._add_points(points, frame.payload, count)

    def _hello(self) -> DeviceInfo:
        request_id, deadline = self._request(Message.HELLO)
        frame = self._response(request_id, deadline)
        if frame.kind != Message.HELLO_REPLY or len(frame.payload) <= U16.size:
            raise ProtocolError("Invalid HELLO_REPLY")
        (max_points,) = U16.unpack_from(frame.payload)
        if not 1 <= max_points <= MAX_POINTS:
            raise ProtocolError(f"Invalid device point limit {max_points}")
        try:
            version = frame.payload[U16.size:].decode("utf-8")
        except UnicodeDecodeError as exc:
            raise ProtocolError("Firmware version is not valid UTF-8") from exc
        self._info = DeviceInfo(max_points, version)
        return self._info

    @staticmethod
    def _add_points(points: list[SweepPoint], payload: bytes, requested: int) -> None:
        size = len(payload) - U16.size
        if not POINT.size <= size <= POINT.size * MAX_DATA_POINTS or size % POINT.size:
            raise ProtocolError("Invalid DATA length")
        (first,) = U16.unpack_from(payload)
        if first != len(points) or first + size // POINT.size > requested:
            raise ProtocolError("DATA indices overlap, leave a gap, or exceed the sweep")
        for hz, re11, im11, re21, im21 in POINT.iter_unpack(payload[U16.size:]):
            points.append(SweepPoint(hz, complex(re11, im11), complex(re21, im21)))

    def _stream_write(self, data: bytes, _remaining_time: float) -> int:
        return self._stream.write(data)

    def _request(self, kind: Message, payload: bytes = b"") -> tuple[int, float]:
        if self._closed or self._broken:
            raise TransportError("Serial connection is closed or unusable. Open a new connection.")
        if self._issued == _REQUEST_IDS:
            raise TransportError("All request IDs have been used. Open a new connection.")
        request_id = self._next_id
        self._next_id = (request_id + 1) % _REQUEST_IDS
        self._issued += 1
        deadline = monotonic() + self._timeout
        data = encode(kind, request_id, payload)
        if self._write_delimiter:
            # A previous incomplete request must end before this new request.
            data = b"\0" + data
        self._write_delimiter = True
        sent = 0
        while sent < len(data):
            remaining = _remaining(deadline, "writing request")
            try:
                written = self._write(data[sent:], remaining)
            except TimeoutError as exc:
                raise ResponseTimeout("Timed out writing request") from exc
            except OSError as exc:
                self._broken = True
                raise TransportError(f"Serial write failed: {exc}") from exc
            if type(written) is not int or not 0 <= written <= len(data) - sent:
                self._broken = True
                raise TransportError("Serial stream returned an invalid write count")
            if written == 0:
                sleep(min(_POLL_DELAY, remaining))
            sent += written
        self._write_delimiter = False
        return request_id, deadline

    def _response(self, request_id: int, deadline: float) -> Frame:
        while True:
            try:
                frame = self._next_frame(deadline)
            except ResponseTimeout:
                if self._incoming and 0 not in self._incoming:
                    self._incoming.clear()
                    self._discard_to_delimiter = True
                raise
            if frame.request_id != request_id:
                continue
            if frame.kind == Message.ERROR:
                if len(frame.payload) != 1 or frame.payload[0] not in _DEVICE_ERRORS:
                    raise ProtocolError("Invalid ERROR payload")
                raise DeviceError(frame.payload[0])
            return frame

    def _next_frame(self, deadline: float) -> Frame:
        while True:
            remaining = _remaining(deadline, "waiting for response")
            if self._discard_to_delimiter:
                end = self._incoming.find(0)
                if end >= 0:
                    del self._incoming[:end + 1]
                    self._discard_to_delimiter = False
                else:
                    self._incoming.clear()
            end = self._incoming.find(0)
            if end >= 0:
                packet = bytes(self._incoming[:end])
                del self._incoming[:end + 1]
                if packet:
                    return decode(packet)
                continue
            if len(self._incoming) > MAX_ENCODED:
                self._incoming.clear()
                self._discard_to_delimiter = True
                raise ProtocolError("Received oversized frame")
            try:
                data = self._stream.read(MAX_ENCODED + 1)
            except TimeoutError as exc:
                raise ResponseTimeout("Timed out reading response") from exc
            except OSError as exc:
                self._broken = True
                raise TransportError(f"Serial read failed: {exc}") from exc
            if not isinstance(data, bytes) or len(data) > MAX_ENCODED + 1:
                self._broken = True
                raise TransportError("Serial stream returned invalid read data")
            self._incoming.extend(data)
            if not data:
                sleep(min(_POLL_DELAY, remaining))
