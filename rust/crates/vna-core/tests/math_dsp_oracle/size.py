"""Flash bytes of the F072 math and DSP set, Rust against the C firmware.

Rust: every input section the linker kept from vna-core in the size binary
(thumbv6m, the workspace release profile, section GC, libgcc float runtime),
read from the linker map, so constant tables are included. C: the same functions
and tables as linked into H.elf. Float and integer runtime routines are listed
but not counted on either side: the firmware links one copy of them. Code and
constant data are counted separately (DECISION section 7, E6).
"""

import os
import re
import subprocess

from emu import load_segments

OUT, NM = os.environ["ORACLE_DIR"], os.environ["NM"]

# The linked contents of vna_math.o and dsp.o, and the window functions, which C
# keeps in main.o.
C_SYMBOLS = {
    "vna_math": ["fft", "rev_nibble", "sin_table_512", "vna_atan2f_deg", "vna_cbrtf", "vna_expf",
                 "vna_log10f_x_10", "vna_logf", "vna_sincosf", "vna_sqrtf"],
    "dsp": ["calculate_gamma", "dsp_process", "generate_DSP_Table", "reset_dsp_accumerator"],
    "window": ["bessel_I0_ext", "besseli0_k", "kaiser_window_ext"],
}
C_TABLES = {"sin_table_512": "vna_math", "rev_nibble": "vna_math", "besseli0_k": "window"}


def c_symbols(elf):
    """name (without GCC's static suffix) -> (address, size)."""
    table = {}
    for line in subprocess.check_output([NM, "-S", elf], text=True).splitlines():
        row = line.split()
        if len(row) == 4:
            table[re.sub(r"\.\d+$", "", row[3])] = (int(row[0], 16), int(row[1], 16))
    return table


def reader(elf):
    segments = list(load_segments(elf))

    def read(address, length):
        for start, data in segments:
            if start <= address < start + len(data):
                return data[address - start:address - start + length]
        return b""

    return read


def main():
    firmware = os.path.join(OUT, "F072/H.elf")
    symbols, c_read = c_symbols(firmware), reader(firmware)
    tables = {c_read(*symbols[name]): (name, group) for name, group in C_TABLES.items()}
    rust_read = reader(os.path.join(OUT, "probe-libgcc/thumbv6m-none-eabi/release/size"))

    # "window setup" is Window::new and weight(): C does that inside
    # transform_domain, so it has no separable C figure.
    groups = {"vna_math": [], "dsp": [], "window": [], "window setup": [], "panic": []}
    runtime = []
    section = re.compile(r"^\s*([0-9a-f]+)\s+[0-9a-f]+\s+([0-9a-f]+)\s+\d+\s+(\S.*?):\((\.(?:text|rodata)[^)]*)\)$")
    with open(os.path.join(OUT, "size.map")) as f:
        for line in f:
            found = section.match(line.rstrip())
            if not found:
                continue
            address, size = int(found.group(1), 16), int(found.group(2), 16)
            origin, name = found.group(3), found.group(4)
            ours = re.search(r"/size-[0-9a-f]+\.[^/]*\.rcgu\.o$", origin) or origin == "<internal>"
            if not ours:
                runtime.append((size, re.sub(r".*/", "", origin).split("(")[0], name))
            elif name.startswith(".rodata"):
                data = rust_read(address, size)
                match = next((v for k, v in tables.items() if data == k), None)
                label, group = (f"table = C {match[0]}", match[1]) if match else (name, "vna_math")
                groups[group].append((size, "data", label))
            elif name != ".text.p_entry":
                short = re.sub(r"^\.text\.(unlikely\.)?", "", name)
                if "panic" in short:
                    group = "panic"
                elif short == "sz_window":
                    group = "window setup"
                elif re.search(r"vna_core4math6window", short):
                    group = "window"
                elif re.search(r"sz_(process|gamma|generate_table|reset)$|vna_core3dsp", short):
                    group = "dsp"
                else:
                    group = "vna_math"
                groups[group].append((size, "code", re.sub(r"_R\w*?vna_core\d+", "", short)))

    def split(pairs):
        code = sum(size for kind, size in pairs if kind == "code")
        data = sum(size for kind, size in pairs if kind == "data")
        return code, data, code + data

    totals = {}
    for group, sections in groups.items():
        c = [("data" if name in C_TABLES else "code", symbols[name][1])
             for name in C_SYMBOLS.get(group, [])]
        totals[group] = split([(kind, size) for size, kind, _ in sections]), split(c)
    # Any panic code belongs to the total: C has none.
    totals["vna_math + dsp"] = tuple(
        tuple(map(sum, zip(*parts)))
        for parts in zip(totals["vna_math"], totals["dsp"], totals["panic"]))

    print(f"{'bytes':16s} {'Rust code':>9s} {'data':>5s} {'total':>6s}   {'C code':>6s} {'data':>5s} "
          f"{'total':>6s}   code ratio  total ratio")
    for group in ("vna_math", "dsp", "vna_math + dsp", "window", "window setup", "panic"):
        rust, c = totals[group]
        row = f"{group:16s} {rust[0]:9d} {rust[1]:5d} {rust[2]:6d}"
        if c[2]:
            row += (f"   {c[0]:6d} {c[1]:5d} {c[2]:6d}   {rust[0] / c[0]:10.2f}"
                    f"  {rust[2] / c[2]:11.2f}")
        print(row)
    for group, sections in groups.items():
        print(f"{group}: " + ", ".join(
            f"{label[:60]} {size}" for size, _, label in sorted(sections, reverse=True)))
    print("runtime also pulled in (shared with the rest of the firmware, not counted):")
    print("            " + ", ".join(f"{origin} {size}" if origin.endswith(".o") else
                                     f"{name.split('.')[-1][:30]} {size}"
                                     for size, origin, name in runtime))


if __name__ == "__main__":
    main()
