"""Wire framing for the headless F072 serial interface."""

import binascii
from dataclasses import dataclass
from enum import IntEnum
from struct import Struct

VERSION = 1
MAX_DECODED = 192
# COBS adds one byte below 254 decoded bytes, plus the separate delimiter.
MAX_ENCODED = MAX_DECODED + 1
MAX_POINTS = 101
MAX_DATA_POINTS = 8
HEADER = Struct("<BBH")
U16 = Struct("<H")
SWEEP_ARGS = Struct("<IIH")
ROCKER_STATUS_FIELDS = Struct("<BB7H")
CAL_STATUS_FIELDS = Struct("<HHIIHHH")
POINT = Struct("<Iffff")


class Message(IntEnum):
    HELLO = 0x01
    SWEEP = 0x02
    CAL_STATUS = 0x03
    ROCKER_STATUS = 0x04
    ROCKER_STATUS_REPLY = 0x85
    CAL_STATUS_REPLY = 0x84
    HELLO_REPLY = 0x81
    DATA = 0x82
    DONE = 0x83
    ERROR = 0xFF


class NanoVNAError(Exception):
    """A client, transport, or device error."""


class ProtocolError(NanoVNAError):
    """A frame failed the wire protocol checks."""


@dataclass(frozen=True, slots=True)
class Frame:
    kind: int
    request_id: int
    payload: bytes


def crc16(data: bytes) -> int:
    return binascii.crc_hqx(data, 0xFFFF)


def encode(kind: Message, request_id: int, payload: bytes) -> bytes:
    if len(payload) > MAX_DECODED - HEADER.size - U16.size:
        raise ValueError("Frame payload exceeds the v1 limit")
    raw = HEADER.pack(VERSION, kind, request_id) + payload
    raw += U16.pack(crc16(raw))

    packet = bytearray(b"\0")
    marker = 0
    for byte in raw:
        if byte:
            packet.append(byte)
        else:
            packet[marker] = len(packet) - marker
            marker = len(packet)
            packet.append(0)
    packet[marker] = len(packet) - marker
    packet.append(0)
    return bytes(packet)


def decode(packet: bytes) -> Frame:
    """Decode one packet, with its delimiter already removed."""
    if not packet or len(packet) > MAX_ENCODED or b"\0" in packet:
        raise ProtocolError("Invalid COBS packet size or delimiter")
    raw = bytearray()
    pos = 0
    while pos < len(packet):
        end = pos + packet[pos]
        if end > len(packet):
            raise ProtocolError("Truncated COBS block")
        raw.extend(packet[pos + 1:end])
        if end < len(packet):
            # A full 0xff block would exceed MAX_DECODED.
            raw.append(0)
        pos = end
    if not HEADER.size + U16.size <= len(raw) <= MAX_DECODED:
        raise ProtocolError("Invalid decoded frame size")
    body = bytes(raw[:-U16.size])
    (received_crc,) = U16.unpack_from(raw, len(body))
    if crc16(body) != received_crc:
        raise ProtocolError("Frame CRC mismatch")
    version, kind, request_id = HEADER.unpack_from(body)
    if version != VERSION:
        raise ProtocolError(f"Unsupported protocol version {version}")
    return Frame(kind, request_id, body[HEADER.size:])
