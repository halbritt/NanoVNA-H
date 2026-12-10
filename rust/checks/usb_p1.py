#!/usr/bin/env python3
"""P1 host byte-audit for the NanoVNA USB descriptors (EMBASSY-PORT-PLAN M0/P1, M2).

Encodes the expected wire bytes of the pinned C descriptor set and compares a
candidate descriptor byte string against them, reporting the first differing
offset.  No hardware and no Embassy build are needed: this is the host half of
probe P1 (FEASIBILITY.md section 5.1 and F5).  A candidate produced by the
patched embassy-usb Builder on a host dummy driver is compared with:

    python3 -B checks/usb_p1.py compare --kind config --hex <hex>
    python3 -B checks/usb_p1.py compare --kind device --file <path>

The expected bytes are built field by field below.  Each field cites the
pinned C source line that fixes it.  Line numbers refer to the pinned
baseline copy that checks/c-baseline prints (c-baseline.pin), never to the
working tree.  The `verify-pinned` mode re-reads that pinned copy and fails
if the tokens that fix these fields have moved or changed, so the encoded
expectations cannot drift silently from the baseline.

Descriptor macro expansion follows the pinned ChibiOS hal_usb.h helpers
(word and BCD values are little endian; every descriptor starts with its
length and type bytes).  Verified at authoring time against the pinned
hal_usb.h:98-220 and os/rt/include/ch.h:51-66 (kernel 4.0.0).
"""

import argparse
import re
import subprocess
import sys
from pathlib import Path

ROOT = Path(__file__).resolve().parents[1]

# --- Wire constants (pinned device descriptor block, lines 39-52) ----------
BCD_USB = 0x0110  # line 40
DEVICE_CLASS = 0x02  # line 41, CDC, non-IAD single function
DEVICE_SUB_CLASS = 0x00  # line 42
DEVICE_PROTOCOL = 0x00  # line 43
MAX_PACKET_SIZE_0 = 0x40  # line 44
VENDOR_ID = 0x0483  # line 45
PRODUCT_ID = 0x5740  # line 46
BCD_DEVICE = 0x0200  # line 47
STR_MANUFACTURER = 1  # lines 23-28 and 48
STR_PRODUCT = 2  # lines 23-28 and 49
STR_SERIAL = 3  # lines 23-28 and 50
NUM_CONFIGURATIONS = 1  # line 51

# --- Configuration constants (pinned configuration block, lines 63-137) ----
CONFIG_TOTAL_LENGTH = 67  # line 65
NUM_INTERFACES = 0x02  # line 66
CONFIGURATION_VALUE = 0x01  # line 67
BM_ATTRIBUTES = 0xC0  # line 69, self powered (bit7 reserved set + bit6)
MAX_POWER_MA = 500  # line 70, encoded as 500/2 in 2 mA units
EP_INTERRUPT_IN = 0x82  # line 112: EP2 | 0x80, 8 bytes, interval 0xFF
EP_BULK_OUT = 0x01  # line 128: EP1, 64 bytes
EP_BULK_IN = 0x81  # line 133: EP1 | 0x80, 64 bytes

# M2 builder buffer sizes (EMBASSY-PORT-PLAN M2).  The 12 byte BOS buffer is
# the 5 byte BOS header plus the 7 byte USB 2.0 extension capability that
# stock embassy-usb 0.6.0 Builder::new writes unconditionally, even though
# the BOS request itself must stall for bcdUSB 0x0110 (see BOS_EXPECTATION).
BUILDER_BUFFERS = {"config_desc": 72, "bos_desc": 12, "control_buf": 64}
BOS_WRITTEN_LENGTH = 12  # 5 byte header + 7 byte capability

# GET_DESCRIPTOR(BOS) expectation, as data.  BOS exists only from USB 2.1
# composite/BOS rules onward; the plan gates the request to STALL when
# bcdUSB is below 0x0201 (EMBASSY-PORT-PLAN section 0 item 3, section 3.2
# USB row, M0 P1).  The pinned C get_descriptor returns NULL for every type
# it does not list, BOS included (pinned lines 241-262), which the ChibiOS
# stack answers with a stall.
BOS_EXPECTATION = {
    "descriptor_type": 0x0F,
    "stall_below_bcd_usb": 0x0201,
    "expected_for_this_device": "STALL",
    "bcd_usb": BCD_USB,
}

# GET_DESCRIPTOR(DEVICE_QUALIFIER) expectation, as data.  A device qualifier
# is a USB 2.0 high-speed concept, so it stalls whenever bcdUSB is below
# 0x0200 (lead decision, W1 lane).  The pinned C get_descriptor returns NULL
# for it too (pinned lines 241-262), which the ChibiOS stack stalls.
QUALIFIER_EXPECTATION = {
    "descriptor_type": 0x06,
    "stall_below_bcd_usb": 0x0200,
    "expected_for_this_device": "STALL",
    "bcd_usb": BCD_USB,
}


def word(value):
    """Little endian u16, as the pinned USB_DESC_WORD and USB_DESC_BCD do."""
    return bytes((value & 0xFF, (value >> 8) & 0xFF))


def device_descriptor():
    """18 byte device descriptor (pinned lines 39-52)."""
    return b"".join((
        bytes((18, 0x01)),
        word(BCD_USB),
        bytes((DEVICE_CLASS, DEVICE_SUB_CLASS, DEVICE_PROTOCOL, MAX_PACKET_SIZE_0)),
        word(VENDOR_ID),
        word(PRODUCT_ID),
        word(BCD_DEVICE),
        bytes((STR_MANUFACTURER, STR_PRODUCT, STR_SERIAL, NUM_CONFIGURATIONS)),
    ))


def _interface(number, endpoints, klass, sub_class):
    return bytes((9, 0x04, number, 0x00, endpoints, klass, sub_class, 0x00, 0x00))


def _endpoint(address, attributes, max_packet, interval):
    return b"".join((bytes((7, 0x05, address, attributes)), word(max_packet), bytes((interval,))))


def config_descriptor():
    """67 byte configuration descriptor tree (pinned lines 63-137)."""
    return b"".join((
        # Configuration, lines 65-70.
        b"".join((bytes((9, 0x02)), word(CONFIG_TOTAL_LENGTH),
                  bytes((NUM_INTERFACES, CONFIGURATION_VALUE, 0x00,
                         BM_ATTRIBUTES, MAX_POWER_MA // 2)))),
        _interface(0x00, 0x01, 0x02, 0x02),  # comm interface, lines 72-82
        b"".join((bytes((5, 0x24, 0x00)), word(0x0110))),  # Header, lines 84-88
        bytes((5, 0x24, 0x01, 0x00, 0x01)),  # Call Management, lines 90-95
        bytes((4, 0x24, 0x02, 0x02)),  # ACM, lines 97-101
        bytes((5, 0x24, 0x06, 0x00, 0x01)),  # Union, lines 103-110
        _endpoint(EP_INTERRUPT_IN, 0x03, 0x0008, 0xFF),  # lines 112-115
        _interface(0x01, 0x02, 0x0A, 0x00),  # data interface, lines 117-126
        _endpoint(EP_BULK_OUT, 0x02, 0x0040, 0x00),  # lines 128-131
        _endpoint(EP_BULK_IN, 0x02, 0x0040, 0x00),  # lines 133-136
    ))


def string_descriptor(text):
    """USB string descriptor: length, type 3, UTF-16LE without terminator."""
    body = text.encode("utf-16-le")
    return bytes((2 + len(body), 0x03)) + body


def lang_descriptor():
    """String 0, US English 0x0409 (pinned lines 150-154)."""
    return b"".join((bytes((4, 0x03)), word(0x0409)))


# String 1, pinned lines 159-163.  String 2, lines 168-178: the F303 (H4)
# build appends "4"; the Embassy port targets the H4, the H form is kept so
# the same harness can audit the F072 variant.
MANUFACTURER = "nanovna.com"
PRODUCT_H4 = "NanoVNA-H4"
PRODUCT_H = "NanoVNA-H"

# String 3 fallback, pinned lines 183-189: the three ChibiOS kernel version
# digits with no separators.  The pinned rt kernel is 4.0.0, hence "400".
SERIAL_FALLBACK = "400"

_MASK32 = 0xFFFF_FFFF
UID_RADIX_BITS = 5  # pinned line 203
UID_SERIAL_CHARS = 64 // UID_RADIX_BITS  # pinned line 204: 12 chars


def uid_serial_text(uid_words):
    """12 char UID serial text (`0-9A-V`, least significant digit first).

    A line by line transcription of the pinned mixing at lines 215-232.
    All arithmetic wraps at 32 bits, as the C uint32_t operations do.
    """
    id0, id1, id2 = (w & _MASK32 for w in uid_words)
    lo = id0 ^ ((id2 * 0x9E37_79B1) & _MASK32)  # line 220
    hi = id1 ^ (((id2 << 16) & _MASK32) | (id2 >> 16)) ^ ((id0 * 0x85EB_CA77) & _MASK32)  # line 221
    lo ^= hi >> 13  # line 222
    hi = (hi + ((lo * 0xC2B2_AE3D) & _MASK32)) & _MASK32  # line 223
    lo ^= hi >> 11  # line 224
    uid = (hi << 32) | lo  # line 225
    chars = []
    for _ in range(UID_SERIAL_CHARS):  # lines 228-232
        c = uid & ((1 << UID_RADIX_BITS) - 1)
        chars.append(chr(ord("0") + c) if c < 0x0A else chr(ord("A") + c - 0x0A))
        uid >>= UID_RADIX_BITS
    return "".join(chars)


def bos_expectation(bcd_usb):
    """Expected answer to GET_DESCRIPTOR(BOS) for a given bcdUSB."""
    return "STALL" if bcd_usb < BOS_EXPECTATION["stall_below_bcd_usb"] else "ACCEPTED"


def qualifier_expectation(bcd_usb):
    """Expected answer to GET_DESCRIPTOR(DEVICE_QUALIFIER) for a given bcdUSB."""
    return "STALL" if bcd_usb < QUALIFIER_EXPECTATION["stall_below_bcd_usb"] else "ACCEPTED"


def expected_map(uid_words=(0, 0, 0)):
    return {
        "device": device_descriptor(),
        "config": config_descriptor(),
        "string0-lang": lang_descriptor(),
        "string1-manufacturer": string_descriptor(MANUFACTURER),
        "string2-product-h4": string_descriptor(PRODUCT_H4),
        "string2-product-h": string_descriptor(PRODUCT_H),
        "string3-serial-fallback": string_descriptor(SERIAL_FALLBACK),
        "string3-serial-uid": string_descriptor(uid_serial_text(uid_words)),
    }


def first_difference(expected, candidate):
    """Offset of the first differing byte, or None when the bytes are equal.

    A length difference after a common prefix reports the first missing or
    extra offset, which is the shorter length.
    """
    for offset, (want, got) in enumerate(zip(expected, candidate)):
        if want != got:
            return offset
    if len(expected) != len(candidate):
        return min(len(expected), len(candidate))
    return None


def compare(name, expected, candidate, out=sys.stdout):
    """Print one comparison line.  Return True only on exact equality."""
    offset = first_difference(expected, candidate)
    if offset is None:
        print(f"{name}: OK ({len(expected)} bytes)", file=out)
        return True
    want = f"0x{expected[offset]:02x}" if offset < len(expected) else "<end>"
    got = f"0x{candidate[offset]:02x}" if offset < len(candidate) else "<end>"
    print(
        f"{name}: MISMATCH at offset {offset}: expected {want}, got {got} "
        f"(expected {len(expected)} bytes, candidate {len(candidate)} bytes)",
        file=out,
    )
    return False


# --- Pinned source anchoring -------------------------------------------------
# Snippets that must still appear, in order, inside each pinned block.  If a
# re-baseline changes a value, verify-pinned fails here first, before any
# candidate is judged against stale expectations.
_DEVICE_ANCHORS = (
    "vcom_device_descriptor_data[18]", "0x0110", "0x02", "0x40",
    "0x0483", "0x5740", "0x0200", "STR_MANUFACTURER", "STR_PRODUCT", "STR_SERIAL",
)
_CONFIG_ANCHORS = (
    "vcom_configuration_descriptor_data[67]", "USB_DESC_CONFIGURATION(67",
    "0xC0", "500 / 2",
    "0x24", "0x00", "0x0110",  # Header functional descriptor
    "0x24", "0x01", "0x00", "0x01",  # Call Management functional descriptor
    "0x24", "0x02", "0x02",  # ACM functional descriptor
    "0x24", "0x06",  # Union functional descriptor
    "USBD1_INTERRUPT_REQUEST_EP|0x80", "0x03", "0x0008", "0xFF",
    "0x0A",  # data interface class
    "USBD1_DATA_AVAILABLE_EP", "0x0040",
    "USBD1_DATA_REQUEST_EP|0x80", "0x0040",
)
_SERIAL_ANCHORS = (
    "CH_KERNEL_MAJOR", "CH_KERNEL_MINOR", "CH_KERNEL_PATCH",
    "UID_RADIX",
    "0x9E3779B1U", "0x85EBCA77U", "hi >> 13", "0xC2B2AE3DU", "hi >> 11",
    "VNA_MODE_USB_UID",
)


def _check_anchors(text, anchors, label):
    pos = 0
    for anchor in anchors:
        found = text.find(anchor, pos)
        if found < 0:
            raise AssertionError(f"{label}: pinned anchor {anchor!r} not found in order")
        pos = found + len(anchor)


def pinned_source_text():
    baseline = Path(subprocess.check_output([ROOT / "checks/c-baseline"], text=True).strip())
    return (baseline / "usbcfg.c").read_text(encoding="utf-8")


def pinned_kernel_text():
    """The pinned ChibiOS kernel header, where the 4.0.0 digits live."""
    chibios = Path(subprocess.check_output([ROOT / "checks/c-baseline", "chibios"], text=True).strip())
    return (chibios / "os/rt/include/ch.h").read_text(encoding="utf-8")


def _define_value(text, name, label):
    found = re.search(rf"^#define\s+{name}\s+(\d+)", text, re.MULTILINE)
    if not found:
        raise AssertionError(f"{label}: pinned #define {name} not found")
    return int(found.group(1))


def _require(pattern, text, label, count=1):
    found = len(re.findall(pattern, text))
    if found < count:
        raise AssertionError(f"{label}: pinned anchor {pattern!r} found {found} times, need {count}")


def verify_pinned(text=None, kernel_text=None):
    """Fail if the encoded expectations no longer match the pinned source."""
    if text is None:
        text = pinned_source_text()
    if kernel_text is None:
        kernel_text = pinned_kernel_text()
    device = text[text.index("vcom_device_descriptor_data"):text.index("vcom_device_descriptor =")]
    config = text[text.index("vcom_configuration_descriptor_data"):text.index("vcom_configuration_descriptor =")]
    _check_anchors(device, _DEVICE_ANCHORS, "device descriptor")
    _check_anchors(config, _CONFIG_ANCHORS, "configuration descriptor")
    _check_anchors(text, _SERIAL_ANCHORS, "serial strings")
    for digits in ("'n', 0, 'a', 0, 'n', 0, 'o', 0, 'v', 0", "'N', 0, 'a', 0, 'n', 0, 'o', 0, 'V', 0"):
        if digits not in text:
            raise AssertionError(f"pinned string anchor missing: {digits!r}")
    # Value anchoring beyond token order (red-team D2): the endpoint
    # constants come from #defines the token scan never reads, and
    # several descriptor fields share token values (0x00, 0x02) with
    # their neighbours, so each is anchored with its own comment.
    data_request = _define_value(text, "USBD1_DATA_REQUEST_EP", "endpoint defines")
    data_available = _define_value(text, "USBD1_DATA_AVAILABLE_EP", "endpoint defines")
    interrupt_request = _define_value(text, "USBD1_INTERRUPT_REQUEST_EP", "endpoint defines")
    if (data_request | 0x80, data_available, interrupt_request | 0x80) != (EP_BULK_IN, EP_BULK_OUT, EP_INTERRUPT_IN):
        raise AssertionError(
            "endpoint defines: pinned USBD1_*_EP values no longer give "
            f"0x{EP_BULK_IN:02x}/0x{EP_BULK_OUT:02x}/0x{EP_INTERRUPT_IN:02x}"
        )
    _require(r"0x00,\s*/\* bDeviceSubClass", device, "device descriptor")
    _require(rf"\b{NUM_CONFIGURATIONS}\)\s*/\* bNumConfigurations", device, "device descriptor")
    _require(r"0x02,\s*/\* bInterfaceSubClass \(Abstract", config, "configuration descriptor")
    _require(r"USB_DESC_BYTE\s+\(0x01\),\s*/\* bSlaveInterface0", config, "configuration descriptor")
    # Both bulk endpoints: wMaxPacketSize 0x0040 followed by bInterval 0x00.
    _require(r"0x0040,\s*/\* wMaxPacketSize\.\s*\*/\s+0x00\),?\s*/\* bInterval", config, "configuration descriptor", count=2)
    # The fallback serial is the three kernel version digits; the
    # digits themselves live in the pinned ChibiOS kernel header.
    kernel = "".join(
        str(_define_value(kernel_text, name, "kernel version"))
        for name in ("CH_KERNEL_MAJOR", "CH_KERNEL_MINOR", "CH_KERNEL_PATCH")
    )
    if kernel != SERIAL_FALLBACK:
        raise AssertionError(f"kernel version: pinned CH_KERNEL_* digits {kernel!r} != fallback serial {SERIAL_FALLBACK!r}")
    _require(r"'0' \+ CH_KERNEL_MAJOR", text, "serial strings")


# --- Self-tests ---------------------------------------------------------------
def selftest(out=sys.stdout):
    expected = expected_map()
    device, config = expected["device"], expected["config"]
    assert len(device) == 18, len(device)
    assert len(config) == 67, len(config)
    # Field spot checks at their descriptor offsets.
    assert device[2:4] == word(0x0110) and device[8:12] == word(0x0483) + word(0x5740)
    assert device[12:14] == word(0x0200) and device[7] == 0x40
    assert config[7] == 0xC0 and config[8] == 250, "self powered, 500 mA"
    assert config[23:28] == bytes((5, 0x24, 0x01, 0x00, 0x01)), "Call Management at 23"
    assert (config[39], config[55], config[62]) == (0x82, 0x01, 0x81), "endpoint addresses"
    assert BUILDER_BUFFERS == {"config_desc": 72, "bos_desc": 12, "control_buf": 64}
    assert len(config) <= BUILDER_BUFFERS["config_desc"] and BOS_WRITTEN <= BUILDER_BUFFERS["bos_desc"]

    ok = True
    # Expected against expected must pass for every descriptor.
    for name, want in expected.items():
        ok &= compare(f"selftest {name}", want, bytes(want), out)
    # One mutated byte must fail, at exactly that offset.
    for name, want, offset in (("device", device, 8), ("config", config, 25), ("config", config, 39)):
        mutated = bytearray(want)
        mutated[offset] ^= 0x01
        assert first_difference(want, bytes(mutated)) == offset, (name, offset)
        assert not compare(f"selftest mutated {name}@{offset} (must fail)", want, bytes(mutated), out)
    # Trailing byte loss and gain report the first missing or extra offset.
    assert first_difference(config, config[:-1]) == 66
    assert first_difference(config, config + b"\x00") == 67
    # BOS: this device stalls, a USB 2.1 device would not.
    assert bos_expectation(BCD_USB) == "STALL" and BOS_EXPECTATION["expected_for_this_device"] == "STALL"
    assert bos_expectation(0x0210) == "ACCEPTED"
    print(f"selftest bos: GET_DESCRIPTOR(BOS) at bcdUSB 0x{BCD_USB:04x} -> STALL (stall below 0x0201)", file=out)
    # Device qualifier: this device stalls, a USB 2.0 device would not.
    assert qualifier_expectation(BCD_USB) == "STALL" and QUALIFIER_EXPECTATION["expected_for_this_device"] == "STALL"
    assert qualifier_expectation(0x0110) == "STALL" and qualifier_expectation(0x0200) == "ACCEPTED"
    print(f"selftest qualifier: GET_DESCRIPTOR(DEVICE_QUALIFIER) at bcdUSB 0x{BCD_USB:04x} -> STALL (stall below 0x0200)", file=out)
    # Serial modes.  Vectors computed independently from the pinned lines
    # 215-232 before this file was written; the zero UID is all '0' digits.
    assert SERIAL_FALLBACK == "400"
    assert uid_serial_text((0, 0, 0)) == "000000000000"
    assert uid_serial_text((1, 2, 3)) == "2T0FBD7FGT3S"
    assert uid_serial_text((0x12345678, 0x9ABCDEF0, 0x0BADF00D)) == "D4OCAO7C8CMA"
    assert uid_serial_text((0xFFFFFFFF, 0xFFFFFFFF, 0xFFFFFFFF)) == "GKGG3FQIC0NE"
    assert re.fullmatch(r"[0-9A-V]{12}", uid_serial_text((7, 8, 9)))
    assert len(expected["string3-serial-uid"]) == 26  # 13 UTF-16 words, pinned line 208
    print("selftest serial: fallback '400' and UID vectors OK", file=out)
    # Anchoring mutations: every newly anchored pinned value must make
    # verify_pinned fail when mutated, or the anchor is decoration.
    pinned, kernel = pinned_source_text(), pinned_kernel_text()
    verify_pinned(pinned, kernel)

    def mutated(pattern, replacement, source):
        changed, n = re.subn(pattern, replacement, source, count=1)
        assert n == 1 and changed != source, pattern
        return changed

    def must_fail(label, text_arg, kernel_arg):
        try:
            verify_pinned(text_arg, kernel_arg)
        except AssertionError:
            print(f"selftest anchor mutation {label}: correctly rejected", file=out)
            return
        raise AssertionError(f"anchor mutation {label} was not rejected")

    must_fail("USBD1_DATA_REQUEST_EP", mutated(r"(#define\s+USBD1_DATA_REQUEST_EP\s+)1", r"\g<1>3", pinned), kernel)
    must_fail("USBD1_INTERRUPT_REQUEST_EP", mutated(r"(#define\s+USBD1_INTERRUPT_REQUEST_EP\s+)2", r"\g<1>4", pinned), kernel)
    must_fail("bDeviceSubClass", mutated(r"0x00(,\s*/\* bDeviceSubClass)", r"0x01\g<1>", pinned), kernel)
    must_fail("bNumConfigurations", mutated(r"\b1(\)\s*/\* bNumConfigurations)", r"2\g<1>", pinned), kernel)
    must_fail("comm bInterfaceSubClass", mutated(r"0x02(,\s*/\* bInterfaceSubClass \(Abstract)", r"0x03\g<1>", pinned), kernel)
    must_fail("Union bSlaveInterface0", mutated(r"(USB_DESC_BYTE\s+\()0x01(\),\s*/\* bSlaveInterface0)", r"\g<1>0x02\g<2>", pinned), kernel)
    must_fail("bulk bInterval", mutated(r"(0x0040,\s*/\* wMaxPacketSize\.\s*\*/\s+)0x00", r"\g<1>0x01", pinned), kernel)
    must_fail("CH_KERNEL_MAJOR", pinned, mutated(r"(#define\s+CH_KERNEL_MAJOR\s+)4", r"\g<1>5", kernel))
    print("usb_p1 selftest: PASS" if ok else "usb_p1 selftest: FAIL", file=out)
    return ok


BOS_WRITTEN = BOS_WRITTEN_LENGTH


def _candidate_bytes(args):
    if args.hex:
        return bytes.fromhex(re.sub(r"[^0-9a-fA-F]", "", args.hex))
    return Path(args.file).read_bytes()


def main(argv=None):
    parser = argparse.ArgumentParser(description=__doc__)
    sub = parser.add_subparsers(dest="mode")
    sub.add_parser("selftest", help="run the built-in self-tests (default)")
    sub.add_parser("verify-pinned", help="anchor expectations to the pinned baseline copy")
    show = sub.add_parser("print", help="print the expected descriptors")
    show.add_argument("--uid", nargs=3, type=lambda s: int(s, 0), default=(0, 0, 0), metavar=("ID0", "ID1", "ID2"))
    cmp_parser = sub.add_parser("compare", help="compare a candidate descriptor")
    cmp_parser.add_argument("--kind", required=True, choices=sorted(expected_map()))
    group = cmp_parser.add_mutually_exclusive_group(required=True)
    group.add_argument("--hex")
    group.add_argument("--file")
    cmp_parser.add_argument("--uid", nargs=3, type=lambda s: int(s, 0), default=(0, 0, 0), metavar=("ID0", "ID1", "ID2"))
    args = parser.parse_args(argv)
    mode = args.mode or "selftest"

    if mode == "selftest":
        return 0 if selftest() else 1
    if mode == "verify-pinned":
        verify_pinned()
        print("usb_p1 verify-pinned: PASS (expectations anchored to pinned baseline)")
        return 0
    if mode == "print":
        for name, want in expected_map(tuple(args.uid)).items():
            print(f"{name} ({len(want)} bytes): {want.hex(' ')}")
        print(f"bos: GET_DESCRIPTOR(BOS) -> {bos_expectation(BCD_USB)} at bcdUSB 0x{BCD_USB:04x}")
        print(f"qualifier: GET_DESCRIPTOR(DEVICE_QUALIFIER) -> {qualifier_expectation(BCD_USB)} at bcdUSB 0x{BCD_USB:04x}")
        print(f"builder buffers: {BUILDER_BUFFERS}")
        return 0
    if mode == "compare":
        want = expected_map(tuple(args.uid))[args.kind]
        return 0 if compare(args.kind, want, _candidate_bytes(args)) else 1
    parser.error(f"unknown mode {mode}")


if __name__ == "__main__":
    sys.exit(main())
