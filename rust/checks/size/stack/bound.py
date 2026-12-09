#!/usr/bin/env python3
"""Static stack bound of a linked ARMv6-M (Thumb) image, from its disassembly.

usage: bound.py IMAGE --assume FILE [--dwarf ELF] [--dis FILE] [--json OUT]
                [--without LABEL]... [--through LABEL]...
       bound.py selftest

Exit status: 0 when every stack in the assumption file's [stacks] is within its size;
1 when one is not; 2 when the analysis cannot finish (an unresolved register call or jump,
a stale assumption, recursion, a failure of the tool). A run with --without is a what-if,
never a bound: it prints its figures and exits 3 (2 when a call is unresolved).

Frames. The frame of a function is what its pushes and stack pointer subtractions take,
tracked in address order. After a return or a tail jump the depth returns to the deepest
depth seen so far in the function (code after it runs inside the frame), so a
shrink-wrapped prologue is never undercounted. `add/sub sp, rN` reads rN from a literal
load or an immediate move; any other value of rN stops the tool. `mov sp, rN` and `msr`
never deepen a frame: they restore the stack pointer or switch stacks (startup and thread
switch code).

Calls. A call (bl) or a jump out of the function (b, b<cond>) adds the callee's chain at
the depth of the instruction. A branch past the start of another function (libgcc's
divide-by-zero paths) counts as a call of that whole function; a branch to no function stops
the tool. A computed jump through pc is a jump table, and every entry is read: an entry
inside the function adds nothing, an entry elsewhere is a call at the depth of the jump.
LLVM's inline table (`add rM, pc; ldrb/ldrh rN, [rM, #OFF]; lsls rN, rN, #1; add pc, rN`) and
its inline table of addresses (`adr rT, TABLE; ...; ldr rN, [rT, rI]; mov pc, rN`) are read
up to the first instruction at or after the table or the first later constant that a
pc-relative load reads. A table of addresses elsewhere (`ldr rT, [pc, #X]; ...;
ldr rN, [rT, rI]; ...; mov pc, rN`) needs its number of entries from the assumption file. A
jump of another form is unresolved.
A register call (blx rN, or bx rN other than lr) is resolved, in order:
  1. rN holds a literal-pool function address (through register moves);
  2. the site is listed in the assumption file (see below);
  3. rN was loaded from slot OFF of a vtable (`ldr rN, [rV, #OFF]`, through register moves
     and stack spills): the candidates are the methods at OFF of every vtable whose trait is
     one of the `dyn` traits that the function's DWARF variables and parameters, inlined
     ones included, refer to (DWARF `<T as Trait>::{vtable}` of the DWARF build); when that
     leaves several traits, the call's own source line (system addr2line on the DWARF build,
     for a function at the same address and size there) keeps the candidates whose method
     name it contains;
  4. rN is an argument of a Rust function: the values its callers pass (three levels).
Otherwise the call is unresolved and the run exits 2.

The DWARF build is a build of the same commit with full debug information
(CARGO_PROFILE_RELEASE_DEBUG=full). It may link some functions at other addresses: vtable
words are read there and every function is carried over to IMAGE by its demangled name,
which has no crate hash. IMAGE itself serves when it has full DWARF.

Assumption file (TOML; every entry states its evidence in `why`):
  roots = [...]                 functions entered by hardware or by the scheduler
  [recursion] LABEL = N         a function that calls itself, at most N deep
  [site."KEY"]                  targets of the register calls at KEY:
      KEY = FUNCTION+0xOFFSET   one call (for code that does not change, such as the
                                pinned C baseline and ChibiOS)
      KEY = FUNCTION            every register call of a function that changes from build
                                to build; `calls = N` states their number, so a call added
                                or removed stops the tool
      targets = [LABEL...]      the called functions, or
      tables = [OBJECT...]      every function address stored in these data objects
                                (demangled names), less `except = [LABEL...]`, or
      trait = "PATH"            the vtable slot rule (3) for this one trait
      callers = [LABEL...]      every function that calls the function holding the site; the
                                tool checks it, and an `except` list requires it
  [jump."FUNCTION+0xOFFSET"]    entries = N: the size of the table of addresses that the
                                computed jump at the key reads (the guard compare, or the
                                values the index can take)
  [interrupts] locked = [REGEX...]
                                functions entered with interrupts disabled: no exception
                                frame is stacked while they or their callees run
  [[context]]                   in the functions that `inside` calls, directly or not, the
                                calls to `exclude`, the calls made by `exclude_from`, the
                                sites `exclude_sites` and the calls `exclude_calls = [[FROM,
                                TO]...]` are not taken
  [stacks.psp] size, roots, interrupt
                                bound = max(deepest chain, deepest interruptible chain +
                                interrupt): the allowance is stacked only where interrupts
                                are enabled
  [stacks.msp] size, levels, nest
                                one root per priority level at most is active; a preempting
                                level adds its deepest root and `nest` bytes of frame

A stale key, a target that the image does not have, a changed call count or an unknown
function in a rule stops the tool: the file must then be updated with its evidence.
"""
import argparse
import bisect
import json
import os
import re
import struct
import subprocess
import sys
import tempfile
import tomllib
from collections import defaultdict
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parent.parent))
import size  # noqa: E402  rust/checks/size/size.py: ELF, demangler and DWARF readers

LINE = re.compile(r"^\s*([0-9a-f]+):\t(\S+)(?:\s+(.*))?$")
REGS = re.compile(r"\{([^}]*)\}")
CLOBBER = ("r0", "r1", "r2", "r3", "ip", "r12", "lr")
WRITES_NOT = ("str", "strb", "strh", "cmp", "cmn", "tst", "push", "b", "bx", "bl", "blx")
COND_BRANCH = re.compile(r"^b(eq|ne|cs|cc|hs|lo|mi|pl|vs|vc|hi|ls|ge|lt|gt|le|al)?$")


class ToolError(Exception):
    """The analysis cannot finish: exit 2."""


def nregs(ops):
    n = 0
    for part in REGS.search(ops).group(1).split(","):
        part = part.strip()
        if "-" in part:
            a, b = part.split("-")
            n += int(b.lstrip("r")) - int(a.lstrip("r")) + 1
        elif part:
            n += 1
    return n


def imm(text):
    m = re.search(r"#(-?(?:0x[0-9a-f]+|\d+))", text)
    return int(m.group(1), 0) if m else None


def trait_key(text):
    """Trait with its generic arguments, without an associated `Output=..` binding."""
    text = text.strip()
    i = text.find(", Output=")
    if i < 0:
        return text
    depth, j = 0, i + 9
    while j < len(text):
        if text[j] == "<":
            depth += 1
        elif text[j] == ">":
            if depth == 0:
                break
            depth -= 1
        j += 1
    return text[:i] + text[j:]


def split_vtable_name(name):
    """'<T as Trait>::{vtable}' -> (T, Trait)."""
    inner = name[1:name.rindex(">::{vtable}")]
    depth = 0
    for i, ch in enumerate(inner):
        if ch == "<":
            depth += 1
        elif ch == ">":
            depth -= 1
        elif depth == 0 and inner.startswith(" as ", i):
            return inner[:i], inner[i + 4:]
    return inner, ""


class Image:
    """Functions, instructions and data words of a linked image."""

    def __init__(self, elf_path, dis_path):
        self.elf = size.Elf(Path(elf_path).read_bytes(), str(elf_path))
        self.sections = [s for s in self.elf.sections if s.loadable and s.type != 8]
        funcs = {}
        for sym in self.elf.symbols:
            if sym.type == 2 and sym.value < 0x20000000:
                start = sym.value & ~1
                if sym.size and (start not in funcs or funcs[start][1] < sym.size):
                    funcs[start] = (sym.name, sym.size)
                elif not sym.size and start not in funcs:
                    funcs[start] = (sym.name, 0)
        starts = sorted(funcs)
        for k, a in enumerate(starts):
            name, n = funcs[a]
            if not n:
                funcs[a] = (name, (starts[k + 1] if k + 1 < len(starts) else a + 2) - a)
        dem = size.Demangler(None).demangle([funcs[a][0] for a in starts])
        self._index(funcs, {a: (dem.get(funcs[a][0]) or funcs[a][0]) for a in starts})
        for line in Path(dis_path).read_text().splitlines():
            m = LINE.match(line)
            if not m or m.group(2).startswith("."):
                continue
            addr = int(m.group(1), 16)
            f = self.owner(addr)
            if f is not None:
                self.code[f].append((addr, re.sub(r"\.(n|w)$", "", m.group(2)),
                                     (m.group(3) or "").split(";")[0].strip()))

    def _index(self, funcs, labels):
        self.funcs, self.starts, self.label = funcs, sorted(funcs), labels
        self.by_name = defaultdict(list)
        for a in self.starts:
            self.by_name[labels[a]].append(a)
            if funcs[a][0] != labels[a]:
                self.by_name[funcs[a][0]].append(a)
        self.code = defaultdict(list)

    def owner(self, addr):
        k = bisect.bisect_right(self.starts, addr) - 1
        if k >= 0 and addr < self.starts[k] + self.funcs[self.starts[k]][1]:
            return self.starts[k]
        return None

    def read(self, addr, n):
        for s in self.sections:
            if s.addr <= addr and addr + n <= s.addr + s.size:
                return self.elf.data[s.offset + addr - s.addr:s.offset + addr - s.addr + n]
        return None

    def word(self, addr):
        b = self.read(addr, 4)
        return int.from_bytes(b, "little") if b is not None else None

    def data_tables(self):
        """Function labels stored in each named data object, by symbol and by demangled name."""
        objs = sorted((s.value, s.size, s.name) for s in self.elf.symbols if s.type == 1 and s.size)
        starts = [o[0] for o in objs]
        out = defaultdict(list)
        for sec in self.sections:
            if sec.name in (".text", "vectors"):
                continue
            for off in range(0, sec.size - 3, 4):
                w = struct.unpack_from("<I", self.elf.data, sec.offset + off)[0]
                a = sec.addr + off
                k = bisect.bisect_right(starts, a) - 1
                if w & 1 and (w & ~1) in self.funcs and k >= 0 and a < objs[k][0] + objs[k][1]:
                    out[objs[k][2]].append(self.label[w & ~1])
        # The demangled name survives a rebuild (no crate hash); a name two objects share is left out.
        dem = size.Demangler(None).demangle(list(out))
        named = defaultdict(list)
        for sym in out:
            if (d := dem.get(sym)) and d != sym:
                named[d].append(sym)
        for d, syms in named.items():
            if len(syms) == 1 and d not in out:
                out[d] = out[syms[0]]
        return out


def enters(img, f, t, addr):
    """The function that a branch of f to t enters: t itself, None for a branch inside f, or the
    function holding t (an entry past its start, bounded by that function's whole chain)."""
    if t in img.funcs:
        return t
    if f <= t < f + img.funcs[f][1]:
        return None
    o = img.owner(t)
    if o is None:
        raise ToolError(f"{img.label[f]} {addr:#x}: branch to {t:#x}, outside every function")
    return o


def analyse(img):
    """Frame, direct calls, register-call sites and computed jumps of every function."""
    frames, calls, sites, jumps = {}, defaultdict(list), [], []
    for f in img.starts:
        ins = img.code.get(f, [])
        depth = body = maxd = 0
        regval = {}
        end = f + img.funcs[f][1]
        for k, (addr, mn, ops) in enumerate(ins):
            if mn in ("mov", "add") and ops.startswith("pc,"):
                jumps.append((f, addr, depth, k, ops.split(",")[1].strip(), mn))
                depth = body
            elif mn == "push":
                depth += 4 * nregs(ops)
            elif mn == "sub" and ops.startswith("sp, #"):
                depth += imm(ops)
            elif mn == "add" and ops.startswith("sp, #"):
                depth = max(0, depth - imm(ops))
            elif mn in ("add", "sub") and re.match(r"sp, (sp, )?r\d+$", ops):
                val = regval.get(ops.split()[-1])
                if val is None:
                    raise ToolError(f"{img.label[f]} {addr:#x}: {mn} {ops}: register value unknown")
                v = val - (1 << 32) if val >= 1 << 31 else val
                depth = max(0, depth - (v if mn == "add" else -v))
            elif mn == "mov" and ops.startswith("sp,"):
                pass  # restores the stack pointer: never deeper
            elif mn == "pop":
                depth = body if "pc" in ops else max(0, depth - 4 * nregs(ops))
            elif mn == "bx":
                if ops != "lr":
                    sites.append((f, addr, depth, ops, k, "tail"))
                depth = body
            elif mn == "bl":
                c = enters(img, f, int(ops.split()[0], 16), addr)
                if c is not None:
                    calls[f].append((depth, c, addr))
            elif mn == "blx":
                t = regval.get(ops.strip())
                if t is not None and (t & ~1) in img.funcs:
                    calls[f].append((depth, t & ~1, addr))
                else:
                    sites.append((f, addr, depth, ops.strip(), k, "call"))
            elif COND_BRANCH.match(mn) and ops:
                t = int(ops.split()[0], 16)
                if not (f <= t < end):
                    calls[f].append((depth, enters(img, f, t, addr), addr))
                    if mn == "b":
                        depth = body
            dest = ops.split(",")[0].strip() if ops else ""
            if mn == "ldr" and "[pc, #" in ops:
                regval[dest] = img.word(((addr + 4) & ~3) + imm(ops.split("[pc,")[1]))
            elif mn in ("movs", "mov") and re.match(r"r\d+, #", ops):
                regval[dest] = imm(ops)
            elif mn == "mov" and re.match(r"r\d+, r\d+$", ops):
                regval[dest] = regval.get(ops.split(",")[1].strip())
            elif mn in ("negs", "rsbs") and re.match(r"r\d+, r\d+", ops):
                v = regval.get(ops.split(",")[1].strip())
                regval[dest] = (-v) & 0xFFFFFFFF if v is not None else None
            elif mn in ("bl", "blx"):
                for r in CLOBBER:
                    regval.pop(r, None)
            elif dest.startswith("r") and mn not in WRITES_NOT:
                regval[dest] = None
            maxd = max(maxd, depth)
            body = max(body, depth)
        frames[f] = maxd
    return frames, calls, sites, jumps


def def_index(ins, k, reg):
    """Index of the last instruction before k that writes reg, or None (a call clobbers r0-r3)."""
    for j in range(k - 1, -1, -1):
        mn, ops = ins[j][1], ins[j][2]
        if mn in ("bl", "blx") and reg in CLOBBER:
            return None
        if mn == "ldmia" and reg in [r.strip() for r in REGS.search(ops).group(1).split(",")]:
            return j
        if mn == "ldmia" and ops.split(",")[0].rstrip("!").strip() == reg and "!" in ops:
            return j
        if mn == "pop" and "pc" in ops:
            continue  # a return: the next instruction is reached by a branch
        if mn == "pop" and reg in ops:
            return j
        if mn in WRITES_NOT or not ops:
            continue
        if ops.split(",")[0].strip() == reg:
            return j
    return None


def spill_store(ins, j, off):
    """Index of the `str rX, [sp, #off]` before j, and rX."""
    for i in range(j - 1, -1, -1):
        s2 = re.match(r"(r\d+), \[sp(?:, #(\d+))?\]$", ins[i][2])
        if ins[i][1] == "str" and s2 and int(s2.group(2) or 0) == off:
            return i, s2.group(1)
    return None, None


def base_add(ins, k, reg, hops=0):
    """Constant added to the pointer in reg since it was loaded (through moves and spills)."""
    j = def_index(ins, k, reg)
    if j is None or hops > 8:
        return 0
    mn, ops = ins[j][1], ins[j][2]
    if mn in ("adds", "add") and re.match(r"r\d+, #", ops):
        return base_add(ins, j, reg, hops + 1) + imm(ops)
    if mn in ("adds", "add") and re.match(r"r\d+, r\d+, #", ops):
        return base_add(ins, j, ops.split(",")[1].strip(), hops + 1) + imm(ops)
    if mn == "mov" and re.match(r"r\d+, r\d+$", ops):
        return base_add(ins, j, ops.split(",")[1].strip(), hops + 1)
    m = re.match(r"r\d+, \[sp(?:, #(\d+))?\]$", ops)
    if mn == "ldr" and m:  # a spilled pointer: follow the store
        i, r = spill_store(ins, j, int(m.group(1) or 0))
        return base_add(ins, i, r, hops + 1) if i is not None else 0
    return 0  # the vtable pointer as loaded from memory (a fat pointer, a static, a supertrait slot)


def slot_of(ins, k, reg, hops=0):
    """Slot offset of the vtable load that defined reg before instruction k, or None."""
    if hops > 8:
        return None
    j = def_index(ins, k, reg)
    if j is None:
        return None
    mn, ops = ins[j][1], ins[j][2]
    if mn == "mov" and re.match(r"r\d+, r\d+$", ops):
        return slot_of(ins, j, ops.split(",")[1].strip(), hops + 1)
    m = re.match(r"r\d+, \[(r\d+|sp)(?:, #(\d+))?\]$", ops)
    if mn == "ldr" and m and m.group(1) == "sp":
        i, r = spill_store(ins, j, int(m.group(2) or 0))
        return slot_of(ins, i, r, hops + 1) if i is not None else None
    if mn == "ldr" and m:
        return int(m.group(2) or 0) + base_add(ins, j, m.group(1))
    m = re.match(r"r\d+, \[(r\d+), (r\d+)\]$", ops)
    if mn == "ldr" and m:
        j2 = def_index(ins, j, m.group(2))
        c = imm(ins[j2][2]) if j2 is not None and ins[j2][1] in ("movs", "mov") and \
            re.match(r"r\d+, #", ins[j2][2]) else None
        if c is None:
            return None
        return c + base_add(ins, j, m.group(1))
    return None


def entry_param(ins, k, reg, hops=0):
    """The argument register (r0-r3 at entry) that reg holds before instruction k, through
    register moves and stack spills; None when reg is computed or a call clobbers it."""
    if hops > 8:
        return None
    for j in range(k - 1, -1, -1):
        mn, ops = ins[j][1], ins[j][2]
        if mn in ("bl", "blx") and reg in CLOBBER:
            return None
        if mn == "pop" and "pc" in ops:
            continue
        if mn in ("ldmia", "pop") and reg in ops:
            return None
        if mn in WRITES_NOT or not ops or ops.split(",")[0].strip() != reg:
            continue
        if mn in ("mov", "movs") and re.match(r"r\d+, r\d+$", ops):
            return entry_param(ins, j, ops.split(",")[1].strip(), hops + 1)
        m = re.match(r"r\d+, \[sp(?:, #(\d+))?\]$", ops)
        if mn == "ldr" and m:
            i, r = spill_store(ins, j, int(m.group(1) or 0))
            return entry_param(ins, i, r, hops + 1) if i is not None else None
        return None
    return reg if reg in ("r0", "r1", "r2", "r3") else None


def dwarf_info(dwarf_elf, img, readelf):
    """Vtables (address, type, trait, methods) and the dyn traits of each function of img."""
    d = size.Dwarf(Path(dwarf_elf), readelf)
    dimg = size.Elf(Path(dwarf_elf).read_bytes(), str(dwarf_elf))
    dsecs = [s for s in dimg.sections if s.loadable and s.type != 8]
    dfun = {}
    for sym in dimg.symbols:
        if sym.type == 2 and sym.value < 0x20000000:
            dfun.setdefault(sym.value & ~1, sym.name)
    ddem = size.Demangler(None).demangle(list(dfun.values()))

    def carry(addr):
        name = dfun.get(addr)
        return [] if name is None else sorted(set(img.by_name.get(ddem.get(name) or name, [])))

    def dword(addr):
        for sec in dsecs:
            if sec.addr <= addr <= sec.addr + sec.size - 4:
                return struct.unpack_from("<I", dimg.data, sec.offset + addr - sec.addr)[0]
        return None
    vtables = []
    for off, die in d.dies.items():
        if die["tag"] != "DW_TAG_variable" or not d.name(off).endswith("::{vtable}"):
            continue
        m = re.search(r"DW_OP_addr: ([0-9a-f]+)", die.get("DW_AT_location", ""))
        if not m:
            continue
        addr = int(m.group(1), 16)
        t = d.ref(off)
        n = len(d.members(t)) if t is not None else 0
        typ, trait = split_vtable_name(d.name(off))
        words = [dword(addr + 4 * i) for i in range(max(n, 3))]
        vtables.append({"addr": addr, "type": typ, "trait": trait, "base": trait_key(trait),
                        "size": words[1] if n > 1 else None, "words": words[3:],
                        "methods": [carry(w & ~1) if w else [] for w in words[3:]],
                        "drop": carry(words[0] & ~1) if words[0] else []})
    traits = defaultdict(set)
    dyn = re.compile(r"^(?:&mut |&|\*mut |\*const )?dyn (.+)$")
    for off, die in d.dies.items():
        if die["tag"] != "DW_TAG_subprogram" or "DW_AT_low_pc" not in die:
            continue
        lows = carry(int(re.match(r"(0x[0-9a-f]+)", die["DW_AT_low_pc"]).group(1), 16) & ~1)
        if not lows:
            continue
        stack = list(die["children"])
        while stack:
            c = stack.pop()
            cd = d.dies[c]
            stack.extend(cd["children"])
            if cd["tag"] not in ("DW_TAG_variable", "DW_TAG_formal_parameter"):
                continue
            t = d.ref(c)
            if t is None and (o := d.ref(c, "DW_AT_abstract_origin")) is not None:
                t = d.ref(o)
            for _ in range(4):
                if t is None:
                    break
                if (mm := dyn.match(d.name(t))):
                    for low in lows:
                        traits[low].add(trait_key(mm.group(1)))
                    break
                if d.dies[t]["tag"] == "DW_TAG_structure_type":
                    # a struct holding a fat pointer: look at its members once
                    for _, _, _, mt in d.members(t):
                        if mt is not None and (mm := dyn.match(d.name(mt))):
                            for low in lows:
                                traits[low].add(trait_key(mm.group(1)))
                    break
                t = d.ref(t)
    dsizes = {sym.value & ~1: sym.size for sym in dimg.symbols if sym.type == 2}
    return vtables, traits, dsizes


def narrow_by_source(resolved, img, dwarf_elf, dsizes):
    """A slot shared by several traits: keep the candidates whose method name the call's own
    source line names (system addr2line: binutils 2.4x reads Rust DWARF 5, the gcc 8 one does
    not). Only for functions at the same address and size in the DWARF build."""
    multi = [r for r in resolved if r[4] and r[4].startswith("vtable slot") and r[4].count("'") > 2
             and dsizes.get(r[0]) == img.funcs[r[0]][1]]
    if not multi:
        return
    out = subprocess.run(["addr2line", "-e", str(dwarf_elf)], input="".join(f"{r[1]:#x}\n" for r in multi),
                         capture_output=True, text=True).stdout
    for r, loc in zip(multi, out.splitlines()):
        m = re.match(r"^(.*\.rs):(\d+)", loc)
        if not m or not Path(m.group(1)).exists():
            continue
        text = Path(m.group(1)).read_text().splitlines()[int(m.group(2)) - 1]
        keep = [c for c in r[3] if re.search(r"\b" + re.escape(img.label[c].rsplit("::", 1)[-1]) + r"\b", text)]
        if keep and len(keep) < len(r[3]):
            r[3] = keep
            r[4] += f"; narrowed by {Path(m.group(1)).name}:{m.group(2)} `{text.strip()[:60]}`"


class Bound:
    """Call graph with the register calls resolved, and the depth queries over it."""

    def __init__(self, img, assume, vtables=(), traits=None, tables=None, narrow=None):
        self.img, self.assume = img, assume
        self.vtables, self.traits = list(vtables), traits or {}
        self.frames, self.calls, sites, jumps = analyse(img)
        self.tables = img.data_tables() if tables is None else tables
        self.recursion = assume.get("recursion", {})
        self.site_addrs = {a for _, a, *_ in sites}
        self.sites_of = defaultdict(list)
        for f, a, *_ in sites:
            self.sites_of[f].append(a)
        by_site = {a: v for k, v in assume.get("site", {}).items() for a in self.site_keys(k, v)}
        self.resolved, self.unresolved = self.resolve(sites, by_site)
        if narrow:
            narrow(self.resolved)
        for f, addr, depth, cands, _, _ in self.resolved:
            for c in cands:
                self.calls[f].append((depth, c, addr))
        self.jump_addrs = {a for _, a, *_ in jumps}
        # Words that pc-relative loads and address computations read: a constant pool, never a table.
        self.literals = sorted({((a + 4) & ~3) + imm(ops.split("pc,")[1]) for ins in img.code.values()
                                for a, mn, ops in ins if (mn == "ldr" and "[pc, #" in ops)
                                or (mn == "add" and re.match(r"r\d+, pc, #", ops))})
        self.jump_entries = {self.jump_key(k): v for k, v in assume.get("jump", {}).items()}
        self.jumps = []
        for f, addr, depth, k, reg, _ in jumps:
            targets = self.jump_targets(f, k, addr)
            if targets is None:
                self.unresolved.append((img.label[f], hex(addr), depth, reg, "jump", []))
                continue
            out = set()
            for t in targets:
                if not (f <= t < f + img.funcs[f][1]):
                    if img.owner(t) is None:
                        raise ToolError(f"{img.label[f]} {addr:#x}: jump table entry {t:#x}, outside every function")
                    out.add(enters(img, f, t, addr))
            for c in sorted(out):
                self.calls[f].append((depth, c, addr))
            self.jumps.append((f, addr, len(targets), sorted(out)))
        locked_re = [re.compile(x) for x in assume.get("interrupts", {}).get("locked", [])]
        self.locked = {a for a in img.funcs if any(r.search(img.label[a]) for r in locked_re)}
        self.rules = []
        for r in assume.get("context", []):
            edges = set()
            for pair in r.get("exclude_calls", []):
                if len(pair) != 2:
                    raise ToolError(f"context: exclude_calls takes [FROM, TO] pairs, not {pair}")
                frm, to = self.functions([pair[0]], "context"), self.functions([pair[1]], "context")
                if not any(c in to for g in frm for _, c, _ in self.calls.get(g, [])):
                    raise ToolError(f"context: {pair[0]} does not call {pair[1]} (stale rule)")
                edges |= {(g, c) for g in frm for c in to}
            self.rules.append((self.functions([r["inside"]], "context"),
                               self.functions(r.get("exclude", []), "context"),
                               self.functions(r.get("exclude_from", []), "context"),
                               {a for x in r.get("exclude_sites", []) for a in self.site_keys(x)},
                               edges))
        self.check_callers(assume)

    def functions(self, names, what):
        out = set()
        for n in names:
            if not self.img.by_name.get(n):
                raise ToolError(f"{what}: unknown function {n}")
            out |= set(self.img.by_name[n])
        return out

    def function(self, name, key):
        fs = sorted({f for f in self.img.starts if self.img.label[f] == name} | set(self.img.by_name.get(name, [])))
        if len(fs) != 1:
            raise ToolError(f"assume site {key}: {len(fs)} functions named {name!r}")
        return fs[0]

    def check_callers(self, assume):
        """A site entry's `callers`: every function that calls the function holding the site,
        directly or through a resolved call, is listed. An `except` list needs them."""
        img = self.img
        callers_of = defaultdict(set)
        for g, lst in self.calls.items():
            for _, c, _ in lst:
                callers_of[c].add(g)
        for key, entry in assume.get("site", {}).items():
            if "except" in entry and "callers" not in entry:
                raise ToolError(f"assume site {key}: an except list depends on the callers of its function; "
                                "state them in callers")
            if "callers" not in entry:
                continue
            listed = self.functions(entry["callers"], f"assume site {key}: callers")
            for holder in {img.owner(a) for a in self.site_keys(key, entry)}:
                extra = sorted(img.label[g] for g in callers_of[holder] - listed)
                if extra:
                    raise ToolError(f"assume site {key}: {img.label[holder]} is also called by {extra} (stale callers)")

    def jump_key(self, key):
        """The computed jump named by a [jump] key: FUNCTION+0xOFFSET or an address."""
        if key.startswith("0x"):
            a = int(key, 16)
        elif re.search(r"\+0x[0-9a-f]+$", key):
            name, _, off = key.rpartition("+")
            a = self.function(name, key) + int(off, 16)
        else:
            raise ToolError(f"assume jump {key}: name it FUNCTION+0xOFFSET or by its address")
        if a not in self.jump_addrs:
            raise ToolError(f"assume jump {key}: no computed jump at {a:#x} (stale assumption)")
        return a

    def inline_end(self, f, k, start):
        """End of an inline table that starts at start, after the jump at instruction k of f: the
        next instruction at or after start (alignment padding can come between the jump and the
        table), or the end of f, and before the first later constant that a pc-relative load
        reads. Returns start when the table does not lie after the jump."""
        ins = self.img.code[f]
        if start <= ins[k][0]:
            return start
        i = bisect.bisect_left(ins, (start,), lo=k + 1)
        end = ins[i][0] if i < len(ins) else f + self.img.funcs[f][1]
        i = bisect.bisect_right(self.literals, start)
        return min(end, self.literals[i]) if i < len(self.literals) else end

    def jump_targets(self, f, k, addr):
        """Targets of the computed jump at instruction k of f, or None when its table is unknown."""
        img, ins = self.img, self.img.code[f]
        mn, reg = ins[k][1], ins[k][2].split(",")[1].strip()
        if mn == "add":
            # LLVM's Thumb-1 jump table: add rM, pc; ldrb/ldrh rN, [rM, #OFF]; lsls rN, rN, #1;
            # add pc, rN; then the table, inline, as far as inline_end allows (the next
            # instruction, or the constant pool that may follow the table).
            if k < 3:
                return None
            (a0, m0, o0), (_, m1, o1), (_, m2, o2) = ins[k - 3], ins[k - 2], ins[k - 1]
            ma = re.match(r"(r\d+), pc$", o0)
            ml = re.match(r"(r\d+), \[(r\d+), #(\d+)\]$", o1)
            if not (m0 == "add" and ma and m1 in ("ldrb", "ldrh") and ml and ml.group(1) == reg
                    and ml.group(2) == ma.group(1) and m2 == "lsls" and o2 == f"{reg}, {reg}, #1"):
                return None
            w = 1 if m1 == "ldrb" else 2
            start = a0 + 4 + int(ml.group(3))
            end = self.inline_end(f, k, start)
            data = img.read(start, end - start) if end > start else None
            if not data:
                return None
            return [addr + 4 + 2 * int.from_bytes(data[i:i + w], "little") for i in range(0, len(data) - w + 1, w)]
        j = def_index(ins, k, reg)
        m = re.match(r"r\d+, \[(r\d+), r\d+\]$", ins[j][2]) if j is not None and ins[j][1] == "ldr" else None
        jt = def_index(ins, j, m.group(1)) if m else None
        ma = re.match(r"r\d+, pc, #(\d+)$", ins[jt][2]) if jt is not None and ins[jt][1] == "add" else None
        if ma and addr not in self.jump_entries:
            # LLVM's inline table of addresses: adr rT, TABLE; ...; ldr rN, [rT, rI]; mov pc, rN;
            # then the words, as far as inline_end allows.
            start = ((ins[jt][0] + 4) & ~3) + int(ma.group(1))
            end = self.inline_end(f, k, start)
            words = [img.word(a) for a in range(start, end - 3, 4)]
            return [x & ~1 for x in words] if words and None not in words else None
        entry = self.jump_entries.get(addr)
        if entry is None:
            return None
        # A table of addresses: ldr rT, [pc, #X]; ...; ldr rN, [rT, rI]; ...; mov pc, rN.
        if jt is None or ins[jt][1] != "ldr" or "[pc, #" not in ins[jt][2]:
            raise ToolError(f"assume jump {addr:#x}: no table of addresses loaded before the jump")
        base = img.word(((ins[jt][0] + 4) & ~3) + imm(ins[jt][2].split("[pc,")[1]))
        words = [img.word(base + 4 * i) if base is not None else None for i in range(entry["entries"])]
        if None in words:
            raise ToolError(f"assume jump {addr:#x}: the table at {base} is not in the image")
        return [x & ~1 for x in words]

    def site_keys(self, key, entry=None):
        """Register-call sites named by an assumption key (module docstring)."""
        if key.startswith("0x"):
            out = [int(key, 16)]
        elif re.search(r"\+0x[0-9a-f]+$", key):
            name, _, off = key.rpartition("+")
            out = [self.function(name, key) + int(off, 16)]
        else:
            out = sorted(self.sites_of.get(self.function(key, key), []))
            want = (entry or self.assume.get("site", {}).get(key, {})).get("calls")
            if want is None or len(out) != want:
                raise ToolError(f"assume site {key}: {len(out)} register calls, the entry states {want}")
        for a in out:
            if a not in self.site_addrs:
                raise ToolError(f"assume site {key}: no register call at {a:#x} (stale assumption)")
        return out

    def slot_cands(self, off, tset):
        """Methods at slot off of the vtables of the traits tset and of the vtables they hold."""
        own = [v for v in self.vtables if v["base"] in tset]
        linked = {id(w) for v in own for w in self.vtables if w["addr"] in v["words"]}
        vts = own + [w for w in self.vtables if id(w) in linked]
        if off >= 12 and vts:
            c = sorted({a for v in vts if (off - 12) // 4 < len(v["methods"]) for a in v["methods"][(off - 12) // 4]})
            return (c, f"vtable slot {off} of {sorted(tset)}") if c else None
        if off == 0 and vts:
            c = sorted({a for v in vts for a in v["drop"]})
            return (c, f"drop slot of {sorted(tset)}") if c else None
        return None

    def resolve(self, sites, by_site):
        img = self.img
        at_index = {x[0]: (g, k) for g, ins in img.code.items() for k, x in enumerate(ins)}
        callers = defaultdict(list)
        for g, lst in self.calls.items():
            for _, callee, at in lst:
                callers[callee].append(at_index[at])

        def value(f, k, reg, budget):
            """Candidate functions that reg holds before instruction k of f, or None."""
            ins = img.code[f]
            j = def_index(ins, k, reg)
            if j is not None and ins[j][1] == "ldr" and "[pc, #" in ins[j][2]:
                w = img.word(((ins[j][0] + 4) & ~3) + imm(ins[j][2].split("[pc,")[1]))
                return ([w & ~1], "literal function address") if w and (w & ~1) in img.funcs else None
            s = slot_of(ins, k, reg)
            if s is not None and self.traits.get(f):
                return self.slot_cands(s, self.traits[f])
            p = entry_param(ins, k, reg)
            if p is None or budget == 0 or not callers.get(f):
                return None
            out, hows = set(), set()
            for g, kc in callers[f]:
                r = value(g, kc, p, budget - 1)
                if r is None:
                    return None
                out.update(r[0])
                hows.add(r[1])
            return sorted(out), f"argument {p}, from {len(callers[f])} call sites: " + "; ".join(sorted(hows))

        resolved, unresolved = [], []
        for f, addr, depth, reg, k, kind in sites:
            cands, how = None, None
            entry = by_site.get(addr)
            if entry and "trait" in entry:
                s = slot_of(img.code[f], k, reg)
                r = self.slot_cands(s, {entry["trait"]}) if s is not None else None
                if r is None:
                    raise ToolError(f"assume site {addr:#x}: no slot of {entry['trait']}")
                cands, how = r[0], f"assumed trait {entry['trait']}: {entry.get('why', '')}; {r[1]}"
            elif entry:
                names = list(entry.get("targets", []))
                for table in entry.get("tables", []):
                    if table not in self.tables:
                        raise ToolError(f"assume site {addr:#x}: no data object {table} holds functions")
                    names += self.tables[table]
                for n in entry.get("except", []):
                    if n not in names:
                        raise ToolError(f"assume site {addr:#x}: except {n} is not a target")
                names = [n for n in names if n not in entry.get("except", [])]
                if any(not img.by_name.get(n) for n in names):
                    raise ToolError(f"assume site {addr:#x}: unknown target among {names}")
                cands = sorted({a for n in names for a in img.by_name[n]})
                how = "assumed: " + entry.get("why", "")
            else:
                rust = img.funcs[f][0].startswith(("_ZN", "_R")) or bool(self.traits.get(f))
                r = value(f, k, reg, 3) if rust else None
                if r:
                    cands, how = r
            if cands is None or (not cands and not (how or "").startswith("assumed")):
                unresolved.append((img.label[f], hex(addr), depth, reg, kind, sorted(self.traits.get(f, set()))))
                continue
            resolved.append([f, addr, depth, cands, how, kind])
        return resolved, unresolved

    def own_calls(self, f, ctx):
        """The calls f makes under the context rules ctx, and the rules active below f."""
        rules = self.rules
        ex_f = set().union(*(rules[i][1] for i in ctx))
        ex_from = set().union(*(rules[i][2] for i in ctx))
        ex_s = set().union(*(rules[i][3] for i in ctx))
        ex_e = set().union(*(rules[i][4] for i in ctx))
        sub = frozenset(ctx | {i for i, r in enumerate(rules) if f in r[0]})
        own = [] if f in ex_from else [c for c in self.calls.get(f, []) if c[1] not in ex_f and c[2] not in ex_s
                                       and (f, c[1]) not in ex_e]
        return own, sub

    def totals(self, skip):
        """Deepest chain below each (function, context); calls into `skip` are not taken."""
        img, memo, state, best = self.img, {}, {}, {}

        def total(f, path=(), ctx=frozenset()):
            key = (f, ctx)
            if key in memo:
                return memo[key]
            if state.get(key) == 1:
                cyc = [x for x, _ in path[[p for p, _ in path].index(f):]] + [f]
                raise ToolError("recursion: " + " -> ".join(img.label[x][:60] for x in cyc))
            state[key] = 1
            own, sub = self.own_calls(f, ctx)
            t, arg = self.frames.get(f, 0), None
            selfdepth = max((d for d, c, _ in own if c == f), default=None)
            if selfdepth is not None and img.label[f] not in self.recursion:
                raise ToolError(f"recursion: {img.label[f]} calls itself; bound it in [recursion]")
            for depth, callee, at in own:
                if callee not in img.funcs or callee == f or callee in skip:
                    continue
                v = depth + total(callee, path + ((f, ctx),), sub)
                if v > t:
                    t, arg = v, (callee, depth, at, sub)
            if selfdepth is not None:
                t += (self.recursion[img.label[f]] - 1) * selfdepth
            state[key] = 2
            memo[key], best[key] = t, arg
            return t
        return total, best

    def through(self, skip, targets, total_all, best_all):
        """The deepest chain that passes through one of `targets`."""
        memo, best, neg = {}, {}, -10**9

        def tt(f, ctx=frozenset()):
            if f in targets:
                return total_all(f, (), ctx)
            key = (f, ctx)
            if key in memo:
                return memo[key]
            memo[key] = neg  # a cycle is bounded by total_all; it adds no chain here
            own, sub = self.own_calls(f, ctx)
            t, arg = neg, None
            for depth, callee, at in own:
                if callee not in self.img.funcs or callee == f or callee in skip:
                    continue
                v = depth + tt(callee, sub)
                if v > t:
                    t, arg = v, (callee, depth, at, sub)
            memo[key], best[key] = t, arg
            return t

        def chain(f):
            out, ctx, inside = [], frozenset(), False
            while f is not None:
                inside = inside or f in targets
                arg = (best_all if inside else best).get((f, ctx))
                out.append(self.step(f, arg))
                f, ctx = (arg[0], arg[3]) if arg else (None, None)
            return out
        return tt, chain

    def step(self, f, arg):
        return (self.img.label[f], self.frames.get(f, 0), arg[1] if arg else None, hex(arg[2]) if arg else None)

    def chain(self, f, best):
        out, ctx = [], frozenset()
        while f is not None:
            arg = best.get((f, ctx))
            out.append(self.step(f, arg))
            f, ctx = (arg[0], arg[3]) if arg else (None, None)
        return out

    def run(self, without=(), through=()):
        """The report: stacks, root chains, through queries and the resolved graph."""
        img, assume = self.img, self.assume
        gone = self.functions(without, "--without")
        total, best = self.totals(gone)
        total_int, best_int = self.totals(self.locked | gone)
        roots = {}
        for r in assume.get("roots", []):
            if not img.by_name.get(r):
                raise ToolError(f"roots: unknown function {r}")
            a = img.by_name[r][0]
            roots[r] = {"depth": total(a), "chain": self.chain(a, best),
                        "depth_interruptible": total_int(a), "chain_interruptible": self.chain(a, best_int)}
        stacks = {}
        st = assume.get("stacks", {})
        if "psp" in st:
            c = st["psp"]
            for r in c["roots"]:
                lk, it = roots[r]["depth"], roots[r]["depth_interruptible"]
                stacks[f"psp {r}"] = {"size": c["size"], "locked_path": lk, "interruptible_path": it,
                                      "interrupt": c["interrupt"], "bound": max(lk, it + c["interrupt"])}
        if "msp" in st:
            c = st["msp"]
            level = [max((roots[h]["depth"], h) for h in lv) for lv in c["levels"]]
            stacks["msp"] = {"size": c["size"], "levels": level, "nest": c["nest"],
                             "bound": sum(d for d, _ in level) + c["nest"] * (len(level) - 1)}
        queries = {}
        for n in through:
            targets = self.functions([n], "--through")
            tt, ch = self.through(gone, targets, total, best)
            tti, chi = self.through(self.locked | gone, targets, total_int, best_int)
            # A function below the PSP root, or the MSP root that reaches it.
            starts = [r for r in st.get("psp", {}).get("roots", [])] + [h for lv in st.get("msp", {}).get("levels", []) for h in lv]
            best_root = max(starts, key=lambda r: tt(img.by_name[r][0]))
            a = img.by_name[best_root][0]
            lk, it = tt(a), tti(a)
            allow = st["psp"]["interrupt"] if best_root in st.get("psp", {}).get("roots", []) else 0
            queries[n] = {"root": best_root, "locked_path": lk, "interruptible_path": it,
                          "bound": max(lk, it + allow) if lk > 0 else None, "chain": ch(a), "chain_interruptible": chi(a)}
        return {"stacks": stacks, "what_if_without": list(without), "through": queries,
                "locked": sorted(img.label[a] for a in self.locked), "roots": roots,
                "resolved": [(img.label[f], hex(a), d, [img.label[c] for c in cs], how, kind)
                             for f, a, d, cs, how, kind in self.resolved],
                "unresolved": self.unresolved,
                "jumps": [(img.label[f], hex(a), n, [img.label[c] for c in out]) for f, a, n, out in self.jumps],
                "vtables": [{**v, "methods": [[img.label.get(a) for a in m] for m in v["methods"]],
                             "drop": [img.label.get(a) for a in v["drop"]]} for v in self.vtables],
                "graph": {img.label[f]: [(d, img.label.get(c, hex(c)), hex(a)) for d, c, a in lst]
                          for f, lst in self.calls.items()},
                "frames_top": sorted(((img.label[f], n) for f, n in self.frames.items()), key=lambda x: -x[1])[:40]}


def arm_tool(name):
    return str(Path(os.environ.get("ARM_GCC_BIN", size.DEFAULT_ARM_BIN)) / f"arm-none-eabi-{name}")


def main(argv):
    p = argparse.ArgumentParser(prog="bound.py", description=__doc__.split("\n\n")[0])
    p.add_argument("image")
    p.add_argument("--assume", required=True, help="assumption file (TOML)")
    p.add_argument("--dwarf", help="a full-DWARF build of the same commit (default: IMAGE)")
    p.add_argument("--dis", help="disassembly of IMAGE (default: objdump -d --no-show-raw-insn)")
    p.add_argument("--json", help="write the report here")
    p.add_argument("--without", action="append", default=[], help="what-if: leave out calls into LABEL")
    p.add_argument("--through", action="append", default=[], help="also report the deepest chain through LABEL")
    args = p.parse_args(argv)
    dwarf = args.dwarf or args.image
    with tempfile.TemporaryDirectory() as tmp:
        dis = args.dis
        if not dis:
            dis = str(Path(tmp) / "image.dis")
            with open(dis, "w") as out:
                subprocess.run([arm_tool("objdump"), "-d", "--no-show-raw-insn", args.image], stdout=out, check=True)
        img = Image(args.image, dis)
    assume = tomllib.loads(Path(args.assume).read_text())
    vtables, traits, dsizes = dwarf_info(dwarf, img, arm_tool("readelf"))
    if not vtables:
        raise ToolError(f"{dwarf}: no vtable in its DWARF; pass a full-DWARF build of the same commit as --dwarf")
    b = Bound(img, assume, vtables, traits, narrow=lambda res: narrow_by_source(res, img, dwarf, dsizes))
    report = b.run(args.without, args.through)
    report.update(image=str(args.image), dwarf=str(dwarf), assume=str(args.assume))
    if args.json:
        Path(args.json).write_text(json.dumps(report, indent=1))
    for u in b.unresolved:
        print("unresolved register call:", u)
    for n, q in report["through"].items():
        if q["bound"] is None:
            print(f"through {n}: not reached from a root")
            continue
        print(f"through {n}: {q['bound']} B from {q['root']} (deepest {q['locked_path']}, "
              f"interruptible {q['interruptible_path']})")
    over = []
    for k, v in report["stacks"].items():
        detail = (f"deepest {v['locked_path']}, interruptible {v['interruptible_path']} + {v['interrupt']}"
                  if "interrupt" in v else
                  ", ".join(f"{h} {d}" for d, h in v["levels"]) + f", nest {v['nest']}")
        state = "within" if v["bound"] <= v["size"] else f"OVER by {v['bound'] - v['size']} B"
        print(f"{k}: bound {v['bound']} B of {v['size']} B ({detail}): {state}")
        if v["bound"] > v["size"]:
            over.append(k)
    print(f"{len(b.resolved)} register calls resolved, {len(b.unresolved)} unresolved, {len(b.jumps)} jump "
          f"tables read, {len(vtables)} vtables")
    if args.without:
        print(f"what-if without {', '.join(args.without)}: not a bound")
    if b.unresolved:
        return 2
    if args.without:
        return 3
    return 1 if over else 0


# ---- self-test: synthetic images, no ELF

class FakeImage(Image):
    def __init__(self, funcs, code, words=None, tables=None, mem=None):
        self._index({a: v for a, v in funcs.items()}, {a: v[0] for a, v in funcs.items()})
        for a, ins in code.items():
            self.code[a] = ins
        self.tables, self.mem = tables or {}, dict(mem or {})
        for a, w in (words or {}).items():
            for i in range(4):
                self.mem[a + i] = (w >> (8 * i)) & 0xFF

    def read(self, addr, n):
        return bytes(self.mem[addr + i] for i in range(n)) if all(addr + i in self.mem for i in range(n)) else None

    def data_tables(self):
        return self.tables


def selftest():
    failures = []

    def check(name, got, want):
        if got != want:
            failures.append(f"{name}: got {got!r}, want {want!r}")

    def raises(name, fn, text):
        try:
            fn()
        except ToolError as e:
            if text not in str(e):
                failures.append(f"{name}: error {e} lacks {text!r}")
            return
        failures.append(f"{name}: no error")

    A, B, C, L, R, X = 0x1000, 0x1100, 0x1200, 0x1300, 0x1400, 0x1500
    funcs = {R: ("root", 0x40), A: ("a", 0x40), B: ("b", 0x40), C: ("c", 0x40), L: ("leaf", 0x10), X: ("locked_I", 0x10)}
    code = {
        # root: 8 B frame; calls a (at 8) and b (at 8)
        R: [(R, "push", "{r7, lr}"), (R + 2, "bl", f"{A:x} <a>"), (R + 6, "bl", f"{B:x} <b>"), (R + 10, "pop", "{r7, pc}")],
        # a: 20 + 8 = 28 B; calls leaf through a literal (blx), then c
        A: [(A, "push", "{r4, r5, r6, r7, lr}"), (A + 2, "sub", "sp, #8"), (A + 4, "ldr", "r3, [pc, #8]"),
            (A + 6, "blx", "r3"), (A + 8, "bl", f"{C:x} <c>"), (A + 12, "add", "sp, #8"), (A + 14, "pop", "{r4, r5, r6, r7, pc}")],
        # b: shrink-wrapped: an early return, then 16 B more; one register call (assumed)
        B: [(B, "push", "{r4, lr}"), (B + 2, "beq", f"{B + 8:x} <b+0x8>"), (B + 4, "pop", "{r4, pc}"),
            (B + 8, "sub", "sp, #16"), (B + 10, "ldr", "r3, [r0, #0]"), (B + 12, "blx", "r3"), (B + 14, "bl", f"{X:x} <locked_I>"),
            (B + 18, "add", "sp, #16"), (B + 20, "pop", "{r4, pc}")],
        # c: 8 B, calls leaf
        C: [(C, "push", "{r7, lr}"), (C + 2, "bl", f"{L:x} <leaf>"), (C + 6, "pop", "{r7, pc}")],
        L: [(L, "push", "{r4, lr}"), (L + 2, "pop", "{r4, pc}")],
        X: [(X, "push", "{r4, r5, r6, r7, lr}"), (X + 2, "sub", "sp, #44"), (X + 4, "add", "sp, #44"), (X + 6, "pop", "{r4, r5, r6, r7, pc}")],
    }
    words = {((A + 4 + 4) & ~3) + 8: L | 1}
    base = {"roots": ["root"], "site": {"b": {"calls": 1, "targets": ["c"], "why": "test"}},
            "stacks": {"psp": {"size": 100, "roots": ["root"], "interrupt": 68}}}

    def bound(assume, img=None):
        return Bound(img or FakeImage(funcs, code, words), assume)

    b = bound(base)
    check("frame of a", b.frames[A], 28)
    check("shrink-wrapped frame of b", b.frames[B], 24)
    check("literal register call", (28, L, A + 6) in b.calls[A], True)
    r = b.run()
    # root 8 -> b 24 -> locked_I 64 = 96; no lock rule, so the same chain is interruptible
    check("deepest chain", r["roots"]["root"]["depth"], 96)
    check("psp bound, no lock rule", r["stacks"]["psp root"]["bound"], 96 + 68)
    r = bound({**base, "interrupts": {"locked": ["_I$"]}}).run()
    # interruptible: root 8 -> a 28 -> c 8 -> leaf 8 = 52
    check("locked function leaves the interruptible chain", r["roots"]["root"]["depth_interruptible"], 52)
    check("psp bound = max(deepest, interruptible + allowance)", r["stacks"]["psp root"]["bound"], max(96, 52 + 68))
    rule = bound({**base, "context": [{"inside": "b", "exclude": ["leaf"], "why": "test"}]})
    check("context rule: below b, calls to leaf are not taken", rule.totals({X})[0](B), 24 + 8)
    check("context rule: elsewhere they are", rule.totals({X})[0](A), 28 + 8 + 8)
    check("without the rule", bound(base).totals({X})[0](B), 24 + 8 + 8)
    r = bound(base).run(through=["a"])
    check("through a", r["through"]["a"]["locked_path"], 8 + 28 + 8 + 8)
    check("site by offset", bound({**base, "site": {"b+0xc": {"targets": ["c"]}}}).run()["roots"]["root"]["depth"], 96)
    raises("stale offset", lambda: bound({**base, "site": {"b+0xa": {"targets": ["c"]}}}), "stale assumption")
    raises("call count", lambda: bound({**base, "site": {"b": {"calls": 2, "targets": ["c"]}}}), "states 2")
    raises("unknown target", lambda: bound({**base, "site": {"b": {"calls": 1, "targets": ["nope"]}}}), "unknown target")
    raises("unknown table", lambda: bound({**base, "site": {"b": {"calls": 1, "tables": ["T"]}}}), "no data object")
    check("table targets", bound({**base, "site": {"b": {"calls": 1, "tables": ["T"]}}},
                                 FakeImage(funcs, code, words, {"T": ["c", "leaf"]})).resolved[0][3], [C, L])
    raises("unknown rule function", lambda: bound({**base, "context": [{"inside": "nope"}]}), "unknown function")
    check("unresolved without assumption", len(bound({**base, "site": {}}).unresolved), 1)
    rec = dict(code)
    rec[L] = [(L, "push", "{r4, lr}"), (L + 2, "bl", f"{L:x} <leaf>"), (L + 6, "pop", "{r4, pc}")]
    raises("recursion", lambda: bound(base, FakeImage(funcs, rec, words)).run(), "calls itself")
    check("bounded recursion", bound({**base, "recursion": {"leaf": 3}}, FakeImage(funcs, rec, words)).totals(set())[0](C),
          8 + 8 + 2 * 8)
    cyc = dict(code)
    cyc[L] = [(L, "push", "{r4, lr}"), (L + 2, "bl", f"{C:x} <c>"), (L + 6, "pop", "{r4, pc}")]
    raises("mutual recursion", lambda: bound(base, FakeImage(funcs, cyc, words)).run(), "recursion: ")
    # address keys
    check("site by address", bound({**base, "site": {hex(B + 12): {"targets": ["c"]}}}).resolved[0][3], [C])
    raises("stale address", lambda: bound({**base, "site": {hex(B + 10): {"targets": ["c"]}}}), "stale assumption")
    # the other context rules (a rule acts on the calls made below its `inside` function)
    rule = bound({**base, "context": [{"inside": "b", "exclude_from": ["c"], "why": "test"}]})
    check("context rule: exclude_from", rule.totals({X})[0](B), 24 + 8)
    rule = bound({**base, "context": [{"inside": "root", "exclude_sites": [hex(B + 12)], "why": "test"}]})
    check("context rule: exclude_sites by address", rule.totals({X, A})[0](R), 8 + 24)
    rule = bound({**base, "context": [{"inside": "root", "exclude_sites": ["b"], "why": "test"}]})
    check("context rule: exclude_sites by function", rule.totals({X, A})[0](R), 8 + 24)
    check("context rule: without it", bound(base).totals({X, A})[0](R), 8 + 24 + 8 + 8)
    rule = bound({**base, "context": [{"inside": "root", "exclude_calls": [["b", "c"]], "why": "test"}]})
    check("context rule: exclude_calls", rule.totals({X, A})[0](R), 8 + 24)
    check("context rule: exclude_calls keeps other edges", rule.totals({X, B})[0](R), 8 + 28 + 8 + 8)
    raises("context rule: stale exclude_calls", lambda: bound({**base, "context": [{"inside": "root",
           "exclude_calls": [["b", "a"]]}]}), "does not call")
    # an except list needs the callers it depends on, and they are checked
    tab = FakeImage(funcs, code, words, {"T": ["c", "leaf"]})
    raises("except without callers", lambda: bound({**base, "site": {"b": {"calls": 1, "tables": ["T"], "except": ["leaf"]}}},
           tab), "state them in callers")
    check("except with its callers", bound({**base, "site": {"b": {"calls": 1, "tables": ["T"], "except": ["leaf"],
          "callers": ["root"]}}}, tab).resolved[0][3], [C])
    raises("stale callers", lambda: bound({**base, "site": {"b": {"calls": 1, "tables": ["T"], "except": ["leaf"],
           "callers": ["a"]}}}, tab), "also called by ['root']")
    # what-if, roots, the main stack
    check("what-if without", bound(base).run(without=["locked_I"])["roots"]["root"]["depth"], 8 + 28 + 8 + 8)
    raises("unknown root", lambda: bound({**base, "roots": ["nope"]}).run(), "unknown function")
    msp = bound({**base, "roots": ["root", "c"], "stacks": {"msp": {"size": 200, "levels": [["root"], ["c"]], "nest": 36}}})
    check("msp bound = sum of the levels + nest", msp.run()["stacks"]["msp"]["bound"], 96 + 16 + 36)
    # vtable slots: the dyn traits of the function (from DWARF), or a trait entry
    V, P, Q = 0x1600, 0x1700, 0x1800
    vt = {"addr": 0x9000, "type": "S", "trait": "T", "base": "T", "size": 4,
          "words": [C | 1, L | 1], "methods": [[C], [L]], "drop": [A]}
    vfuncs = {**funcs, V: ("_ZN1v", 0x10), P: ("_ZN1p", 0x10), Q: ("q", 0x10)}
    vcode = {**code,
             V: [(V, "push", "{r4, lr}"), (V + 2, "ldr", "r3, [r1, #16]"), (V + 4, "blx", "r3"),
                 (V + 6, "ldr", "r3, [r1, #0]"), (V + 8, "blx", "r3"), (V + 10, "pop", "{r4, pc}")],
             P: [(P, "push", "{r4, lr}"), (P + 2, "blx", "r0"), (P + 4, "pop", "{r4, pc}")],
             Q: [(Q, "push", "{r4, lr}"), (Q + 2, "ldr", "r0, [pc, #4]"), (Q + 4, "bl", f"{P:x} <_ZN1p>"),
                 (Q + 8, "pop", "{r4, pc}")]}
    vwords = {**words, ((Q + 2 + 4) & ~3) + 4: C | 1}

    def at(b, f):
        return [r[3] for r in b.resolved if r[0] == f]
    vb = Bound(FakeImage(vfuncs, vcode, vwords), base, [vt], {V: {"T"}})
    check("vtable method slot and drop slot", at(vb, V), [[L], [A]])
    check("argument: the values the callers pass", at(vb, P), [[C]])
    vb = Bound(FakeImage(vfuncs, vcode, vwords), {**base, "site": {**base["site"], "_ZN1v": {"calls": 2, "trait": "T"}}}, [vt])
    check("trait entry", at(vb, V), [[L], [A]])
    raises("trait entry without vtables", lambda: Bound(FakeImage(vfuncs, vcode, vwords),
           {**base, "site": {**base["site"], "_ZN1v": {"calls": 2, "trait": "U"}}}, [vt]), "no slot of U")
    check("no traits: unresolved", [u[0] for u in Bound(FakeImage(vfuncs, vcode, vwords), base, [vt]).unresolved], ["_ZN1v", "_ZN1v"])
    # computed jumps: an inline (LLVM) table, a table of addresses with its number of entries
    J, K, M, G = 0x1900, 0x1A0C, 0x1C00, 0x1D00  # K = J + 12 + 2 * 0x80: an inline entry reaches it
    jfuncs = {**funcs, J: ("j", 0x20), G: ("g", 0x20), K: ("k", 0x10), M: ("m", 0x10)}
    jcode = {**code,
             J: [(J, "push", "{r4, lr}"), (J + 2, "add", "r2, pc"), (J + 4, "ldrb", "r2, [r2, #4]"),
                 (J + 6, "lsls", "r2, r2, #1"), (J + 8, "add", "pc, r2"), (J + 14, "movs", "r0, #1"),
                 (J + 16, "pop", "{r4, pc}")],
             G: [(G, "push", "{r4, lr}"), (G + 2, "ldr", "r1, [pc, #8]"), (G + 4, "lsls", "r3, r3, #2"),
                 (G + 6, "ldr", "r3, [r1, r3]"), (G + 8, "mov", "pc, r3"), (G + 10, "pop", "{r4, pc}")],
             K: [(K, "push", "{r4, r5, lr}"), (K + 2, "pop", "{r4, r5, pc}")],
             M: [(M, "push", "{r7, lr}"), (M + 2, "bl", f"{C + 2:x} <c+0x2>"), (M + 6, "pop", "{r7, pc}")]}
    table = 0x9100
    jwords = {**words, ((G + 2 + 4) & ~3) + 8: table, table: (G + 10) | 1, table + 4: (G + 2) | 1}

    def jb(assume, inline=(0, 1, 2, 4), extra=None):
        mem = {J + 10 + i: e for i, e in enumerate(inline)}
        return Bound(FakeImage(jfuncs, jcode, {**jwords, **(extra or {})}, mem=mem), assume)
    with_g = {**base, "jump": {"g+0x8": {"entries": 2, "why": "test"}}}
    b = jb(with_g)
    check("jump tables read", [(hex(a), n, out) for _, a, n, out in b.jumps], [(hex(J + 8), 4, []), (hex(G + 8), 2, [])])
    check("jump tables: no unresolved", [u[1] for u in b.unresolved], [])
    b = jb(with_g, inline=(0, 1, 2, (K - J - 12) // 2))
    check("inline table entry outside: a call", (8, K, J + 8) in b.calls[J], True)
    b = jb({**base, "jump": {"g+0x8": {"entries": 3}}}, extra={table + 8: K | 1})
    check("address table entry outside: a call", (8, K, G + 8) in b.calls[G], True)
    check("table of addresses without an entry: unresolved", [u[1] for u in jb(base).unresolved], [hex(G + 8)])
    raises("stale jump key", lambda: jb({**base, "jump": {"g+0x6": {"entries": 2}}}), "stale assumption")
    raises("jump entry outside every function", lambda: jb({**base, "jump": {"g+0x8": {"entries": 3}}}, extra={table + 8: 0x7001}),
           "outside every function")
    check("entry past a function's start: a call of that function", (8, C, M + 2) in jb(with_g).calls[M], True)
    Z = 0x18F0  # its constant at J + 12 ends J's inline table there
    zb = Bound(FakeImage({**jfuncs, Z: ("z", 0x10)}, {**jcode, Z: [(Z, "ldr", f"r0, [pc, #{J + 12 - ((Z + 4) & ~3)}]"),
               (Z + 2, "bx", "lr")]}, jwords, mem={J + 10 + i: e for i, e in enumerate((0, 1, 2, (K - J - 12) // 2))}), with_g)
    check("inline table ends at a constant", [(hex(a), n, out) for _, a, n, out in zb.jumps][0], (hex(J + 8), 2, []))
    T = 0x1E00  # LLVM's inline table of addresses after adr
    tb = Bound(FakeImage({**jfuncs, T: ("t", 0x30)}, {**jcode, T: [
        (T, "push", "{r4, lr}"), (T + 2, "lsls", "r0, r0, #2"), (T + 4, "add", "r1, pc, #4"),
        (T + 6, "ldr", "r1, [r1, r0]"), (T + 8, "mov", "pc, r1"), (T + 10, "nop", ""),
        (T + 20, "pop", "{r4, pc}")]},
        {**jwords, T + 12: (T + 20) | 1, T + 16: K | 1}), with_g)
    check("inline table of addresses", [(n, out) for f, a, n, out in tb.jumps if f == T], [(2, [K])])
    check("inline table of addresses: a call", (8, K, T + 8) in tb.calls[T], True)
    check("inline table of addresses: padding before it", [a for _, a, _, _ in tb.jumps if a == T + 8], [T + 8])
    nowhere = {**jcode, M: [(M, "push", "{r7, lr}"), (M + 2, "bl", "7000 <x>"), (M + 6, "pop", "{r7, pc}")]}
    raises("branch outside every function", lambda: Bound(FakeImage(jfuncs, nowhere, jwords), with_g), "outside every function")
    for f in failures:
        print("selftest:", f)
    print(f"selftest: {'FAILED' if failures else 'passed'} ({len(failures)} failures)")
    return 1 if failures else 0


if __name__ == "__main__":
    try:
        if sys.argv[1:2] == ["selftest"]:
            sys.exit(selftest())
        sys.exit(main(sys.argv[1:]))
    except (ToolError, size.ToolError) as e:
        print(f"bound.py: {e}", file=sys.stderr)
        sys.exit(2)
    except Exception:  # a failure of the tool is never a pass or an over-size result
        import traceback
        traceback.print_exc()
        sys.exit(2)
