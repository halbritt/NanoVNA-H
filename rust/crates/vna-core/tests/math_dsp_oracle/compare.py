"""Check that every function of vna_math.c and dsp.c present in both ELF files
has the same instructions (addresses and section padding aside).

usage: compare.py OBJECT_LINK.elf FIRMWARE.elf
"""

import re
import subprocess
import sys

NAMES = (
    "fft vna_sincosf vna_sqrtf vna_cbrtf vna_logf vna_log10f_x_10 vna_atan2f_deg vna_expf "
    "vna_atan2f vna_atanf vna_modff dsp_process calculate_gamma generate_DSP_Table "
    "reset_dsp_accumerator fetch_amplitude fetch_amplitude_ref"
).split()


def functions(elf):
    out = subprocess.check_output(["arm-none-eabi-objdump", "-d", "--no-show-raw-insn", elf], text=True)
    table, current = {}, None
    for line in out.splitlines():
        header = re.match(r"^[0-9a-f]+ <([^>]+)>:$", line)
        if header:
            current = header.group(1)
            table[current] = []
        elif not line.strip():
            current = None
        elif current:
            text = line.split("\t", 1)[1] if "\t" in line else line.strip()
            text = re.sub(r"\s*;.*$", "", text)
            text = re.sub(r"\b[0-9a-f]{7,8} <([^>+]+)(\+0x[0-9a-f]+)?>", r"<\1\2>", text)
            text = re.sub(r"\.word\t0x(08|20)[0-9a-f]{6}", ".word\tADDRESS", text)
            table[current].append(re.sub(r"\.\d{4,}\b", "", text))
    return table


def body(lines):
    lines = [x for x in lines if x != "..." and not x.startswith("nop")]
    while lines and lines[-1] in (".word\t0x00000000", "movs\tr0, r0"):
        lines.pop()
    return lines


def main():
    objects, firmware = functions(sys.argv[1]), functions(sys.argv[2])
    shared = [n for n in NAMES if n in objects and n in firmware]
    different = [n for n in shared if body(objects[n]) != body(firmware[n])]
    name = sys.argv[2].rsplit("/", 1)[-1]
    if different:
        sys.exit(f"{name}: object code differs from the firmware in {different}")
    print(f"{name}: {len(shared)} vna_math/dsp functions identical to the object link")


if __name__ == "__main__":
    main()
