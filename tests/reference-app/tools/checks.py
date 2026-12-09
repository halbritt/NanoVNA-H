"""Mechanical checks of the whole-application host oracle (T12a); run.sh calls them.

  checks.py patch-files PATCH                 files a patch changes
  checks.py patch-offsets FARM PATCH          every hunk applied at its stated line
  checks.py deps CLASS BASE FARM HERE PATCHED -- DEPFILES  what each compile read
  checks.py macros HERE BASE                  the macro rule (README, "Macro rule")
  checks.py bridge HEADER                     the ABI-boundary rules for bridge.h
  checks.py ubsan TRIAGED LOG...              only triaged UBSan reports
  checks.py manifest OUT KEY=VALUE...         manifest.json, sorted keys
  checks.py tree-list DIR                     "mode blob path" of every file, sorted

Standard library only; run with python3 -I -B.
"""
import hashlib
import json
import os
import re
import subprocess
import sys


def die(msg):
    sys.exit("checks: " + msg)


def patch_targets(path):
    files = []
    for line in open(path, encoding="utf-8"):
        m = re.match(r"^\+\+\+ b/(\S+)", line)
        if m:
            files.append(m.group(1))
    if not files:
        die(f"{path}: no file in the patch")
    return files


def cmd_patch_files(args):
    for f in patch_targets(args[0]):
        print(f)


def cmd_patch_offsets(args):
    """After git apply: the new side of every hunk is at the stated line."""
    farm, patch = args
    target, hunks, cur = None, [], None
    for line in open(patch, encoding="utf-8"):
        line = line.rstrip("\n")
        m = re.match(r"^\+\+\+ b/(\S+)", line)
        if m:
            target = m.group(1)
            continue
        m = re.match(r"^@@ -\d+(?:,\d+)? \+(\d+)(?:,(\d+))? @@", line)
        if m:
            cur = [target, int(m.group(1)), []]
            hunks.append(cur)
            continue
        if cur is not None and line[:1] in (" ", "+"):
            cur[2].append(line[1:])
    if not hunks:
        die(f"{patch}: no hunk")
    for target, start, new in hunks:
        lines = open(os.path.join(farm, target), encoding="latin-1").read().split("\n")
        got = lines[start - 1:start - 1 + len(new)]
        if got != new:
            die(f"{patch}: a hunk of {target} did not apply at line {start} (offset or fuzz)")


def cmd_deps(args):
    """deps CLASS BASE FARM HERE PATCHED_LIST -- DEPFILE...

    firmware: a firmware source may read the pinned copy (but not a file that
      has a patched copy), the farm's patched copies, shim/ and system headers.
    app: glue/app.c, compiled with the firmware flags: as firmware, plus
      glue/app.c and glue/bridge.h.
    host: os.c, runner.c and the shared models: glue/, ../sim-models/ and
      system headers, never a firmware header or shim/.
    Every patched copy must still have its recorded sha256."""
    i = args.index("--")
    klass, base, farm, here, patched_list = args[:i]
    if klass not in ("firmware", "app", "host"):
        die(f"deps: unknown class {klass}")
    depfiles = args[i + 1:]
    base, farm, here = (os.path.realpath(p) for p in (base, farm, here))
    shim = os.path.join(here, "shim")
    patched = {}
    for line in open(patched_list, encoding="utf-8"):
        rel, digest = line.split()
        patched[rel] = digest
    app_files = {os.path.join(here, "glue", "app.c"), os.path.join(here, "glue", "bridge.h")}
    bad = []
    count = 0
    for df in depfiles:
        text = open(df, encoding="utf-8").read().replace("\\\n", " ")
        first = text.split("\n", 1)[0]
        _, _, deps = first.partition(":")
        for dep in deps.split():
            count += 1
            real = os.path.realpath(dep)
            if real.startswith("/usr/"):
                continue
            if klass == "host":
                if not (real.startswith(os.path.join(here, "glue") + os.sep)
                        or real.startswith(os.path.join(os.path.dirname(here), "sim-models") + os.sep)):
                    bad.append(f"{df}: host code reads {real}")
                continue
            if real.startswith(base + os.sep):
                rel = os.path.relpath(real, base)
                if rel in patched:
                    bad.append(f"{df}: reads the unpatched baseline copy of {rel}")
            elif real.startswith(farm + os.sep):
                rel = os.path.relpath(real, farm)
                if rel not in patched:
                    bad.append(f"{df}: reads {rel} from the farm, which is not a patched copy")
                elif hashlib.sha256(open(real, "rb").read()).hexdigest() != patched[rel]:
                    bad.append(f"{df}: the patched copy of {rel} changed")
            elif real.startswith(shim + os.sep):
                pass
            elif klass == "app" and real in app_files:
                pass
            else:
                bad.append(f"{df}: reads {real}, outside the allowed trees")
    if bad:
        die("dependency rule:\n  " + "\n  ".join(sorted(set(bad))))
    print(f"dependency rule ({klass}): ok, {len(depfiles)} objects, {count} reads")


DEFINE = re.compile(r"^\s*#\s*(define|undef)\s+([A-Za-z_][A-Za-z0-9_]*)", re.M)


def strip_comments(text):
    text = re.sub(r"/\*.*?\*/", lambda m: "\n" * m.group(0).count("\n"), text, flags=re.S)
    return re.sub(r"//[^\n]*", "", text)


def cmd_macros(args):
    here, base = args
    # 1. app.c: before #include "main.c" the only directive is #define main firmware_main.
    app = strip_comments(open(os.path.join(here, "glue/app.c"), encoding="utf-8").read())
    head, sep, _ = app.partition('#include "main.c"')
    if not sep:
        die('glue/app.c does not include "main.c"')
    directives = [l.strip() for l in head.split("\n") if l.strip()]
    if directives != ["#define main firmware_main"]:
        die("glue/app.c: before main.c only '#define main firmware_main' is allowed, found: %r" % directives)
    # 2. names the firmware defines (outside tests/ and ChibiOS/)
    fw = set()
    for root, dirs, files in os.walk(base):
        rel = os.path.relpath(root, base)
        if rel.split(os.sep)[0] in ("tests", "ChibiOS", "rust", "docs"):
            dirs[:] = []
            continue
        for f in files:
            if f.endswith((".c", ".h")):
                text = strip_comments(open(os.path.join(root, f), encoding="latin-1").read())
                fw.update(n for k, n in DEFINE.findall(text) if k == "define")
    # 3. shim/*.h define only names the firmware does not define
    clash = []
    for f in sorted(os.listdir(os.path.join(here, "shim"))):
        if f.endswith(".h"):
            text = strip_comments(open(os.path.join(here, "shim", f), encoding="utf-8").read())
            for kind, name in DEFINE.findall(text):
                if name in fw and not name.startswith("REFAPP_"):
                    clash.append(f"shim/{f}: {kind} {name}")
    # 4. shim/override/*.h redefine only the listed bus and HAL names
    allowed = {}
    for line in open(os.path.join(here, "shim/override/names.txt"), encoding="utf-8"):
        line = line.split("#", 1)[0].split()
        if line:
            if len(line) < 3:
                die("shim/override/names.txt: each name needs a file, the name and its kind")
            allowed.setdefault(line[0], set()).add(line[1])
    for f in sorted(os.listdir(os.path.join(here, "shim/override"))):
        if f.endswith(".h"):
            text = strip_comments(open(os.path.join(here, "shim/override", f), encoding="utf-8").read())
            undefs = {n for k, n in DEFINE.findall(text) if k == "undef"}
            for kind, name in DEFINE.findall(text):
                if name not in allowed.get(f, set()):
                    clash.append(f"shim/override/{f}: {kind} {name} is not in names.txt")
                elif kind == "define" and name not in undefs:
                    clash.append(f"shim/override/{f}: {name} defined without #undef of the original")
    if clash:
        die("macro rule:\n  " + "\n  ".join(clash))
    print(f"macro rule: ok ({len(fw)} firmware macro names checked)")


def cmd_bridge(args):
    text = strip_comments(open(args[0], encoding="utf-8").read())
    body = "\n".join(l for l in text.split("\n") if not l.lstrip().startswith("#"))
    words = re.findall(r"[A-Za-z_][A-Za-z0-9_]*", body)
    banned = {"enum", "struct", "union", "char", "bool", "_Bool", "short", "long", "float", "double", "signed",
              "unsigned", "int", "typedef"}
    found = sorted(set(w for w in words if w in banned))
    if found:
        die(f"{args[0]}: words outside the ABI-boundary rules: {found}")
    if re.search(r":\s*\d", body):
        die(f"{args[0]}: a bitfield")
    print("bridge rules: ok")


def cmd_ubsan(args):
    """Every sanitizer report must be a triaged location with its triaged check.

    UBSan prints "FILE:L:C: runtime error: ..." and, with report_error_type=1,
    "SUMMARY: UndefinedBehaviorSanitizer: CHECK FILE:L:C". Each runtime error
    needs a summary with a triaged (location, check); any AddressSanitizer or
    LeakSanitizer error fails."""
    triaged = set()
    for line in open(args[0], encoding="utf-8"):
        line = line.split("#", 1)[0].split()
        if line:
            triaged.add((line[0], line[1]))
    summaries, errors, bad = set(), set(), []
    for log in args[1:]:
        for line in open(log, encoding="utf-8", errors="replace"):
            m = re.search(r"SUMMARY: UndefinedBehaviorSanitizer: (\S+) (\S+?):(\d+):(\d+)", line)
            if m:
                check, path, ln, col = m.groups()
                summaries.add((f"{os.path.basename(path)}:{ln}:{col}", check))
                continue
            m = re.search(r"(\S+?):(\d+):(\d+): runtime error:", line)
            if m:
                path, ln, col = m.groups()
                errors.add(f"{os.path.basename(path)}:{ln}:{col}")
                continue
            if re.search(r"ERROR: (AddressSanitizer|LeakSanitizer)|SUMMARY: (AddressSanitizer|LeakSanitizer)", line):
                bad.append(line.strip())
    for loc in sorted(errors):
        if not any(l == loc for l, _ in summaries):
            bad.append(f"{loc}: a runtime error without a summary line")
    for loc, check in sorted(summaries):
        ok = (loc, check) in triaged
        print(f"ubsan report: {loc} {check}" + (" (triaged)" if ok else ""))
        if not ok:
            bad.append(f"{loc} {check}")
    if bad:
        die("sanitizer reports outside the triage list:\n  " + "\n  ".join(sorted(set(bad))))
    print(f"sanitizer: {len(summaries)} report location(s), all triaged")


def cmd_manifest(args):
    out = args[0]
    data = {}
    for kv in args[1:]:
        k, _, v = kv.partition("=")
        if v.startswith("@json:"):
            v = json.loads(v[6:])
        data[k] = v
    with open(out, "w", encoding="utf-8") as fh:
        json.dump(data, fh, sort_keys=True, indent=2)
        fh.write("\n")


def cmd_tree_list(args):
    root = args[0]
    paths = []
    for dirpath, dirs, files in os.walk(root):
        for f in files:
            paths.append(os.path.relpath(os.path.join(dirpath, f), root))
        for d in list(dirs):
            if os.path.islink(os.path.join(dirpath, d)):
                paths.append(os.path.relpath(os.path.join(dirpath, d), root))
    paths.sort()
    proc = subprocess.run(["git", "hash-object", "--no-filters", "--stdin-paths"], cwd=root,
                          input="\n".join(paths) + "\n", capture_output=True, text=True, check=True)
    ids = proc.stdout.split()
    lines = []
    for p, oid in zip(paths, ids):
        full = os.path.join(root, p)
        if os.path.islink(full) or not os.path.isfile(full):
            mode = "not-a-file"
        else:
            mode = "100755" if os.stat(full).st_mode & 0o100 else "100644"
        lines.append(f"{mode} {oid} {p}")
    sys.stdout.write("\n".join(sorted(lines)) + "\n")


COMMANDS = {
    "patch-files": cmd_patch_files,
    "patch-offsets": cmd_patch_offsets,
    "deps": cmd_deps,
    "macros": cmd_macros,
    "bridge": cmd_bridge,
    "ubsan": cmd_ubsan,
    "manifest": cmd_manifest,
    "tree-list": cmd_tree_list,
}

if __name__ == "__main__":
    if len(sys.argv) < 2 or sys.argv[1] not in COMMANDS:
        die("usage: checks.py " + "|".join(COMMANDS))
    COMMANDS[sys.argv[1]](sys.argv[2:])
