"""Run the measurement modules of the unchanged firmware images under Unicorn.

A case is an instrument state and a list of operations. `Firmware.run` applies
them to the image the way plot.c does and returns what the C code did, one text
line per event: marker moves, redraw requests, the result memory and every
cell_printf call with its arguments. world.rs makes the same lines from the Rust.

The measurement code that runs is the image's own, with three rules of this
harness around it.

(a) The Rust port gives each module its own zeroed result where C reuses one
    union. The harness zeroes measure_memory when the result type changes, and
    reads zeros for a module that has not computed, so the comparison does not
    see that difference. `run stale` (keep_memory) leaves C's bytes alone and
    lists what then differs.
(b) A series module that never computed has a null header pointer. C reads
    address 0 through it, where both images hold the initial stack pointer
    0x20000100, whose first byte is 0. The harness reads an empty string.
(c) measure_prepare and cell_draw_measure (plot.c) are inlined into their
    callers, so _prepare and _draw model them: the mode test, the update-flag
    test, the call through measure[] and the clearing of the flags. The colour
    selection is not modelled.
"""

import os
import re
import struct
import subprocess
import sys

from unicorn import UC_HOOK_CODE, UcError
from unicorn import arm_const as arm

sys.path.insert(0, os.path.join(os.path.dirname(__file__), "..", "math_dsp_oracle"))
import emu  # noqa: E402  (the T04 helper)

CELL = 32  # CELLWIDTH and CELLHEIGHT on both boards
MARKERS = 8
TD_TIME = 1  # DOMAIN_TIME in props_mode
FAMILY = {1: 1, 2: 2, 3: 2, 4: 2, 5: 3, 6: 4, 7: 5}  # mode -> result type
# The words of each result type: i integer, f float, p the header pointer.
LAYOUT = {1: "i" + "f" * 13 + "i", 2: "p" + "iii" + "fffff", 3: "f" * 18, 4: "f" * 10,
          5: "iff" * 6 + "i"}


def struct_offsets(elf, readelf, wanted):
    """{member: offset} of the one structure that has all the wanted members."""
    text = subprocess.check_output([readelf, "--debug-dump=info", elf], text=True, errors="replace")
    structs, members, current = [], {}, None
    name = None
    for line in text.splitlines():
        die = re.match(r"\s*<(\d+)><[0-9a-f]+>: Abbrev Number: \d+ \((\w+)\)", line)
        if die:
            kind = die.group(2)
            if kind == "DW_TAG_structure_type":
                members = {}
                structs.append(members)
                current = int(die.group(1))
            elif current is not None and int(die.group(1)) <= current:
                current = None
            name = None
            member = kind == "DW_TAG_member" and current is not None
            name = "" if member else None
            continue
        if name is None:
            continue
        found = re.search(r"DW_AT_name\s*:.*?([A-Za-z_]\w*)\s*$", line)
        if found:
            name = found.group(1)
        found = re.search(r"DW_AT_data_member_location\s*:\s*(\d+)", line)
        if found and name:
            members[name] = int(found.group(1))
    matches = [s for s in structs if all(w in s for w in wanted)]
    assert matches and all(m == matches[0] for m in matches), (elf, wanted, len(matches))
    return matches[0]


def float_text(word):
    return "nan" if word & 0x7FFFFFFF > 0x7F800000 else "%08x" % word


def quoted(data):
    return '"%s"' % "".join(chr(b) if 0x20 <= b < 0x7F and b not in b'"\\' else "\\x%02x" % b
                            for b in data)


def line(event):
    kind, *rest = event
    if kind == "print":
        x, y, pattern, args = rest
        out = "print %d %d %s" % (x, y, quoted(pattern))
        for letter, word in args:
            out += " " + letter + (float_text(word) if letter == "f" else
                                   "%02x" % (word & 0xFF) if letter == "c" else "%08x" % word)
        return out
    if kind == "memory":
        mode, header, words = rest
        out = "memory %d" % mode + ("" if header is None else " " + quoted(header))
        return out + "".join(" f" + float_text(w) if t == "f" else " %08x" % w for t, w in words)
    return " ".join([kind] + [str(v) for v in rest])


def parse_format(pattern):
    """The conversion letters of a pattern that takes an argument."""
    out, i = [], 0
    while i < len(pattern):
        if pattern[i:i + 1] != b"%":
            i += 1
            continue
        i += 1
        while pattern[i:i + 1] and pattern[i:i + 1] in b"-+ 0123456789.j*":
            assert pattern[i:i + 1] != b"*", pattern
            i += 1
        letter = pattern[i:i + 1].decode()
        assert letter in ("c", "d", "q", "f", "F", "%"), pattern
        if letter != "%":
            out.append(letter)
        i += 1
    return out


class Firmware:
    def __init__(self, elf, core, nm, readelf, keep_memory=False):
        self.keep_memory = keep_memory  # without rule (a)
        self.img = img = emu.Image(elf, core, nm)
        props = struct_offsets(elf, readelf, ["_frequency0", "_markers", "_velocity_factor"])
        config = struct_offsets(elf, readelf, ["_measure_r", "_harmonic_freq_threshold"])
        self.props = {k: img.addr("current_props") + v for k, v in props.items()}
        self.measure_r = img.addr("config") + config["_measure_r"]
        self.points_max = img.symbols["measured"][1] // 16
        table = img.read(img.addr("measure"), 96)
        # {option, update, cell callback, prepare callback} per mode.
        self.table = [struct.unpack_from("<BBxxII", table, 12 * m) for m in range(8)]
        self.names = {address: name for name, (address, _) in img.symbols.items()}
        self.events = []
        for name, handler in (
            ("cell_printf", self._printf),
            ("set_marker_index", self._marker),
            ("invalidate_rect_func", self._rect),
            ("markmap_all_markers", self._markmap),
        ):
            address = img.addr(name)
            img.uc.hook_add(UC_HOOK_CODE, handler, begin=address, end=address)

    # -- hooks -------------------------------------------------------------

    def _reg(self, index):
        return self.img.uc.reg_read(arm.UC_ARM_REG_R0 + index)

    def _printf(self, uc, _address, _size, _data):
        x, y = (struct.unpack("<i", struct.pack("<I", self._reg(i)))[0] for i in (0, 1))
        pattern = self._string(self._reg(2), 80)
        # AAPCS variadic arguments: r3, then the stack; doubles are 8-aligned.
        sp, used, core_free, args = uc.reg_read(arm.UC_ARM_REG_SP), 0, True, []
        for letter in parse_format(pattern):
            if letter in "fF":
                core_free = False
                used = (used + 7) & ~7
                value = struct.unpack("<d", self.img.read(sp + used, 8))[0]
                used += 8
                args.append(("f", struct.unpack("<I", struct.pack("<f", value))[0]))
                continue
            if core_free:
                word, core_free = uc.reg_read(arm.UC_ARM_REG_R3), False
            else:
                word = struct.unpack("<I", self.img.read(sp + used, 4))[0]
                used += 4
            args.append(({"d": "d", "q": "u", "c": "c"}[letter], word))
        self.events.append(("print", x, y, pattern, args))
        # Skip the body: no cell buffer is set up.
        uc.reg_write(arm.UC_ARM_REG_R0, 0)
        uc.reg_write(arm.UC_ARM_REG_PC, uc.reg_read(arm.UC_ARM_REG_LR))

    def _string(self, pointer, limit):
        if not pointer:
            return b""  # rule (b)
        try:
            return self.img.read(pointer, limit).split(b"\0")[0]
        except UcError:
            assert self.keep_memory, "bad string pointer %#x" % pointer
            return b"<unreadable>"

    def _marker(self, _uc, _address, _size, _data):
        marker = struct.unpack("<i", struct.pack("<I", self._reg(0)))[0]
        self.events.append(("move", marker, self._reg(1)))

    def _rect(self, _uc, _address, _size, _data):
        # markmap_all_markers is the last call of the one prepare that uses it,
        # and invalidates the marker text itself (a tail call on F303): a rect
        # after it is part of the "markmap" event.
        if ("markmap",) not in self.events:
            self.events.append(("rect", *(self._reg(i) for i in range(4))))

    def _markmap(self, _uc, _address, _size, _data):
        self.events.append(("markmap",))

    # -- state -------------------------------------------------------------

    def _u8(self, address, value):
        self.img.write(address, struct.pack("<B", value & 0xFF))

    def _u16(self, address, value):
        self.img.write(address, struct.pack("<H", value))

    def _u32(self, address, value):
        self.img.write(address, struct.pack("<I", value))

    def load(self, case):
        img, props = self.img, self.props
        points, f0, f1 = case["points"], case["f0"], case["f1"]
        assert points <= self.points_max
        self._u16(props["_sweep_points"], points)
        self._u32(props["_frequency0"], f0)
        self._u32(props["_frequency1"], f1)
        # set_frequencies (main.c:1510)
        steps = max(points - 1, 1)
        span = (f1 - f0) & 0xFFFFFFFF
        self._u32(img.addr("_f_start"), f0)
        self._u32(img.addr("_f_delta"), span // steps if points > 1 else 0)
        self._u32(img.addr("_f_error"), span % steps if points > 1 else 0)
        self._u16(img.addr("_f_points"), steps)
        self._u16(props["_mode"], TD_TIME if case["time"] else 0)
        self._u8(props["_active_marker"], case["active"])
        for i, (index, frequency) in enumerate(case["markers"]):
            img.write(props["_markers"] + 8 * i, struct.pack("<BBHI", 1, 0, index, frequency))
        self._u8(props["_velocity_factor"], case["vf"])
        self._u32(self.measure_r, case["r"])
        self._u32(img.addr("real_cable_len"), case["length"])
        self.set_data(case["data"][1])
        img.write(img.addr("measure_memory"), bytes(76))
        self.owner = None  # the result type measure_memory holds
        self._u8(img.addr("data_update"), 0)
        self._u8(props["_measure"], 0)

    def set_data(self, data):
        base = self.img.addr("measured")
        for channel in range(2):
            words = [w for pair in data[channel] for w in pair]
            self.img.put_words(base + channel * 8 * self.points_max, words)

    # -- operations ----------------------------------------------------------

    def run(self, case):
        """Apply the case's operations; returns the event lines of each."""
        self.load(case)
        flags_address = self.img.addr("data_update")
        results = []
        for op in case["ops"]:
            self.events = []
            kind = op[0]
            if kind == "mode":  # plot_set_measure_mode
                self.img.call("plot_set_measure_mode", ints=[op[1]], count=100_000)
                accepted = int(op[1] < 8)
                assert not accepted or self.img.read(self.props["_measure"], 1)[0] == op[1]
                self.events.append(("accepted", accepted))
            elif kind == "flag":
                self._u8(flags_address, self.img.read(flags_address, 1)[0] | op[1])
            elif kind == "prepare":  # measure_prepare
                self._prepare(flags_address)
            elif kind == "draw":  # cell_draw_measure
                self._draw(op[1], op[2])
            elif kind == "marker":  # the user moves the active marker
                active = case["active"]
                if 0 <= active < MARKERS:
                    self.img.write(self.props["_markers"] + 8 * active,
                                   struct.pack("<BBHI", 1, 0, op[1], op[2]))
            elif kind == "data":  # a new sweep
                self.set_data(op[2])
            elif kind == "time":
                self._u16(self.props["_mode"], TD_TIME if op[1] else 0)
            else:
                raise AssertionError(kind)
            results.append([line(e) for e in self.events])
        return results

    def _enabled_mode(self):  # measure_enable
        mode = self.img.read(self.props["_measure"], 1)[0]
        time = struct.unpack("<H", self.img.read(self.props["_mode"], 2))[0] & TD_TIME
        return None if mode >= 8 or time else mode

    def _prepare(self, flags_address):
        mode = self._enabled_mode()
        if mode is None:
            return
        _option, update, _cell, prepare = self.table[mode]
        flags = self.img.read(flags_address, 1)[0]
        if prepare and flags & update:
            if self.owner != FAMILY[mode]:
                if not self.keep_memory:  # rule (a)
                    self.img.write(self.img.addr("measure_memory"), bytes(76))
                self.owner = FAMILY[mode]
            self._call(prepare, [mode, flags], 20_000_000)
        self._u8(flags_address, 0)
        if mode:
            self.events.append(("memory", mode, *self._memory(mode)))

    def _memory(self, mode):
        layout = LAYOUT[FAMILY[mode]]
        if self.owner == FAMILY[mode] or self.keep_memory:
            words = self.img.words(self.img.addr("measure_memory"), len(layout))
        else:
            words = [0] * len(layout)  # rule (a)
        header = None
        typed = list(zip(layout, words))
        if layout[0] == "p":
            header = self._string(words[0], 16)
            typed = typed[1:]
        # int16 num_matches and uint8 count: the rest of the word is padding.
        mask = {1: 0xFFFF, 5: 0xFF}.get(FAMILY[mode])
        if mask:
            typed[-1] = ("i", typed[-1][1] & mask)
        return header, typed

    def _draw(self, x0, y0):
        mode = self._enabled_mode()
        if mode is None or not self.table[mode][2]:
            return
        memory = self.img.addr("measure_memory")
        saved = self.img.read(memory, 76)
        if self.owner != FAMILY[mode] and not self.keep_memory:  # rule (a)
            self.img.write(memory, bytes(76))
        x = 10 if self.points_max == 101 else 15  # STR_MEASURE_X
        self._call(self.table[mode][2], [x - x0, 80 - y0], 1_000_000)
        self.img.write(memory, saved)

    def _call(self, address, ints, count):
        """Call a measure[] callback; `count` bounds its instructions."""
        try:
            self.img.call(self.names[address & ~1], ints=ints, count=count)
        except UcError:
            # Only C working from another module's bytes is allowed to fault.
            assert self.keep_memory, "the firmware faulted"
            self.events.append(("fault",))

    # -- helpers the firmware link removes ------------------------------------


def unused_helpers(elf, nm, rng, cases=12):
    """Lines for linear_regression and linear_interpolation, from plot.o linked
    into `elf` without section removal."""
    img = emu.Image(elf, "m0", nm)
    # getx and gety: two `bx lr` instructions whose r0 a hook fills in.
    getx, gety = emu.SCRATCH + 0x100, emu.SCRATCH + 0x104
    img.write(getx, b"\x70\x47\x00\xbf\x70\x47\x00\xbf")
    series = {}

    def value(uc, address, _size, _data):
        uc.reg_write(arm.UC_ARM_REG_R0, series[address][uc.reg_read(arm.UC_ARM_REG_R0) & 0xFFFF])

    for address in (getx, gety):
        img.uc.hook_add(UC_HOOK_CODE, value, begin=address, end=address)

    def word(x):
        return struct.unpack("<I", struct.pack("<f", x))[0]

    out = []
    result = emu.SCRATCH
    for _ in range(cases):
        n = rng.randrange(3, 24)
        series[getx] = [word(rng.uniform(-2, 40)) for _ in range(n)]
        series[gety] = [word(rng.uniform(-90, 90)) for _ in range(n)]
        # linear_regression(int N, getx, gety, float *result)
        img.call("linear_regression", ints=[n, getx | 1, gety | 1, result], count=1_000_000)
        out.append("linear_regression %s %s %s %s" % (
            ",".join("%08x" % w for w in series[getx]), ",".join("%08x" % w for w in series[gety]),
            *map(float_text, img.words(result, 2))))
        args = [word(rng.uniform(-100, 100)), word(rng.uniform(-100, 100)), word(rng.uniform(0, 1))]
        got = img.call("linear_interpolation", floats=args, count=100_000)  # soft float: r0
        out.append("linear_interpolation %s %s" % (" ".join("%08x" % a for a in args), float_text(got)))
    return out
