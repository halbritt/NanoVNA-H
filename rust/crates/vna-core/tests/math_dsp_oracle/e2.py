"""E2: the F072 audio half-buffer path, C `dsp_process` against the Rust probe.

Executes both under emulation and counts instructions per 48-frame block, then
estimates Cortex-M0 cycles with the instruction timings of the Cortex-M0 TRM
(DDI 0432C table 3-1), the STM32F0 single-cycle multiplier and the firmware's
flash setting (1 wait state with prefetch, ACR = 0x11):

  core    no flash penalty
  typical core + 1 per taken branch, call or return + 1 per literal load
  bound   core + 1 per instruction + 1 per literal load (as if no prefetch)

This is a static model applied to the executed path, not a measurement on
hardware. Interrupt entry, exit and the C or Rust wrapper are not included.
"""

import os
import random
import re
import struct
import subprocess

from unicorn import UC_HOOK_CODE
from unicorn import arm_const as arm

from emu import STACK_TOP
from images import (ACC, BUF_B, Images, c_get_acc, c_set_acc, c_table, r_get_acc, r_set_acc,
                    r_set_table)

OBJDUMP = os.environ["OBJDUMP"]
BUDGET_US, LIMIT_US, MHZ = 250, 150, 48


def disassembly(path):
    """address -> (mnemonic, operands, function)."""
    text = subprocess.check_output([OBJDUMP, "-d", "--no-show-raw-insn", path], text=True)
    table, function = {}, None
    for line in text.splitlines():
        header = re.match(r"^[0-9a-f]+ <(.+)>:$", line)
        if header:
            function = header.group(1)
            continue
        row = re.match(r"^\s*([0-9a-f]+):\t(\S+)\s*([^;]*)", line)
        if row:
            table[int(row.group(1), 16)] = (row.group(2), row.group(3).strip(), function)
    return table


def registers(operands):
    inside = operands[operands.index("{") + 1:operands.index("}")]
    count = 0
    for part in inside.split(","):
        ends = [p.strip() for p in part.split("-")]
        count += 1 if len(ends) == 1 else int(ends[1][1:]) - int(ends[0][1:]) + 1
    return count


def cycles(mnemonic, operands, taken):
    """Cortex-M0 cycles with zero wait states."""
    base = mnemonic.split(".")[0]
    if base in ("push", "stmia"):
        return 1 + registers(operands)
    if base == "pop":
        return (4 if "pc" in operands else 1) + registers(operands)
    if base == "ldmia":
        return 1 + registers(operands)
    if base.startswith(("ldr", "str")):
        return 2
    if base == "bl":
        return 4
    if base in ("bx", "blx", "b"):
        return 3
    if re.fullmatch(r"b(eq|ne|cs|cc|mi|pl|vs|vc|hi|ls|ge|lt|gt|le|hs|lo)", base):
        return 3 if taken else 1
    if operands.startswith("pc"):
        return 3
    return 1


def stack_depth(image, name, ints):
    """Most bytes below the entry stack pointer used by one call."""
    low = [STACK_TOP]

    def watch(uc, _pc, _size, _data):
        low[0] = min(low[0], uc.reg_read(arm.UC_ARM_REG_SP))

    hook = image.uc.hook_add(UC_HOOK_CODE, watch)
    image.uc.ctl_flush_tb()
    try:
        image.call(name, ints=ints)
    finally:
        image.uc.hook_del(hook)
        image.uc.ctl_flush_tb()
    return STACK_TOP - low[0]


def f303_instructions(images):
    """Instruction counts only; no cycle model for the Cortex-M4."""
    rng = random.Random(0x303)
    block = struct.pack("<96h", *[rng.randint(-32768, 32767) for _ in range(96)])
    table = c_table(images.c4, 12000)
    r_set_table(images.r4, table)
    counts = []
    for image, name, ints in (
            (images.c4, "dsp_process", [BUF_B, 96]),
            (images.r4, "p_dsp_process_f303", [ACC, images.r4.addr("P_TABLE"), BUF_B])):
        image.write(BUF_B, block)
        if image is images.c4:
            c_set_acc(image, [0] * 4, wide=True)
        else:
            r_set_acc(image, [0] * 4, wide=True)
        counts.append(len(image.trace(name, ints=ints)))
    return counts


def profile(image, listing, name, ints):
    trace = image.trace(name, ints=ints)
    total = {"instructions": 0, "core": 0, "typical": 0, "bound": 0}
    by_function = {}
    for index, pc in enumerate(trace):
        mnemonic, operands, function = listing[pc]
        following = trace[index + 1] if index + 1 < len(trace) else None
        taken = following is not None and following not in (pc + 2, pc + 4)
        if mnemonic == "bl":
            taken = True
        redirect = taken or "pc" in operands and mnemonic.startswith(("pop", "mov", "add")) or mnemonic == "bx"
        literal = mnemonic.startswith("ldr") and "[pc" in operands
        core = cycles(mnemonic, operands, taken)
        total["instructions"] += 1
        total["core"] += core
        total["typical"] += core + bool(redirect) + literal
        total["bound"] += core + 1 + literal
        entry = by_function.setdefault(function, [0, 0])
        entry[0] += 1
        entry[1] += core
    return total, by_function


# The functions that are the port itself; everything else they call is the
# float runtime (libgcc or compiler-builtins).
BODY = re.compile(r"^dsp_process$|vna_core")


def split(by_function, wrapper=None):
    """(instructions, core cycles) of the body and of the float runtime."""
    body, soft = [0, 0], [0, 0]
    for function, (instructions, core) in by_function.items():
        if wrapper and function == wrapper:
            continue
        target = body if BODY.search(function) else soft
        target[0] += instructions
        target[1] += core
    return body, soft


def blocks():
    rng = random.Random(0x45325)
    yield "zeros", [0] * 96
    yield "full-scale +", [32767] * 96
    yield "full-scale -", [-32768] * 96
    yield "alternating", [32767 if i % 3 else -32768 for i in range(96)]
    for trial in range(40):
        yield f"random {trial}", [rng.randint(-32768, 32767) for _ in range(96)]


def main():
    images = Images()
    out = os.environ["ORACLE_DIR"]
    sides = {
        "C": (images.c0, disassembly(os.path.join(out, "F072/H.elf"))),
        "Rust/libgcc": (images.r0g, disassembly(
            os.path.join(out, "probe-libgcc/thumbv6m-none-eabi/release/math-dsp-probe"))),
        "Rust/builtins": (images.r0, disassembly(
            os.path.join(out, "probe/thumbv6m-none-eabi/release/math-dsp-probe"))),
    }
    rng = random.Random(7)
    worst, ratio, count = {}, {}, 0
    for offset in (12000, 4000, 96000):
        table = c_table(images.c0, offset)
        for label, (image, _) in sides.items():
            if label != "C":
                r_set_table(image, table)
        for label_, samples in blocks():
            block = struct.pack("<96h", *samples)
            # Accumulators before the block: empty, or as after many blocks.
            for start in (0.0, 3.0e9):
                values = [struct.unpack("<I", struct.pack("<f", start * rng.uniform(-1, 1)))[0]
                          for _ in range(4)]
                count += 1
                rows, results = {}, {}
                for label, (image, listing) in sides.items():
                    image.write(BUF_B, block)
                    if label == "C":
                        c_set_acc(image, values, wide=False)
                        wrapper, name, ints = None, "dsp_process", [BUF_B, 96]
                    else:
                        r_set_acc(image, values, wide=False)
                        wrapper = name = "p_dsp_process_f072"
                        ints = [ACC, image.addr("P_TABLE"), BUF_B]
                    total, parts = profile(image, listing, name, ints)
                    results[label] = c_get_acc(image, False) if label == "C" else r_get_acc(image, False)
                    own = parts.get(wrapper, [0, 0]) if wrapper else [0, 0]
                    body, soft = split(parts, wrapper)
                    rows[label] = {
                        "instructions": total["instructions"] - own[0],
                        "core": total["core"] - own[1],
                        "typical": total["typical"] - own[1],
                        "bound": total["bound"] - own[1],
                        "body": body[0], "body_core": body[1],
                        "soft": soft[0], "soft_core": soft[1],
                    }
                    best = worst.setdefault(label, dict(rows[label]))
                    for field, value in rows[label].items():
                        best[field] = max(best[field], value)
                for label in sides:
                    assert results[label] == results["C"], (offset, label_, start, label, results)
                    for field in ("instructions", "typical"):
                        key = (label, field)
                        ratio[key] = max(ratio.get(key, 0.0), rows[label][field] / rows["C"][field])

    print("F072, one 48-frame half buffer; each figure is the worst of %d blocks." % count)
    print("Accumulators matched C on every block.")
    print("%-34s" % "" + "".join("%15s" % label for label in sides))
    for label, field in (("instructions", "instructions"), ("  in the ported function(s)", "body"),
                         ("  in the float runtime", "soft"), ("cycles, core", "core"),
                         ("  in the ported function(s)", "body_core"), ("  in the float runtime", "soft_core"),
                         ("cycles, typical", "typical"), ("cycles, bound", "bound")):
        print("%-34s" % label + "".join("%15d" % worst[side][field] for side in sides))
    for label, field in (("time, typical", "typical"), ("time, bound", "bound")):
        print("%-34s" % (label + " (us at %d MHz)" % MHZ)
              + "".join("%15.1f" % (worst[side][field] / MHZ) for side in sides))
    for label, field in (("instructions Rust/C, worst block", "instructions"),
                         ("typical cycles Rust/C, worst block", "typical")):
        print("%-34s" % label + "".join("%15.3f" % ratio[(side, field)] for side in sides))
    print("budget %d us per block; E2 hard limit %d us" % (BUDGET_US, LIMIT_US))
    print("stack below entry: " + ", ".join(
        "%s %d B" % (label, stack_depth(image, "dsp_process", [BUF_B, 96]) if label == "C" else
                     stack_depth(image, "p_dsp_process_f072", [ACC, image.addr("P_TABLE"), BUF_B]))
        for label, (image, _) in sides.items()) + " (Rust: 8 B of it is the probe wrapper)")
    print("F303 instructions per block: C %d, Rust %d" % tuple(f303_instructions(images)))


if __name__ == "__main__":
    main()
