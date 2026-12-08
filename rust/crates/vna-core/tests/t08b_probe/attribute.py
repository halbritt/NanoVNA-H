#!/usr/bin/env python3
"""Attribute the code of the size probe to the functions of vna_core::plot.

usage: attribute.py BASE_ELF FULL_ELF ARM_GCC_BIN

Each instruction is charged to the innermost inlined frame whose source is in
src/plot, so code that the compiler inlines from elsewhere (core iterators,
application state getters) counts for the plot function that uses it, as C
inlining does. Also lists compiler runtime helpers that only the plot image
links, fails on panic or formatting symbols, and prints the static RAM.
"""
import collections
import re
import subprocess
import sys

base, full, arm = sys.argv[1], sys.argv[2], sys.argv[3]


def run(*command, **kwargs):
    return subprocess.run(command, capture_output=True, text=True, check=True, **kwargs).stdout


def symbols(elf):
    out = {}
    for line in run(f"{arm}/arm-none-eabi-nm", "-S", "--radix=d", elf).splitlines():
        parts = line.split()
        if len(parts) == 4:
            out[parts[3]] = (int(parts[1]), parts[2])
    return out


def sections(elf):
    out = {}
    for line in run(f"{arm}/arm-none-eabi-size", "-A", elf).splitlines():
        parts = line.split()
        if len(parts) >= 2 and parts[0].startswith("."):
            out[parts[0]] = int(parts[1])
    return out


def short(name):
    """The function name without crate paths and generic arguments."""
    plain, depth = "", 0
    for ch in name:
        if ch == "<":
            depth += 1
        elif ch == ">":
            depth -= 1
        elif depth == 0:
            plain += ch
    if not plain.strip(":"):  # A method of `<Type<..>>`.
        plain = name.rsplit(">::", 1)[-1]
    parts = [p for p in plain.split("::") if p and p != "{closure#0}"]
    return parts[-1] if parts else name


disassembly = run(f"{arm}/arm-none-eabi-objdump", "-d", full)
sizes = {}
for line in disassembly.splitlines():
    match = re.match(r"\s+([0-9a-f]+):\t((?:[0-9a-f]{4} ?){1,2}|[0-9a-f]{8})\s", line)
    if match:
        sizes[int(match.group(1), 16)] = len(match.group(2).replace(" ", "")) // 2

addresses = sorted(sizes)
frames, current = {}, None
output = run("addr2line", "-e", full, "-i", "-f", "-C", "-a",
             input="\n".join(hex(a) for a in addresses)).splitlines()
i = 0
while i < len(output):
    if output[i].startswith("0x"):
        current = int(output[i], 16)
        frames[current] = []
        i += 1
    else:
        frames[current].append((output[i], output[i + 1]))
        i += 2

by_function = collections.Counter()
by_file = collections.Counter()
for address in addresses:
    for name, location in frames.get(address, []):
        if "/src/plot/" in location:
            file = location.split("/src/plot/")[1].split(":")[0]
            by_function[(file, short(name))] += sizes[address]
            by_file[file] += sizes[address]
            break

code = sum(by_file.values())
rodata = sections(full).get(".rodata", 0) - sections(base).get(".rodata", 0)
print(f"plot code {code} B, rodata growth {rodata} B, total {code + rodata} B")
print("  by file: " + ", ".join(f"{f} {n}" for f, n in by_file.most_common()))
for (file, name), n in sorted(by_function.items(), key=lambda item: -item[1]):
    if n >= 40:
        print(f"  {n:6d}  {file:11s} {name}")
rest = sum(n for n in by_function.values() if n < 40)
print(f"  {rest:6d}  {'':11s} (functions under 40 B)")

base_symbols, full_symbols = symbols(base), symbols(full)
helpers = []
for name, (size, _) in full_symbols.items():
    if name not in base_symbols and re.search(r"__aeabi|__clz|__udiv|__div|mem(cpy|set|clr|move|cmp)|compiler_builtins", name):
        helpers.append(f"{run('c++filt', name).strip().split('::')[-1]} {size}")
print("  runtime helpers only with the plot: " + (", ".join(sorted(helpers)) or "none"))

bad = [n for n in full_symbols if re.search(r"panicking|core::fmt|4core3fmt", run("c++filt", n))] \
    if any("panick" in n or "3fmt" in n for n in full_symbols) else []
if "T08B_PLOT" in full_symbols:
    print(f"  static RAM (Plot) {full_symbols['T08B_PLOT'][0]} B")
if bad:
    print("error: panic or formatting code: " + " ".join(run("c++filt", n).strip() for n in bad))
    sys.exit(1)
