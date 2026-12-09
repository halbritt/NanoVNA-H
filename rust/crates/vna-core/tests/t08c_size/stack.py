#!/usr/bin/env python3
"""Deepest call chain of the T08c probe, from its disassembly.

Usage: stack.py <objdump> <probe object>

The frame of a function is what its pushes and its stack pointer subtractions
take. A call or a tail jump to another function of the object adds that
function's chain. A call out of the object (the `Host` functions of the image)
adds nothing: that stack belongs to the module that is called.

A call through a register is read when the register holds an address from the
literal pool of the function: the compiler loads the address of a function
that it calls several times. The script looks back from the call for the load
(through register moves), takes the symbol of that literal, and also counts
every other function of the object that the literal pool of the caller names.
It stops with an error at any other register call, at a stack adjustment that
it cannot read and at recursion, so a printed depth is a complete count for
the object.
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


WRITES_FIRST = re.compile(
    r"^(mov|movs|mov\.w|ldr|ldr\.w|ldrb|ldrh|ldrsb|ldrsh|add|adds|sub|subs|and|ands|orr|orrs|eor|eors|"
    r"lsl|lsls|lsr|lsrs|asr|asrs|mul|muls|mvn|mvns|neg|negs|rsb|rsbs|adc|adcs|sbc|sbcs|bic|bics|"
    r"uxtb|uxth|sxtb|sxth|movw|movt|adr|add\.w|sub\.w|addw|subw|ubfx|sbfx|clz|rev|udiv|sdiv|mla|mls)$")


def call_target(name, code, at, register, literals):
    """The symbol that `register` holds at instruction `at`, read backwards."""
    for mnemonic, operands in reversed(code[:at]):
        first = operands.split(",")[0].strip()
        if mnemonic in ("pop", "pop.w") and register in operands:
            break
        if first != register or not WRITES_FIRST.match(mnemonic):
            continue
        literal = re.match(r"^\w+, \[pc, #\d+\]\s*$", operands.split(";")[0])
        if mnemonic in ("ldr", "ldr.w") and literal:
            address = re.search(r";\s*\(?([0-9a-f]+) <", operands)
            symbol = literals.get(int(address.group(1), 16)) if address else None
            if symbol:
                return symbol
            break
        move = re.match(r"^\w+, (r\d+|sl|fp|ip)\s*$", operands.split(";")[0])
        if mnemonic in ("mov", "movs", "mov.w") and move:
            register = move.group(1)
            continue
        break
    sys.exit(f"{name}: call through {register} is not a literal of the function")


def short(symbol):
    """`vna_core::ui::draw::menu` for the mangled name of a crate function.

    A method has the path of its module, then its type, then its own name:
    `vna_core::app::stimulus::set_sweep_frequency`, `vna_core::ui::draw::Button::new`.
    """
    path = re.search(r"8vna_core((?:\d+[A-Za-z_][A-Za-z_0-9]*?(?=\d|K|N|C|E|I|$))+)", symbol)
    if not path:
        return symbol
    names, rest = ["vna_core"], path.group(1)
    while re.match(r"\d+", rest):
        length = re.match(r"\d+", rest)
        start = length.end()
        names.append(rest[start:start + int(length.group(0))])
        rest = rest[start + int(length.group(0)):]
    # A method of a type with a constant parameter: the name follows the
    # parameter, and the parameters of the method follow the name.
    method = re.search(r"Kj[0-9a-f]+_E(\d+)", symbol)
    if method:
        name = symbol[method.end():method.end() + int(method.group(1))]
        if re.fullmatch(r"[a-z_][a-z_0-9]*", name):
            names.append(name)
    # A method of a type without parameters: the type, then the name.
    plain = re.search(r"_(\d+)([A-Z][A-Za-z0-9]*?)(\d+)([a-z_][a-z_0-9]*)$", symbol)
    if plain and [int(plain.group(1)), int(plain.group(3))] == [len(plain.group(2)), len(plain.group(4))]:
        names += [plain.group(2), plain.group(4)]
    return "::".join(names)


def main():
    objdump, path = sys.argv[1:3]
    text = subprocess.run([objdump, "-dr", "--no-show-raw-insn", path], check=True,
                          capture_output=True, text=True).stdout
    frames, calls, name = {}, {}, None
    code, literals, register_calls = {}, {}, {}
    pushed = adjusted = 0
    for line in text.split("\n"):
        header = re.match(r"^[0-9a-f]+ <(.+)>:$", line)
        if header:
            name = header.group(1)
            frames[name], calls[name] = 0, set()
            code[name], literals[name], register_calls[name] = [], {}, []
            pushed = adjusted = 0
            continue
        if name is None:
            continue
        relocation = re.search(r"R_ARM_THM_(CALL|JUMP24|JUMP11|JUMP19)\s+(\S+)", line)
        if relocation:
            if relocation.group(1) == "CALL" or relocation.group(2) not in (name, ".text"):
                calls[name].add(relocation.group(2))
            continue
        word = re.match(r"^\s*([0-9a-f]+): R_ARM_ABS32\s+(\S+)", line)
        if word:
            literals[name][int(word.group(1), 16)] = word.group(2)
            continue
        if re.search(r"R_ARM_\w+", line):
            sys.exit(f"{name}: relocation not read: {line.strip()}")
        instruction = re.match(r"^\s*[0-9a-f]+:\s+(\S+)\s*(.*)$", line)
        if not instruction:
            continue
        mnemonic, operands = instruction.group(1), instruction.group(2).split(";")[0].strip()
        code[name].append((mnemonic, instruction.group(2).strip()))
        if mnemonic in ("push", "push.w") or (mnemonic.startswith("stmdb") and operands.startswith("sp!")):
            pushed += 4 * registers(operands)
        elif mnemonic == "vpush":
            pushed += 8 * registers(operands)
        elif re.match(r"^(str|str\.w|strd|vstr)\b", mnemonic) and re.search(r"\[sp, #-(\d+)\]!$", operands):
            pushed += int(re.search(r"\[sp, #-(\d+)\]!$", operands).group(1))
        elif re.match(r"^(ldr|ldr\.w|ldrd|vldr)\b", mnemonic) and re.search(r"\[sp\], #(\d+)$", operands):
            pass
        elif re.search(r"\[sp[^\]]*\]!|\[sp\],", operands):
            sys.exit(f"{name}: stack writeback not read: {mnemonic} {operands}")
        elif mnemonic in ("sub", "sub.w", "subw") and re.match(r"^sp, (sp, )?#\d+$", operands):
            adjusted += int(operands.rsplit("#", 1)[1])
        elif mnemonic in ("add", "add.w", "addw") and re.match(r"^sp, (sp, )?#\d+$", operands):
            adjusted -= int(operands.rsplit("#", 1)[1])
        elif re.match(r"^(add|sub|mov)\S*$", mnemonic) and re.match(r"^sp\b", operands) \
                and not operands.startswith("sp, #") and "sp, sp, #" not in operands:
            sys.exit(f"{name}: stack adjustment not read: {mnemonic} {operands}")
        elif mnemonic in ("blx", "bx") and not operands.startswith("lr"):
            register_calls[name].append((len(code[name]) - 1, operands))
        elif mnemonic in ("pop", "pop.w", "vpop") or mnemonic.startswith("ldmia"):
            pass
        frames[name] = max(frames[name], pushed + max(adjusted, 0))

    through_register = 0
    for name, sites in register_calls.items():
        for at, register in sites:
            calls[name].add(call_target(name, code[name], at, register, literals[name]))
            through_register += 1
        if sites:
            calls[name].update(symbol for symbol in literals[name].values() if symbol in frames)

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
    print(f"{len(frames)} functions, {through_register} calls through a register, all to literals")
    print(f"deepest chain: {total} bytes in {len(chain)} functions")
    for function in chain:
        print(f"  {frames[function]:4d}  {short(function)}")


if __name__ == "__main__":
    main()
