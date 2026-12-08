"""Flash and RAM of the measurement modules: Rust against the C firmware.

Rust: every input section the linker kept from the size binary (the workspace
release profile, section GC) less the stand-ins for the instrument and the cell
printer, read from the linker map. C: the functions and data of measure.c as
linked, its string literals, and the three plot.c items the port also covers.
The float runtime and vna_math functions are shared by both and not counted.
"""

import os
import re
import subprocess

OUT, NM, REPO = os.environ["ORACLE_DIR"], os.environ["NM"], os.environ["REPO"]

# plot.c's part of the module: dispatch table, mode setter, channel query.
PLOT_ITEMS = ["measure", "plot_set_measure_mode", "plot_get_measure_channels"]
SHARED = re.compile(r"4math|sz_sqrtf|__aeabi|compiler_builtins|memcpy|memclr")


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
    source = open(os.path.join(REPO, "measure.c")).read()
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
            size, origin, name = int(found.group(2), 16), found.group(3), found.group(4)
            ours = re.search(r"/size-[0-9a-f]+\.[^/]*\.rcgu\.o$", origin) or origin == "<internal>"
            # _RNvX...4sizeNtB: a trait method of the size binary's stand-ins.
            if name == ".text.p_entry" or re.search(r"_RNvX\w*?4sizeNtB|panic", name):
                continue
            if not ours or SHARED.search(name):
                shared.append((size, name))
            else:
                kind = "data" if name.startswith(".rodata") else "code"
                short = re.sub(r"^\.(text|rodata)\.(unlikely\.)?", "", name)
                short = re.sub(r"_R\w*?(vna_core\d+(measure)?\d*|size\d+)", "", short)
                kept.append((size, kind, short))
    code = sum(size for size, kind, _ in kept if kind == "code")
    data = sum(size for size, kind, _ in kept if kind == "data")
    elf = os.path.join(OUT, "probe", target, "release/size")
    ram = {row.split()[3]: int(row.split()[1], 16)
           for row in subprocess.check_output([NM, "-S", elf], text=True).splitlines()
           if len(row.split()) == 4}["MEASURE"]
    return code, data, ram, kept, shared


def main():
    for board, c_elf, target, map_name in (
            ("H (F072, thumbv6m)", "F072/H.elf", "thumbv6m-none-eabi", "size-h.map"),
            ("H4 (F303 -ffp-contract=off, thumbv7em)", "F303-unfused/H4.elf",
             "thumbv7em-none-eabihf", "size-h4.map")):
        c_code, c_data, c_ram, rows, literals, strings = c_size(os.path.join(OUT, c_elf))
        r_code, r_data, r_ram, kept, shared = rust_size(target, map_name)
        print(board)
        print("  %-6s %6s %6s %6s  %s" % ("", "code", "const", "flash", "static RAM"))
        print("  %-6s %6d %6d %6d  %d" % ("C", c_code, c_data, c_code + c_data, c_ram))
        print("  %-6s %6d %6d %6d  %d" % ("Rust", r_code, r_data, r_code + r_data, r_ram))
        print("  Rust - C flash: %+d (%.2f)" % (r_code + r_data - c_code - c_data,
                                                (r_code + r_data) / (c_code + c_data)))
        print("  C: %d symbols and %d string literals (%d B)" % (len(rows), literals, strings))
        print("  Rust sections: " + ", ".join(
            "%s %d" % (name[:70], size) for size, _, name in sorted(kept, reverse=True)))
        print("  shared, not counted: " + ", ".join(
            "%s %d" % (name.split(".")[-1][-40:], size) for size, name in sorted(shared, reverse=True)))


if __name__ == "__main__":
    main()
