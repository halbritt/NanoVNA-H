#!/usr/bin/env python3
"""Deepest call chain of the T08c probe, from its disassembly.

Usage: stack.py <objdump> <probe object>

The frame of a function is what its pushes and its stack pointer subtractions
take. A call or a tail jump to another function of the object adds that
function's chain. A call out of the object (the `Host` functions of the image)
adds nothing: that stack belongs to the module that is called. The script
stops with an error at a stack adjustment or a call that it cannot read, so a
printed depth is a complete count for the object.
"""
import re
import subprocess
import sys

REGISTER_LIST = re.compile(r"\{([^}]*)\}")


def registers(text):
    """Number of 4-byte core registers, or 8-byte double registers, in a list."""
    count = 0
    for part in REGISTER_LIST.search(text).group(1).split(","):
        part = part.strip()
        if "-" in part:
            first, last = part.split("-")
            count += int(last.lstrip("rd")) - int(first.lstrip("rd")) + 1
        else:
            count += 1
    return count


def main():
    objdump, path = sys.argv[1:3]
    text = subprocess.run([objdump, "-dr", "--no-show-raw-insn", path], check=True,
                          capture_output=True, text=True).stdout
    frames, calls, name = {}, {}, None
    pushed = adjusted = 0
    for line in text.split("\n"):
        header = re.match(r"^[0-9a-f]+ <(.+)>:$", line)
        if header:
            name = header.group(1)
            frames[name], calls[name] = 0, set()
            pushed = adjusted = 0
            continue
        if name is None:
            continue
        relocation = re.search(r"R_ARM_THM_(CALL|JUMP24|JUMP11|JUMP19)\s+(\S+)", line)
        if relocation:
            if relocation.group(1) == "CALL" or relocation.group(2) not in (name, ".text"):
                calls[name].add(relocation.group(2))
            continue
        instruction = re.match(r"^\s*[0-9a-f]+:\s+(\S+)\s*(.*)$", line)
        if not instruction:
            continue
        mnemonic, operands = instruction.group(1), instruction.group(2).split(";")[0].strip()
        if mnemonic in ("push", "push.w") or (mnemonic.startswith("stmdb") and operands.startswith("sp!")):
            pushed += 4 * registers(operands)
        elif mnemonic == "vpush":
            pushed += 8 * registers(operands)
        elif mnemonic in ("sub", "sub.w", "subw") and re.match(r"^sp, (sp, )?#\d+$", operands):
            adjusted += int(operands.rsplit("#", 1)[1])
        elif mnemonic in ("add", "add.w", "addw") and re.match(r"^sp, (sp, )?#\d+$", operands):
            adjusted -= int(operands.rsplit("#", 1)[1])
        elif re.match(r"^(add|sub|mov)\S*$", mnemonic) and re.match(r"^sp\b", operands) \
                and not operands.startswith("sp, #") and "sp, sp, #" not in operands:
            sys.exit(f"{name}: stack adjustment not read: {mnemonic} {operands}")
        elif mnemonic in ("blx", "bx") and not operands.startswith("lr"):
            sys.exit(f"{name}: indirect call or jump: {mnemonic} {operands}")
        elif mnemonic in ("pop", "pop.w", "vpop") or mnemonic.startswith("ldmia"):
            pass
        frames[name] = max(frames[name], pushed + max(adjusted, 0))

    best = {}

    def depth(function, path):
        if function not in frames:
            return 0, []  # outside the object
        if function in path:
            sys.exit("recursion: " + " -> ".join(path + [function]))
        if function not in best:
            deepest, chain = 0, []
            for callee in sorted(calls[function]):
                below, below_chain = depth(callee, path + [function])
                if below > deepest:
                    deepest, chain = below, below_chain
            best[function] = (frames[function] + deepest, [function] + chain)
        return best[function]

    total, chain = max((depth(function, []) for function in frames), key=lambda item: item[0])
    print(f"deepest chain: {total} bytes in {len(chain)} functions")
    for function in chain:
        print(f"  {frames[function]:4d}  {function[:110]}")


if __name__ == "__main__":
    main()
