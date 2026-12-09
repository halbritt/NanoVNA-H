#!/usr/bin/env python3
"""Static stack bound of a linked ARMv6-M (Thumb) image, from its disassembly. An image whose Arm
attributes name another architecture (Tag_CPU_arch other than v6-M or v6S-M, such as the H4's
v7E-M) stops the tool: it reads Thumb-1 code only.

usage: bound.py IMAGE --assume FILE [--dwarf ELF] [--dis FILE] [--json OUT]
                [--without LABEL]... [--frame LABEL=BYTES]... [--through LABEL]...
       bound.py selftest
       bound.py controls [OTHER_BOUND_PY]   the review controls, against this tool or another version

Exit status: 0 when every stack in the assumption file's [stacks] is within its size;
1 when one is not; 2 when the analysis cannot finish (an unresolved register call or jump,
a stale assumption, recursion, a failure of the tool). A run with --without or --frame is a
what-if, never a bound: it prints its figures and exits 3 (2 when a call is unresolved).

Control flow. The instructions of each function form a graph: an instruction is followed by
the next one, except after an unconditional branch, a return (`bx`, `pop {.., pc}`), a computed
jump or a trap (`udf`, `bkpt`); a branch inside the function also leads to its target, and a
computed jump to each entry of its table that lies inside the function. A branch or a table
entry to an address inside the function that is not an instruction stops the tool.

Frames. The stack depth at an instruction is the deepest over the paths from the function's
entry (a worklist over the graph): pushes and stack pointer subtractions deepen it, pops and
additions return it. `add/sub sp, rN` reads rN as a constant (a literal load or an immediate
move, the same on every path), whatever the register and its name (r8-r12 are also sb, sl, fp,
ip); a write of sp of another form stops the tool. `mov sp, rN` takes the depth that rN holds
when rN is derived from the stack pointer on every path (`mov rN, sp` or `add rN, sp, #imm`,
then register moves and constant additions: LLVM's frame pointer epilogue); at a [switch] site
(thread switch code) it keeps the depth; any other `mov sp, rN` stops the tool. `msr` never
changes a frame. An instruction that no path reaches takes the function's deepest depth. The
frame of a function is its deepest depth.

Calls. A call (bl) or a jump out of the function (b, b<cond>) adds the callee's chain at the
depth of the instruction. A branch past the start of another function (libgcc's divide-by-zero
paths) counts as a call of that whole function; a branch to no function stops the tool. A
computed jump through pc is a jump table, and every entry is read: an entry inside the function
is an edge of its graph, an entry elsewhere is a call at the depth of the jump. LLVM's inline
tables (`add rM, pc; ldrb/ldrh rN, [rM, #OFF]; lsls rN, rN, #1; add pc, rN`, or `adr rM, TABLE;
[lsls rI, rI, #1;] ldrb/ldrh rN, [rM, rI]; lsls rN, rN, #1; add pc, rN`, with no other path into
them after the adr) and its inline table of addresses (`adr rT, TABLE; ...; ldr rN, [rT, rI];
mov pc, rN`) are read up to the first
instruction at or after the table or the first later constant that a pc-relative load reads. A
table of addresses elsewhere (`ldr rT, [pc, #X]; ...; ldr rN, [rT, rI]; ...; mov pc, rN`) needs
its number of entries from the assumption file; with an entry there, an inline table takes its
first N entries (the guard compare bounds the index, and padding after a table can read as
entries). A jump of another form is unresolved.

Register values. Constants and values derived from the stack pointer are carried forward along
the graph; where paths join, a register keeps a value only when every path gives it the same.
A query for the instruction that defines a register follows every path back from the
instruction that reads it; when several instructions define it, the candidates of each are
taken. A stack spill is followed to its store: `ldr rY, [sp, #O]` reads the word that
`str rX, [sp, #O']` wrote when the two offsets name the same word at the depths of the two
instructions, and only when every path into the function's joins agrees on the depth. Every
write that may reach the word on a path to the load is a store of it: a push or a store through
sp, or through a register that holds a stack address on every path, at an offset the tool knows;
a byte or halfword store into the word; a store through an address that may be a stack address
at an offset the tool does not know (it may write any word at or above that address); and,
once a stack address that reaches the word has left the function's own use (in r0-r3 at a call,
in a stack argument, or stored through a register that holds no stack address), a store through
any other pointer and a call. The value is followed only when every such store is a whole word
of a register that the tool follows. The tool assumes that code reaches through a stack address
only the words at and above it (compilers form an address in a frame by adding a non-negative
offset; a register offset that is a known constant is added as it is, negative or not) and that
a callee given one, in r0-r3 or in a stack argument, stores it, or returns an address derived
from it, only at or above it. A callee reads its stack arguments through its own stack pointer:
one that touches its stack only below its entry stack pointer, at offsets that the tool knows,
holds no address at or above it, lets no stack address leave and enters only such functions by
its tail calls reads none (no_stack_args), as the stack arguments of its own calls lie in its
frame; a bl to it gives it r0-r3 only. Once a path stored a stack address through a pointer, a word
loaded through any pointer may be that address. A load through a register that may hold a
stack address reads a word that the tool cannot name.

A register call (blx rN, or bx rN other than lr) is resolved, in order:
  1. rN holds a literal-pool function address;
  2. the site is listed in the assumption file (see below);
  3. rN was loaded from slot OFF of a vtable (`ldr rN, [rV, #OFF]`): the candidates are the
     methods at OFF of every vtable of each `dyn` trait (with its Output binding) that the
     function's DWARF variables and parameters, inlined ones included, refer to; and, when rV was
     loaded from a supertrait pointer of one of those vtables, the methods at OFF of the vtable
     that the pointer holds. The call is unresolved when a trait of the function has no vtable in
     the image (unless [dead_trait] lists it), when a vtable holds methods of one of the traits
     outside a vtable of it that the tool verified (a gap, below), or when the supertrait pointer
     it follows holds a vtable that the tool cannot verify. Where the receiver's trait cannot be
     told, the union over the function's traits is taken: a larger set of candidates, never a
     smaller one;
  4. rN is an argument of a Rust function: the values its callers pass (three levels).
Otherwise the call is unresolved and the run exits 2. In (3) each origin of the vtable pointer
must be one that the tool follows to a vtable (vt_sources): an argument or a stack argument, a
word loaded from an object (a vtable of one of the traits), a supertrait pointer of a vtable, or
a constant inside a vtable. A call's result, a value computed or loaded at an offset that the
tool does not know, a load through a register that may hold a stack address and a chain of more
than eight loads leave the call unresolved; so does a `trait` entry whose slot the tool cannot
read that way (name the targets instead). For the base of a load that may read a supertrait
pointer the rule is narrower, as the load reads one only when the base holds a vtable: an origin
that the tool cannot follow (a value computed or loaded at an offset that it does not know, a
value that it lost, a register's value at entry other than an argument) stops it whenever the
image has a supertrait pointer, as the value may be a vtable's address plus the pointer's
offset; a call's result, a whole word that the callee returns, stops it when the load's offset
is that of a supertrait pointer; a constant is followed to the address that the load reads.

Vtables. The DWARF build is a build of the same commit with full debug information
(CARGO_PROFILE_RELEASE_DEBUG=full). It names each vtable `<T as Trait>::{vtable}` with its
entries; some functions may be linked at other addresses there, so vtable words are read there
and every function is carried over to IMAGE by its demangled names, which have no crate hash.
IMAGE itself serves when it has full DWARF. An entry named `__super_trait_ptrN` holds the vtable
of a supertrait S of Trait for T (trait upcasting). It is taken as S's vtable when its size and
alignment are those of the parent, its methods are the entries of the parent just before the
pointer (after the previous pointer), every one named `<_ as S>::_` by a symbol at its address
(a closure inside a method, `<_ as S>::_::{closure#N}`, is no method of S), and the word after
them is not another method of S; otherwise the pointer is not verified. rustc lays the vtable of
the first supertrait (and of its own first supertrait) at the start of a vtable: a trait S whose
methods all lie before the segment of the first supertrait pointer, with no method of the
vtable's own trait among or before them, has the view of the vtable up to its last method of S
(none when the first pointer is not verified). Any other entry that holds
a method of a trait S, outside the segment of a verified pointer, is a gap of S: the vtables of S
that the tool knows may not be all, and a call through S is unresolved. A vtable of an Fn trait
matches a `dyn` trait whose Output binding is the DWARF return type of the vtable's methods,
written with the namespaces that hold it.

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
                                (demangled names), less `except = [LABEL...]`
                                (`except_rows = [N...]`: the tool checks that they are the
                                functions at these indexes of the one table), or
      trait = "PATH"            the vtable slot rule (3) for this one trait
      callers = [LABEL...]      every function that calls the function holding the site; the
                                tool checks it, and an `except` list requires it
  [jump."FUNCTION+0xOFFSET"]    entries = N: the size of the table of addresses that the
                                computed jump at the key reads, or the number of the first
                                entries of an inline table that it takes (the guard compare,
                                or the values the index can take); N above the entries that
                                the tool reads from an inline table stops it
  [switch."FUNCTION+0xOFFSET"]  a `mov sp, rN` that switches stacks (thread switch code): the
                                depth is kept
  [dead_trait."PATH"]           a `dyn` trait that no type implements in the image: calls
                                through its vtable cannot run. The tool checks that a function
                                refers to it and that the image has no vtable and no method of it
  [pin."FUNCTION"]              sha256 = HEX: the function's bytes (its symbol's extent) hash to
                                this value; the code that another entry's evidence reads (such
                                as the predicate behind an except list) has not changed
  [interrupts] locked = [REGEX...]
                                functions entered with interrupts disabled: no exception
                                frame is stacked while they or their callees run
  [[context]]                   in the functions that `inside` calls, directly or not, the
                                calls to `exclude`, the calls made by `exclude_from`, the
                                sites `exclude_sites` and the calls `exclude_calls = [[FROM,
                                TO]...]` are not taken; with `direct = true`, only in the
                                functions that `inside` calls directly (a call whose target
                                the caller chooses, such as a closure that it passes)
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
import ast
import bisect
import functools
import hashlib
import importlib.util
import json
import math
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
CLOBBER = ("r0", "r1", "r2", "r3", "r12", "lr")
REG_ALIAS = {"sb": "r9", "sl": "r10", "fp": "r11", "ip": "r12", "r13": "sp", "r14": "lr", "r15": "pc"}
REG_ALIAS_RE = re.compile(r"\b(sb|sl|fp|ip|r13|r14|r15)\b")
REG_OTHER = re.compile(r"\b(a[1-4]|v[1-8]|tr|wr)\b")
WRITES_NOT = ("str", "strb", "strh", "cmp", "cmn", "tst", "push", "b", "bx", "bl", "blx", "stmia",
              "msr", "cpsid", "cpsie")
COND_BRANCH = re.compile(r"^b(eq|ne|cs|cc|hs|lo|mi|pl|vs|vc|hi|ls|ge|lt|gt|le|al)?$")
SP_READS = ("cmp", "cmn", "tst", "str", "strb", "strh", "push", "pop")  # sp first, not written
ENTRY = -1
MASK = 0xFFFFFFFF
FN_TRAITS = ("core::ops::function::FnOnce<", "core::ops::function::FnMut<", "core::ops::function::Fn<")
ARGS = ("r0", "r1", "r2", "r3")
ENTRY_ARGS = tuple(f"entry {r}" for r in ARGS)
METHOD = re.compile(r"^[A-Za-z_][A-Za-z0-9_]*(::<.*>)?(::\{shim:[a-z]+#\d+\})?$")


class ToolError(Exception):
    """The analysis cannot finish: exit 2."""


class Unattributed(Exception):
    """A vtable call that the evidence does not attribute: an unresolved call (exit 2)."""


def canon(ops):
    """The operands with one name for each register: r0-r12, sp, lr and pc. objdump writes
    r10-r12 as sl, fp and ip (and r9 as sb under some -M reg-names options), and reg-names-raw
    writes sp, lr and pc as r13-r15 in some forms; register names of the APCS convention stop
    the tool. A symbol in angle brackets is left as it is."""
    head, sep, tail = ops.partition("<")
    if REG_OTHER.search(head):
        raise ToolError(f"operands {ops!r}: register names of another convention; give objdump's default names")
    return REG_ALIAS_RE.sub(lambda m: REG_ALIAS[m.group(1)], head) + sep + tail


def signed(v):
    return v - (1 << 32) if v >= 1 << 31 else v


def shift(mn, a, n):
    """lsls, lsrs, asrs or rors of the 32-bit value a by n bits."""
    if mn == "lsls":
        return (a << n) & MASK if n < 32 else 0
    if mn == "lsrs":
        return a >> n if n < 32 else 0
    if mn == "asrs":
        return (signed(a) >> min(n, 31)) & MASK
    n %= 32
    return ((a >> n) | (a << (32 - n))) & MASK


BITS = {"ands": lambda a, b: a & b, "orrs": lambda a, b: a | b, "eors": lambda a, b: a ^ b,
        "bics": lambda a, b: a & ~b, "muls": lambda a, b: a * b}
UNARY = {"mvns": lambda a: ~a, "uxtb": lambda a: a & 0xFF, "uxth": lambda a: a & 0xFFFF,
         "sxtb": lambda a: ((a & 0xFF) ^ 0x80) - 0x80, "sxth": lambda a: ((a & 0xFFFF) ^ 0x8000) - 0x8000,
         "rev": lambda a: int.from_bytes((a & MASK).to_bytes(4, "little"), "big"),
         "rev16": lambda a: ((a & 0xFF00FF00) >> 8) | ((a & 0x00FF00FF) << 8),
         "revsh": lambda a: ((((a & 0xFF) << 8) | ((a >> 8) & 0xFF)) ^ 0x8000) - 0x8000}


# Code forms a stack address from one by moving it, or adding or subtracting an offset (add, adds,
# sub, subs; orrs on bits that are clear): compilers emit no other operation for it. The result of
# these others is not an address; a mask (ands, bics) or the subtraction of a register may be any.
NOT_ADDRESS = ("mvns", "negs", "rsbs", "lsls", "lsrs", "asrs", "rors", "muls", "uxtb", "uxth", "sxtb", "sxth",
               "rev", "rev16", "revsh", "adcs", "sbcs", "eors")


def reglist(ops):
    out = []
    for part in REGS.search(ops).group(1).split(","):
        part = part.strip()
        if "-" in part:
            a, b = part.split("-")
            out += [f"r{i}" for i in range(int(a.lstrip("r")), int(b.lstrip("r")) + 1)]
        elif part:
            out.append(part)
    return out


def nregs(ops):
    return len(reglist(ops))


def imm(text):
    m = re.search(r"#(-?(?:0x[0-9a-f]+|\d+))", text)
    return int(m.group(1), 0) if m else None


def is_move(mn, ops):
    return mn in ("mov", "movs") and re.match(r"r\d+, r\d+$", ops) is not None


def writes(mn, ops, reg):
    """Whether the instruction writes reg (the registers a call clobbers are apart)."""
    if mn in ("pop", "ldmia"):
        return reg in reglist(ops) or (mn == "ldmia" and "!" in ops and ops.split(",")[0].rstrip("!").strip() == reg)
    if mn == "stmia":
        return "!" in ops and ops.split(",")[0].rstrip("!").strip() == reg
    if mn in WRITES_NOT or not ops:
        return False
    return ops.split(",")[0].strip() == reg


def close_angle(text, i):
    """Index of the '>' that closes the '<' at text[i] (an arrow '->' closes nothing), or -1."""
    depth = 0
    for j in range(i, len(text)):
        if text[j] == "<":
            depth += 1
        elif text[j] == ">" and text[j - 1:j] != "-":
            depth -= 1
            if depth == 0:
                return j
    return -1


def top_find(text, sep):
    """Index of sep in text outside angle brackets, or -1."""
    depth = 0
    for i, ch in enumerate(text):
        if ch == "<":
            depth += 1
        elif ch == ">" and text[i - 1:i] != "-":
            depth -= 1
        elif depth == 0 and text.startswith(sep, i):
            return i
    return -1


def norm_trait(text):
    """A trait as the DWARF writes it: the demangler's `101: usize` const arguments and `(T,)`
    one-tuples are `101` and `(T)` there."""
    text = re.sub(r"\b(\d+): [iu](?:8|16|32|64|128|size)\b", r"\1", text.strip())
    return text.replace(",)", ")")


def split_output(text):
    """'Trait<A, Output=O>' -> ('Trait<A>', 'O'); a trait without that binding -> (text, None)."""
    text = norm_trait(text)
    i = text.find(", Output=")
    if i < 0:
        return text, None
    depth, j = 0, i + 9
    while j < len(text):
        if text[j] == "<":
            depth += 1
        elif text[j] == ">" and text[j - 1] != "-":
            if depth == 0:
                break
            depth -= 1
        j += 1
    return text[:i] + text[j:], text[i + 9:j]


def trait_key(text):
    """Trait with its generic arguments, without an associated `Output=..` binding."""
    return split_output(text)[0]


def split_vtable_name(name):
    """'<T as Trait>::{vtable}' -> (T, Trait)."""
    inner = name[1:name.rindex(">::{vtable}")]
    i = top_find(inner, " as ")
    return (inner[:i], inner[i + 4:]) if i >= 0 else (inner, "")


def impl_trait(name):
    """The trait of a method named '<T as Trait>::name' (normalized), with its generic arguments
    and a vtable shim; None for another name, such as a closure in a method
    ('<T as Trait>::name::{closure#0}'), which is no method of the trait."""
    if not name.startswith("<"):
        return None
    j = close_angle(name, 0)
    if j < 0 or not name.startswith("::", j + 1) or "{closure" in name[j:] or not METHOD.match(name[j + 3:]):
        return None
    inner = name[1:j]
    i = top_find(inner, " as ")
    return norm_trait(inner[i + 4:]) if i >= 0 else None


V6M = {11: "v6-M", 12: "v6S-M"}  # Tag_CPU_arch values of ARMv6-M (Arm ELF attributes)


def check_arch(attrs, label):
    """Refuse an image that is not ARMv6-M: the tool reads Thumb-1 only (16-bit instructions, bl,
    no Thumb-2 or FPU forms), and in Thumb-2 code it would misread the stack and register writes.
    attrs are the image's public "aeabi" attributes (Tag_CPU_arch = 6)."""
    arch = attrs.get(6)
    if arch not in V6M:
        raise ToolError(f"{label}: Tag_CPU_arch {arch!r}, not an ARMv6-M image (v6-M 11 or v6S-M 12): "
                        "the tool reads Thumb-1 code only")


class Image:
    """Functions, instructions and data words of a linked image."""

    def __init__(self, elf_path, dis_path):
        self.elf = size.Elf(Path(elf_path).read_bytes(), str(elf_path))
        check_arch(self.elf.arm_attributes(), elf_path)
        self.sections = [s for s in self.elf.sections if s.loadable and s.type != 8]
        funcs, alias = {}, defaultdict(set)
        for sym in self.elf.symbols:
            if sym.type == 2 and sym.value < 0x20000000:
                start = sym.value & ~1
                alias[start].add(sym.name)
                if sym.size and (start not in funcs or funcs[start][1] < sym.size):
                    funcs[start] = (sym.name, sym.size)
                elif not sym.size and start not in funcs:
                    funcs[start] = (sym.name, 0)
        starts = sorted(funcs)
        for k, a in enumerate(starts):
            name, n = funcs[a]
            if not n:
                funcs[a] = (name, (starts[k + 1] if k + 1 < len(starts) else a + 2) - a)
        dem = size.Demangler(None).demangle(sorted({n for a in starts for n in alias[a]}))
        self._index(funcs, {a: (dem.get(funcs[a][0]) or funcs[a][0]) for a in starts},
                    {a: {dem.get(n) or n for n in alias[a]} for a in starts})
        for line in Path(dis_path).read_text().splitlines():
            m = LINE.match(line)
            if not m or m.group(2).startswith("."):
                continue
            addr = int(m.group(1), 16)
            f = self.owner(addr)
            if f is not None:
                self.code[f].append((addr, re.sub(r"\.(n|w)$", "", m.group(2)),
                                     canon((m.group(3) or "").split(";")[0].strip())))

    def _index(self, funcs, labels, names=None):
        self.funcs, self.starts, self.label = funcs, sorted(funcs), labels
        self.names = names or {a: {labels[a]} for a in funcs}  # every symbol's demangled name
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


def enters(img, f, t, addr, call=False):
    """The function that a branch (call: a bl) of f to t enters: t for the start of another
    function (or of f, for a bl: recursion), None for f's own code (a branch to f's start is a
    loop), or the function holding t (an entry past its start, bounded by that function's whole
    chain). A symbol's size can reach past the next function's start (libgcc's assembly): an
    address belongs to the function that starts last before it."""
    o = img.owner(t)
    if o is None:
        raise ToolError(f"{img.label[f]} {addr:#x}: branch to {t:#x}, outside every function")
    if t in img.funcs and (t != f or call):
        return t
    return None if o == f else o


MINKEY = -(1 << 30)  # a key below every stack word: all of them


def stack_writes(insn, state):
    """The stack words that an instruction writes: a list of (key, reg, whole), key being the
    word's offset from the stack pointer at the function's entry and whole False for a byte or
    halfword store; or ("unknown", regs, low) for a store of regs through an address that may be a
    stack address at an offset that the tool does not know: it may write any word at or above the
    key low (the address's floor, step), None: any word. A store through a register that holds no
    stack address, or a received one (step), writes no stack word here: Flow.stores treats it as a
    store through a pointer, which may write every word that an escaped address reaches."""
    _, mn, ops = insn
    depth, consts, sp, may = state[0], state[1], state[2], state[3]
    if mn == "push":
        regs = reglist(ops)
        top = depth + 4 * len(regs)
        return [(4 * i - top, r, True) for i, r in enumerate(regs)]
    if mn == "stmia":
        base, regs = ops.split(",")[0].rstrip("!").strip(), reglist(ops)
        if base in sp:
            return [(4 * i - sp[base], r, True) for i, r in enumerate(regs)]
        return ("unknown", regs, may[base]) if may.get(base, RECEIVED) != RECEIVED else []
    if mn not in ("str", "strb", "strh"):
        return []
    reg = ops.split(",")[0].strip()
    m = re.match(r"r\d+, \[(r\d+|sp)(?:, #(\d+))?\]$", ops)
    if m:
        s = depth if m.group(1) == "sp" else sp.get(m.group(1))
        if s is not None:
            key = int(m.group(2) or 0) - s
            return [(key if mn == "str" else key & ~3, reg, mn == "str")]
        return ("unknown", [reg], may[m.group(1)] & ~3) if may.get(m.group(1), RECEIVED) != RECEIVED else []
    m = re.match(r"r\d+, \[(r\d+), (r\d+)\]$", ops)
    if m:
        for b, i in ((m.group(1), m.group(2)), (m.group(2), m.group(1))):
            if b in sp and i in consts:
                key = signed(consts[i]) - sp[b]
                return [(key if mn == "str" else key & ~3, reg, mn == "str")]
        fl = [plus(may, consts, x, y) for x, y in ((m.group(1), m.group(2)), (m.group(2), m.group(1)))
              if may.get(x, RECEIVED) != RECEIVED]
        return ("unknown", [reg], min(fl) & ~3) if fl else []
    return ("unknown", [reg], None)


RECEIVED = math.inf  # the floor of an address received from a callee (step)


def plus(may, consts, r, i):
    """The floor of the address r + i: r may hold a stack address (may), i is a register whose
    value is a known constant, which may be negative, or another value (taken as non-negative)."""
    return may[r] + (signed(consts[i]) if i in consts else 0)


def lower(a, b):
    """The floor (step) of a value that has floor a on one path and b on another; None: none."""
    return b if a is None else a if b is None else min(a, b)


def floor_of(spw, key=None):
    """The floor of the stack addresses that the stack word `key` may hold (spw, step); with key
    None, that any word may hold; None when it holds none."""
    return functools.reduce(lower, [v for k, v in spw.items()
                                    if key is None or k == key or (type(k) is tuple and key >= k[1])], None)


def floor_from(spw, low):
    """The floor of the stack addresses that a word at or above the key low may hold, or None."""
    return functools.reduce(lower, [v for k, v in spw.items() if type(k) is tuple or low is None or k >= low], None)


def step(img, insn, state):
    """The state after one instruction (Flow): the depth; the registers that hold a known
    constant; the registers that hold a stack address on every path, each as the depth that the
    address names; the registers that may hold a stack address on some path, each with the floor
    of that address (the lowest key, stack_writes, that it may name: an address reaches the words
    at and above it); the stack words that may hold a stack address, each with its floor (keys;
    ("ge", KEY): every word at or above KEY); and out, the floor of the stack addresses that a
    path stored through a pointer (a register that holds no stack address, or a received one),
    None for none. A direct callee is given the stack addresses only in those of r0-r3 that its
    own machine code (entry_reads) or DWARF cross-check can read before writing (all four when
    unknown); an indirect call gives all four, and a callee reads stack arguments (at or above the
    stack pointer, as Flow.escapes counts them) unless it reads none (no_stack_args). An address that a callee
    returns, or stores at or above an address that it was given, has the floor RECEIVED, and so
    has every word loaded through a pointer once out is set: it may be an address stored there,
    or one that a callee read from there and returned (a call's result is no stack address here,
    but each word loaded through it is RECEIVED, and a load through that reads a word that the
    tool cannot name). A RECEIVED address lies at or above the given addresses, which escaped
    (Flow.escapes), and arithmetic keeps it there (an address reaches only the words at and above
    it), so the escape covers a store through it or a call given it; the tool marks it only so
    that a load through it reads a word that it cannot name."""
    addr, mn, ops = insn
    depth, consts, sp, may, spw, out = state
    consts, sp, may, spw = dict(consts), dict(sp), dict(may), dict(spw)

    def hold(key, fl):
        spw[key] = lower(spw.get(key), fl)
    w = stack_writes(insn, state)
    if isinstance(w, tuple):
        fl = [may[r] for r in w[1] if r in may]
        if fl:
            hold(("ge", MINKEY if w[2] is None else w[2]), min(fl))
    else:
        for key, reg, whole in w:
            if reg in may:
                if whole:
                    spw.pop(key, None)
                hold(key, may[reg])
            elif whole:
                spw.pop(key, None)
        if not w and mn in ("str", "strb", "strh", "stmia"):  # a store through a pointer
            regs = reglist(ops) if mn == "stmia" else [ops.split(",")[0].strip()]
            out = functools.reduce(lower, [may[r] for r in regs if r in may], out)
    if mn == "push":
        depth += 4 * nregs(ops)
    elif mn in ("add", "sub") and re.match(r"sp, (sp, )?#", ops):
        depth = depth + imm(ops) if mn == "sub" else max(0, depth - imm(ops))
    elif mn in ("add", "sub") and re.match(r"sp, (sp, )?r\d+$", ops):
        v = consts.get(ops.split()[-1])
        if v is not None:
            depth = max(0, depth - signed(v)) if mn == "add" else depth + signed(v)
    elif mn == "mov" and ops.startswith("sp,"):
        depth = sp.get(ops.split(",")[1].strip(), depth)
    elif mn == "pop":
        depth = max(0, depth - 4 * nregs(ops))
    if mn in ("bl", "blx"):
        tgt = int(ops.split()[0], 16) if mn == "bl" else None
        quiet = tgt is not None and tgt in getattr(img, "no_stack_args", ())
        er = getattr(img, "entry_reads", None)
        read_args = er.get(tgt, ARGS) if (tgt is not None and er is not None) else ARGS
        given = functools.reduce(lower, [may[r] for r in ARGS if r in read_args and r in may]
                                 + ([] if quiet else [fl for key, fl in spw.items()
                                                      if type(key) is tuple or key >= -depth]), None)
        if given is not None:  # a callee given a stack address may store it at or above itself, or return it
            hold(("ge", given), RECEIVED)
        mr = getattr(img, "must_writes_ret", None)
        written = mr.get(tgt, set()) if (mn == "bl" and mr is not None) else set()
        for r in CLOBBER:
            consts.pop(r, None)
            sp.pop(r, None)
            if r in written:
                may.pop(r, None)
        if given is not None:
            may["r0"] = lower(may.get("r0"), RECEIVED)
            may["r1"] = lower(may.get("r1"), RECEIVED)
        return depth, consts, sp, may, spw, out
    if mn in ("pop", "ldmia", "stmia"):
        regs = reglist(ops) if mn != "stmia" else []
        base = "sp" if mn == "pop" else ops.split(",")[0].rstrip("!").strip()
        if mn == "pop":
            loaded = {r: floor_of(spw, 4 * i - state[0]) for i, r in enumerate(regs)}
        elif base in sp:
            loaded = {r: floor_of(spw, 4 * i - sp[base]) for i, r in enumerate(regs)}
        else:
            loaded = {r: floor_from(spw, may[base]) if base in may else
                      RECEIVED if out is not None and mn == "ldmia" else None for r in regs}
        if "!" in ops and base not in regs:
            consts.pop(base, None)
            if base in sp:
                sp[base] -= 4 * (len(regs) or nregs(ops))
                may[base] = -sp[base]
        for r, fl in loaded.items():
            consts.pop(r, None)
            sp.pop(r, None)
            may.pop(r, None)
            if fl is not None:
                may[r] = fl
        return depth, consts, sp, may, spw, out
    dest = ops.split(",")[0].strip() if ops else ""
    if not re.match(r"r\d+$", dest) or mn in WRITES_NOT:
        return depth, consts, sp, may, spw, out
    regs = [x.strip() for x in ops.split(",")]
    src = regs[1] if len(regs) > 1 else ""
    c = s = None
    fl = ()  # the floor of a stack address that dest may hold, None for none; (): from the sources
    if mn == "ldr" and "[pc, #" in ops:
        c = img.word(((addr + 4) & ~3) + imm(ops.split("[pc,")[1]))
    elif mn == "add" and re.match(r"r\d+, pc, #", ops):
        c = ((addr + 4) & ~3) + imm(ops)
    elif mn in ("ldr", "ldrb", "ldrh", "ldrsb", "ldrsh"):
        mm = re.match(r"r\d+, \[(r\d+|sp)(?:, #(\d+))?\]$", ops)
        mr = re.match(r"r\d+, \[(r\d+), (r\d+)\]$", ops)
        fl = None
        if mn != "ldr":
            pass
        elif mm:
            b = depth if mm.group(1) == "sp" else sp.get(mm.group(1))
            if b is not None:
                fl = floor_of(spw, int(mm.group(2) or 0) - b)
            elif mm.group(1) in may:
                fl = floor_from(spw, may[mm.group(1)])
            elif out is not None:  # memory that a stack address was stored to
                fl = RECEIVED
        elif mr:
            x, y = mr.group(1), mr.group(2)
            if x in sp and y in consts:
                fl = floor_of(spw, signed(consts[y]) - sp[x])
            elif y in sp and x in consts:
                fl = floor_of(spw, signed(consts[x]) - sp[y])
            elif x in may or y in may:
                fl = floor_from(spw, min(plus(may, consts, z, o) for z, o in ((x, y), (y, x)) if z in may))
            elif out is not None:
                fl = RECEIVED
    elif mn in ("movs", "mov") and re.match(r"r\d+, #", ops):
        c, fl = imm(ops) & MASK, None
    elif is_move(mn, ops):
        c, s, fl = consts.get(src), sp.get(src), may.get(src)
    elif mn == "mov" and src == "sp":
        s = depth
    elif mn == "add" and re.match(r"r\d+, sp, #", ops):
        s = depth - imm(ops)
    elif mn in ("negs", "rsbs") and re.match(r"r\d+, r\d+", ops):
        c = (-consts[src]) & MASK if src in consts else None
    elif mn in ("adds", "subs", "add", "sub") and re.match(r"r\d+, (r\d+, )?#", ops):
        k = 1 if mn.startswith("add") else -1
        frm = src if len(regs) == 3 else dest
        c = (consts[frm] + k * imm(ops)) & MASK if frm in consts else None
        s = sp[frm] - k * imm(ops) if frm in sp else None
        if s is None and frm in may:
            fl = may[frm] - (imm(ops) if k == -1 else 0)
    elif mn in ("adds", "subs", "add") and re.match(r"r\d+, (r\d+|sp)(, r\d+)?$", ops):
        a, b = (regs[1], regs[2]) if len(regs) == 3 else (dest, regs[1])
        k = -1 if mn == "subs" else 1
        va, vb = consts.get(a), consts.get(b)
        sa, sb = depth if a == "sp" else sp.get(a), depth if b == "sp" else sp.get(b)
        if va is not None and vb is not None:
            c = (va + k * vb) & MASK
        elif sa is not None and vb is not None:
            s = sa - k * signed(vb)
        elif k == 1 and sb is not None and va is not None:
            s = sb - signed(va)
        elif k == -1 and (a == "sp" or may.get(a, RECEIVED) != RECEIVED):
            fl = MINKEY
        elif k == 1 and (a in may and vb is not None or b in may and va is not None):
            fl = plus(may, consts, a, b) if a in may and vb is not None else plus(may, consts, b, a)
    elif mn in ("lsls", "lsrs", "asrs") and len(regs) == 3:
        c = shift(mn, consts[src], imm(regs[2])) if src in consts else None
    elif mn in ("lsls", "lsrs", "asrs", "rors") and len(regs) == 2:
        c = shift(mn, consts[dest], consts[src] & 0xFF) if dest in consts and src in consts else None
    elif mn in BITS and len(regs) == 2:
        c = BITS[mn](consts[dest], consts[src]) & MASK if dest in consts and src in consts else None
    elif mn in UNARY and len(regs) == 2:
        c = UNARY[mn](consts[src]) & MASK if src in consts else None
    if s is not None:
        fl = -s
    elif fl == ():
        rest = ops.split(",", 1)[1] if "," in ops else ""
        srcs = [x for x in re.findall(r"\b(r\d+|sp)\b", rest) if x == "sp" or x in may]
        if mn in ("adds", "add", "orrs", "ands", "bics") and len(regs) == 2 and dest in may:
            srcs.append(dest)
        fls = [-depth if x == "sp" else may[x] for x in srcs]
        fl = (None if not fls or mn in NOT_ADDRESS else RECEIVED if all(x == RECEIVED for x in fls)
              else min(fls) if mn in ("adds", "add", "orrs") else MINKEY)
    consts.pop(dest, None)
    sp.pop(dest, None)
    may.pop(dest, None)
    if c is not None:
        consts[dest] = c
    if s is not None:
        sp[dest] = s
    if fl is not None:
        may[dest] = fl
    return depth, consts, sp, may, spw, out


def widen(old, new):
    """The state `new` that replaces `old` at an instruction whose state changed more than eight
    times (a loop that moves an address down): each floor that fell, and each word at or above a
    key that a store at an unknown offset reaches and that is new, is unbounded (MINKEY), so the
    states stop changing."""
    may = {r: MINKEY if r in old[3] and v < old[3][r] else v for r, v in new[3].items()}
    spw = {}
    for key, v in new[4].items():
        if key in old[4]:
            v = MINKEY if v < old[4][key] else v
        elif type(key) is tuple:
            key, v = ("ge", MINKEY), MINKEY
        spw[key] = min(spw.get(key, v), v)
    out = MINKEY if old[5] is not None and new[5] is not None and new[5] < old[5] else new[5]
    return new[0], new[1], new[2], may, spw, out


def join(a, b):
    """Two states where paths meet: the deeper depth, the values both agree on, the stack
    addresses that either may hold, with the lower floor."""
    def low(x, y):
        return {r: lower(x.get(r), y.get(r)) for r in {**x, **y}}
    return (max(a[0], b[0]), {r: v for r, v in a[1].items() if b[1].get(r) == v},
            {r: v for r, v in a[2].items() if b[2].get(r) == v}, low(a[3], b[3]), low(a[4], b[4]),
            lower(a[5], b[5]))


START = (0, {}, {}, {}, {}, None)


def touches_above(insn, state):
    """Whether an instruction may touch a stack word at or above the stack pointer at the
    function's entry (no_stack_args): through sp or a register that holds a stack address on every
    path, at a word that reaches key 0 or at an offset that the tool does not know; or through a
    register that may hold a stack address, at any offset."""
    _, mn, ops = insn
    depth, consts, sp, may = state[0], state[1], state[2], state[3]
    if mn == "pop":
        return 4 * nregs(ops) - depth > 0
    if mn in ("ldmia", "stmia"):
        base = ops.split(",")[0].rstrip("!").strip()
        return 4 * nregs(ops) - sp[base] > 0 if base in sp else base in may
    size = {"ldr": 4, "str": 4, "ldrh": 2, "ldrsh": 2, "strh": 2, "ldrb": 1, "ldrsb": 1, "strb": 1}.get(mn)
    if size is None:
        return False
    m = re.match(r"r\d+, \[(r\d+|sp)(?:, #(\d+))?\]$", ops)
    if m:
        s = depth if m.group(1) == "sp" else sp.get(m.group(1))
        return int(m.group(2) or 0) - s + size > 0 if s is not None else m.group(1) in may
    m = re.match(r"r\d+, \[(r\d+), (r\d+)\]$", ops)
    if m:
        for b, i in ((m.group(1), m.group(2)), (m.group(2), m.group(1))):
            if b in sp:
                return i not in consts or signed(consts[i]) - sp[b] + size > 0
        return m.group(1) in may or m.group(2) in may
    return False


def no_stack_args(img, flows):
    """The functions that read no stack argument, so that a bl to one gives it the stack addresses
    in r0-r3 only (step): a function whose depth is the same on every path, that touches its stack
    only below its entry stack pointer (touches_above), holds no address at or above it and none
    that it does not know exactly (a floor is a bound below: it may reach above), lets no
    stack address leave (Flow.escapes), and whose tail calls (a branch or a computed jump into
    another function, a bl before it pushes a frame) enter only such functions. A register tail
    call (bx rN, or blx before a frame) or a function without code may read them. The stack
    arguments that a function passes to its own calls lie in its frame, below that pointer."""
    ok, tails = set(), {}
    for f in img.starts:
        flow = flows.get(f)
        if flow is None or not flow.ins or flow.state is None or not flow.exact or flow.escaped is not None:
            continue
        ts = set(flow.tails)
        for k, insn in enumerate(flow.ins):
            a, mn, ops = insn
            st = flow.state[k]
            out = flow.outs[k]
            if touches_above(insn, st) or any(v <= 0 for v in out[2].values()) \
                    or any(fl != RECEIVED for r, fl in out[3].items() if r not in out[2]):
                break  # an address that it does not know exactly may lie at or above its entry
            if (mn == "bx" and ops != "lr") or (mn == "blx" and st[0] == 0):
                break
            if mn == "bl" and st[0] == 0:
                ts.add(enters(img, f, int(ops.split()[0], 16), a, call=True))
        else:
            ok.add(f)
            tails[f] = ts
    changed = True
    while changed:
        changed = False
        for f in sorted(ok):
            if any(t not in ok for t in tails[f]):
                ok.discard(f)
                changed = True
    return ok


def _entry_insn_rw(img, f, insn, targets=None):
    """Classify one instruction for entry_reads: (modelled, reads, must_writes, callees, all_four)."""
    a, mn, ops = insn
    args = set(ARGS)
    if mn in ("nop", "wfi", "wfe", "sev", "yield", "dmb", "dsb", "isb", "cpsid", "cpsie", "udf", "bkpt"):
        return True, set(), set(), set(), False
    if mn == "mrs" and re.match(r"r\d+, \S+$", ops):
        return True, set(), {ops.split(",")[0].strip()} & args, set(), False
    if mn == "msr" and re.match(r"\S+, r\d+$", ops):
        return True, {ops.split(",")[1].strip()} & args, set(), set(), False
    if mn == "bx":
        if ops == "lr":
            return True, set(), set(), set(), False
        return True, {ops.strip()} & args, set(), set(), True
    if mn == "blx":
        return True, {ops.strip()} & args, set(), set(), True
    if mn == "bl":
        t = int(ops.split()[0], 16)
        c = enters(img, f, t, a, call=True)
        if c is None or t != c:
            return True, set(), set(), set(), True
        return True, set(), set(), {c}, False
    if COND_BRANCH.match(mn) and ops:
        t = int(ops.split()[0], 16)
        c = enters(img, f, t, a)
        if c is not None and t != c:
            return True, set(), set(), set(), True
        return True, set(), set(), ({c} if c is not None else set()), False
    if mn in ("mov", "add") and ops.startswith("pc,"):
        src = ops.split(",")[1].strip()
        ts = targets.get(a) if targets is not None else None
        if isinstance(ts, list):
            cs = set()
            for t in ts:
                c = enters(img, f, t, a)
                if c is not None:
                    if t != c:
                        return True, {src} & args, set(), set(), True
                    cs.add(c)
            return True, {src} & args, set(), cs, False
        return True, {src} & args, set(), set(), True
    if mn == "push":
        return True, set(reglist(ops)) & args, set(), set(), False
    if mn == "pop":
        return True, set(), set(reglist(ops)) & args, set(), False
    if mn == "stmia":
        base = ops.split(",")[0].rstrip("!").strip()
        rl = set(reglist(ops))
        return True, ({base} | rl) & args, ({base} & args if "!" in ops else set()), set(), False
    if mn == "ldmia":
        base = ops.split(",")[0].rstrip("!").strip()
        rl = set(reglist(ops))
        return True, {base} & args, (rl | ({base} if "!" in ops else set())) & args, set(), False
    if mn in ("str", "strb", "strh"):
        return True, set(re.findall(r"\br\d+\b", ops)) & args, set(), set(), False
    if mn in ("ldr", "ldrb", "ldrh", "ldrsb", "ldrsh"):
        dest, _, rest = ops.partition(",")
        dest = dest.strip()
        if not re.match(r"r\d+$", dest):
            return False, set(), set(), set(), False
        return True, set(re.findall(r"\br\d+\b", rest)) & args, {dest} & args, set(), False
    if mn in ("cmp", "cmn", "tst"):
        return True, set(re.findall(r"\br\d+\b", ops)) & args, set(), set(), False
    if mn == "mov" and re.match(r"sp, (r\d+|lr|sp|pc)$", ops):
        return True, {ops.split(",")[1].strip()} & args, set(), set(), False
    if mn in ("add", "sub") and re.match(r"sp, (sp, )?#", ops):
        return True, set(), set(), set(), False
    if mn in ("add", "sub") and re.match(r"sp, (sp, )?r\d+$", ops):
        return True, {ops.split()[-1]} & args, set(), set(), False
    if mn in ("mov", "movs") and re.match(r"(r\d+|lr), (?:r\d+|lr|sp|pc|#-?(?:0x[0-9a-f]+|\d+))$", ops):
        parts = [p.strip() for p in ops.split(",")]
        return True, {parts[1]} & args, {parts[0]} & args, set(), False
    parts = [p.strip() for p in ops.split(",")]
    if mn in ("mvns", "negs", "rsbs", "uxtb", "uxth", "sxtb", "sxth", "rev", "rev16", "revsh"):
        if len(parts) >= 2 and re.match(r"r\d+$", parts[0]):
            return True, {parts[1]} & args, {parts[0]} & args, set(), False
    three = ("adds", "subs", "add", "lsls", "lsrs", "asrs")
    two_rmw = ("adds", "subs", "add", "sub", "adcs", "sbcs", "ands", "orrs", "eors", "bics", "muls", "lsls", "lsrs", "asrs", "rors")
    op_re = re.compile(r"^(?:r\d+|#-?(?:0x[0-9a-f]+|\d+))$")
    if len(parts) == 3 and mn in three and re.match(r"r\d+$", parts[0]) and op_re.match(parts[2]):
        if parts[1] in ("sp", "pc"):
            return True, {parts[2]} & args, {parts[0]} & args, set(), False
        return True, {parts[1], parts[2]} & args, {parts[0]} & args, set(), False
    if len(parts) == 2 and mn in two_rmw and re.match(r"(r\d+|lr)$", parts[0]):
        if mn == "add" or re.match(r"r\d+$", parts[0]):
            return True, {parts[0], parts[1]} & args, {parts[0]} & args, set(), False
    return False, set(), set(), set(), False


def _load_reads_slot(insn, state, slot_key):
    """True if insn (not a restoring pop) may read any byte of stack word slot_key."""
    _, mn, ops = insn
    if mn not in ("ldmia", "ldr", "ldrb", "ldrh", "ldrsb", "ldrsh") or "[pc," in ops:
        return False
    depth, consts, sp, may = state[0], state[1], state[2], state[3]
    if mn == "ldmia":
        base = ops.split(",")[0].rstrip("!").strip()
        if base in sp:
            return any(abs((4 * i - sp[base]) - slot_key) < 4 for i in range(nregs(ops)))
        return may.get(base, RECEIVED) <= slot_key
    m = re.match(r"r\d+, \[(r\d+|sp)(?:, #(\d+))?\]$", ops)
    if m:
        s = depth if m.group(1) == "sp" else sp.get(m.group(1))
        if s is not None:
            return abs((int(m.group(2) or 0) - s) - slot_key) < 4
        return m.group(1) != "sp" and may.get(m.group(1), RECEIVED) <= slot_key
    m = re.match(r"r\d+, \[(r\d+), (r\d+)\]$", ops)
    if not m:
        return True
    x, y = m.group(1), m.group(2)
    for b, i in ((x, y), (y, x)):
        if b in sp and i in consts:
            return abs((signed(consts[i]) - sp[b]) - slot_key) < 4
    return any(plus(may, consts, z, o) <= slot_key for z, o in ((x, y), (y, x))
               if may.get(z, RECEIVED) != RECEIVED)


def _save_restore_pushes(flow, args):
    """Find push/pop save-and-restore of r0-r3: push_k -> exempt arg regs, pop_k -> restored
    regs (which regain entry values after pop_k). Requires flow.exact, at least one pop of the
    same reg from the same slot, flow.stores == {(push_k, r)} on every path to every such pop,
    no other touch/pop of the slot, and no frame address reaching the slot computed or escaped."""
    push_exempt, pop_restore = defaultdict(set), defaultdict(set)
    ins = flow.ins
    pops_by_slot = defaultdict(list)
    for k, (_, mn, ops) in enumerate(ins):
        if mn == "pop":
            d = flow.depth[k]
            for i, r in enumerate(reglist(ops)):
                pops_by_slot[4 * i - d].append((k, r))
    for k, (_, mn, _) in enumerate(ins):
        if mn != "push":
            continue
        for slot_key, r, whole in stack_writes(ins[k], flow.state[k]):
            if not whole or r not in args:
                continue
            pops = pops_by_slot.get(slot_key, [])
            if not pops or any(pr != r for _, pr in pops):
                continue
            if not all(flow.stores(pk, slot_key) == {(k, r)} for pk, _ in pops):
                continue
            if flow.escaped is not None and flow.escaped <= slot_key:
                continue
            if any(fl <= slot_key for st in flow.outs for fl in st[3].values()):
                continue
            if any(fl <= slot_key for st in flow.state for fl in st[3].values()):
                continue
            touched = False
            for j in range(len(ins)):
                if j == k:
                    continue
                if ins[j][1] == "mov" and ins[j][2].startswith("sp,"):
                    touched = True
                    break
                w = stack_writes(ins[j], flow.state[j])
                if isinstance(w, tuple):
                    if w[2] is None or w[2] <= slot_key:
                        touched = True
                        break
                elif any(abs(k2 - slot_key) < 4 for k2, _, _ in w):
                    touched = True
                    break
                if ins[j][1] == "pop":
                    d_j = flow.depth[j]
                    if any((4 * i - d_j) != slot_key and abs((4 * i - d_j) - slot_key) < 4
                           for i in range(len(reglist(ins[j][2])))):
                        touched = True
                        break
                elif _load_reads_slot(ins[j], flow.state[j], slot_key):
                    touched = True
                    break
            if touched:
                continue
            push_exempt[k].add(r)
            for pk, _ in pops:
                pop_restore[pk].add(r)
    return push_exempt, pop_restore


def entry_reads(img, flows, dwarf_args=None, targets=None, mismatches=None, must_ret=None):
    """Which of r0-r3 each function may read before writing them on every path: forward
    must-written dataflow over machine code (intersection at joins), closed over direct callees
    and external branches, with save-and-restore push/pop exempted when its slot is isolated.
    An indirect call or tail call (blx/bx rN), an intra-function bl, a branch/jump/call into
    another function past its start, an unmodelled instruction, an inexact flow, a variadic entry,
    or an unfollowed function fails closed to all four. DWARF formal parameters are reported in
    mismatches (diagnosis only). If `must_ret` is given, it records registers of r0-r3 must-written
    at every return/external tail (restoring pops clear restored registers so callers keep old
    provenance)."""
    all4 = set(ARGS)
    local_reads, callees_of, ret_writes = {}, defaultdict(set), {}
    for f in img.starts:
        flow = flows.get(f)
        if flow is None or not flow.ins or flow.state is None or not flow.exact:
            local_reads[f] = set(all4)
            ret_writes[f] = set()
            continue
        push_exempt, pop_restore = _save_restore_pushes(flow, all4)
        n = len(flow.ins)
        must_in = [None] * n
        must_in[0] = set()
        work = [0]
        while work:
            k = work.pop()
            _, _, w, _, _ = _entry_insn_rw(img, f, flow.ins[k], targets)
            out = (must_in[k] | w) - pop_restore.get(k, set())
            for s in flow.succ[k]:
                nxt = out if must_in[s] is None else (must_in[s] & out)
                if nxt != must_in[s]:
                    must_in[s] = nxt
                    work.append(s)
        reads, ret_outs, safe_ret = set(), [], True
        for k in range(n):
            mw = must_in[k]
            if mw is None:
                continue
            ok, r, w, cs, fail4 = _entry_insn_rw(img, f, flow.ins[k], targets)
            if not ok:
                reads = set(all4)
                safe_ret = False
                break
            if flow.ins[k][1] == "push":
                r = r - push_exempt.get(k, set())
            if fail4:
                reads |= all4 - mw
                safe_ret = False
            reads |= r - mw
            for c in cs:
                callees_of[f].add((c, frozenset(mw)))
            _, mn, ops = flow.ins[k]
            if (mn == "bx" and ops == "lr") or (mn == "pop" and "pc" in ops) or (mn != "bl" and cs):
                ret_outs.append((mw | w) - pop_restore.get(k, set()))
        local_reads[f] = reads
        ret_writes[f] = set.intersection(*ret_outs) if (safe_ret and ret_outs) else set()
    er = {f: set(local_reads[f]) for f in img.starts}
    if dwarf_args:
        for f, (_, variadic) in dwarf_args.items():
            if f in er and variadic:
                er[f] = set(all4)
                ret_writes[f] = set()
    changed = True
    while changed:
        changed = False
        for f, deps in callees_of.items():
            cur = set(er[f])
            for c, mw in deps:
                cur |= er.get(c, all4) - mw
            if cur != er[f]:
                er[f] = cur
                changed = True
    if mismatches is not None and dwarf_args:
        for f in sorted(er, key=lambda x: (img.label[x], x)):
            if f in dwarf_args:
                dr, variadic = dwarf_args[f]
                if not variadic and er[f] != dr:
                    mismatches.append((f, sorted(er[f]), sorted(dr), sorted(er[f] - dr), sorted(dr - er[f])))
    if must_ret is not None:
        must_ret.update(ret_writes)
    return er


class Flow:
    """The control flow graph of one function, the state at each instruction, and the queries
    that follow every path back from an instruction (module docstring)."""

    def __init__(self, img, f, ins, targets):
        self.img, self.f, self.ins = img, f, ins
        n = len(ins)
        at = {a: k for k, (a, _, _) in enumerate(ins)}

        def inside(t, a, what):
            e = enters(img, f, t, a)
            if e is not None:  # a tail call (no_stack_args)
                self.tails.add(e)
                return []
            if t not in at:
                raise ToolError(f"{img.label[f]} {a:#x}: {what} {t:#x}, not an instruction of the function")
            return [at[t]]
        self.tails = set()
        self.succ = []
        for k, (a, mn, ops) in enumerate(ins):
            nxt = [k + 1] if k + 1 < n else []
            if mn in ("mov", "add") and ops.startswith("pc,"):
                ts = targets.get(a)
                s = sorted({j for t in ts for j in inside(t, a, "jump table entry")}) if isinstance(ts, list) else []
            elif mn in ("bx", "udf", "bkpt") or (mn == "pop" and "pc" in ops):
                s = []
            elif COND_BRANCH.match(mn) and ops:
                tk = inside(int(ops.split()[0], 16), a, "branch to")
                s = tk if mn in ("b", "bal") else nxt + tk
            else:
                s = nxt
            self.succ.append(s)
        self.preds = [[] for _ in range(n)]
        if n:
            self.preds[0].append(ENTRY)
        for k, s in enumerate(self.succ):
            for j in s:
                self.preds[j].append(k)
        self.state = self.depth = self.consts = self.outs = None
        self.exact = False
        self.escaped = None

    def forward(self):
        """The state before every instruction (module docstring) and after it."""
        img, ins, succ, n = self.img, self.ins, self.succ, len(self.ins)
        st = [None] * n

        changes = [0] * n

        def run(work):
            while work:
                k = work.pop()
                out = step(img, ins[k], st[k])
                for s in succ[k]:
                    new = out if st[s] is None else join(st[s], out)
                    if new != st[s]:
                        if new[0] > 0x10000:
                            raise ToolError(f"{img.label[self.f]} {ins[s][0]:#x}: the frame grows without bound")
                        if st[s] is not None:
                            changes[s] += 1
                            if changes[s] > 8:
                                new = widen(st[s], new)
                        st[s] = new
                        work.append(s)
        if n:
            st[0] = START
            run([0])
            dead = [k for k in range(n) if st[k] is None]
            if dead:
                top = max(max(s[0], step(img, ins[k], s)[0]) for k, s in enumerate(st) if s)
                for k in dead:
                    st[k] = (top,) + START[1:]
                run(dead)
        outs = [step(img, ins[k], st[k]) for k in range(n)]
        self.state, self.depth, self.consts, self.outs = st, [s[0] for s in st], [s[1] for s in st], outs
        self.exact = all(outs[k][0] == st[s][0] for k in range(n) for s in succ[k])
        self.escaped = self.escapes()
        return outs

    def escapes(self):
        """The lowest key (stack_writes) that a stack address which leaves the function's own use
        may reach: its floor (step), for an address in r0-r3 at a call, in a stack word at or above
        the stack pointer at a call (a stack argument), or stored through a register that holds no
        stack address; lowered to the floor of each stack address that a word it reaches may hold.
        None when none leaves. An address reaches the words at and above it."""
        low, held = None, {}
        for k, (a, mn, ops) in enumerate(self.ins):
            st = self.state[k]
            may, spw = st[3], st[4]
            for key, fl in spw.items():
                held[key] = min(held.get(key, fl), fl)
            fls = []
            if mn in ("bl", "blx"):
                fls += [may[r] for r in ARGS if r in may]
                fls += [fl for key, fl in spw.items() if type(key) is tuple or key >= -st[0]]
            if mn in ("str", "strb", "strh", "stmia") and stack_writes(self.ins[k], st) == []:
                regs = [ops.split(",")[0].strip()] if mn != "stmia" else reglist(ops)
                fls += [may[r] for r in regs if r in may]
            for fl in fls:
                low = fl if low is None else min(low, fl)
        while low is not None:
            new = min([low] + [fl for key, fl in held.items() if type(key) is tuple or key >= low])
            if new == low:
                break
            low = new
        return None if low == RECEIVED else low

    def back(self, k, stop):
        """What `stop` returns at the first instruction where it returns a value on each path back
        from k; "entry" for a path that reaches the function's entry."""
        out, seen, work = set(), set(), list(self.preds[k])
        while work:
            i = work.pop()
            if i == ENTRY:
                out.add("entry")
                continue
            if i in seen:
                continue
            seen.add(i)
            r = stop(i)
            if r is None:
                work.extend(self.preds[i])
            else:
                out.add(r)
        return out

    def defs(self, k, reg):
        """The instructions that define reg on the paths into k; "entry" when a path reaches the
        function's entry without one, "call" when a call clobbers it."""
        def stop(i):
            mn, ops = self.ins[i][1], self.ins[i][2]
            if mn in ("bl", "blx") and reg in CLOBBER:
                return "call"
            return i if writes(mn, ops, reg) else None
        return self.back(k, stop)

    def def_index(self, k, reg):
        """The one instruction that defines reg on every path into k, or None."""
        d = self.defs(k, reg)
        x = next(iter(d)) if len(d) == 1 else None
        return x if isinstance(x, int) else None

    def read_key(self, d, reg=None):
        """The key (stack_writes) of the stack word that the load at d reads into reg: through sp
        or through a register that holds a stack address on every path, at an offset that the tool
        knows; None for another instruction."""
        mn, ops = self.ins[d][1], self.ins[d][2]
        depth, consts, sp = self.state[d][0], self.state[d][1], self.state[d][2]
        if mn == "ldr":
            m = re.match(r"r\d+, \[(r\d+|sp)(?:, #(\d+))?\]$", ops)
            if m:
                s = depth if m.group(1) == "sp" else sp.get(m.group(1))
                return int(m.group(2) or 0) - s if s is not None else None
            m = re.match(r"r\d+, \[(r\d+), (r\d+)\]$", ops)
            for b, i in ((m.group(1), m.group(2)), (m.group(2), m.group(1))) if m else ():
                if b in sp and i in consts:
                    return signed(consts[i]) - sp[b]
            return None
        regs = reglist(ops) if mn in ("ldmia", "pop") else []
        if reg not in regs:
            return None
        if mn == "pop":
            return 4 * regs.index(reg) - depth
        base = ops.split(",")[0].rstrip("!").strip()
        return 4 * regs.index(reg) - sp[base] if base in sp else None

    def stores(self, j, key):
        """On each path back from j, what wrote the stack word `key`: (i, reg) for a store or a push
        of reg at i, "entry" for a path that reaches the function's entry, or why its value is not
        known on that path: a byte or halfword store; a store through a stack address at an
        offset that the tool does not know; a call or a store through a pointer when a stack
        address at or below the word escaped (escapes); the frame released past the word."""
        def stop(i):
            mn = self.ins[i][1]
            w = stack_writes(self.ins[i], self.state[i])
            if isinstance(w, tuple):
                if w[2] is None or key >= w[2]:
                    return "a store through a stack address at an offset that the tool does not know"
            else:
                for k2, reg, whole in w:
                    if k2 == key:
                        return (i, reg) if whole else "a byte or halfword store"
            esc = self.escaped is not None and key >= self.escaped
            if esc and mn in ("bl", "blx"):
                return "a call, after a stack address at or below the word escaped"
            if esc and w == [] and mn in ("str", "strb", "strh", "stmia"):
                return "a store through a pointer, after a stack address at or below the word escaped"
            if self.depth[i] < -key:
                return "the frame released past the word"
            return None
        return self.back(j, stop)

    def origins(self, k, reg, hops=0):
        """Where the value in reg before k comes from, on every path: triples (j, add, r), add being
        the constant added to it since and r the register that j wrote. j is the instruction that
        loaded or computed it, or a string: "entry rN" (the register's value at the function's
        entry), "stack argument" (a word of the caller's frame that no path writes), "call" (a
        call's result) or "lost: WHY" (the tool cannot follow it). Register moves, additions of
        constants, the base that ldmia or stmia writes back (the base before it plus 4 for each
        register; in a loop the chain grows past eight steps and is lost) and the stack words that
        the function wrote are followed (stores)."""
        out = set()
        for d in self.defs(k, reg):
            if hops > 8:
                out.add(("lost: a chain longer than eight steps", 0, None))
            elif d == "entry":
                out.add((f"entry {reg}", 0, None))
            elif d == "call":
                out.add(("call", 0, None))
            else:
                out |= self.origin_of(d, reg, hops)
        return out

    def origin_of(self, d, reg, hops):
        mn, ops = self.ins[d][1], self.ins[d][2]
        regs = [x.strip() for x in ops.split(",")]
        consts = self.consts[d]
        if mn in ("adds", "subs", "add", "sub") and re.match(r"r\d+, (r\d+, )?#", ops):
            sign = 1 if mn.startswith("add") else -1
            src = regs[1] if len(regs) == 3 else regs[0]
            return {(j, a + sign * imm(ops), r) for j, a, r in self.origins(d, src, hops + 1)}
        if mn in ("adds", "subs", "add") and re.match(r"r\d+, r\d+(, r\d+)?$", ops):
            a, b = (regs[1], regs[2]) if len(regs) == 3 else (regs[0], regs[1])
            sign = -1 if mn == "subs" else 1
            if b in consts and a not in consts:
                return {(j, x + sign * signed(consts[b]), r) for j, x, r in self.origins(d, a, hops + 1)}
            if sign == 1 and a in consts and b not in consts:
                return {(j, x + signed(consts[a]), r) for j, x, r in self.origins(d, b, hops + 1)}
            return {(d, 0, reg)}
        if is_move(mn, ops):
            return self.origins(d, regs[1], hops + 1)
        if mn in ("ldmia", "stmia") and "!" in ops and reg == ops.split(",")[0].rstrip("!").strip():
            # the writeback (Thumb: an ldmia whose list holds its base has none, and no "!"): the
            # base before it plus 4 for each register
            return {(j, a + 4 * nregs(ops), r) for j, a, r in self.origins(d, reg, hops + 1)}
        key = self.read_key(d, reg)
        if key is None:
            if mn in ("ldr", "ldmia") and set(re.findall(r"r\d+", ops.split(",", 1)[1] if mn == "ldr" else
                                                          ops.split(",")[0])) & self.state[d][3].keys():
                return {("lost: a load through a register that may hold a stack address, from a word that the "
                         "tool cannot name", 0, None)}
            return {(d, 0, reg)}
        if not self.exact:
            return {("lost: a stack word read in a function whose depth differs between paths", 0, None)}
        out = set()
        for x in self.stores(d, key):
            if isinstance(x, tuple):
                out |= self.origins(x[0], x[1], hops + 1)
            elif x == "entry":
                out.add(("stack argument", 0, None) if key >= 0 else ("lost: a stack word read before any store", 0, None))
            else:
                out.add((f"lost: {x}", 0, None))
        return out

    def result(self, j, reg):
        """The constant that instruction j writes to reg, or None."""
        return self.outs[j][1].get(reg)

    def stack_address(self, j, reg):
        """Whether instruction j writes a stack address to reg on every path."""
        return reg in self.outs[j][2]

    def load_of(self, j, reg=None):
        """(rB, OFF): the load at j reads the word at rB + OFF into reg (`ldr rN, [rB, #OFF]`,
        `ldr rN, [rB, rI]` with rI a constant, or reg's word of `ldmia rB, {...}`); None for
        another instruction or an offset that the tool does not compute."""
        if not isinstance(j, int):
            return None
        mn, ops = self.ins[j][1], self.ins[j][2]
        if mn == "ldmia":
            regs = reglist(ops)
            return (ops.split(",")[0].rstrip("!").strip(), 4 * regs.index(reg)) if reg in regs else None
        if mn != "ldr":
            return None
        m = re.match(r"r\d+, \[(r\d+)(?:, #(\d+))?\]$", ops)
        if m:
            return m.group(1), int(m.group(2) or 0)
        m = re.match(r"r\d+, \[(r\d+), (r\d+)\]$", ops)
        if m and self.consts is not None:
            c = self.consts[j]
            if m.group(2) in c:
                return m.group(1), signed(c[m.group(2)])
            if m.group(1) in c:
                return m.group(2), signed(c[m.group(1)])
        return None


def analyse(img, flows, switches):
    """Frame, direct calls, register-call sites and computed jumps of every function."""
    frames, calls, sites, jumps = {}, defaultdict(list), [], []
    for f in img.starts:
        flow = flows.get(f)
        if flow is None or not flow.ins:
            frames[f] = 0
            continue
        outs = flow.forward()
        frame = 0
        for k, (addr, mn, ops) in enumerate(flow.ins):
            depth, consts, sp = flow.state[k][:3]
            frame = max(frame, depth, outs[k][0])
            if mn in ("mov", "add") and ops.startswith("pc,"):
                jumps.append((f, addr, depth, k, ops.split(",")[1].strip(), mn))
            elif re.match(r"sp\b", ops) and mn not in SP_READS:
                # Every instruction that writes sp: the forms that step() models, else the tool stops.
                if mn in ("add", "sub") and re.match(r"sp, (sp, )?#\d+$", ops):
                    pass
                elif mn in ("add", "sub") and re.match(r"sp, (sp, )?r\d+$", ops):
                    if consts.get(ops.split()[-1]) is None:
                        raise ToolError(f"{img.label[f]} {addr:#x}: {mn} {ops}: register value unknown")
                elif mn == "mov" and re.match(r"sp, r\d+$", ops):
                    r = ops.split(",")[1].strip()
                    if r not in sp and addr not in switches:
                        raise ToolError(f"{img.label[f]} {addr:#x}: mov {ops}: {r} is not derived from the stack "
                                        "pointer on every path, and the site is not a [switch] entry")
                else:
                    raise ToolError(f"{img.label[f]} {addr:#x}: {mn} {ops}: a write of sp that the tool does not model")
            elif mn == "bx":
                if ops != "lr":
                    sites.append((f, addr, depth, ops, k, "tail"))
            elif mn == "bl":
                c = enters(img, f, int(ops.split()[0], 16), addr, call=True)
                if c is not None:
                    calls[f].append((depth, c, addr))
            elif mn == "blx":
                t = consts.get(ops.strip())
                if t is not None and (t & ~1) in img.funcs:
                    calls[f].append((depth, t & ~1, addr))
                else:
                    sites.append((f, addr, depth, ops.strip(), k, "call"))
            elif COND_BRANCH.match(mn) and ops:
                c = enters(img, f, int(ops.split()[0], 16), addr)
                if c is not None:
                    calls[f].append((depth, c, addr))
        frames[f] = frame
    return frames, calls, sites, jumps


def super_vtable(words, prev, i, dword, traits_at):
    """(S, n): the supertrait pointer at entry i of a vtable (entries `words`, previous pointer at
    entry prev) holds the vtable of S, whose n methods are the entries i-n..i-1; None when the
    evidence does not show it (module docstring)."""
    w = words[i]
    if not w or w & 3:
        return None
    head = [dword(w + 4 * j) for j in range(3)]
    if None in head or head[1] != words[1] or head[2] != words[2]:
        return None
    found = []
    for s in traits_at(dword(w + 12)):
        for n in range(i - prev - 1, 0, -1):
            sw = [dword(w + 12 + 4 * j) for j in range(n + 1)]
            if sw[:n] != words[i - n:i] or not all(x == 0 or s in traits_at(x) for x in sw[:n]):
                continue
            if not (sw[n] and s in traits_at(sw[n])):  # the vtable ends with the segment
                found.append((s, n))
            break
    return found[0] if len(found) == 1 else None


def expand_vtables(raw, dword, names_at, carry, ret_of=lambda a: None):
    """Vtable views of the DWARF vtables `raw` (addr, type, trait, n entries, supers: the byte
    offsets of the `__super_trait_ptrN` entries): each vtable, the vtable that each supertrait
    pointer holds when it is verified, and the vtable of each supertrait laid at the start of a
    vtable. A view's `gaps` maps a trait to the entries that hold its methods outside a verified
    vtable of it: the tool cannot attribute a call through that trait."""
    def traits_at(w):
        return {t for n in names_at(w & ~1) if (t := impl_trait(n))} if w else set()

    def view(addr, typ, trait, words, how):
        key, out = split_output(trait)
        if out is None and key.startswith(FN_TRAITS):
            rs = {r for w in words[3:] if w and (r := ret_of(w & ~1)) is not None}
            out = rs.pop() if len(rs) == 1 else None
        return {"addr": addr, "type": typ, "trait": trait, "base": key, "output": out,
                "size": words[1] if len(words) > 1 else None, "words": words[3:],
                "methods": [carry(w & ~1) if w else [] for w in words[3:]],
                "drop": carry(words[0] & ~1) if words and words[0] else [], "how": how, "subs": {}, "gaps": {}}
    views = []

    def account(v, words, ptrs):
        """The supertraits laid at the start of v (its entries before the first supertrait
        pointer's segment: rustc lays the first supertrait's vtable there, before v's own methods)
        and v's gaps. ptrs: (entry, number of methods of its verified segment, or None) of each
        supertrait pointer. A trait whose entries lie at the start is a supertrait only if no
        method of v's own trait lies among them or before them; else its entries are a gap."""
        segs = [(i - n, i) for i, n in ptrs if n is not None]
        lead = len(words) if not ptrs else (ptrs[0][0] - ptrs[0][1] if ptrs[0][1] is not None else 3)
        at = defaultdict(list)
        for j in range(3, len(words)):
            if j in {i for i, _ in ptrs} or any(a <= j < b for a, b in segs):
                continue
            for t in traits_at(words[j]) - {v["base"]}:
                at[t].append(j)
        own = [j for j in range(3, len(words)) if v["base"] in traits_at(words[j])]
        for t, js in sorted(at.items()):
            if max(js) < lead and not any(j < max(js) and t not in traits_at(words[j]) for j in own):
                views.append(view(v["addr"], v["type"], t, words[:max(js) + 1], f"supertrait at the start of {v['trait']}"))
            else:
                v["gaps"][t] = js
    for r in raw:
        words = [dword(r["addr"] + 4 * i) for i in range(r["n"])]
        v = view(r["addr"], r["type"], r["trait"], words, "DWARF")
        views.append(v)
        prev, ptrs, subs = 2, [], []
        for o in r["supers"]:
            i = o // 4
            sub = super_vtable(words, prev, i, dword, traits_at)
            if sub is None:
                v["subs"][o] = None
                ptrs.append((i, None))
            else:
                trait, n = sub
                sw = [dword(words[i] + 4 * j) for j in range(3 + n)]
                s = view(words[i], r["type"], trait, sw, f"supertrait pointer +{o} of {r['trait']}")
                v["subs"][o] = s
                views.append(s)
                subs.append((s, sw))
                ptrs.append((i, n))
            prev = i
        account(v, words, ptrs)
        for s, sw in subs:
            account(s, sw, [])
    return views


def _dwarf_type(d, off):
    t = d.ref(off)
    if t is None and (o := d.ref(off, "DW_AT_abstract_origin")) is not None:
        t = d.ref(o)
    return t


def _dwarf_align(d, t):
    while t is not None and d.dies[t]["tag"] in (
            "DW_TAG_typedef", "DW_TAG_const_type", "DW_TAG_volatile_type", "DW_TAG_restrict_type"):
        t = d.ref(t)
    if t is None:
        return 4
    die = d.dies[t]
    if "DW_AT_alignment" in die:
        return d.number(die["DW_AT_alignment"]) or 4
    if die["tag"] == "DW_TAG_base_type":
        sz = d.size(t)
        return min(8, sz) if sz >= 8 else max(1, sz)
    if die["tag"] == "DW_TAG_enumeration_type":
        base = d.ref(t)
        return _dwarf_align(d, base) if base is not None else max(1, min(4, d.size(t)))
    if die["tag"] == "DW_TAG_array_type":
        return _dwarf_align(d, d.ref(t))
    if die["tag"] in ("DW_TAG_structure_type", "DW_TAG_union_type"):
        ms = [_dwarf_align(d, mt) for _, _, _, mt in d.members(t) if mt is not None]
        return max(ms) if ms else 1
    return 4


def _dwarf_formal_regs(d, sub_off):
    """Map DWARF formal parameters of sub_off to AAPCS r0-r3, plus variadic flag."""
    children = d.dies[sub_off]["children"]
    has_p = any(d.dies[c]["tag"] in ("DW_TAG_formal_parameter", "DW_TAG_unspecified_parameters") for c in children)
    if not has_p and (ao := d.ref(sub_off, "DW_AT_abstract_origin")) is not None:
        children = d.dies[ao]["children"]
    if any(d.dies[c]["tag"] == "DW_TAG_unspecified_parameters" for c in children):
        return set(ARGS), True
    ncrn, regs = 0, set()
    for c in children:
        if d.dies[c]["tag"] != "DW_TAG_formal_parameter":
            continue
        t = _dwarf_type(d, c)
        if t is None:
            return set(ARGS), True
        sz = d.size(t)
        if sz <= 0:
            continue
        if _dwarf_align(d, t) >= 8 and (ncrn & 1):
            ncrn += 1
        for _ in range((sz + 3) // 4):
            if ncrn < 4:
                regs.add(f"r{ncrn}")
                ncrn += 1
    return regs, False


def dwarf_info(dwarf_elf, img, readelf, with_params=False):
    """Vtable views (expand_vtables), dyn traits and (when with_params) formal parameter regs."""
    d = size.Dwarf(Path(dwarf_elf), readelf)
    dimg = size.Elf(Path(dwarf_elf).read_bytes(), str(dwarf_elf))
    dsecs = [s for s in dimg.sections if s.loadable and s.type != 8]
    dsyms = defaultdict(set)
    for sym in dimg.symbols:
        if sym.type == 2 and sym.value < 0x20000000:
            dsyms[sym.value & ~1].add(sym.name)
    ddem = size.Demangler(None).demangle(sorted({n for s in dsyms.values() for n in s}))

    def names_at(addr):
        return {ddem.get(n) or n for n in dsyms.get(addr & ~1, ())}

    def carry(addr):
        return sorted({a for n in names_at(addr) for a in img.by_name.get(n, [])})

    def dword(addr):
        for sec in dsecs:
            if addr is not None and sec.addr <= addr <= sec.addr + sec.size - 4:
                return struct.unpack_from("<I", dimg.data, sec.offset + addr - sec.addr)[0]
        return None
    def qualname(off):
        """A type's name with the namespaces that hold it, as a `dyn` type's name writes it."""
        parts, up = [d.name(off)], d.dies[off]["parent"]
        while up is not None and d.dies[up]["tag"] in ("DW_TAG_namespace", "DW_TAG_structure_type",
                                                       "DW_TAG_union_type", "DW_TAG_enumeration_type"):
            parts.append(d.name(up))
            up = d.dies[up]["parent"]
        return "::".join(reversed(parts))
    rets = {}
    for off, die in d.dies.items():
        if die["tag"] == "DW_TAG_subprogram" and "DW_AT_low_pc" in die:
            low = int(re.match(r"(0x[0-9a-f]+)", die["DW_AT_low_pc"]).group(1), 16) & ~1
            t = d.ref(off)
            rets.setdefault(low, qualname(t) if t is not None else "()")
    raw = []
    for off, die in d.dies.items():
        if die["tag"] != "DW_TAG_variable" or not d.name(off).endswith("::{vtable}"):
            continue
        m = re.search(r"DW_OP_addr: ([0-9a-f]+)", die.get("DW_AT_location", ""))
        if not m:
            continue
        t = d.ref(off)
        members = d.members(t) if t is not None else []
        n = max([o // 4 + 1 for _, o, _, _ in members] + [d.size(t) // 4 if t is not None else 0, 3])
        typ, trait = split_vtable_name(d.name(off))
        raw.append({"addr": int(m.group(1), 16), "type": typ, "trait": trait, "n": n,
                    "supers": sorted(o for nm, o, _, _ in members if nm.startswith("__super_trait_ptr"))})
    vtables = expand_vtables(raw, dword, names_at, carry, rets.get)
    traits = defaultdict(set)
    dyn = re.compile(r"^(?:&mut |&|\*mut |\*const )?dyn (.+)$")
    args_map = {}
    for off, die in d.dies.items():
        if die["tag"] != "DW_TAG_subprogram" or "DW_AT_low_pc" not in die:
            continue
        lows = carry(int(re.match(r"(0x[0-9a-f]+)", die["DW_AT_low_pc"]).group(1), 16) & ~1)
        if not lows:
            continue
        if with_params:
            dr, var = _dwarf_formal_regs(d, off)
            for low in lows:
                if low not in args_map:
                    args_map[low] = (set(dr), var)
                else:
                    prev_dr, prev_var = args_map[low]
                    args_map[low] = (prev_dr & dr, prev_var or var)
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
                        traits[low].add(norm_trait(mm.group(1)))
                    break
                if d.dies[t]["tag"] == "DW_TAG_structure_type":
                    # a struct holding a fat pointer: look at its members once
                    for _, _, _, mt in d.members(t):
                        if mt is not None and (mm := dyn.match(d.name(mt))):
                            for low in lows:
                                traits[low].add(norm_trait(mm.group(1)))
                    break
                t = d.ref(t)
    if with_params:
        return vtables, traits, args_map
    return vtables, traits


class Bound:
    """Call graph with the register calls resolved, and the depth queries over it."""

    def __init__(self, img, assume, vtables=(), traits=None, tables=None):
        self.img, self.assume = img, assume
        self.vtables, self.traits = list(vtables), traits or {}
        self.by_base, self.gaps = defaultdict(list), defaultdict(list)
        for v in self.vtables:
            self.by_base[v.get("base") or trait_key(v["trait"])].append(v)
            for t, js in v.get("gaps", {}).items():
                self.gaps[t].append((v["addr"], js))
        self.dead = {norm_trait(k): v for k, v in assume.get("dead_trait", {}).items()}
        self.super_at = {at for v in self.vtables for at in v.get("subs", {})}
        self.check_dead()
        self.tables = img.data_tables() if tables is None else tables
        self.recursion = assume.get("recursion", {})
        # Words that pc-relative loads and address computations read: a constant pool, never a table.
        self.literals = sorted({((a + 4) & ~3) + imm(ops.split("pc,")[1]) for ins in img.code.values()
                                for a, mn, ops in ins if (mn == "ldr" and "[pc, #" in ops)
                                or (mn == "add" and re.match(r"r\d+, pc, #", ops))})
        self.jump_addrs = {a for ins in img.code.values() for a, mn, ops in ins
                           if mn in ("mov", "add") and ops.startswith("pc,")}
        self.jump_entries = {self.jump_key(k): v for k, v in assume.get("jump", {}).items()}
        self.switches = {self.switch_key(k) for k in assume.get("switch", {})}
        # The tables are read on the graph without their own edges, then again with them; they
        # must not change.
        targets = {}
        for _ in range(4):
            self.flow = {f: Flow(img, f, ins, targets) for f, ins in img.code.items()}
            new = {}
            for f, ins in img.code.items():
                for k, (a, _, _) in enumerate(ins):
                    if a in self.jump_addrs:
                        try:
                            new[a] = self.jump_targets(f, k, a)
                        except ToolError as e:
                            new[a] = str(e)
            if new == targets:
                break
            targets = new
        else:
            raise ToolError("computed jumps: their tables change with the edges they add")
        for a, t in targets.items():
            if isinstance(t, str):
                raise ToolError(t)
        # Direct callees receive stack addresses only in their entry-read r0-r3 (all four when
        # unknown or flagged by DWARF cross-check). The callees that read no stack argument narrow
        # stack-argument passing (step, no_stack_args) until the quiet set converges.
        # Populate forward flow state before entry_reads so save/restore analysis can check
        # flow.exact, slot isolation, and frame-address safety. Direct callees receive stack
        # addresses only in their entry-read r0-r3 (all four when unfollowed or variadic).
        # DWARF parameters are reported as diagnosis only.
        for flow in self.flow.values():
            if flow.ins:
                flow.forward()
        dwarf_args = getattr(img, "dwarf_args", None)
        self.dwarf_mismatches = []
        img.must_writes_ret = {}
        img.entry_reads = entry_reads(img, self.flow, dwarf_args=dwarf_args, targets=targets,
                                      mismatches=self.dwarf_mismatches, must_ret=img.must_writes_ret)
        img.no_stack_args = set()
        for _ in range(4):
            self.frames, self.calls, sites, jumps = analyse(img, self.flow, self.switches)
            quiet = no_stack_args(img, self.flow)
            if quiet == img.no_stack_args:
                break
            img.no_stack_args = quiet
        else:
            raise ToolError("stack arguments: the callees that read none change with the flows")
        self.site_addrs = {a for _, a, *_ in sites}
        self.sites_of = defaultdict(list)
        for f, a, *_ in sites:
            self.sites_of[f].append(a)
        by_site = {a: v for k, v in assume.get("site", {}).items() for a in self.site_keys(k, v)}
        self.resolved, self.unresolved = self.resolve(sites, by_site)
        for f, addr, depth, cands, _, _ in self.resolved:
            for c in cands:
                self.calls[f].append((depth, c, addr))
        self.jumps = []
        for f, addr, depth, k, reg, _ in jumps:
            ts = targets.get(addr)
            if ts is None:
                self.unresolved.append((img.label[f], hex(addr), depth, reg, "jump", [], "table unknown"))
                continue
            out = set()
            for t in ts:
                if img.owner(t) is None:
                    raise ToolError(f"{img.label[f]} {addr:#x}: jump table entry {t:#x}, outside every function")
                if (c := enters(img, f, t, addr)) is not None:
                    out.add(c)
            for c in sorted(out):
                self.calls[f].append((depth, c, addr))
            self.jumps.append((f, addr, len(ts), sorted(out)))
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
                               edges, bool(r.get("direct", False))))
        self.check_callers(assume)
        self.check_pins(assume)

    def check_pins(self, assume):
        """A [pin] entry: the function's bytes (its symbol's extent, literals included) hash to
        the stated sha256, so the code that another entry's evidence describes has not changed."""
        for name, entry in assume.get("pin", {}).items():
            f = self.function(name, f"pin {name}")
            data = self.img.read(f, self.img.funcs[f][1])
            h = hashlib.sha256(data or b"").hexdigest()
            if h != entry.get("sha256"):
                raise ToolError(f"pin {name}: its code changed (sha256 {h}); re-establish the entries that depend on it")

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

    def check_dead(self):
        """A [dead_trait] entry: a function refers to the trait (with its Output binding), the
        image has no vtable of it and no vtable holds methods of it; a trait other than an Fn
        trait has no method in the image either (closures implement the Fn traits unnamed)."""
        used = {t for ts in self.traits.values() for t in ts}
        for t in self.dead:
            if t not in used:
                raise ToolError(f"dead_trait {t}: no function refers to it (stale assumption)")
            key, output = split_output(t)
            if any(output is None or v.get("output") in (None, output) for v in self.by_base.get(key, [])):
                raise ToolError(f"dead_trait {t}: the image has a vtable of it (stale assumption)")
            if key in self.gaps:
                raise ToolError(f"dead_trait {t}: the vtable at {self.gaps[key][0][0]:#x} holds methods of it")
            if key.startswith(FN_TRAITS):
                continue
            path = key.split("<")[0]
            impl = sorted({self.img.label[a] for a, ns in self.img.names.items() for n in ns
                           if (it := impl_trait(n)) and it.split("<")[0] == path})
            if impl:
                raise ToolError(f"dead_trait {t}: {impl[0]} implements it (stale assumption)")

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

    def address_key(self, key, what):
        """The address named by a key FUNCTION+0xOFFSET or 0xADDRESS."""
        if key.startswith("0x"):
            return int(key, 16)
        if re.search(r"\+0x[0-9a-f]+$", key):
            name, _, off = key.rpartition("+")
            return self.function(name, key) + int(off, 16)
        raise ToolError(f"assume {what} {key}: name it FUNCTION+0xOFFSET or by its address")

    def jump_key(self, key):
        """The computed jump named by a [jump] key."""
        a = self.address_key(key, "jump")
        if a not in self.jump_addrs:
            raise ToolError(f"assume jump {key}: no computed jump at {a:#x} (stale assumption)")
        return a

    def switch_key(self, key):
        """The `mov sp, rN` named by a [switch] key."""
        a = self.address_key(key, "switch")
        f = self.img.owner(a)
        if f is None or not any(x == a and mn == "mov" and ops.startswith("sp,") for x, mn, ops in self.img.code[f]):
            raise ToolError(f"assume switch {key}: no mov sp, rN at {a:#x} (stale assumption)")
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

    def first_entries(self, addr, out):
        """The entries of an inline table that the computed jump at addr can take: all that the
        tool reads, or the first N with a [jump] entry (the guard compare before the table
        bounds the index; padding after the table can read as further entries)."""
        entry = self.jump_entries.get(addr)
        if entry is None:
            return out
        if not 1 <= entry["entries"] <= len(out):
            raise ToolError(f"assume jump {addr:#x}: {entry['entries']} entries, but the inline table holds {len(out)}")
        return out[:entry["entries"]]

    def jump_targets(self, f, k, addr):
        """Targets of the computed jump at instruction k of f, or None when its table is unknown."""
        img, flow = self.img, self.flow[f]
        ins = flow.ins
        mn, reg = ins[k][1], ins[k][2].split(",")[1].strip()
        if mn == "add":
            # LLVM's Thumb-1 jump tables: add rM, pc; ldrb/ldrh rN, [rM, #OFF]; lsls rN, rN, #1;
            # add pc, rN, or adr rM, TABLE; ...; ldrb/ldrh rN, [rM, rI]; lsls rN, rN, #1; add pc,
            # rN with the adr at most two instructions before the load (a halfword index is
            # scaled between them); no other path into them. Then the table, inline, as far as
            # inline_end allows (the next instruction, or the constant pool that may follow it).
            if k < 3 or any(flow.preds[i] != [i - 1] for i in (k - 2, k - 1, k)):
                return None
            (a0, m0, o0), (_, m1, o1), (_, m2, o2) = ins[k - 3], ins[k - 2], ins[k - 1]
            if m1 not in ("ldrb", "ldrh") or m2 != "lsls" or o2 != f"{reg}, {reg}, #1":
                return None
            ma = re.match(r"(r\d+), pc$", o0)
            ml = re.match(r"(r\d+), \[(r\d+), #(\d+)\]$", o1)
            mr = re.match(r"(r\d+), \[(r\d+), (r\d+)\]$", o1)
            if m0 == "add" and ma and ml and ml.group(1) == reg and ml.group(2) == ma.group(1):
                start = a0 + 4 + int(ml.group(3))
            elif mr and mr.group(1) == reg:
                j = flow.def_index(k - 2, mr.group(2))
                mj = re.match(r"r\d+, pc, #(\d+)$", ins[j][2]) if j is not None and ins[j][1] == "add" else None
                if not mj or j < k - 4 or any(flow.preds[i] != [i - 1] for i in range(j + 1, k + 1)):
                    return None
                start = ((ins[j][0] + 4) & ~3) + int(mj.group(1))
            else:
                return None
            w = 1 if m1 == "ldrb" else 2
            end = self.inline_end(f, k, start)
            data = img.read(start, end - start) if end > start else None
            if not data:
                return None
            out = [addr + 4 + 2 * int.from_bytes(data[i:i + w], "little") for i in range(0, len(data) - w + 1, w)]
            # Alignment padding after the last entry (up to 3 bytes, before an instruction or a
            # constant) reads as entries that jump into the table itself, which no entry does.
            while out and len(out) * w >= len(data) - 3 + w and start <= out[-1] < end:
                out.pop()
            return self.first_entries(addr, out)
        j = flow.def_index(k, reg)
        m = re.match(r"r\d+, \[(r\d+), r\d+\]$", ins[j][2]) if j is not None and ins[j][1] == "ldr" else None
        jt = flow.def_index(j, m.group(1)) if m else None
        ma = re.match(r"r\d+, pc, #(\d+)$", ins[jt][2]) if jt is not None and ins[jt][1] == "add" else None
        if ma:
            # LLVM's inline table of addresses: adr rT, TABLE; ...; ldr rN, [rT, rI]; mov pc, rN;
            # then the words, as far as inline_end allows.
            start = ((ins[jt][0] + 4) & ~3) + int(ma.group(1))
            end = self.inline_end(f, k, start)
            words = [img.word(a) for a in range(start, end - 3, 4)]
            return self.first_entries(addr, [x & ~1 for x in words]) if words and None not in words else None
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
        if key.startswith("0x") or re.search(r"\+0x[0-9a-f]+$", key):
            out = [self.address_key(key, "site")]
        else:
            out = sorted(self.sites_of.get(self.function(key, key), []))
            want = (entry or self.assume.get("site", {}).get(key, {})).get("calls")
            if want is None or len(out) != want:
                raise ToolError(f"assume site {key}: {len(out)} register calls, the entry states {want}")
        for a in out:
            if a not in self.site_addrs:
                raise ToolError(f"assume site {key}: no register call at {a:#x} (stale assumption)")
        return out

    def trait_vtables(self, f, tset):
        """The vtables of the dyn traits tset of f (each with its Output binding); Unattributed when
        one has none and is not a [dead_trait]."""
        out = []
        for t in sorted(tset):
            key, output = split_output(t)
            if key in self.gaps:
                a, js = self.gaps[key][0]
                raise Unattributed(f"{self.img.label[f]} refers to dyn {t}; the vtable at {a:#x} holds its methods "
                                   f"(entries {js}) outside a verified vtable of it")
            vs = [v for v in self.by_base.get(key, [])
                  if output is None or v.get("output") is None or v["output"] == output]
            if vs:
                out += vs
            elif norm_trait(t) not in self.dead:
                raise Unattributed(f"{self.img.label[f]} refers to dyn {t}, which has no vtable in the image")
        return out

    def vt_sources(self, f, k, reg, tset, hops=0, off=None):
        """(vtable, add) pairs that the vtable pointer in reg before instruction k of f can be, add
        being the constant added to it (module docstring). Each origin of the value (origins) must
        be one that the tool follows to a vtable: an argument, or a word loaded from an object, is a
        vtable of one of the traits tset; a word loaded from a vtable's supertrait pointer is the
        vtable that the pointer holds; a constant is the vtable at that address. Unattributed for
        every other origin: a call's result, a value computed or loaded at an offset that the tool
        does not know, a value that it cannot follow (origins).
        With off, reg is the base register of a load at that offset, which reads a supertrait
        pointer only if reg holds a vtable: an origin that the tool cannot follow then stops it only
        when the word that the load reads can be a supertrait pointer of a vtable in the image."""
        flow, img, out = self.flow[f], self.img, {}
        what = "the vtable pointer" if off is None else f"the base of the load at +{off}"
        for j, add, r in flow.origins(k, reg):
            why, word, vs = None, True, []
            if j == "stack argument" or j in ENTRY_ARGS:
                vs = [(v, 0) for v in self.trait_vtables(f, tset)]
            elif isinstance(j, str):
                why, word = {"call": "a call's result"}.get(j, j), j == "call"
            else:
                a, mn, ops = flow.ins[j]
                lo, c = flow.load_of(j, r), flow.result(j, r)
                if lo is not None and hops >= 8:
                    why = "a chain of more than eight loads"
                elif lo is not None:
                    vs = [(v, 0) for v in self.trait_vtables(f, tset)]
                    for v, add2 in self.vt_sources(f, j, lo[0], tset, hops + 1, lo[1]):
                        at = lo[1] + add2
                        if at in v.get("subs", {}):
                            s = v["subs"][at]
                            if s is None:
                                raise Unattributed(f"{img.label[f]} loads the supertrait pointer +{at} of "
                                                   f"{v['trait']}, whose vtable the tool cannot verify")
                            vs.append((s, 0))
                elif c is not None:
                    at = c + (add + off if off is not None else 0)  # the address that a load reads
                    vs = [(v, c - v["addr"]) for v in self.vtables if v["addr"] <= at < v["addr"] + 12 + 4 * len(v["words"])]
                    if not vs and off is None:
                        why = f"the constant {c:#x} at {a:#x}, inside no vtable"
                elif flow.stack_address(j, r):
                    if off is None:
                        why = f"the stack address that {a:#x} computes"
                else:
                    why = f"{mn} {ops} at {a:#x}, " + ("a load at an offset that the tool does not know"
                                                         if mn in ("ldr", "ldmia") else "a value that it computes")
                    word = False
            if why is not None:
                if off is None:
                    raise Unattributed(f"{img.label[f]} {flow.ins[k][0]:#x}: {what} in {reg} comes from {why}")
                if (off + add in self.super_at) if word else bool(self.super_at):
                    raise Unattributed(f"{img.label[f]} {flow.ins[k][0]:#x}: {what} in {reg} comes from {why}; "
                                       + (f"+{off + add} is a supertrait pointer of a vtable" if word else
                                          "the load can read a supertrait pointer"))
                continue
            for v, delta in vs:
                out[(id(v), add + delta)] = (v, add + delta)
        return list(out.values())

    def value(self, f, k, reg, budget, tset=None, hops=0):
        """Candidate functions that reg holds before instruction k of f, and how; None when the
        tool cannot tell. tset replaces the function's dyn traits (a `trait` site entry)."""
        out, hows = set(), set()
        for d in self.flow[f].defs(k, reg):
            r = self.value_of(f, d, reg, budget, tset, hops)
            if r is None:
                return None
            out.update(r[0])
            hows.add(r[1])
        return sorted(out), "; ".join(sorted(hows))

    def value_of(self, f, d, reg, budget, tset, hops):
        """value() for one definition d of reg (an instruction index, "entry" or "call")."""
        img, flow = self.img, self.flow[f]
        if hops > 8 or d == "call":
            return None
        if d == "entry":
            sites = self.callers.get(f)
            if reg not in ARGS or budget == 0 or not sites or tset is not None:
                return None
            out, hows = set(), set()
            for g, kc in sites:
                r = self.value(g, kc, reg, budget - 1)
                if r is None:
                    return None
                out.update(r[0])
                hows.add(r[1])
            return sorted(out), f"argument {reg}, from {len(sites)} call sites: " + "; ".join(sorted(hows))
        a, mn, ops = flow.ins[d]
        if mn == "ldr" and "[pc, #" in ops:
            w = img.word(((a + 4) & ~3) + imm(ops.split("[pc,")[1]))
            return ([w & ~1], "literal function address") if w and (w & ~1) in img.funcs else None
        if is_move(mn, ops):
            return self.value(f, d, ops.split(",")[1].strip(), budget, tset, hops + 1)
        key = flow.read_key(d, reg)
        if key is not None:
            if not flow.exact:
                return None
            out, hows = set(), set()
            for x in flow.stores(d, key):
                r = self.value(f, x[0], x[1], budget, tset, hops + 1) if isinstance(x, tuple) else None
                if r is None:
                    return None
                out.update(r[0])
                hows.add(r[1])
            return sorted(out), "; ".join(sorted(hows))
        if mn in ("ldr", "ldmia") and set(re.findall(r"r\d+", ops.split(",", 1)[1] if mn == "ldr" else
                                                     ops.split(",")[0])) & flow.state[d][3].keys():
            return None
        lo = flow.load_of(d, reg)
        ts = self.traits.get(f, set()) if tset is None else tset
        if lo is None or not ts:
            return None
        out, used = set(), set()
        for v, add in self.vt_sources(f, d, lo[0], ts):
            s = lo[1] + add
            if s >= 12 and (s - 12) % 4 == 0 and (s - 12) // 4 < len(v["methods"]):
                m = v["methods"][(s - 12) // 4]
            else:
                m = v["drop"] if s == 0 else []
            if m:
                out.update(m)
                used.add(f"slot {s} of {v['trait']}" + ("" if v.get("how", "DWARF") == "DWARF" else f" ({v['how']})"))
        if not out:
            return None
        return sorted(out), "vtable " + ", ".join(sorted(used)) + f"; traits {sorted(ts)}"

    def resolve(self, sites, by_site):
        img = self.img
        at_index = {x[0]: (g, k) for g, ins in img.code.items() for k, x in enumerate(ins)}
        self.callers = defaultdict(list)
        for g, lst in self.calls.items():
            for _, callee, at in lst:
                self.callers[callee].append(at_index[at])
        resolved, unresolved = [], []
        for f, addr, depth, reg, k, kind in sites:
            cands, how = None, None
            entry = by_site.get(addr)
            try:
                if entry and "trait" in entry:
                    try:
                        r = self.value(f, k, reg, 0, {entry["trait"]})
                    except Unattributed:
                        r = None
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
                    if "except_rows" in entry:
                        tabs = entry.get("tables", [])
                        rows = self.tables.get(tabs[0], []) if len(tabs) == 1 else []
                        held = [rows[i] if i < len(rows) else None for i in entry["except_rows"]]
                        if len(tabs) != 1 or sorted(map(str, held)) != sorted(entry.get("except", [])):
                            raise ToolError(f"assume site {addr:#x}: rows {entry['except_rows']} of {tabs} hold {held}, "
                                            "not the except list (stale assumption)")
                    names = [n for n in names if n not in entry.get("except", [])]
                    if any(not img.by_name.get(n) for n in names):
                        raise ToolError(f"assume site {addr:#x}: unknown target among {names}")
                    cands = sorted({a for n in names for a in img.by_name[n]})
                    how = "assumed: " + entry.get("why", "")
                elif img.funcs[f][0].startswith(("_ZN", "_R")) or self.traits.get(f):
                    r = self.value(f, k, reg, 3)
                    if r:
                        cands, how = r
            except Unattributed as e:
                cands, how = None, str(e)
            if cands is None or (not cands and not (how or "").startswith("assumed")):
                unresolved.append((img.label[f], hex(addr), depth, reg, kind, sorted(self.traits.get(f, set())), how or ""))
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
        sub = frozenset({i for i in ctx if not rules[i][5]} | {i for i, r in enumerate(rules) if f in r[0]})
        own = [] if f in ex_from else [c for c in self.calls.get(f, []) if c[1] not in ex_f and c[2] not in ex_s
                                       and (f, c[1]) not in ex_e]
        return own, sub

    def selfdepth(self, f, own):
        """The deepest depth at which f calls itself, or None; a call needs a [recursion] entry."""
        d = max((d for d, c, _ in own if c == f), default=None)
        if d is not None and self.img.label[f] not in self.recursion:
            raise ToolError(f"recursion: {self.img.label[f]} calls itself; bound it in [recursion]")
        return d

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
            selfdepth = self.selfdepth(f, own)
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
            selfdepth = self.selfdepth(f, own)
            for depth, callee, at in own:
                if callee not in self.img.funcs or callee == f or callee in skip:
                    continue
                v = depth + tt(callee, sub)
                if v > t:
                    t, arg = v, (callee, depth, at, sub)
            if selfdepth is not None and t > neg:
                # the chain can pass through the recursion's deepest call first
                t += (self.recursion[self.img.label[f]] - 1) * selfdepth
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

    def cut_frames(self, frames):
        """What-if: each function named in frames (LABEL -> bytes) takes that frame, and each of
        its calls is made at most that deep (an upper bound of the depth after a cut)."""
        for name, n in frames.items():
            for f in self.functions([name], "--frame"):
                if n > self.frames.get(f, 0):
                    raise ToolError(f"--frame {name}={n}: larger than its frame {self.frames.get(f, 0)} B")
                self.frames[f] = n
                self.calls[f] = [(min(d, n), c, a) for d, c, a in self.calls.get(f, [])]

    def run(self, without=(), through=(), frames=None):
        """The report: stacks, root chains, through queries and the resolved graph."""
        img, assume = self.img, self.assume
        self.cut_frames(frames or {})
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
        return {"stacks": stacks, "what_if_without": list(without), "what_if_frames": dict(frames or {}), "through": queries,
                "locked": sorted(img.label[a] for a in self.locked), "roots": roots,
                "resolved": [(img.label[f], hex(a), d, [img.label[c] for c in cs], how, kind)
                             for f, a, d, cs, how, kind in self.resolved],
                "unresolved": self.unresolved,
                "dwarf_mismatches": [{"function": img.label[f], "reads": r, "dwarf": dr,
                                      "code_only": co, "dwarf_only": do}
                                     for f, r, dr, co, do in self.dwarf_mismatches],
                "jumps": [(img.label[f], hex(a), n, [img.label[c] for c in out]) for f, a, n, out in self.jumps],
                "vtables": [{**v, "methods": [[img.label.get(a) for a in m] for m in v["methods"]],
                             "drop": [img.label.get(a) for a in v["drop"]],
                             "subs": {str(o): (hex(s["addr"]) if s else None) for o, s in v.get("subs", {}).items()}}
                            for v in self.vtables],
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
    p.add_argument("--frame", action="append", default=[], metavar="LABEL=BYTES",
                   help="what-if: LABEL's frame cut to BYTES, its calls made at most that deep")
    args = p.parse_args(argv)
    frames = {}
    for x in args.frame:
        name, _, n = x.rpartition("=")
        if not name or not n.isdigit():
            raise ToolError(f"--frame {x}: give LABEL=BYTES")
        frames[name] = int(n)
    dwarf = args.dwarf or args.image
    with tempfile.TemporaryDirectory() as tmp:
        dis = args.dis
        if not dis:
            dis = str(Path(tmp) / "image.dis")
            with open(dis, "w") as out:
                subprocess.run([arm_tool("objdump"), "-d", "--no-show-raw-insn", args.image], stdout=out, check=True)
        img = Image(args.image, dis)
    assume = tomllib.loads(Path(args.assume).read_text())
    vtables, traits, dwarf_args = dwarf_info(dwarf, img, arm_tool("readelf"), with_params=True)
    if not vtables:
        raise ToolError(f"{dwarf}: no vtable in its DWARF; pass a full-DWARF build of the same commit as --dwarf")
    img.dwarf_args = dwarf_args
    b = Bound(img, assume, vtables, traits)
    report = b.run(args.without, args.through, frames)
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
    named = sum(1 for v in vtables if v.get("how") == "DWARF")
    if b.dwarf_mismatches:
        code_n = sum(1 for _, _, _, co, _ in b.dwarf_mismatches if co)
        dwarf_n = sum(1 for _, _, _, _, do in b.dwarf_mismatches if do)
        print(f"dwarf entry mismatches: {len(b.dwarf_mismatches)} ({code_n} code_only, {dwarf_n} dwarf_only)")
    print(f"{len(b.resolved)} register calls resolved, {len(b.unresolved)} unresolved, {len(b.jumps)} jump "
          f"tables read, {len(vtables)} vtables ({named} named in DWARF)")
    if args.without or frames:
        print("what-if" + (f" without {', '.join(args.without)}" if args.without else "")
              + (f" frames {', '.join(f'{k}={v}' for k, v in frames.items())}" if frames else "") + ": not a bound")
    if b.unresolved:
        return 2
    if args.without or frames:
        return 3
    return 1 if over else 0


# ---- self-test: synthetic images, no ELF

class FakeImage(Image):
    def __init__(self, funcs, code, words=None, tables=None, mem=None):
        self._index({a: v for a, v in funcs.items()}, {a: v[0] for a, v in funcs.items()})
        for a, ins in code.items():
            self.code[a] = [(x, mn, canon(ops)) for x, mn, ops in ins]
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
    # direct: only in the functions that `inside` calls directly (a is one of root's, c is not)
    rule = bound({**base, "context": [{"inside": "root", "direct": True, "exclude_calls": [["a", "c"]], "why": "test"}]})
    check("direct rule: a direct callee", rule.totals({X, B})[0](R), 8 + 28 + 8)
    rule = bound({**base, "context": [{"inside": "root", "direct": True, "exclude_calls": [["c", "leaf"]], "why": "test"}]})
    check("direct rule: not below a direct callee", rule.totals({X, B})[0](R), 8 + 28 + 8 + 8)
    rule = bound({**base, "context": [{"inside": "root", "exclude_calls": [["c", "leaf"]], "why": "test"}]})
    check("rule without direct: below a direct callee too", rule.totals({X, B})[0](R), 8 + 28 + 8)
    rule = bound({**base, "context": [{"inside": "a", "direct": True, "exclude_calls": [["c", "leaf"]], "why": "test"}]})
    check("direct rule: its inside's direct callee", rule.totals({X, B})[0](R), 8 + 28 + 8)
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
    exc = {"calls": 1, "tables": ["T"], "except": ["leaf"], "callers": ["root"]}
    check("except at its rows", bound({**base, "site": {"b": {**exc, "except_rows": [1]}}}, tab).resolved[0][3], [C])
    raises("except at other rows", lambda: bound({**base, "site": {"b": {**exc, "except_rows": [0]}}}, tab),
           "not the except list")
    # a pin: the function's bytes hash to the stated value
    pmem = {L + i: x for i, x in enumerate(range(16))}
    pimg = FakeImage(funcs, code, words, mem=pmem)
    digest = hashlib.sha256(bytes(range(16))).hexdigest()
    check("pin", bound({**base, "pin": {"leaf": {"sha256": digest}}}, pimg).frames[L], 8)
    raises("pin of changed code", lambda: bound({**base, "pin": {"leaf": {"sha256": "0" * 64}}}, pimg), "its code changed")
    # what-if, roots, the main stack
    check("what-if without", bound(base).run(without=["locked_I"])["roots"]["root"]["depth"], 8 + 28 + 8 + 8)
    # root 8 -> b (24 cut to 12; its calls at most 12 deep) -> locked_I 64
    check("what-if frame", bound(base).run(frames={"b": 12})["roots"]["root"]["depth"], 8 + 12 + 64)
    raises("what-if frame larger than the frame", lambda: bound(base).run(frames={"b": 40}), "larger than its frame")
    raises("unknown root", lambda: bound({**base, "roots": ["nope"]}).run(), "unknown function")
    msp = bound({**base, "roots": ["root", "c"], "stacks": {"msp": {"size": 200, "levels": [["root"], ["c"]], "nest": 36}}})
    check("msp bound = sum of the levels + nest", msp.run()["stacks"]["msp"]["bound"], 96 + 16 + 36)
    # vtable slots: the dyn traits of the function (from DWARF), or a trait entry
    V, P, Q = 0x1600, 0x1700, 0x1800
    vt = {"addr": 0x9000, "type": "S", "trait": "T", "base": "T", "size": 4,
          "words": [C | 1, L | 1], "methods": [[C], [L]], "drop": [A]}
    vfuncs = {**funcs, V: ("_ZN1v", 0x10), P: ("_ZN1p", 0x10), Q: ("q", 0x10)}
    vcode = {**code,
             V: [(V, "push", "{r4, lr}"), (V + 2, "mov", "r4, r1"), (V + 4, "ldr", "r3, [r4, #16]"), (V + 6, "blx", "r3"),
                 (V + 8, "ldr", "r3, [r4, #0]"), (V + 10, "blx", "r3"), (V + 12, "pop", "{r4, pc}")],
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

    def jb(assume, inline=(1, 2, 1, 2), extra=None):
        mem = {J + 10 + i: e for i, e in enumerate(inline)}
        return Bound(FakeImage(jfuncs, jcode, {**jwords, **(extra or {})}, mem=mem), assume)
    with_g = {**base, "jump": {"g+0x8": {"entries": 2, "why": "test"}}}
    b = jb(with_g)
    check("jump tables read", [(hex(a), n, out) for _, a, n, out in b.jumps], [(hex(J + 8), 4, []), (hex(G + 8), 2, [])])
    check("jump tables: no unresolved", [u[1] for u in b.unresolved], [])
    b = jb(with_g, inline=(1, 2, 1, (K - J - 12) // 2))
    check("inline table entry outside: a call", (8, K, J + 8) in b.calls[J], True)
    b = jb({**base, "jump": {"g+0x8": {"entries": 3}}}, extra={table + 8: K | 1})
    check("address table entry outside: a call", (8, K, G + 8) in b.calls[G], True)
    check("table of addresses without an entry: unresolved", [u[1] for u in jb(base).unresolved], [hex(G + 8)])
    raises("stale jump key", lambda: jb({**base, "jump": {"g+0x6": {"entries": 2}}}), "stale assumption")
    raises("jump entry outside every function", lambda: jb({**base, "jump": {"g+0x8": {"entries": 3}}}, extra={table + 8: 0x7001}),
           "outside every function")
    raises("jump entry inside an instruction", lambda: jb({**base, "jump": {"g+0x8": {"entries": 3}}}, extra={table + 8: (G + 12) | 1}),
           "not an instruction")
    check("entry past a function's start: a call of that function", (8, C, M + 2) in jb(with_g).calls[M], True)
    Z = 0x18F0  # its constant at J + 12 ends J's inline table there
    zb = Bound(FakeImage({**jfuncs, Z: ("z", 0x10)}, {**jcode, Z: [(Z, "ldr", f"r0, [pc, #{J + 12 - ((Z + 4) & ~3)}]"),
               (Z + 2, "bx", "lr")]}, jwords, mem={J + 10 + i: e for i, e in enumerate((1, 2, 1, (K - J - 12) // 2))}), with_g)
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
    H = 0x1E40  # LLVM's inline halfword table after adr and a scaled index (adr reaches H + 12)
    hcode = [(H, "push", "{r4, lr}"), (H + 2, "add", "r1, pc, #8"), (H + 4, "lsls", "r0, r0, #1"),
             (H + 6, "ldrh", "r0, [r1, r0]"), (H + 8, "lsls", "r0, r0, #1"), (H + 10, "add", "pc, r0"),
             (H + 16, "movs", "r0, #1"), (H + 18, "pop", "{r4, pc}")]
    hmem = {H + 12: 1, H + 13: 0, H + 14: 2, H + 15: 0}

    def hb(ins):
        return Bound(FakeImage({**jfuncs, H: ("h", 0x14)}, {**jcode, H: ins}, jwords, mem={**hmem, **{
            J + 10 + i: e for i, e in enumerate((1, 2, 1, 2))}}), with_g)
    check("inline table after adr", [(n, out) for f, a, n, out in hb(hcode).jumps if f == H], [(2, [])])
    check("inline table after adr: its edges", [5 in p for p in hb(hcode).flow[H].preds[6:]], [True, True])
    check("inline table after another base: unresolved", [u[1] for u in hb(
        [x if x[0] != H + 2 else (H + 2, "mov", "r1, r2") for x in hcode]).unresolved], [hex(H + 10)])
    check("inline table after adr, another path in: unresolved", [u[1] for u in hb(
        [x if x[0] != H + 16 else (H + 16, "b", f"{H + 4:x} <h+0x4>") for x in hcode]).unresolved], [hex(H + 10)])
    nowhere = {**jcode, M: [(M, "push", "{r7, lr}"), (M + 2, "bl", "7000 <x>"), (M + 6, "pop", "{r7, pc}")]}
    raises("branch outside every function", lambda: Bound(FakeImage(jfuncs, nowhere, jwords), with_g), "outside every function")
    # entry_reads unit tests: report names DWARF mismatch, and _dwarf_formal_regs AAPCS rules.
    vts = [{**VT_T, "subs": {20: VT_S}}, VT_S]
    mis_img = FakeImage({C20: ("c20", 0x10), Q: ("_ZN1q", 0x10), F: ("_ZN1f", 0x40),
                         **{a: (n, 0x10) for a, (n, _) in METHODS.items()}},
                        {C20: [(C20, "push", "{r4, r5, r6, r7, lr}"), (C20 + 2, "pop", "{r4, r5, r6, r7, pc}")],
                         Q: [(Q, "mov", "r0, r2"), (Q + 2, "bx", "lr")],
                         F: [(F, "push", "{r4, r5, r6, r7, lr}"), (F + 2, "sub", "sp, #16"), (F + 4, "mov", "r6, r0"),
                             (F + 6, "add", "r1, sp, #8"), (F + 8, "bl", f"{C20:x} <c20>"),
                             (F + 12, "add", "r1, sp, #8"), (F + 14, "mov", "r0, r6"), (F + 16, "bl", f"{Q:x} <q>"),
                             (F + 20, "ldr", "r1, [r0, #4]"), (F + 22, "ldr", "r2, [r1, #12]"),
                             (F + 24, "blx", "r2"), (F + 26, "add", "sp, #16"), (F + 28, "pop", "{r4, r5, r6, r7, pc}")],
                         **{a: c for a, (_, c) in METHODS.items()}},
                        {}, {}, {})
    mis_img.dwarf_args = {Q: ({"r0"}, False)}
    mis_b = Bound(mis_img, {"roots": []}, vts, {F: {"T"}})
    check("report names DWARF mismatch", mis_b.run()["dwarf_mismatches"],
          [{"function": "_ZN1q", "reads": ["r2"], "dwarf": ["r0"], "code_only": ["r2"], "dwarf_only": ["r0"]}])
    class FakeDwarf:
        def __init__(self, dies):
            self.dies = dies
        def ref(self, off, attr="DW_AT_type"):
            return self.dies[off].get(attr)
        def number(self, text):
            return int(text, 0) if text is not None else None
        def size(self, off):
            return self.dies[off].get("_size", 0) if off is not None else 0
        def members(self, off):
            return [(c, 0, 0, self.dies[c].get("DW_AT_type")) for c in self.dies[off].get("children", [])]
    fd = FakeDwarf({
        1: {"tag": "DW_TAG_subprogram", "children": [2, 3, 4]},
        2: {"tag": "DW_TAG_formal_parameter", "DW_AT_type": 10},  # 4B -> r0
        3: {"tag": "DW_TAG_formal_parameter", "DW_AT_type": 11},  # ZST -> skipped
        4: {"tag": "DW_TAG_formal_parameter", "DW_AT_type": 12},  # u64 8-byte aligned -> skips r1, takes r2, r3
        10: {"tag": "DW_TAG_base_type", "_size": 4},
        11: {"tag": "DW_TAG_structure_type", "_size": 0, "children": []},
        12: {"tag": "DW_TAG_base_type", "_size": 8},
        20: {"tag": "DW_TAG_subprogram", "children": [21, 22]},
        21: {"tag": "DW_TAG_formal_parameter", "DW_AT_type": 10},
        22: {"tag": "DW_TAG_unspecified_parameters", "children": []},
    })
    check("AAPCS formal regs align 8B and skip ZST", _dwarf_formal_regs(fd, 1), ({"r0", "r2", "r3"}, False))
    check("variadic formal regs give all four", _dwarf_formal_regs(fd, 20), ({"r0", "r1", "r2", "r3"}, True))
    controls(check, raises, failures)
    for f in failures:
        print("selftest:", f)
    print(f"selftest: {'FAILED' if failures else 'passed'} ({len(failures)} failures)")
    return 1 if failures else 0


CONTROLS = ("control_branch", "control_mov_sp", "control_vtables", "control_views", "control_join", "control_through",
            "control_provenance", "control_sp_register", "control_prefix", "control_spill_kill",
            "control_lost_base", "control_escape", "control_negative_offset", "control_arch", "control_jump_entries",
            "control_writeback", "control_writeback_count", "control_quiet_callee", "control_reading_callee",
            "control_entry_reads", "control_entry_reads_fail_closed", "control_r46f_soundness",
            "control_dwarf_diagnosis", "control_entry_save_restore")


def controls(check, raises, failures):
    """The review controls. Each R46 control (control_branch to control_through) but control_views
    (a function a0cf718 lacks) fails on a0cf718, each R46c control (control_provenance to
    control_spill_kill) fails on f978625, and each control of the R46c verdict c6197e65
    (control_lost_base to control_jump_entries) fails on a4c865f: the defect it shows. All pass
    here."""
    for name in CONTROLS:
        globals()[name](check, raises)


C20, ROOT, W, F = 0x2000, 0x2100, 0x2200, 0x2400


def one(name, ins, extra=None, assume=None, words=None, traits=None, vtables=(), dwarf_args=None):
    """A Bound of one function `name` (code ins), the 20 B leaf c20, and extra functions
    {address: (name, code)}."""
    leaf = [(C20, "push", "{r4, r5, r6, r7, lr}"), (C20 + 2, "pop", "{r4, r5, r6, r7, pc}")]
    fs = {C20: ("c20", 0x10), ins[0][0]: (name, 0x80), **{a: (n, 0x10) for a, (n, _) in (extra or {}).items()}}
    code = {C20: leaf, ins[0][0]: ins, **{a: c for a, (_, c) in (extra or {}).items()}}
    img = FakeImage(fs, code, words or {})
    if dwarf_args is not None:
        img.dwarf_args = dwarf_args
    return Bound(img, {"roots": [], **(assume or {})}, vtables, traits)


def control_branch(check, raises):
    """Finding 2: an internal branch after the frame is released; the cold block it skips runs
    at the full depth (a0cf718: 208 instead of 228)."""
    cold = [(W, "push", "{r7, lr}"), (W + 2, "sub", "sp, #200"), (W + 4, "beq", f"{W + 12:x} <w+0xc>"),
            (W + 6, "add", "sp, #200"), (W + 8, "b", f"{W + 18:x} <w+0x12>"), (W + 10, "nop", ""),
            (W + 12, "bl", f"{C20:x} <c20>"), (W + 16, "add", "sp, #200"), (W + 18, "pop", "{r7, pc}")]
    b = one("w", cold)
    check("internal branch: the cold call runs at 208", (208, C20, W + 12) in b.calls[W], True)
    check("internal branch: chain 208 + 20", b.totals(set())[0](W), 228)


def control_mov_sp(check, raises):
    """Finding 3: mov sp, rN takes a value derived from sp on every path, or keeps the depth at a
    [switch] site; any other value stops the tool (a0cf718: passes with 8 B)."""
    raises("mov sp from a computed value", lambda: one("w", [
        (W, "push", "{r7, lr}"), (W + 2, "mov", "r3, sp"), (W + 4, "subs", "r3, r3, r0"), (W + 6, "mov", "sp, r3"),
        (W + 8, "pop", "{r7, pc}")]), "not derived from the stack pointer")
    fp = one("w", [(W, "push", "{r4, r5, r6, r7, lr}"), (W + 2, "add", "r7, sp, #12"), (W + 4, "sub", "sp, #508"),
                   (W + 6, "sub", "sp, #100"), (W + 8, "subs", "r6, r7, #7"), (W + 10, "subs", "r6, #5"),
                   (W + 12, "mov", "sp, r6"), (W + 14, "bl", f"{C20:x} <c20>"), (W + 18, "pop", "{r4, r5, r6, r7, pc}")])
    check("mov sp from the frame pointer: the depth after the push", (20, C20, W + 14) in fp.calls[W], True)
    check("mov sp from the frame pointer: frame", fp.frames[W], 628)
    sw = [(W, "push", "{r4, r5, r6, r7, lr}"), (W + 2, "mov", "r3, sp"), (W + 4, "str", "r3, [r1, #12]"),
          (W + 6, "ldr", "r3, [r0, #12]"), (W + 8, "mov", "sp, r3"), (W + 10, "pop", "{r4, r5, r6, r7, pc}")]
    raises("stack switch without an entry", lambda: one("w", sw), "not a [switch] entry")
    check("stack switch with its entry", one("w", sw, assume={"switch": {"w+0x8": {"why": "test"}}}).frames[W], 20)
    raises("stale switch", lambda: one("w", sw, assume={"switch": {"w+0x6": {"why": "test"}}}), "stale assumption")


M1, M2, M3, SM = 0x2500, 0x2600, 0x2700, 0x2800
METHODS = {M1: ("<X as T>::m1", [(M1, "bx", "lr")]), M2: ("<X as T>::m2", [(M2, "bx", "lr")]),
           M3: ("<X as T>::m3", [(M3, "bx", "lr")]),
           SM: ("<X as S>::s", [(SM, "push", "{r4, lr}"), (SM + 2, "bl", f"{C20:x} <c20>"), (SM + 6, "pop", "{r4, pc}")])}
VT_T = {"addr": 0x9000, "type": "X", "trait": "T", "base": "T", "size": 8,
        "words": [M1 | 1, M2 | 1, 0x9100], "methods": [[M1], [M2], []], "drop": []}
VT_S = {"addr": 0x9100, "type": "X", "trait": "S", "base": "S", "size": 8, "words": [SM | 1], "methods": [[SM]],
        "drop": [], "how": "supertrait pointer +20 of T", "subs": {}}


def control_vtables(check, raises):
    """Finding 1: the call loads the supertrait pointer at +20 of T's vtable, then slot 12 of the
    vtable it holds (S). It is never the method at slot 12 of T alone: without S's vtable the call
    is unresolved (a0cf718: resolved to m1), with it the call takes S's method; a call through T's
    own slot does not take the vtables T holds (a0cf718 merged them); a trait without a vtable
    leaves the call unresolved unless [dead_trait] lists it, and that entry is checked."""
    up = [(F, "push", "{r4, lr}"), (F + 2, "ldr", "r1, [r0, #4]"), (F + 4, "ldr", "r1, [r1, #20]"),
          (F + 6, "ldr", "r2, [r1, #12]"), (F + 8, "blx", "r2"), (F + 10, "pop", "{r4, pc}")]
    b = one("_ZN1f", up, METHODS, traits={F: {"T", "S"}}, vtables=[VT_T])
    check("supertrait call without its vtable: unresolved", [u[1] for u in b.unresolved], [hex(F + 8)])
    b = one("_ZN1f", up, METHODS, traits={F: {"T"}}, vtables=[{**VT_T, "subs": {20: None}}])
    check("supertrait pointer not verified: unresolved", [u[1] for u in b.unresolved], [hex(F + 8)])
    b = one("_ZN1f", up, METHODS, traits={F: {"T"}}, vtables=[{**VT_T, "subs": {20: VT_S}}, VT_S])
    check("supertrait call follows the pointer", [r[3] for r in b.resolved if r[0] == F], [[M1, SM]])
    direct = [(F, "push", "{r4, lr}"), (F + 2, "ldr", "r1, [r0, #4]"), (F + 4, "ldr", "r2, [r1, #12]"),
              (F + 6, "blx", "r2"), (F + 8, "pop", "{r4, pc}")]
    b = one("_ZN1f", direct, METHODS, traits={F: {"T"}}, vtables=[{**VT_T, "subs": {20: VT_S}}, VT_S])
    check("a slot of T is not merged with the vtables T holds", [r[3] for r in b.resolved if r[0] == F], [[M1]])
    b = one("_ZN1f", direct, METHODS, traits={F: {"T", "D"}}, vtables=[VT_T])
    check("a trait without a vtable leaves the call unresolved", [u[1] for u in b.unresolved], [hex(F + 6)])
    b = one("_ZN1f", direct, METHODS, assume={"dead_trait": {"D": {"why": "test"}}}, traits={F: {"T", "D"}}, vtables=[VT_T])
    check("a dead trait adds no candidate", [r[3] for r in b.resolved if r[0] == F], [[M1]])
    raises("dead trait with a vtable", lambda: one("_ZN1f", direct, METHODS, assume={"dead_trait": {"T": {}}},
           traits={F: {"T"}}, vtables=[VT_T]), "has a vtable")
    raises("dead trait implemented", lambda: one("_ZN1f", direct, METHODS, assume={"dead_trait": {"S": {}}},
           traits={F: {"T", "S"}}, vtables=[VT_T]), "implements it")
    raises("dead trait nobody refers to", lambda: one("_ZN1f", direct, METHODS, assume={"dead_trait": {"E": {}}},
           traits={F: {"T"}}, vtables=[VT_T]), "no function refers")


def control_views(check, raises):
    """Finding 1, the vtables: <X as T> with first supertrait P (m0, m1) and supertrait S (s, then
    the pointer at entry 6) gives T's vtable, S's and P's; a pointer whose vtable has another size
    or goes on past the segment is not verified; an Fn vtable takes its methods' return type."""
    mem = {0x9000: 0, 0x9004: 8, 0x9008: 4, 0x900C: 0x2901, 0x9010: M1 | 1, 0x9014: SM | 1, 0x9018: 0x9100,
           0x9100: 0, 0x9104: 8, 0x9108: 4, 0x910C: SM | 1, 0x9110: 0}
    names = {0x2900: {"<X as P>::m0"}, M1: {"<X as P>::m1"}, SM: {"<X as S>::s"}}
    raw = [{"addr": 0x9000, "type": "X", "trait": "T", "n": 7, "supers": [24]}]

    def views(m):
        return expand_vtables(raw, m.get, lambda a: names.get(a, set()), lambda a: [a])
    check("vtable views", [(v["trait"], v["addr"], v["words"]) for v in views(mem)],
          [("T", 0x9000, [0x2901, M1 | 1, SM | 1, 0x9100]), ("S", 0x9100, [SM | 1]), ("P", 0x9000, [0x2901, M1 | 1])])
    check("supertrait vtable of another size: not verified", [v["trait"] for v in views({**mem, 0x9104: 12})], ["T"])
    check("supertrait vtable longer than its segment: not verified", views({**mem, 0x9110: SM | 1})[0]["subs"], {24: None})
    fn = expand_vtables([{"addr": 0x9000, "type": "c", "trait": "core::ops::function::FnMut<(&[u8])>", "n": 5, "supers": []}],
                        {0x900C: M1 | 1, 0x9010: M2 | 1}.get, lambda a: set(), lambda a: [a], {M1: "bool", M2: "bool"}.get)
    check("Fn vtable output", fn[0]["output"], "bool")
    # a method of S after the pointer, outside S's verified segment: a gap of S; a call through
    # dyn S is unresolved, while a call through T is not
    gap = {**mem, 0x901C: SM | 1}
    raw8 = [{"addr": 0x9000, "type": "X", "trait": "T", "n": 8, "supers": [24]}]
    gv = expand_vtables(raw8, gap.get, lambda a: names.get(a, set()), lambda a: [a])
    check("gap: a method of S outside its segment", gv[0]["gaps"], {"S": [7]})
    b = one("_ZN1f", [(F, "push", "{r4, lr}"), (F + 2, "ldr", "r1, [r0, #4]"), (F + 4, "ldr", "r2, [r1, #12]"),
                      (F + 6, "blx", "r2"), (F + 8, "pop", "{r4, pc}")], METHODS, traits={F: {"S"}}, vtables=gv)
    check("gap: a call through S is unresolved", [u[1] for u in b.unresolved], [hex(F + 6)])
    b = one("_ZN1f", [(F, "push", "{r4, lr}"), (F + 2, "ldr", "r1, [r0, #4]"), (F + 4, "ldr", "r2, [r1, #12]"),
                      (F + 6, "blx", "r2"), (F + 8, "pop", "{r4, pc}")], METHODS, traits={F: {"T"}}, vtables=gv)
    check("gap: a call through T is resolved", [r[3] for r in b.resolved if r[0] == F], [[0x2900]])
    # a dead Fn trait: no vtable with its Output
    fv = [{**fn[0], "methods": [[M1], [M2]]}]
    direct = [(F, "push", "{r4, lr}"), (F + 2, "ldr", "r1, [r0, #4]"), (F + 4, "ldr", "r2, [r1, #16]"),
              (F + 6, "blx", "r2"), (F + 8, "pop", "{r4, pc}")]
    other = "core::ops::function::FnMut<(&[u8]), Output=u16>"
    same = "core::ops::function::FnMut<(&[u8],), Output=bool>"
    b = one("_ZN1f", direct, METHODS, assume={"dead_trait": {other: {}}}, traits={F: {norm_trait(same), other}}, vtables=fv)
    check("dead Fn trait of another Output", [r[3] for r in b.resolved if r[0] == F], [[M2]])
    raises("dead Fn trait with a vtable of its Output", lambda: one("_ZN1f", direct, METHODS,
           assume={"dead_trait": {same: {}}}, traits={F: {norm_trait(same)}}, vtables=fv), "has a vtable")


def control_join(check, raises):
    """Non-blocking 2: register values where paths join. Two literals reach the call, and two
    vtable slots (a0cf718 took the last one in address order)."""
    LA, LB = 0x2A00, 0x2B00
    lit = [(F, "push", "{r4, lr}"), (F + 2, "beq", f"{F + 10:x} <f+0xa>"), (F + 4, "ldr", "r3, [pc, #12]"),
           (F + 6, "b", f"{F + 12:x} <f+0xc>"), (F + 8, "nop", ""), (F + 10, "ldr", "r3, [pc, #12]"),
           (F + 12, "blx", "r3"), (F + 14, "pop", "{r4, pc}")]
    b = one("_ZN1f", lit, {LA: ("la", [(LA, "bx", "lr")]), LB: ("lb", [(LB, "bx", "lr")])},
            words={F + 20: LA | 1, F + 24: LB | 1})
    check("literals on two paths: both", [r[3] for r in b.resolved if r[0] == F], [[LA, LB]])
    two = [(F, "push", "{r4, lr}"), (F + 2, "ldr", "r1, [r0, #4]"), (F + 4, "beq", f"{F + 10:x} <f+0xa>"),
           (F + 6, "ldr", "r2, [r1, #16]"), (F + 8, "b", f"{F + 12:x} <f+0xc>"), (F + 10, "ldr", "r2, [r1, #12]"),
           (F + 12, "blx", "r2"), (F + 14, "pop", "{r4, pc}")]
    b = one("_ZN1f", two, METHODS, traits={F: {"T"}}, vtables=[VT_T])
    check("vtable slots on two paths: both", [r[3] for r in b.resolved if r[0] == F], [[M1, M2]])


def control_through(check, raises):
    """Non-blocking 3: --through below a recursive function adds its recursion (a0cf718: 36)."""
    RC, LF = 0x2C00, 0x2D00
    extra = {RC: ("rec", [(RC, "push", "{r4, r5, r6, r7, lr}"), (RC + 2, "bl", f"{RC:x} <rec>"),
                          (RC + 6, "bl", f"{LF:x} <lf>"), (RC + 10, "pop", "{r4, r5, r6, r7, pc}")]),
             LF: ("lf", [(LF, "push", "{r7, lr}"), (LF + 2, "pop", "{r7, pc}")])}
    b = one("root", [(ROOT, "push", "{r7, lr}"), (ROOT + 2, "bl", f"{RC:x} <rec>"), (ROOT + 6, "pop", "{r7, pc}")], extra,
            assume={"roots": ["root"], "recursion": {"rec": 5}, "stacks": {"psp": {"size": 200, "roots": ["root"], "interrupt": 0}}})
    r = b.run(through=["lf"])
    check("recursion: root bound", r["roots"]["root"]["depth"], 8 + 28 + 4 * 20)
    check("through below a recursion", r["through"]["lf"]["locked_path"], 8 + 28 + 4 * 20)


def control_provenance(check, raises):
    """R46c finding 1: a call through slot 12 of the vtable that T's supertrait pointer +20
    holds (S), in a function that refers only to T. The tool follows the values that it can
    compute (an offset shifted into place, a move through r12, a store and load through a stack
    alias) to S's method, and stops on each value that it cannot follow: a spill in a function
    whose depth differs between paths, an offset that it does not know, a call's result, a chain
    longer than eight steps (f978625 took T's vtable, m1 alone, for each)."""
    vts = [{**VT_T, "subs": {20: VT_S}}, VT_S]

    def run(body):
        ins = [(F, "push", "{r4, r5, r6, r7, lr}")]
        for mn, ops in body + [("ldr", "r2, [r1, #12]"), ("blx", "r2"), ("pop", "{r4, r5, r6, r7, pc}")]:
            ins.append((ins[-1][0] + (4 if ins[-1][1] == "bl" else 2), mn, ops))
        b = one("_ZN1f", ins, METHODS, traits={F: {"T"}}, vtables=vts)
        return [r[3] for r in b.resolved if r[0] == F], [int(u[1], 16) - F for u in b.unresolved]
    up = [("ldr", "r1, [r0, #4]"), ("ldr", "r1, [r1, #20]")]
    check("offset shifted into place", run([("ldr", "r1, [r0, #4]"), ("movs", "r3, #5"), ("lsls", "r3, r3, #2"),
                                            ("ldr", "r1, [r1, r3]")]), ([[M1, SM]], []))
    check("move through r12", run(up + [("mov", "ip, r1"), ("mov", "r1, ip")]), ([[M1, SM]], []))
    check("store and load through a stack alias", run(up + [("add", "r4, sp, #4"), ("str", "r1, [r4, #0]"),
                                                            ("movs", "r1, #0"), ("ldr", "r1, [r4, #0]")]), ([[M1, SM]], []))
    check("spill in a function of inexact depth", run(up + [("str", "r1, [sp, #4]"), ("cmp", "r0, #0"),
                                                            ("beq", f"{F + 14:x} <f+0xe>"), ("sub", "sp, #8"),
                                                            ("ldr", "r1, [sp, #4]")]), ([], [18]))
    check("offset not known", run([("ldr", "r1, [r0, #4]"), ("ldr", "r1, [r1, r3]")]), ([], [8]))
    check("a call's result", run([("ldr", "r1, [r0, #4]"), ("bl", f"{C20:x} <c20>")]), ([], [10]))
    check("chain longer than eight steps", run(up + [("mov", "r2, r1"), ("mov", "r1, r2")] * 5), ([], [28]))


def control_sp_register(check, raises):
    """R46c finding 2: sp adjusted by a register that objdump writes as ip, sl or fp (r12, r10,
    r11), or under raw names: the tool takes the register's known value or stops; any other write
    of sp, and register names of another convention, stop it (f978625 ignored all of them: frame
    8 instead of 1,032, and no error)."""
    lit = W + 0x40

    def grow(mov, add):
        return one("w", [(W, "push", "{r7, lr}"), (W + 2, "add", "r7, sp, #0"),
                         (W + 4, "ldr", f"r3, [pc, #{lit - ((W + 8) & ~3)}]"), (W + 6, "mov", mov), (W + 8, "add", add),
                         (W + 10, "bl", f"{C20:x} <c20>"), (W + 14, "mov", "sp, r7"), (W + 16, "pop", "{r7, pc}")],
                   words={lit: (-1024) & 0xFFFFFFFF})
    b = grow("ip, r3", "sp, ip")
    check("add sp, ip: frame", b.frames[W], 1032)
    check("add sp, ip: the call at 1,032", (1032, C20, W + 10) in b.calls[W], True)
    check("raw names: frame", grow("r12, r3", "r13, r12").frames[W], 1032)
    for mn, ops in (("add", "sp, ip"), ("add", "sp, sl"), ("sub", "sp, fp")):
        raises(f"{mn} {ops} of a value not known", lambda: one("w", [
            (W, "push", "{r7, lr}"), (W + 2, "mov", "ip, r0"), (W + 4, mn, ops), (W + 6, "pop", "{r7, pc}")]),
            "register value unknown")
    raises("a write of sp of another form", lambda: one("w", [
        (W, "push", "{r7, lr}"), (W + 2, "add", "sp, r1, r2"), (W + 4, "pop", "{r7, pc}")]), "does not model")
    raises("register names of another convention", lambda: one("w", [
        (W, "push", "{r7, lr}"), (W + 2, "add", "sp, v1"), (W + 4, "pop", "{r7, pc}")]), "another convention")


def control_prefix(check, raises):
    """R46c finding 3: a trait whose methods lie at the start of a vtable is the supertrait laid
    there only if no method of the vtable's own trait comes before them. T's vtable [drop, size,
    align, <X as T>::m0, <X as U>::m0] holds U's method outside a vtable of U: a gap (f978625
    made it a view of U); [.., <X as U>::m0, <X as T>::m0] is U laid at the start."""
    TM, UM = 0x2900, 0x2A00
    names = {TM: {"<X as T>::m0"}, UM: {"<X as U>::m0"}}

    def views(first, second):
        mem = {0x9000: 0, 0x9004: 4, 0x9008: 4, 0x900C: first | 1, 0x9010: second | 1}
        return expand_vtables([{"addr": 0x9000, "type": "X", "trait": "T", "n": 5, "supers": []}], mem.get,
                              lambda a: names.get(a, set()), lambda a: [a])
    v = views(TM, UM)
    check("a method of T before U's: no view of U", [x["trait"] for x in v], ["T"])
    check("a method of T before U's: a gap of U", v[0]["gaps"], {"U": [4]})
    check("U's method first: U laid at the start", [(x["trait"], x["words"]) for x in views(UM, TM)],
          [("T", [UM | 1, TM | 1]), ("U", [UM | 1])])


def control_spill_kill(check, raises):
    """R46c finding 4: a function pointer stored to [sp, #4] and loaded back for a call. A call
    given the word's address, a store through a pointer after that address escaped, a store at an
    offset that the tool does not know from a stack address, or a byte store into the word may
    change it: the call is unresolved (f978625 took the stored literal). A call given only a
    higher address leaves the word as it was."""
    SMALL, lit = 0x2E00, F + 0x40

    def run(mid):
        ins = [(F, "push", "{r4, r5, r6, r7, lr}"), (F + 2, "sub", "sp, #8"),
               (F + 4, "ldr", f"r3, [pc, #{lit - ((F + 8) & ~3)}]"), (F + 6, "str", "r3, [sp, #4]")]
        for mn, ops in mid + [("ldr", "r3, [sp, #4]"), ("blx", "r3"), ("add", "sp, #8"), ("pop", "{r4, r5, r6, r7, pc}")]:
            ins.append((ins[-1][0] + (4 if ins[-1][1] == "bl" else 2), mn, ops))
        b = one("_ZN1f", ins, {SMALL: ("small", [(SMALL, "bx", "lr")])}, words={lit: SMALL | 1})
        return [r[3] for r in b.resolved if r[0] == F], len(b.unresolved)
    check("nothing between: the stored literal", run([]), ([[SMALL]], 0))
    check("a call given the word's address", run([("add", "r0, sp, #4"), ("bl", f"{C20:x} <c20>")]), ([], 1))
    check("a call given a higher address", run([("add", "r0, sp, #8"), ("bl", f"{C20:x} <c20>")]), ([[SMALL]], 0))
    check("a store through a pointer after the address escaped", run([("add", "r0, sp, #4"), ("str", "r0, [r5, #0]"),
                                                                      ("str", "r2, [r6, #0]")]), ([], 1))
    check("a store at an offset not known from a stack address", run([("add", "r4, sp, #0"), ("str", "r1, [r4, r2]")]),
          ([], 1))
    check("a byte store into the word", run([("strb", "r1, [sp, #5]")]), ([], 1))


def control_lost_base(check, raises):
    """c6197e65 finding 2: the base of a load that may read a supertrait pointer comes from an
    origin that the tool cannot follow: a spill in a function of inexact depth, a chain of more
    than eight moves, a spill that a byte store changes, a load at an offset that it does not
    know. The base may be T's vtable plus 20 (adds r1, r1, #20, as LLVM adds an offset above
    124), so the load at +0 may read S's vtable: the call is unresolved (a4c865f took T's vtable,
    m1 alone, for each). A constant before a vtable, read at an offset into it, reaches S's vtable
    through the pointer (a4c865f dropped it). A base that the tool follows, and a call's result,
    whose word at +4 is no supertrait pointer, resolve."""
    vts = [{**VT_T, "subs": {20: VT_S}}, VT_S]
    lit = F + 0x40

    def run(body):
        ins = [(F, "push", "{r4, r5, r6, r7, lr}")]
        for mn, ops in body + [("ldr", "r2, [r1, #12]"), ("blx", "r2"), ("pop", "{r4, r5, r6, r7, pc}")]:
            ins.append((ins[-1][0] + (4 if ins[-1][1] == "bl" else 2), mn, ops))
        b = one("_ZN1f", ins, METHODS, traits={F: {"T"}}, vtables=vts, words={lit: VT_T["addr"] - 4})
        return [r[3] for r in b.resolved if r[0] == F], len(b.unresolved)
    pre = [("ldr", "r1, [r0, #4]"), ("adds", "r1, r1, #20")]
    check("a base that the tool follows", run(pre + [("ldr", "r1, [r1, #0]")]), ([[M1, SM]], 0))
    check("a call's result", run([("bl", f"{C20:x} <c20>"), ("ldr", "r1, [r0, #4]")]), ([[M1]], 0))
    check("spill in a function of inexact depth", run(pre + [("str", "r1, [sp, #4]"), ("cmp", "r0, #0"),
                                                            ("beq", f"{F + 14:x} <f+0xe>"), ("sub", "sp, #8"),
                                                            ("ldr", "r1, [sp, #4]"), ("ldr", "r1, [r1, #0]")]), ([], 1))
    check("chain longer than eight steps", run(pre + [("mov", "r2, r1"), ("mov", "r1, r2")] * 5 + [("ldr", "r1, [r1, #0]")]),
          ([], 1))
    check("spill changed by a byte store", run(pre + [("str", "r1, [sp, #4]"), ("strb", "r7, [sp, #5]"),
                                                      ("ldr", "r1, [sp, #4]"), ("ldr", "r1, [r1, #0]")]), ([], 1))
    check("load at an offset not known", run([("ldr", "r1, [r4, r5]"), ("ldr", "r1, [r1, #0]")]), ([], 1))
    check("constant before a vtable", run([("ldr", f"r1, [pc, #{lit - ((F + 6) & ~3)}]"), ("ldr", "r1, [r1, #24]")]),
          ([[M1, SM]], 0))


def control_escape(check, raises):
    """c6197e65 finding 3: S's vtable, loaded from T's supertrait pointer +20, waits in [sp, #8],
    whose address then leaves the function: in a stack argument of a call to a function that reads
    it (arg0 returns [sp, #0]; c20 reads none, no_stack_args), or stored through a pointer before a
    call or before a load through that pointer. The call's result, or the word loaded, may be that
    address, so the vtable loaded through it is a word that the tool cannot name: the call is
    unresolved (a4c865f took T's vtable, m1 alone, for each). A call's result when no address
    left, and a vtable loaded through the pointer before the store, resolve."""
    vts = [{**VT_T, "subs": {20: VT_S}}, VT_S]
    A0 = 0x2340

    def run(body):
        ins = [(F, "push", "{r4, r5, r6, r7, lr}"), (F + 2, "sub", "sp, #16")]
        for mn, ops in body + [("ldr", "r2, [r1, #12]"), ("blx", "r2"), ("add", "sp, #16"), ("pop", "{r4, r5, r6, r7, pc}")]:
            ins.append((ins[-1][0] + (4 if ins[-1][1] == "bl" else 2), mn, ops))
        b = one("_ZN1f", ins, {**METHODS, A0: ("arg0", [(A0, "ldr", "r0, [sp, #0]"), (A0 + 2, "bx", "lr")])},
                traits={F: {"T"}}, vtables=vts)
        return [r[3] for r in b.resolved if r[0] == F], len(b.unresolved)
    spill = [("ldr", "r1, [r0, #4]"), ("ldr", "r1, [r1, #20]"), ("str", "r1, [sp, #8]"), ("add", "r4, sp, #8")]
    call = ("bl", f"{C20:x} <c20>")
    check("no address left: the call's result", run(spill + [call, ("ldr", "r1, [r0, #4]")]), ([[M1]], 0))
    check("a load through the pointer before the store", run(spill + [("ldr", "r1, [r3, #4]"), ("str", "r4, [r3, #0]")]),
          ([[M1]], 0))
    check("in a stack argument of a call", run(spill + [("str", "r4, [sp, #0]"), ("bl", f"{A0:x} <arg0>"),
                                                        ("ldr", "r1, [r0, #0]")]), ([], 1))
    check("stored through a pointer, then a call", run(spill + [("str", "r4, [r3, #0]"), call, ("ldr", "r1, [r0, #0]")]),
          ([], 1))
    check("stored through a pointer, then loaded back", run(spill + [("str", "r4, [r3, #0]"), ("ldr", "r6, [r3, #0]"),
                                                                      ("ldr", "r1, [r6, #0]")]), ([], 1))


def control_negative_offset(check, raises):
    """c6197e65 finding 4: r4 holds sp+8 plus an offset that the tool does not know (r7, taken as
    non-negative), so it may hold a stack address but none exactly on any path, and r5 holds -4:
    a store through r4 + r5, or through r4 after adds r4, r4, r5, may write [sp, #4], where a
    function pointer waits for its call: the call is unresolved (a4c865f kept the floor sp+8 and
    took the stored literal). With r5 = 4 the stores reach sp+12 and above only. A byte store
    through r4 - 1 changes the word [sp, #4] that holds the byte. A load through
    r4 + r5 may read [sp, #4] holding the address sp+0: stored through a pointer, the address
    leaves, and a later store through a pointer may change [sp, #0] (a4c865f took its literal)."""
    SMALL, lit = 0x2E00, F + 0x60

    def run(mid, c=-4, setup=(("str", "r3, [sp, #4]"),), word="r3, [sp, #4]"):
        ins = [(F, "push", "{r4, r5, r6, r7, lr}"), (F + 2, "sub", "sp, #16"),
               (F + 4, "ldr", f"r3, [pc, #{lit - ((F + 8) & ~3)}]")]
        body = list(setup) + [("add", "r4, sp, #8"), ("adds", "r4, r4, r7"), ("movs", f"r5, #{abs(c)}"),
                              ("negs", "r5, r5") if c < 0 else ("nop", "")]
        for mn, ops in body + mid + [("ldr", word), ("blx", "r3"), ("add", "sp, #16"), ("pop", "{r4, r5, r6, r7, pc}")]:
            ins.append((ins[-1][0] + (4 if ins[-1][1] == "bl" else 2), mn, ops))
        b = one("_ZN1f", ins, {SMALL: ("small", [(SMALL, "bx", "lr")])}, words={lit: SMALL | 1})
        return [r[3] for r in b.resolved if r[0] == F], len(b.unresolved)
    check("r5 = 4: the stores reach sp+12 and above", run([("str", "r6, [r4, r5]"), ("adds", "r4, r4, r5"),
                                                           ("str", "r6, [r4, #0]")], c=4), ([[SMALL]], 0))
    check("store through r4 + r5", run([("str", "r6, [r4, r5]")]), ([], 1))
    check("store after adds r4, r4, r5", run([("adds", "r4, r4, r5"), ("str", "r6, [r4, #0]")]), ([], 1))
    check("byte store one below the floor", run([("subs", "r4, #1"), ("strb", "r6, [r4, #0]")], c=4), ([], 1))
    held = (("str", "r3, [sp, #0]"), ("mov", "r6, sp"), ("str", "r6, [sp, #4]"))
    # [sp, #4] is cleared before the call: an address in a word at the call is a stack argument
    leave = [("ldr", "r6, [r4, r5]"), ("str", "r6, [r1, #0]"), ("str", "r2, [r1, #4]"), ("str", "r2, [sp, #4]")]
    check("r5 = 4: a load above the address", run(leave, c=4, setup=held, word="r3, [sp, #0]"), ([[SMALL]], 0))
    check("load through r4 + r5 of an address that leaves", run(leave, setup=held, word="r3, [sp, #0]"), ([], 1))


def control_writeback(check, raises):
    """R46e delta: ldmia rB!, {...} (or stmia) leaves rB plus 4 for each register, so the base of
    a load is followed through it. An object's vtable word after a writeback and subs #8, a vtable
    walked by ldmia to its supertrait pointer (+8, then +12: S's vtable), and an object's word
    after stmia and subs #4 resolve (cd624f7 took the writeback for a load at an offset that it
    does not know, or a value that it computes: unresolved, as T has a supertrait pointer)."""
    vts = [{**VT_T, "subs": {20: VT_S}}, VT_S]

    def run(body):
        ins = [(F, "push", "{r4, r5, r6, r7, lr}")]
        for mn, ops in body + [("ldr", "r2, [r1, #12]"), ("blx", "r2"), ("pop", "{r4, r5, r6, r7, pc}")]:
            ins.append((ins[-1][0] + (4 if ins[-1][1] == "bl" else 2), mn, ops))
        b = one("_ZN1f", ins, METHODS, traits={F: {"T"}}, vtables=vts)
        return [r[3] for r in b.resolved if r[0] == F], len(b.unresolved)
    check("an object's vtable word after a writeback and subs #8",
          run([("mov", "r5, r0"), ("ldmia", "r5!, {r0, r1}"), ("subs", "r5, #8"), ("ldmia", "r5!, {r0, r1}")]),
          ([[M1]], 0))
    check("a vtable walked by ldmia to its supertrait pointer",
          run([("ldr", "r5, [r0, #4]"), ("ldmia", "r5!, {r2, r3}"), ("ldr", "r1, [r5, #12]")]), ([[M1, SM]], 0))
    check("an object's word after stmia and subs #4",
          run([("mov", "r5, r0"), ("stmia", "r5!, {r2}"), ("subs", "r5, #4"), ("ldr", "r1, [r5, #4]")]), ([[M1]], 0))


def control_writeback_count(check, raises):
    """R46e delta: in a loop the tool cannot see how many times ldmia r5! has run, so r5 may be
    the base plus any multiple of 8: the chain back through the writeback grows past eight steps,
    the base is lost, and the call stays unresolved (T has a supertrait pointer)."""
    vts = [{**VT_T, "subs": {20: VT_S}}, VT_S]
    ins = [(F, "push", "{r4, r5, r6, r7, lr}"), (F + 2, "mov", "r5, r0"), (F + 4, "ldmia", "r5!, {r0, r1}"),
           (F + 6, "cmp", "r0, #0"), (F + 8, "bne", f"{F + 4:x} <f+0x4>"), (F + 10, "ldr", "r2, [r1, #12]"),
           (F + 12, "blx", "r2"), (F + 14, "pop", "{r4, r5, r6, r7, pc}")]
    b = one("_ZN1f", ins, METHODS, traits={F: {"T"}}, vtables=vts)
    check("a writeback in a loop", ([r[3] for r in b.resolved if r[0] == F], len(b.unresolved)), ([], 1))


Q, Q2 = 0x2300, 0x2380


def quiet_run(callee, more=None, words=None, stale_r1=False, dwarf_args=None):
    """f gives a helper the address sp+8 (read via r1), so every word at or above it may hold an
    address that the helper stored there; f then calls q with r0 = its own argument and r1 = 0 (or
    sp+8 when stale_r1), and calls through the vtable at +4 of q's result."""
    vts = [{**VT_T, "subs": {20: VT_S}}, VT_S]
    R = 0x2080
    r1_reader = [(R, "push", "{r4, r5, r6, r7, lr}"), (R + 2, "str", "r1, [r4, #0]"), (R + 4, "pop", "{r4, r5, r6, r7, pc}")]
    set_r1 = ("add", "r1, sp, #8") if stale_r1 else ("movs", "r1, #0")
    body = [("push", "{r4, r5, r6, r7, lr}"), ("sub", "sp, #16"), ("mov", "r6, r0"), ("add", "r1, sp, #8"),
            ("bl", f"{R:x} <r1leaf>"), set_r1, ("mov", "r0, r6"), ("bl", f"{Q:x} <q>"),
            ("ldr", "r1, [r0, #4]"), ("ldr", "r2, [r1, #12]"), ("blx", "r2"), ("add", "sp, #16"),
            ("pop", "{r4, r5, r6, r7, pc}")]
    ins = []
    for mn, ops in body:
        ins.append((ins[-1][0] + (4 if ins[-1][1] == "bl" else 2) if ins else F, mn, ops))
    extra = {**METHODS, R: ("r1leaf", r1_reader), Q: ("_ZN1q", callee), **(more or {})}  # a Rust name: its register calls resolve by value
    b = one("_ZN1f", ins, extra, traits={F: {"T"}}, vtables=vts, words=words, dwarf_args=dwarf_args)
    return [r[3] for r in b.resolved if r[0] == F], len(b.unresolved)


def control_quiet_callee(check, raises):
    """R46e delta: q loads a field of its argument and returns; it reads no stack argument, so the
    bl gives it r0-r3 only, which hold no stack address, and the vtable that f loads through q's
    result resolves (cd624f7 gave q the words at or above sp+8, so q's result was an address that
    f may have received, and the vtable loaded through it a word that the tool cannot name)."""
    check("q reads no stack argument", quiet_run([(Q, "ldr", "r0, [r0, #0]"), (Q + 2, "bx", "lr")]), ([[M1]], 0))


def control_reading_callee(check, raises):
    """R46e delta: a callee that may read a stack argument is still given every word at or above
    the stack pointer, so q's result may be the address that c20 received and the call through it
    stays unresolved: q reads [sp, #0] at its entry, tail-calls a function that does (by a branch,
    through a register, or by a bl before it has a frame), lets an address of its own frame leave,
    returns the address of its stack arguments or an address of its stack at an offset that the
    tool does not know (or passes one to its tail call), reads through a stack address at an offset that
    the tool does not know (an addition or a register offset), pops a word that it did not push,
    or reads [sp, #4] at a depth that differs between paths (0 on one)."""
    reads = [(Q2, "ldr", "r0, [sp, #0]"), (Q2 + 2, "bx", "lr")]
    check("q reads its stack argument", quiet_run([(Q, "ldr", "r0, [sp, #0]"), (Q + 2, "bx", "lr")]), ([], 1))
    check("q tail-calls a function that reads one", quiet_run([(Q, "b", f"{Q2:x} <q2>")], {Q2: ("q2", reads)}),
          ([], 1))
    check("q lets an address of its frame leave", quiet_run([(Q, "push", "{r7, lr}"), (Q + 2, "mov", "r0, sp"),
                                                            (Q + 4, "bl", f"{C20:x} <c20>"),
                                                            (Q + 8, "pop", "{r7, pc}")]), ([], 1))
    check("q returns the address of its stack arguments", quiet_run([(Q, "mov", "r0, sp"), (Q + 2, "bx", "lr")]),
          ([], 1))
    check("q reads through a stack address at an offset not known",
          quiet_run([(Q, "push", "{r7, lr}"), (Q + 2, "mov", "r1, sp"), (Q + 4, "adds", "r1, r1, r0"),
                     (Q + 6, "ldr", "r0, [r1, #0]"), (Q + 8, "pop", "{r7, pc}")]), ([], 1))
    check("q reads at a register offset not known", quiet_run([(Q, "push", "{r7, lr}"), (Q + 2, "mov", "r1, sp"),
                                                                (Q + 4, "ldr", "r0, [r1, r0]"),
                                                                (Q + 6, "pop", "{r7, pc}")]), ([], 1))
    check("q pops its stack argument", quiet_run([(Q, "pop", "{r0}"), (Q + 2, "sub", "sp, #4"), (Q + 4, "bx", "lr")]),
          ([], 1))
    framed = [(Q, "push", "{r7, lr}"), (Q + 2, "sub", "sp, #8"), (Q + 4, "mov", "r1, sp"),
              (Q + 6, "adds", "r1, r1, r0"), (Q + 8, "mov", "r0, r1"), (Q + 10, "add", "sp, #8")]
    check("q returns an address of its stack at an offset not known",
          quiet_run(framed + [(Q + 12, "pop", "{r7, pc}")]), ([], 1))
    check("q passes one to its tail call",
          quiet_run(framed + [(Q + 12, "pop", "{r7}"), (Q + 14, "pop", "{r2}"), (Q + 16, "mov", "lr, r2"),
                              (Q + 18, "b", f"{Q2:x} <q2>")], {Q2: ("q2", [(Q2, "bx", "lr")])}), ([], 1))
    check("q's depth differs between paths", quiet_run([(Q, "cmp", "r0, #0"), (Q + 2, "beq", f"{Q + 6:x} <q+0x6>"),
                                                         (Q + 4, "sub", "sp, #8"), (Q + 6, "ldr", "r0, [sp, #4]"),
                                                         (Q + 8, "bx", "lr")]), ([], 1))
    check("q tail-calls through a register", quiet_run([(Q, "ldr", "r3, [pc, #4]"), (Q + 2, "bx", "r3")],
                                                       {Q2: ("q2", reads)}, words={Q + 8: Q2 | 1}), ([], 1))
    check("q calls a function that reads one before it has a frame",
          quiet_run([(Q, "bl", f"{Q2:x} <q2>"), (Q + 4, "bx", "lr")], {Q2: ("q2", reads)}), ([], 1))


def control_entry_reads(check, raises):
    """Fix B: a direct callee is given a stack address only in the r0-r3 that its machine code or
    DWARF cross-check can read before writing. Stale stack address sp+8 in r1 is not given when q
    never reads r1, or writes r1 on every path before reading it (fails on 91d052b, passes now)."""
    check("q never reads stale stack address in r1",
          quiet_run([(Q, "ldr", "r0, [r0, #0]"), (Q + 2, "bx", "lr")], stale_r1=True), ([[M1]], 0))
    check("q overwrites r1 on every path before reading r1",
          quiet_run([(Q, "movs", "r1, #0"), (Q + 2, "adds", "r1, #1"), (Q + 4, "ldr", "r0, [r0, r1]"),
                     (Q + 6, "bx", "lr")], stale_r1=True), ([[M1]], 0))
    check("q agrees with DWARF r0 only",
          quiet_run([(Q, "ldr", "r0, [r0, #0]"), (Q + 2, "bx", "lr")],
                    stale_r1=True, dwarf_args={Q: ({"r0"}, False)}), ([[M1]], 0))


def control_entry_reads_fail_closed(check, raises):
    """Fix B: direct callees that may read r1 on some path, write it only on one path before a
    read, call a callee/tail reading r1, make an indirect call before writing r1, execute an
    unmodelled instruction, have inexact flow, trigger variadic fallback, push r1 without a
    matching pop, or store r1 still receive r1 -> unresolved."""
    reads_r1 = [(Q2, "ldr", "r0, [r1, #0]"), (Q2 + 2, "bx", "lr")]
    leaf_q2 = [(Q2, "movs", "r0, #0"), (Q2 + 2, "bx", "lr")]
    check("r1 read on one path only",
          quiet_run([(Q, "cmp", "r2, #0"), (Q + 2, "beq", f"{Q + 6:x} <q+0x6>"),
                     (Q + 4, "ldr", "r0, [r1, #0]"), (Q + 6, "bx", "lr")], stale_r1=True), ([], 1))
    check("r1 written on one path only before read after join",
          quiet_run([(Q, "push", "{r4, lr}"), (Q + 2, "cmp", "r2, #0"), (Q + 4, "beq", f"{Q + 8:x} <q+0x8>"),
                     (Q + 6, "movs", "r1, #0"), (Q + 8, "ldr", "r0, [r1, #0]"),
                     (Q + 10, "pop", "{r4, pc}")], stale_r1=True), ([], 1))
    check("callee reads r1 before r1 is written",
          quiet_run([(Q, "push", "{r4, lr}"), (Q + 2, "bl", f"{Q2:x} <q2>"), (Q + 6, "pop", "{r4, pc}")],
                    {Q2: ("q2", reads_r1)}, stale_r1=True), ([], 1))
    check("indirect call before r1 is written",
          quiet_run([(Q, "push", "{r4, lr}"), (Q + 2, "ldr", "r2, [pc, #8]"), (Q + 4, "blx", "r2"),
                     (Q + 6, "movs", "r1, #0"), (Q + 8, "pop", "{r4, pc}")],
                    {Q2: ("q2", leaf_q2)}, words={Q + 12: Q2 | 1}, stale_r1=True), ([], 1))
    check("tail call to a reader of r1",
          quiet_run([(Q, "b", f"{Q2:x} <q2>")], {Q2: ("q2", reads_r1)}, stale_r1=True), ([], 1))
    check("unmodelled instruction gives all four",
          quiet_run([(Q, "svc", "#0"), (Q + 2, "bx", "lr")], stale_r1=True), ([], 1))
    check("inexact flow gives all four",
          quiet_run([(Q, "cmp", "r2, #0"), (Q + 2, "beq", f"{Q + 6:x} <q+0x6>"), (Q + 4, "sub", "sp, #4"),
                     (Q + 6, "movs", "r1, #0"), (Q + 8, "bx", "lr")], stale_r1=True), ([], 1))
    check("variadic entry gives all four",
          quiet_run([(Q, "ldr", "r0, [r0, #0]"), (Q + 2, "bx", "lr")],
                    stale_r1=True, dwarf_args={Q: ({"r0"}, True)}), ([], 1))
    check("push without restoring pop counts as read",
          quiet_run([(Q, "push", "{r1, r4, lr}"), (Q + 2, "ldr", "r0, [r0, #0]"),
                     (Q + 4, "pop", "{r2, r4, pc}")], stale_r1=True), ([], 1))
    check("str source counts as read",
          quiet_run([(Q, "push", "{r4, lr}"), (Q + 2, "sub", "sp, #8"), (Q + 4, "str", "r1, [sp, #0]"),
                     (Q + 6, "ldr", "r0, [r0, #0]"), (Q + 8, "add", "sp, #8"),
                     (Q + 10, "pop", "{r4, pc}")], stale_r1=True), ([], 1))


def control_r46f_soundness(check, raises):
    """R46f verdict findings 1-3 at 12fa6a8: a pass-through return register (r0 or r1) that a
    callee does not must-write at every return keeps its caller stack address across bl (not
    clobbered in step); branches/calls into another function past its start and intra-function bl
    fail closed to all four (all seven failing inputs fail on 12fa6a8)."""
    vts = [{**VT_T, "subs": {20: VT_S}}, VT_S]

    def pass_through(callee, ret="r0", dwarf_args=None):
        body = [("push", "{r4, r5, r6, r7, lr}"), ("sub", "sp, #16"),
                ("ldr", "r1, [r0, #4]"), ("ldr", "r1, [r1, #20]"), ("str", "r1, [sp, #8]"),
                ("add", f"{ret}, sp, #8"), ("bl", f"{Q:x} <q>"),
                ("ldr", f"r1, [{ret}, #0]"), ("ldr", "r2, [r1, #12]"), ("blx", "r2"),
                ("add", "sp, #16"), ("pop", "{r4, r5, r6, r7, pc}")]
        ins = []
        for mn, ops in body:
            ins.append((ins[-1][0] + (4 if ins[-1][1] == "bl" else 2) if ins else F, mn, ops))
        b = one("_ZN1f", ins, {**METHODS, Q: ("_ZN1q", callee)}, traits={F: {"T"}}, vtables=vts, dwarf_args=dwarf_args)
        return [r[3] for r in b.resolved if r[0] == F], len(b.unresolved)

    check("BUG-1a: pass-through r0 without DWARF", pass_through([(Q, "bx", "lr")]), ([], 1))
    check("BUG-1b: pass-through r0 with DWARF r0", pass_through([(Q, "bx", "lr")], dwarf_args={Q: ({"r0"}, False)}), ([], 1))
    check("BUG-1c: pass-through r1 with DWARF r0 r1",
          pass_through([(Q, "movs", "r0, #0"), (Q + 2, "bx", "lr")], ret="r1", dwarf_args={Q: ({"r0", "r1"}, False)}),
          ([], 1))
    check("BUG-1d: pass-through r0 across push/pop with DWARF r0",
          pass_through([(Q, "push", "{r4, lr}"), (Q + 2, "nop", ""), (Q + 4, "pop", "{r4, pc}")],
                       dwarf_args={Q: ({"r0"}, False)}), ([], 1))
    check("BUG-1e: pass-through r0 unwritten on one path",
          pass_through([(Q, "cmp", "r2, #0"), (Q + 2, "beq", f"{Q + 6:x} <q+0x6>"),
                        (Q + 4, "movs", "r0, #0"), (Q + 6, "bx", "lr")]), ([], 1))
    check("BUG-2a: mid-function external branch fails closed",
          quiet_run([(Q, "b", f"{Q2 + 2:x} <q2+0x2>")],
                    {Q2: ("q2", [(Q2, "movs", "r1, #0"), (Q2 + 2, "ldr", "r0, [r1, #0]"), (Q2 + 4, "bx", "lr")])},
                    stale_r1=True), ([], 1))
    check("BUG-3b: intra-function bl fails closed",
          quiet_run([(Q, "push", "{r4, lr}"), (Q + 2, "bl", f"{Q + 8:x} <q+0x8>"), (Q + 6, "pop", "{r4, pc}"),
                     (Q + 8, "ldr", "r0, [r1, #0]"), (Q + 10, "bx", "lr")], stale_r1=True), ([], 1))


def control_dwarf_diagnosis(check, raises):
    """T13a-LIVE2 R1: DWARF formal parameters are a diagnosis only; entry reads come from the
    machine code alone. Mismatches name both code_only and dwarf_only registers, without widening
    or narrowing the given set (fails on 12fa6a8)."""
    vts = [{**VT_T, "subs": {20: VT_S}}, VT_S]
    R = 0x2080
    r1_reader = [(R, "push", "{r4, r5, r6, r7, lr}"), (R + 2, "str", "r1, [r4, #0]"), (R + 4, "pop", "{r4, r5, r6, r7, pc}")]
    body = [("push", "{r4, r5, r6, r7, lr}"), ("sub", "sp, #16"), ("mov", "r6, r0"), ("add", "r1, sp, #8"),
            ("bl", f"{R:x} <r1leaf>"), ("add", "r1, sp, #8"), ("mov", "r0, r6"), ("bl", f"{Q:x} <q>"),
            ("ldr", "r1, [r0, #4]"), ("ldr", "r2, [r1, #12]"), ("blx", "r2"), ("add", "sp, #16"),
            ("pop", "{r4, r5, r6, r7, pc}")]
    ins = []
    for mn, ops in body:
        ins.append((ins[-1][0] + (4 if ins[-1][1] == "bl" else 2) if ins else F, mn, ops))
    extra = {**METHODS, R: ("r1leaf", r1_reader), Q: ("_ZN1q", [(Q, "mov", "r0, r2"), (Q + 2, "bx", "lr")])}
    b = one("_ZN1f", ins, extra, traits={F: {"T"}}, vtables=vts, dwarf_args={Q: ({"r0"}, False)})
    check("DWARF mismatch does not widen given set", ([r[3] for r in b.resolved if r[0] == F], len(b.unresolved)), ([[M1]], 0))
    check("DWARF mismatch lists code_only and dwarf_only", b.run()["dwarf_mismatches"],
          [{"function": "_ZN1q", "reads": ["r2"], "dwarf": ["r0"], "code_only": ["r2"], "dwarf_only": ["r0"]}])
    check("DWARF extra parameter does not narrow or widen",
          quiet_run([(Q, "ldr", "r0, [r0, #0]"), (Q + 2, "bx", "lr")],
                    stale_r1=True, dwarf_args={Q: ({"r0", "r1"}, False)}), ([[M1]], 0))


def control_entry_save_restore(check, raises):
    """T13a-LIVE2 R2: a clean push/pop save and restore of r0-r3 preserves the register so push
    is not a read (fails on 12fa6a8), and restores caller provenance after pop/return (R46f
    agreement). Any read between push and pop before write, slot touch, pop into another
    register, frame address reaching the slot, or read after pop remains a read."""
    vts = [{**VT_T, "subs": {20: VT_S}}, VT_S]
    check("save/restore helper preserves r1",
          quiet_run([(Q, "push", "{r1}"), (Q + 2, "movs", "r1, #0"), (Q + 4, "adds", "r1, #1"),
                     (Q + 6, "pop", "{r1}"), (Q + 8, "bx", "lr")], stale_r1=True), ([[M1]], 0))
    body = [("push", "{r4, r5, r6, r7, lr}"), ("sub", "sp, #16"),
            ("ldr", "r1, [r0, #4]"), ("ldr", "r1, [r1, #20]"), ("str", "r1, [sp, #8]"),
            ("add", "r1, sp, #8"), ("bl", f"{Q:x} <q>"),
            ("ldr", "r1, [r1, #0]"), ("ldr", "r2, [r1, #12]"), ("blx", "r2"),
            ("add", "sp, #16"), ("pop", "{r4, r5, r6, r7, pc}")]
    ins = []
    for mn, ops in body:
        ins.append((ins[-1][0] + (4 if ins[-1][1] == "bl" else 2) if ins else F, mn, ops))
    pb = one("_ZN1f", ins, {**METHODS, Q: ("_ZN1q", [(Q, "push", "{r1}"), (Q + 2, "movs", "r1, #0"),
                                                      (Q + 4, "pop", "{r1}"), (Q + 6, "bx", "lr")])},
             traits={F: {"T"}}, vtables=vts)
    check("preserved register across push/pop keeps caller value at call site",
          ([r[3] for r in pb.resolved if r[0] == F], len(pb.unresolved)), ([], 1))
    check("r1 read between push and pop",
          quiet_run([(Q, "push", "{r1}"), (Q + 2, "mov", "r2, r1"), (Q + 4, "movs", "r1, #0"),
                     (Q + 6, "pop", "{r1}"), (Q + 8, "bx", "lr")], stale_r1=True), ([], 1))
    check("save slot read by another instruction",
          quiet_run([(Q, "push", "{r1}"), (Q + 2, "movs", "r1, #0"), (Q + 4, "ldr", "r2, [sp, #0]"),
                     (Q + 6, "pop", "{r1}"), (Q + 8, "bx", "lr")], stale_r1=True), ([], 1))
    check("popped into another register",
          quiet_run([(Q, "push", "{r1}"), (Q + 2, "movs", "r1, #0"),
                     (Q + 4, "pop", "{r2}"), (Q + 6, "bx", "lr")], stale_r1=True), ([], 1))
    check("frame address taken",
          quiet_run([(Q, "push", "{r1, r4, lr}"), (Q + 2, "mov", "r0, sp"), (Q + 4, "bl", f"{C20:x} <c20>"),
                     (Q + 8, "movs", "r1, #0"), (Q + 10, "pop", "{r1, r4, pc}")], stale_r1=True), ([], 1))
    check("read of r1 after the pop",
          quiet_run([(Q, "push", "{r1}"), (Q + 2, "movs", "r1, #0"), (Q + 4, "pop", "{r1}"),
                     (Q + 6, "ldr", "r0, [r1, #0]"), (Q + 8, "bx", "lr")], stale_r1=True), ([], 1))


def control_arch(check, raises):
    """c6197e65 P4: the tool reads Thumb-1 code only, so it refuses an image of another
    architecture, such as the H4's Cortex-M4 (Tag_CPU_arch 13, v7E-M), or one without Arm
    attributes (a4c865f read either as ARMv6-M code). An ARMv6-M image (v6S-M, 12) loads."""
    import struct
    import tempfile

    def elf(tags):
        attrs = bytes(tags)
        file = b"\x01" + struct.pack("<I", 5 + len(attrs)) + attrs
        sec = b"A" + struct.pack("<I", 4 + 6 + len(file)) + b"aeabi\0" + file if tags else b""
        names = b"\0.shstrtab\0.ARM.attributes\0"
        shoff = 52 + len(names) + len(sec)
        head = (b"\x7fELF\x01\x01\x01" + bytes(9) + struct.pack("<HHIIIIIHHHHHH", 2, 40, 1, 0, 0, shoff, 0x5000200,
                                                                     52, 0, 0, 40, 3, 1))
        shdrs = (bytes(40) + struct.pack("<10I", 1, 3, 0, 0, 52, len(names), 0, 0, 1, 0)
                 + struct.pack("<10I", 11, 0x70000003, 0, 0, 52 + len(names), len(sec), 0, 0, 1, 0))
        return head + names + sec + shdrs
    with tempfile.TemporaryDirectory() as d:
        dis = Path(d, "x.dis")
        dis.write_text("")
        for name, tags in (("v7e-m", [6, 13, 7, 77]), ("none", []), ("v6s-m", [6, 12, 7, 77])):
            Path(d, name).write_bytes(elf(tags))
        raises("a Cortex-M4 image", lambda: Image(Path(d, "v7e-m"), dis), "not an ARMv6-M image")
        raises("an image without Arm attributes", lambda: Image(Path(d, "none"), dis), "not an ARMv6-M image")
        check("an ARMv6-M image loads", Image(Path(d, "v6s-m"), dis).funcs, {})


def control_jump_entries(check, raises):
    """agent-3611's report (record 12a995f2): padding after an inline jump table (the nop 0x46c0)
    reads as a further entry; a [jump] entry gives the number of entries that the guard compare
    allows, and the tool takes the first N (a4c865f ignored the entry for an inline table). An
    entry larger than the table read is an error."""
    J, K = 0x2F00, 0x3000
    code = [(J, "push", "{r4, lr}"), (J + 2, "cmp", "r2, #1"), (J + 4, "bhi", f"{J + 18:x} <j+0x12>"),
            (J + 6, "add", "r2, pc"), (J + 8, "ldrb", "r2, [r2, #4]"), (J + 10, "lsls", "r2, r2, #1"),
            (J + 12, "add", "pc, r2"), (J + 18, "movs", "r0, #1"), (J + 20, "pop", "{r4, pc}")]
    pad = (K - J - 16) // 2
    mem = {J + 14 + i: e for i, e in enumerate((1, 1, pad, pad))}  # two entries, then two bytes that reach k

    def run(assume=None):
        return Bound(FakeImage({J: ("j", 0x18), K: ("k", 0x10)}, {J: code, K: [(K, "push", "{r4, r5, r6, r7, lr}"),
                     (K + 2, "pop", "{r4, r5, r6, r7, pc}")]}, {}, mem=mem), {"roots": [], **(assume or {})})
    check("without an entry: the padding is an entry", [n for _, a, n, _ in run().jumps], [4])
    b = run({"jump": {"j+0xc": {"entries": 2, "why": "test"}}})
    check("with entries = 2: the first two", ([n for _, a, n, _ in b.jumps], [c for c in b.calls[J] if c[1] == K]), ([2], []))
    raises("entries larger than the table", lambda: run({"jump": {"j+0xc": {"entries": 5}}}), "the inline table holds 4")


def run_controls(other=None):
    """The R46 controls against this tool, or against the version of bound.py at `other`: there,
    each control that fails shows the defect it was written for."""
    ns = globals()
    if other:
        spec = importlib.util.spec_from_file_location("bound_other", other)
        mod = importlib.util.module_from_spec(spec)
        spec.loader.exec_module(mod)
        ns = dict(vars(mod))
        names = {"C20", "ROOT", "W", "F", "M1", "M2", "M3", "SM", "METHODS", "VT_T", "VT_S", "CONTROLS", "Q", "Q2"}

        def assigned(node):
            ts = [e for t in node.targets for e in (t.elts if isinstance(t, ast.Tuple) else [t])]
            return any(isinstance(t, ast.Name) and t.id in names for t in ts)
        body = [n for n in ast.parse(Path(__file__).read_text()).body
                if (isinstance(n, ast.FunctionDef) and (n.name in ("one", "quiet_run") or n.name.startswith("control_")))
                or (isinstance(n, ast.Assign) and assigned(n))]
        exec(compile(ast.Module(body=body, type_ignores=[]), __file__, "exec"), ns)
    status = 0
    for name in ns["CONTROLS"]:
        failures = []

        def check(what, got, want):
            if got != want:
                failures.append(f"{what}: got {got!r}, want {want!r}")

        def raises(what, fn, text):
            try:
                fn()
            except ns["ToolError"] as e:
                if text not in str(e):
                    failures.append(f"{what}: error {e} lacks {text!r}")
                return
            failures.append(f"{what}: no error")
        try:
            ns[name](check, raises)
        except Exception as e:  # a control that the other version cannot even run
            failures.append(f"cannot run: {type(e).__name__}: {e}")
        print(f"{name}: {'FAILS' if failures else 'passes'}" + "".join(f"\n    {x}" for x in failures))
        status |= bool(failures)
    return int(status)


if __name__ == "__main__":
    try:
        if sys.argv[1:2] == ["selftest"]:
            sys.exit(selftest())
        if sys.argv[1:2] == ["controls"]:
            sys.exit(run_controls(sys.argv[2] if len(sys.argv) > 2 else None))
        sys.exit(main(sys.argv[1:]))
    except (ToolError, size.ToolError) as e:
        print(f"bound.py: {e}", file=sys.stderr)
        sys.exit(2)
    except Exception:  # a failure of the tool is never a pass or an over-size result
        import traceback
        traceback.print_exc()
        sys.exit(2)
