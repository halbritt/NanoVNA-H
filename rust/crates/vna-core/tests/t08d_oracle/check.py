"""Compare vna_core::measure with the firmware, write vectors, report coverage.

Expected lines always come from the C images (firmware.py). See ./run.
"""

import argparse
import collections
import os
import random
import re
import struct
import subprocess
import sys

import corpus
import firmware
from firmware import Firmware, emu, line

OUT, NM = os.environ["ORACLE_DIR"], os.environ["NM"]
READELF, ADDR2LINE = os.environ["READELF"], os.environ["ADDR2LINE"]
C_IMAGES = {False: ("F072/H.elf", "m0"), True: ("F303-unfused/H4.elf", "m4f")}
PROBES = {False: ("thumbv6m-none-eabi", "m0"), True: ("thumbv7em-none-eabihf", "m4f")}
OPCODES = {"mode": 1, "flag": 2, "prepare": 3, "draw": 4, "marker": 5, "data": 6, "time": 7}


def signed(word):
    return word - 0x100000000 if word & 0x80000000 else word


class Probe:
    def __init__(self, target, core):
        self.img = emu.Image(os.path.join(OUT, "probe", target, "release/probe"), core, NM)

    def run(self, case):
        img = self.img
        sets = [case["data"][1]]
        words = [int(case["h4"]), case["points"], case["f0"], case["f1"], case["time"],
                 case["active"] & 0xFFFFFFFF, case["vf"], case["r"], case["length"]]
        for index, hz in case["markers"]:
            words += [index, hz]
        for op in case["ops"]:
            args = list(op[1:])
            if op[0] == "data":
                args = [len(sets)]
                sets.append(op[2])
            args += [0] * (2 - len(args))
            words += [OPCODES[op[0]], args[0], args[1]]
        words += [0, 0, 0]
        assert len(words) <= 1024 and len(sets) <= 4
        img.put_words(img.addr("INPUT"), words)
        for k, data in enumerate(sets):
            for channel in range(2):
                img.put_words(img.addr("DATA") + 8 * 401 * (2 * k + channel),
                              [w for pair in data[channel] for w in pair])
        count = img.call("p_run", count=50_000_000)
        return self._decode(img.words(img.addr("OUTPUT"), count))

    @staticmethod
    def _decode(words):
        stream = iter(words)
        take = lambda: next(stream)
        text = lambda: bytes(take() for _ in range(take()))
        ops, events = [], []
        for tag in stream:
            if tag == 0:
                ops.append([line(e) for e in events])
                events = []
            elif tag == 1:
                events.append(("accepted", take()))
            elif tag == 2:
                events.append(("move", signed(take()), take()))
            elif tag == 3:
                events.append(("rect", *(signed(take()) for _ in range(4))))
            elif tag == 4:
                events.append(("markmap",))
            elif tag == 5:
                mode = take()
                header = text() if take() else None
                typed = []
                for _ in range(take()):
                    kind = "f" if take() else "i"
                    typed.append((kind, take()))
                events.append(("memory", mode, header, typed))
            elif tag == 6:
                x, y, pattern = signed(take()), signed(take()), text()
                args = []
                for _ in range(take()):
                    kind = "fduc"[take()]
                    args.append((kind, take()))
                events.append(("print", x, y, pattern, args))
            else:
                raise AssertionError("tag %d" % tag)
        return ops


def c_images(keep_memory=False):
    return {h4: Firmware(os.path.join(OUT, path), core, NM, READELF, keep_memory)
            for h4, (path, core) in C_IMAGES.items()}


def probe_images():
    return {h4: Probe(*target) for h4, target in PROBES.items()}


def check_thresholds(image):
    """The directed cases sit exactly on measure.c's limits, by the C's own
    arithmetic: otherwise they would not tell <= from <."""
    for name, (limit, word) in corpus.AT_THRESHOLD.items():
        image.img.put_words(emu.SCRATCH, [word, 0])
        got = image.img.call(name, ints=[0, emu.SCRATCH], count=100_000)  # soft float: r0
        assert got == corpus.bits(limit), "%s(%#x) = %#x, not %r" % (name, word, got, limit)


def portable(case):
    """False when a sample is NaN or infinite. Such cases stay out of the vectors
    that `cargo test` runs on the host: the sign and payload of a NaN differ from
    the target's, and the firmware's bit-level sqrt and log read them."""
    return all(word & 0x7F800000 != 0x7F800000
               for data in corpus.data_sets(case) for channel in data
               for pair in channel for word in pair)


def op_text(op):
    return " ".join(str(v) for v in (op[:2] if op[0] == "data" else op))


def vector_text(cases, expected, helpers, header):
    out = ["# " + h for h in header]
    written = set()

    def data(name, channels):
        if name not in written:
            written.add(name)
            words = [w for channel in channels for pair in channel for w in pair]
            out.append("data %s %d %s" % (name, len(channels[0]), " ".join("%x" % w for w in words)))

    for case in cases:
        data(*case["data"])
        for op in case["ops"]:
            if op[0] == "data":
                data(*op[1:])
    for case, ops in zip(cases, expected):
        markers = ",".join("%d:%x" % marker for marker in case["markers"])
        out.append("case %s %s h4=%d f0=%d f1=%d time=%d active=%d vf=%d r=%x length=%x markers=%s" % (
            case["name"], case["data"][0], case["h4"], case["f0"], case["f1"], case["time"],
            case["active"], case["vf"], case["r"], case["length"], markers))
        for op, events in zip(case["ops"], ops):
            out.append("op " + op_text(op))
            out += ["  " + event for event in events]
        out.append("end")
    return "\n".join(out + helpers) + "\n"


def helper_lines():
    return firmware.unused_helpers(os.path.join(OUT, "F072-helpers.elf"), NM, random.Random(7))


def summary(cases, expected):
    modes, kinds = collections.Counter(), collections.Counter()
    for ops in expected:
        for events in ops:
            for event in events:
                kinds[event.split(" ")[0]] += 1
                if event.startswith("memory "):
                    modes[int(event.split(" ")[1])] += 1
    return "%d cases (%d on H4, %d operations); events %s; results per mode %s" % (
        len(cases), sum(c["h4"] for c in cases), sum(len(c["ops"]) for c in cases),
        dict(sorted(kinds.items())), dict(sorted(modes.items())))


def compare(cases):
    images = c_images()
    check_thresholds(images[False])
    probes = probe_images()
    expected, failures = [], []
    for case in cases:
        want = images[case["h4"]].run(case)
        expected.append(want)
        got = probes[case["h4"]].run(case)
        if got != want:
            for i, (op, a, b) in enumerate(zip(case["ops"], want, got)):
                if a != b:
                    failures.append((case["name"], case["h4"], i, op_text(op), a, b))
                    break
            else:
                failures.append((case["name"], case["h4"], -1, "operation count", want, got))
    print(summary(cases, expected))
    for name, h4, i, op, want, got in failures[:8]:
        print("MISMATCH %s h4=%d operation %d (%s)" % (name, h4, i, op))
        for a, b in zip(want + [""] * len(got), got + [""] * len(want)):
            if a != b:
                print("  C    %s\n  Rust %s" % (a, b))
                break
    print("Rust differs from C in %d of %d cases" % (len(failures), len(cases)))

    # Negative control: the Rust given data one ulp away must differ from C.
    changed = collections.Counter()
    for case, want in zip(cases, expected):
        if len(changed) == 7:
            break
        nudged = dict(case, data=(case["data"][0], [[(a ^ 1, b ^ 1) for a, b in channel]
                                                     for channel in case["data"][1]]))
        for a, b in zip(want, probes[case["h4"]].run(nudged)):
            for x, y in zip(a, b):
                if x != y and x.startswith("memory "):
                    changed[int(x.split(" ")[1])] += 1
    print("negative control: data nudged one ulp changed results of modes %s" % sorted(changed))

    return 1 if failures or len(changed) != 7 else 0


MODES = ("none", "L/C match", "shunt", "series", "crystal", "filter", "cable", "resonance")


def shown(events):
    """What reaches the screen, and a fault."""
    return [e for e in events if e.startswith(("print ", "fault"))]


def stale(cases):
    """Without rule (a) of firmware.py: C draws from what the previous module
    left in measure_memory. Reports the cases in which the screen then differs
    from the Rust, each counted once at its first such draw, under the module
    drawing. Draws that come before that module's own prepare are counted apart:
    plot.c prepares before it draws."""
    images, probes = c_images(keep_memory=True), probe_images()
    differ, early, examples = collections.Counter(), collections.Counter(), {}
    faults = 0
    for case in cases:
        want = images[case["h4"]].run(case)
        got = probes[case["h4"]].run(case)
        faults += sum("fault" in events for events in want)
        mode, prepared, counted = 0, True, [False, False]
        for op, a, b in zip(case["ops"], want, got):
            if op[0] == "mode" and op[1] < len(MODES):
                mode, prepared = op[1], False
            elif op[0] == "prepare" and any(e.startswith("memory %d" % mode) for e in a):
                prepared = True
            if op[0] != "draw" or shown(a) == shown(b):
                continue
            if not counted[prepared]:
                counted[prepared] = True
                (differ if prepared else early)[mode] += 1
            if prepared:
                pairs = zip(shown(a) + ["-"] * len(b), shown(b) + ["-"] * len(a))
                examples.setdefault(mode, (case["name"], *next(p for p in pairs if p[0] != p[1])))
    named = lambda counter: {MODES[m]: n for m, n in sorted(counter.items())}
    print("%d cases with C keeping the previous module's bytes; %d faults" % (len(cases), faults))
    print("screen differs after the module's prepare in %d cases: %s" % (
        sum(differ.values()), named(differ)))
    for mode, (name, c, rust) in sorted(examples.items()):
        print("  %-9s %s\n    C    %s\n    Rust %s" % (MODES[mode], name, c, rust))
    print("screen differs before it (a draw plot.c does not make) in %d cases: %s" % (
        sum(early.values()), named(early)))
    return 0 if differ else 1  # nothing found would mean the rule was still on


def fused(cases):
    """The shipped H4 image, which fuses multiply-add, against the unfused build
    the Rust is held to, on the H4 cases. The Rust takes no part. A case differs
    "in a decision" when anything but the bits of a float differs: a marker
    move, an integer result such as a frequency or a count, a string or a line."""
    unfused = c_images()[True]
    shipped = Firmware(os.path.join(OUT, "F303/H4.elf"), "m4f", NM, READELF)
    blur = lambda ops: [[re.sub(r" f(?:[0-9a-f]{8}|nan)\b", " f", e) for e in events]
                        for events in ops]
    total, differ, decisions = 0, 0, collections.Counter()
    for case in cases:
        if not case["h4"]:
            continue
        total += 1
        a, b = unfused.run(case), shipped.run(case)
        if a == b:
            continue
        differ += 1
        mode = 0
        for op, x, y in zip(case["ops"], blur(a), blur(b)):
            if op[0] == "mode" and op[1] < len(MODES):
                mode = op[1]
            if x != y:
                decisions[mode] += 1
                break
    print("%d H4 cases: %d differ between shipped and unfused C, %d of them in a decision" % (
        total, differ, sum(decisions.values())))
    print("decisions by module of the first one: %s" % {
        MODES[m]: n for m, n in sorted(decisions.items())})
    return 0


def write_vectors(path):
    cases = [case for case in corpus.golden() if portable(case)]
    images = c_images()
    check_thresholds(images[False])
    expected = [images[case["h4"]].run(case) for case in cases]
    header = [
        "Expected behaviour of measure.c, from the unchanged firmware images under",
        "emulation: t08d_oracle/run vectors. Do not edit; never produced by the Rust.",
        "Words are IEEE-754 bit patterns or integers in hexadecimal.",
    ]
    with open(path, "w") as f:
        # `measure[].option` by mode, as both images hold it.
        options = [[str(row[0]) for row in images[h4].table] for h4 in (False, True)]
        assert options[0] == options[1]
        extra = helper_lines() + ["channels " + " ".join(options[0])]
        f.write(vector_text(cases, expected, extra, header))
    print(summary(cases, expected))
    print("wrote %s (%d bytes)" % (path, os.path.getsize(path)))


def coverage(cases):
    """Which instructions of measure.c's code in H.elf the cases execute. The one
    expected to remain is prepare_series' `default: return`, which its three
    table entries cannot reach."""
    elf = os.path.join(OUT, "F072/H.elf")
    ranges = []
    for row in subprocess.check_output([NM, "-S", "-l", elf], text=True).splitlines():
        found = re.match(r"([0-9a-f]+) ([0-9a-f]+) [tT] (\S+)\s+.*measure\.c:\d+", row)
        if found:
            start = int(found.group(1), 16)
            ranges.append((start, start + int(found.group(2), 16), found.group(3)))
    images = c_images()
    executed = set()
    for start, end, _ in ranges:
        images[False].img.uc.hook_add(firmware.UC_HOOK_CODE,
                                      lambda _u, pc, _s, _d: executed.add(pc), begin=start, end=end - 1)
    count = 0
    for case in cases:
        if not case["h4"]:
            images[False].run(case)
            count += 1
    missed = collections.defaultdict(list)
    total = 0
    for start, end, name in ranges:
        listing = subprocess.check_output(
            [os.environ["NM"].replace("-nm", "-objdump"), "-d", "--start-address=%d" % start,
             "--stop-address=%d" % end, elf], text=True)
        for row in listing.splitlines():
            found = re.match(r"\s*([0-9a-f]+):\t[0-9a-f ]+\t(\S+)", row)
            # Literal pools and alignment padding are not code.
            if found and not found.group(2).startswith(".") and found.group(2) != "nop":
                total += 1
                if int(found.group(1), 16) not in executed:
                    missed[name].append(found.group(1))
    print("%d H cases executed %d of %d instructions of measure.c's functions in H.elf" % (
        count, total - sum(map(len, missed.values())), total))
    for name, addresses in sorted(missed.items()):
        where = subprocess.check_output([ADDR2LINE, "-e", elf] + addresses, text=True).split("\n")
        lines = sorted({re.sub(r".*/| \(.*", "", w) for w in where if w})
        print("  not executed in %s: %d instructions (%s)" % (name, len(addresses), ", ".join(lines)))
    return 0


def main():
    parser = argparse.ArgumentParser()
    parser.add_argument("--cases", type=int, default=3000)
    parser.add_argument("--seed", type=int, default=1)
    parser.add_argument("--vectors")
    parser.add_argument("--coverage", action="store_true")
    parser.add_argument("--stale", action="store_true")
    parser.add_argument("--fused", action="store_true")
    args = parser.parse_args()
    if args.vectors:
        return write_vectors(args.vectors)
    cases = corpus.golden() + corpus.random_cases(args.cases, args.seed)
    changed = corpus.equalize_nans(cases)
    print("%d cases had a sample with two different NaNs; made equal" % changed)
    if args.coverage:
        return coverage(cases)
    if args.stale:
        return stale(cases)
    if args.fused:
        return fused(cases)
    return compare(cases)


if __name__ == "__main__":
    sys.exit(main())
