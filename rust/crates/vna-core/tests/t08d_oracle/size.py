"""Flash and RAM of the measurement modules: Rust against the C firmware.

Rust: every input section the linker kept from the size binary (the workspace
release profile, section GC) less the stand-ins for the instrument and the cell
printer, read from the linker map; panic code counts. C: the functions and data
of measure.c as linked, its string literals, and the three plot.c items the port
also covers. The float runtime and vna_math functions are shared by both and not
counted.

For the H the Rust code is also set against C area by area. LTO inlines most of
the module into two functions, so each instruction goes to the innermost frame of
its inline chain that lies in src/measure/.
"""

import os
import re
import subprocess
from collections import defaultdict

OUT, NM = os.environ["ORACLE_DIR"], os.environ["NM"]
OBJDUMP, ADDR2LINE = os.environ["OBJDUMP"], os.environ["ADDR2LINE"]
RUST = os.path.join(os.path.dirname(os.path.abspath(__file__)), "..", "..", "..", "..")
# The C sources are the pinned copy of the baseline.
BASELINE = subprocess.check_output([os.path.join(RUST, "checks/c-baseline")], text=True).strip()

# plot.c's part of the module: dispatch table, mode setter, channel query.
PLOT_ITEMS = ["measure", "plot_set_measure_mode", "plot_get_measure_channels"]
# The rest of plot.c's dispatch, which GCC inlines into the drawing code: not in
# the C total above, but shown against the Rust entry points.
PLOT_GLUE = ["measure_prepare", "measure_enable", "cell_draw_measure", "measure_set_flag",
             "plot_set_measure_mode", "plot_get_measure_channels"]
# area: (C functions, Rust source file)
AREAS = {
    "search, interpolation, regression": (
        ["measure_search_value", "search_peak_value", "measure_get_value", "match_quadratic_equation",
         "parabolic_interpolation", "parabolic_regression", "_lesserf", "_greaterf"], "search"),
    "series, shunt, crystal": (
        ["prepare_series", "analysis_lcseries", "draw_serial_result", "s21pow2", "s21tan", "s21logmag"],
        "series"),
    "L/C matching": (["prepare_lc_match", "draw_lc_match", "lc_match_x_str"], "lc_match"),
    "filter": (["draw_filter_result", "find_filter_pass", "prepare_filter", "draw_s21_pass"], "filter"),
    "cable": (["prepare_s11_cable", "draw_s11_cable", "s11loss", "s11index", "s11imag"], "cable"),
    "resonance": (["prepare_s11_resonance", "draw_s11_resonance", "add_resonance_value",
                   "s11_resonance_min"], "resonance"),
}
SHARED = re.compile(r"4math|sz_sqrtf|__aeabi|compiler_builtins|memcpy|memclr")
HELPER = re.compile(r"__aeabi_\w+|__u?divmod\w+|__clz\w+|mem(cpy|set|move|cmp|clr)\w*")


def c_size(elf):
    rows = {}
    for line in subprocess.check_output([NM, "-S", "-l", elf], text=True).splitlines():
        found = re.match(r"[0-9a-f]+ ([0-9a-f]+) (\w) (\S+)(?:\s+(.*))?", line)
        if not found:
            continue
        size, kind, name, where = int(found.group(1), 16), found.group(2), found.group(3), found.group(4)
        if (where and "measure.c:" in where) or name in PLOT_ITEMS:
            rows[name] = (kind.lower(), size)
    code = sum(size for kind, size in rows.values() if kind == "t")
    data = sum(size for kind, size in rows.values() if kind == "r")
    ram = sum(size for kind, size in rows.values() if kind in "bd")
    # String literals are merged into anonymous .rodata: count them from source.
    source = open(os.path.join(BASELINE, "measure.c")).read()
    source = re.sub(r"(?s)/\*.*?\*/|//[^\n]*|#if 0.*?#else|#if 0.*?#endif|_Static_assert\(.*?\);", "", source)
    glyphs = dict(S_OHM="\x1e", S_DELTA="\x17", S_Hz="Hz", S_HENRY="H", S_FARAD="F", S_METRE="m", S_dB="dB")
    literals = set()
    for run in re.findall(r'(?:(?:"(?:[^"\\\n]|\\.)*"|\bS_\w+)[ \t]*)+', source):
        parts = re.findall(r'"((?:[^"\\\n]|\\.)*)"|\b(S_\w+)', run)
        literals.add("".join(text if text else glyphs[name] for text, name in parts))
    literals = {s for s in literals if s and s not in glyphs.values()}
    strings = sum(len(s) + 1 for s in literals)
    return code, data + strings, ram, rows, len(literals), strings


def rust_size(target, map_name):
    section = re.compile(
        r"^\s*([0-9a-f]+)\s+[0-9a-f]+\s+([0-9a-f]+)\s+\d+\s+(\S.*?):\((\.(?:text|rodata)[^)]*)\)$")
    kept, shared = [], []
    with open(os.path.join(OUT, map_name)) as f:
        for line in f:
            found = section.match(line.rstrip())
            if not found:
                continue
            address, size = int(found.group(1), 16), int(found.group(2), 16)
            origin, name = found.group(3), found.group(4)
            ours = re.search(r"/size-[0-9a-f]+\.[^/]*\.rcgu\.o$", origin) or origin == "<internal>"
            # _RNvX...4sizeNtB: a trait method of the size binary's stand-ins.
            if name == ".text.p_entry" or re.search(r"_RNvX\w*?4sizeNtB|rust_begin_unwind", name):
                continue
            if not ours or SHARED.search(name):
                shared.append((size, name))
            else:
                kind = "data" if name.startswith(".rodata") else "code"
                short = re.sub(r"^\.(text|rodata)\.(unlikely\.)?", "", name)
                short = re.sub(r"_R\w*?(vna_core\d+(measure)?\d*|size\d+)", "", short)
                kept.append((size, kind, short, address, name))
    code = sum(row[0] for row in kept if row[1] == "code")
    data = sum(row[0] for row in kept if row[1] == "data")
    elf = os.path.join(OUT, "probe", target, "release/size")
    ram = {row.split()[3]: int(row.split()[1], 16)
           for row in subprocess.check_output([NM, "-S", elf], text=True).splitlines()
           if len(row.split()) == 4}["MEASURE"]
    return code, data, ram, kept, shared


def instructions(elf):
    """(address, bytes) of everything objdump disassembles, in address order."""
    listing = subprocess.check_output([OBJDUMP, "-d", "--no-show-raw-insn", elf], text=True)
    starts = sorted(int(m[1], 16) for m in re.finditer(r"(?m)^\s*([0-9a-f]+):\t\S", listing))
    return [(a, b - a if b - a <= 4 else 2) for a, b in zip(starts, starts[1:] + [starts[-1] + 2])]


def inline_chains(elf, addresses):
    """For each address the (function, file:line) frames, innermost first."""
    out = subprocess.run([ADDR2LINE, "-a", "-f", "-i", "-e", elf], check=True, capture_output=True,
                         text=True, input="".join(f"{a:#x}\n" for a in addresses)).stdout.splitlines()
    chains, i = [], 0
    while i < len(out):
        if re.match(r"^0x[0-9a-f]+$", out[i]):
            chains.append([])
            i += 1
        else:
            chains[-1].append((out[i], out[i + 1]))
            i += 2
    return chains


def by_source_file(elf, kept):
    """Bytes of the counted code sections by file of src/measure/."""
    code = [(address, size, name) for size, kind, _, address, name in kept if kind == "code"]
    todo = [(a, name, min(n, start + size - a)) for a, n in instructions(elf)
            for start, size, name in code if start <= a < start + size]
    totals, previous = defaultdict(int), "other"
    for (_, name, length), chain in zip(todo, inline_chains(elf, [a for a, _, _ in todo])):
        files = (re.search(r"src/measure/(\w+)\.rs", where) for _, where in chain)
        hit = next((m[1] for m in files if m), None)
        # Line entries of a discarded libgcc object shadow a few functions; their
        # symbol still names the module.
        symbol = re.search(r"8vna_core7measure(\d+)(\w+)", name)
        if hit is None and symbol and any(".c:" in where for _, where in chain):
            hit = symbol[2][:int(symbol[1])]
        if hit is None:
            # Literal pools and padding have no line: they go with the code before.
            hit = previous if all(where.startswith("??") for _, where in chain) else "other"
        totals[hit] += length
        previous = hit
    # Alignment between sections is not an instruction.
    totals["other"] += sum(size for _, size, _ in code) - sum(totals.values())
    return totals


def c_glue(elf):
    """Bytes of plot.c's dispatch functions, inlined copies included."""
    found = instructions(elf)
    chains = inline_chains(elf, [a for a, _ in found])
    return sum(length for (_, length), chain in zip(found, chains)
               if any(function in PLOT_GLUE for function, _ in chain))


def symbols(elf):
    return {row.split()[-1]: int(row.split()[1], 16) if len(row.split()) == 4 else 0
            for row in subprocess.check_output([NM, "-S", elf], text=True).splitlines()}


def area_table(c_elf, rust_elf, rows, kept):
    c_functions = {re.sub(r"\.(constprop|part|isra)\.\d+$", "", name): size
                   for name, (kind, size) in rows.items() if kind == "t"}
    assigned = {name for names, _ in AREAS.values() for name in names} | set(PLOT_ITEMS)
    assert set(c_functions) <= assigned, f"C functions without an area: {set(c_functions) - assigned}"
    rust = by_source_file(rust_elf, kept)
    table = [(area, sum(c_functions.get(name, 0) for name in names), rust.pop(file, 0))
             for area, (names, file) in AREAS.items()]
    table.append(("entry points and dispatch (C: plot.c, inlined)", c_glue(c_elf), rust.pop("mod", 0)))
    table.append(("cell text helpers", 0, rust.pop("cell", 0)))
    table.append(("copies of plot.c value functions", 0, rust.pop("values", 0)))
    table.append(("probe glue and padding", 0, rust.pop("other", 0)))
    assert not rust, f"Rust files without a row: {dict(rust)}"
    # The rows depend on this tool, which is the host's and not pinned.
    tool = subprocess.check_output([ADDR2LINE, "--version"], text=True).splitlines()[0]
    print("  areas by source line, from %s" % tool)
    print("  %-48s %6s %6s %6s" % ("code by area", "C", "Rust", ""))
    for area, c, r in table:
        print("  %-48s %6d %6d %+6d" % (area, c, r, r - c))
    print("  %-48s %6d %6d %+6d" % ("total", sum(c for _, c, _ in table), sum(r for _, _, r in table),
                                    sum(r - c for _, c, r in table)))


def main():
    for board, c_elf, target, map_name in (
            ("H (F072, thumbv6m)", "F072/H.elf", "thumbv6m-none-eabi", "size-h.map"),
            ("H4 (F303 -ffp-contract=off, thumbv7em)", "F303-unfused/H4.elf",
             "thumbv7em-none-eabihf", "size-h4.map")):
        c_elf = os.path.join(OUT, c_elf)
        rust_elf = os.path.join(OUT, "probe", target, "release/size")
        c_code, c_data, c_ram, rows, literals, strings = c_size(c_elf)
        r_code, r_data, r_ram, kept, shared = rust_size(target, map_name)
        print(board)
        print("  %-6s %6s %6s %6s  %s" % ("", "code", "const", "flash", "static RAM"))
        print("  %-6s %6d %6d %6d  %d" % ("C", c_code, c_data, c_code + c_data, c_ram))
        print("  %-6s %6d %6d %6d  %d" % ("Rust", r_code, r_data, r_code + r_data, r_ram))
        print("  Rust - C flash: %+d (%.2f)" % (r_code + r_data - c_code - c_data,
                                                (r_code + r_data) / (c_code + c_data)))
        print("  C: %d symbols and %d string literals (%d B)" % (len(rows), literals, strings))
        if target.startswith("thumbv6m"):
            area_table(c_elf, rust_elf, rows, kept)
        ours, theirs = symbols(rust_elf), symbols(c_elf)
        new = {name: size for name, size in ours.items() if HELPER.fullmatch(name) and name not in theirs}
        print("  runtime helpers the C image lacks: " +
              (", ".join(f"{name} {size}" for name, size in sorted(new.items())) or "none"))
        print("  Rust sections: " + ", ".join(
            "%s %d" % (name[:70], size) for size, _, name, _, _ in sorted(kept, reverse=True)))
        print("  shared, not counted: " + ", ".join(
            "%s %d" % (name.split(".")[-1][-40:], size) for size, name in sorted(shared, reverse=True)))


if __name__ == "__main__":
    main()
