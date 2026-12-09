"""Compile a file with the command line the production build used for
another source file.

Usage: armcc_like.py BUILD_LOG TEMPLATE_SOURCE SRC_DIR NEW_SOURCE OUTPUT_OBJECT [EXTRA_ARG...]

BUILD_LOG is the output of the baseline `make ... USE_VERBOSE_COMPILE=yes`,
which echoes every compiler command.  The single command that compiled
TEMPLATE_SOURCE (for example main.c) is reused unchanged except for: the
source file, the object file, the assembler listing (-Wa,-alms=) and the
dependency file (-MF), which are redirected next to OUTPUT_OBJECT, and the
EXTRA_ARGs, which are added before the source.  It runs in SRC_DIR, as make
did.  The compiler is found on PATH, as in the build.
"""
import shlex
import subprocess
import sys


def link_like():
    log, src_dir, old_obj, new_obj, out_elf, out_map = sys.argv[2:8]
    found = []
    with open(log, encoding="utf-8", errors="replace") as fh:
        for line in fh:
            try:
                toks = shlex.split(line)
            except ValueError:
                continue
            if toks and toks[0].endswith("arm-none-eabi-gcc") and "-nostartfiles" in toks and old_obj in toks:
                found.append(toks)
    if len(found) != 1:
        sys.exit(f"armcc_like: expected one link command with {old_obj}, found {len(found)}")
    toks = found[0]
    cmd, i = [], 0
    while i < len(toks):
        t = toks[i]
        if t == old_obj:
            cmd.append(new_obj)
        elif t == "-o":
            cmd += ["-o", out_elf]
            i += 1
        elif t.startswith("-Wl,-Map="):
            parts = t.split(",")
            cmd.append(",".join(f"-Map={out_map}" if p.startswith("-Map=") else p for p in parts))
        else:
            cmd.append(t)
        i += 1
    with open(out_elf[:-4] + ".link.cmd", "w", encoding="utf-8") as fh:
        fh.write(shlex.join(cmd) + "\n")
    subprocess.run(cmd, cwd=src_dir, check=True)


def main():
    if len(sys.argv) > 1 and sys.argv[1] == "--link":
        link_like()
        return
    log, template, src_dir, new_source, output = sys.argv[1:6]
    extra = sys.argv[6:]
    found = []
    with open(log, encoding="utf-8", errors="replace") as fh:
        for line in fh:
            try:
                toks = shlex.split(line)
            except ValueError:
                continue
            if toks and toks[0].endswith("arm-none-eabi-gcc") and "-c" in toks and template in toks:
                found.append(toks)
    if len(found) != 1:
        sys.exit(f"armcc_like: expected one compile command for {template}, found {len(found)}")
    cmd, out, i = [], [], 0
    toks = found[0]
    while i < len(toks):
        t = toks[i]
        if t == template:
            out.append("SRC")
            cmd += extra + [new_source]
        elif t == "-o":
            cmd += ["-o", output]
            i += 1
        elif t == "-MF":
            cmd += ["-MF", output + ".d"]
            i += 1
        elif t.startswith("-Wa,-alms="):
            cmd.append("-Wa,-alms=" + output[:-2] + ".lst")
        else:
            cmd.append(t)
        i += 1
    if out != ["SRC"]:
        sys.exit("armcc_like: template source not found exactly once")
    with open(output[:-2] + ".cmd", "w", encoding="utf-8") as fh:
        fh.write(shlex.join(cmd) + "\n")
    subprocess.run(cmd, cwd=src_dir, check=True)


if __name__ == "__main__":
    main()
