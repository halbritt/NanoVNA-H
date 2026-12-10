#!/usr/bin/env python3
"""Static stack bound of a linked ARMv6-M (Thumb) or ARMv7-M / ARMv7E-M (Thumb-2 + FPU) image,
from its disassembly. An image whose Arm attributes name another architecture stops the tool.

usage: bound.py IMAGE --assume FILE [--dwarf ELF] [--dis FILE] [--json OUT]
                [--without LABEL]... [--frame LABEL=BYTES]... [--through LABEL]...
       bound.py selftest
       bound.py controls [OTHER_BOUND_PY]   the review controls, against this tool or another version

Exit status: 0 when every stack in the assumption file's [stacks] is within its size;
1 when one is not; 2 when the analysis cannot finish (an unresolved register call or jump,
a stale assumption, recursion, a failure of the tool). A run with --without or --frame is a
what-if, never a bound: it prints its figures and exits 3 (2 when a call is unresolved).

Control flow. The instructions of each function form a graph: an instruction is followed by
the next one, except after an unconditional branch, a return (`bx`, `pop {.., pc}`,
`ldmia {.., pc}`, `ldr pc, [sp], #N`), a computed jump (`add/mov pc, rN`, `tbb`, `tbh`) or
a trap (`udf`, `bkpt`); a branch (`b<cond>`, `cbz`, `cbnz`) inside the function also leads to
its target, and a computed jump to each entry of its table that lies inside the function.
Thumb-2 `it[te]{0,3}` blocks split into condition-matched T and E paths (and open both T and E
continuations after any flag-setting or call slot), so conditional returns and tail-call
epilogues preserve exact stack depth on the fall-through path; a branch into the interior of
an IT block or a mismatched condition suffix stops the tool. A branch or table entry to an
address inside the function that is not an instruction stops the tool.

Frames. The stack depth at an instruction is the deepest over the paths from the function's
entry (a worklist over the graph): `push`, `stmdb sp!`, `vpush` (4 B per s-reg, 8 B per d-reg),
pre/post-indexed `str`/`ldr`/`strd`/`ldrd` with writeback on `sp`, and `add`/`sub`/`addw`/`subw`
on `sp` adjust it. `add/sub sp, rN` reads rN as a constant (literal load, `movw`/`movt`, or
immediate move, the same on every path), whatever the register and its name (r8-r12 are also
sb, sl, fp, ip); a write of sp of another form stops the tool. `mov sp, rN` takes the depth
that rN holds when rN is derived from the stack pointer on every path (`mov rN, sp` or
`add/sub rN, sp, #imm`, then register moves and constant additions: LLVM's frame pointer
epilogue); at a [switch] site (thread switch code) it keeps the depth; any other `mov sp, rN`
stops the tool. `msr` never changes a frame. An instruction that no path reaches takes the
function's deepest depth. The frame of a function is its deepest depth.

Instruction classification. Instructions without an explicit constant/address rule fall to a
sound conservative default: pure non-writing ops and FP compares (`vcmp`/`vcmpe`) leave registers
unchanged; FP arithmetic (`vabs` preserving exact floor; `vneg`, `vadd`, `vcvt*`, etc. conservative)
and all `vmov`/`vmov.f32`/`vmov.f64` forms (core/FP, FP/FP, two core <-> d or 2 s) propagate
stack-address taint normalized to `s0-s31`; 1-dest ALU/DSP/bitfield ops (including `bfc`/`bfi`
reading their destination and zero/unknown-count shifts) and 2-dest long multiplies clear every
destination register to unknown and propagate stack-address taint conservatively; any store without
an exact stack-word offset (including `vstr`, shifted stores, and exclusive stores) counts
conservatively as a stack write. Any instruction the tool cannot classify, or any unmodeled
`vmov`/memory addressing form or write of `sp` or `pc`, stops the tool (exit 2).

Calls. A call (bl) or a jump out of the function (b, b<cond>, cbz, cbnz) adds the callee's chain at the
depth of the instruction. LLVM machine-outlined fragments (`OUTLINED_FUNCTION_*`) are never treated as
AAPCS calls: each is validated as straight-line code (no internal branch, IT block, nested bl/blx,
pc-relative load, or forbidden sp change) and inlined into every caller (`bl` clobbers lr and rewrites
a trailing `b target`/`bx rN` to `bl target`/`blx rN`; `b` inlines an outlined tail/epilogue verbatim);
any outlined function violating those conditions or entered indirectly stops the tool. GCC Thumb-1
switch helpers (`__gnu_thumb1_case_{uqi,sqi,uhi,shi}`) are modeled as computed jumps over their inline
tables (preserving r0-r12, clobbering lr, and counting the helper's own frame); any other
`__gnu_thumb1_case_*` stops the tool. A `pop`/`ldmia sp!`/`ldr pc, [sp], #N` whose pc slot was
explicitly overwritten with a non-lr value (such as libgcc's Thumb-1 `__aeabi_uldivmod` divide-by-zero
tail jump) is modeled as a tail call (constant target) or unresolved tail site (unknown target).
A branch past the start of another function (libgcc's divide-by-zero paths) counts as a call of that
whole function; a branch to no function stops the tool. A computed jump through pc or `tbb`/`tbh` is a jump table, and every entry is read: an entry
inside the function is an edge of its graph, an entry elsewhere is a call at the depth of the
jump. Thumb-2 inline tables (`tbb [pc, rI]` bytes and `tbh [pc, rI, lsl #1]` halfwords at
addr + 4), LLVM's Thumb-1 inline tables (`add rM, pc; ldrb/ldrh rN, [rM, #OFF]; lsls rN, rN, #1;
add pc, rN`, or `adr rM, TABLE; [lsls rI, rI, #1;] ldrb/ldrh rN, [rM, rI]; lsls rN, rN, #1; add pc,
rN`, with no other path into them after the adr) and its inline table of addresses (`adr rT, TABLE;
...; ldr rN, [rT, rI]; mov pc, rN`) are read up to the first instruction at or after the table or
the first later constant that a pc-relative load (`ldr`, `vldr`, `add`/`addw`/`subw`/`adr`) reads.
A table of addresses elsewhere (`ldr rT, [pc, #X]; ...; ldr rN, [rT, rI]; ...; mov pc, rN`), or a
non-PC `tbb`/`tbh`, needs its number of entries from the assumption file; with an entry there, an
inline table takes its first N entries (the guard compare bounds the index, and padding after a
table can read as entries). A jump of another form is unresolved.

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
a callee given one, in r0-r3 (or FPU argument registers s0-s15/d0-d7) or in a stack argument,
stores it, or returns an address derived from it, only at or above it. A callee reads its stack
arguments through its own stack pointer: one that touches its stack only below its entry stack
pointer, at offsets that the tool knows, holds no address at or above it, lets no stack address
leave, has no unresolved computed jump and enters only such functions by its tail calls reads
none (no_stack_args), as the stack arguments of its own calls lie in its frame; a bl (or direct
constant blx) to it gives it argument registers only. Once a path stored a stack address through a pointer, a word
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
must be one whose static type is covered by the function's DWARF traits or yields a known vtable
(vt_sources): an argument or a stack argument, a local stack address (as base of a load), a
DWARF-verified static global whose walked traits lie in the function's traits (as base of a
load), a word loaded through a verified base (checking supertrait pointers at every hop), or a
constant inside a known vtable. Every other origin — a call's result, a lost/escaped origin, a
constant outside any verified vtable or global, a value computed or loaded at an offset that the
tool does not know, a load through a register that may hold a stack address, and a chain of more
than eight loads — leaves the call unresolved, both for the vtable pointer itself and for any
base pointer it is loaded through (whether the method pointer, vtable pointer, or base pointer is
spilled or kept in registers); so does a `trait` entry whose slot the tool cannot read that way
(name the targets instead). DWARF trait discovery walks every reachable field, variant, element,
pointer, qualifier, typedef, and subroutine-type signature of each function's parameters, local
variables (inlined included), and return type, stopping with ToolError on any unhandled DWARF tag.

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
  [stacks.psp] size, roots, interrupt [, interrupt_fpu] [, locked_interrupt] [, locked_interrupt_fpu]
                                bound = max(deepest chain + locked_allow, deepest interruptible
                                chain + interrupt_allow): locked_allow defaults to 0 (ARMv6-M
                                cpsid i) and models ARMv7-M BASEPRI interrupts above the kernel
                                lock when set; *_fpu selects the extended FPU allowance when the
                                root reaches FPU instructions
  [stacks.msp] size, levels, nest [, nest_fpu]
                                one root per priority level at most is active; each preemptable
                                level adds its deepest root plus `nest_fpu` (if the root reaches
                                FPU instructions and `nest_fpu` is set) or `nest` bytes of frame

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
from collections import defaultdict, deque
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parent.parent))
import size  # noqa: E402  rust/checks/size/size.py: ELF, demangler and DWARF readers

LINE = re.compile(r"^\s*([0-9a-f]+):\t(\S+)(?:\s+(.*))?$")
REGS = re.compile(r"\{([^}]*)\}")
CLOBBER = ("r0", "r1", "r2", "r3", "r12", "lr")
REG_ALIAS = {"sb": "r9", "sl": "r10", "fp": "r11", "ip": "r12", "r13": "sp", "r14": "lr", "r15": "pc"}
REG_ALIAS_RE = re.compile(r"\b(sb|sl|fp|ip|r13|r14|r15)\b")
REG_OTHER = re.compile(r"\b(a[1-4]|v[1-8]|tr|wr)\b")
CORE = r"(?:r\d+|lr)"
CORE_RE = re.compile(rf"^{CORE}$")
VREG = r"(?:s\d+|d\d+)"
VREG_RE = re.compile(rf"^{VREG}$")
SREG_RE = re.compile(r"^s\d+$")
DREG_RE = re.compile(r"^d\d+$")
IT_RE = re.compile(r"^it[te]{0,3}$")
IT_INV = {"eq": "ne", "ne": "eq", "cs": "cc", "cc": "cs", "hs": "lo", "lo": "hs",
          "mi": "pl", "pl": "mi", "vs": "vc", "vc": "vs", "hi": "ls", "ls": "hi",
          "ge": "lt", "lt": "ge", "gt": "le", "le": "gt"}
IT_EQUIV = {"cs": ("cs", "hs"), "hs": ("hs", "cs"), "cc": ("cc", "lo"), "lo": ("lo", "cc")}
COND_BRANCH = re.compile(r"^b(eq|ne|cs|cc|hs|lo|mi|pl|vs|vc|hi|ls|ge|lt|gt|le|al)?$")
NO_WRITE = frozenset({"cmp", "cmn", "tst", "teq", "nop", "cpsid", "cpsie", "dmb", "dsb", "isb",
                      "clrex",
                      "wfi", "wfe", "sev", "yield", "svc", "udf", "bkpt", "msr", "vmsr",
                      "pld", "pli", "dbg", "it"})
VMOV_MNS = frozenset({"vmov", "vmov.f32", "vmov.f64"})
VFP_ALU_RE = re.compile(r"^v(?:abs|add|sub|mul|div|neg|sqrt|cmp|cmpe|cvt[a-z]*|"
                        r"mla|mls|nmla|nmls|nmul|fma|fms|fnma|fnms)"
                        r"\.(?:f32|f64|s32|u32|s16|u16)(?:\.(?:f32|f64|s32|u32|s16|u16))?$")
LOAD_SINGLE = frozenset({"ldr", "ldrb", "ldrh", "ldrsb", "ldrsh", "ldrt", "ldrbt", "ldrht",
                         "ldrsbt", "ldrsht", "ldrex", "ldrexb", "ldrexh"})
STORE_SINGLE = frozenset({"str", "strb", "strh", "strt", "strbt", "strht"})
STORE_EX = frozenset({"strex", "strexb", "strexh"})
LDM_MNS = frozenset({"ldmia", "ldm", "ldmfd", "ldmdb", "ldmea"})
STM_MNS = frozenset({"stmia", "stm", "stmea", "stmdb", "stmfd"})
VLDM_MNS = frozenset({"vldmia", "vldmdb"})
VSTM_MNS = frozenset({"vstmia", "vstmdb"})
STORE_MNS = STORE_SINGLE | STORE_EX | STM_MNS | VSTM_MNS | frozenset({"strd", "push", "vpush", "vstr"})
SETS_FLAGS = frozenset({"cmp", "cmn", "tst", "teq", "adds", "subs", "ands", "orrs", "eors", "bics",
                        "movs", "mvns", "lsls", "lsrs", "asrs", "rors", "rsbs", "adcs", "sbcs",
                        "muls", "negs", "orns", "rrxs", "umulls", "smulls", "umlals", "smlals",
                        "bl", "blx"})
EXACT_ALU = frozenset({"mov", "movs", "movw", "movt", "mvn", "mvns", "neg", "negs",
                       "add", "adds", "addw", "sub", "subs", "subw", "adr",
                       "lsl", "lsls", "lsr", "lsrs", "asr", "asrs", "ror", "rors",
                       "and", "ands", "orr", "orrs", "eor", "eors", "bic", "bics",
                       "uxtb", "uxth", "sxtb", "sxth"})
ALU_1DEST = frozenset({"adc", "adcs", "sbc", "sbcs", "rsb", "rsbs", "mul", "muls", "mla", "mls",
                       "sdiv", "udiv", "clz", "rbit", "rev", "rev16", "revsh", "ubfx", "sbfx",
                       "bfc", "bfi", "pkhbt", "pkhtb", "orn", "orns", "rrx", "rrxs", "mrs",
                       "uxtab", "uxtah", "uxtb16", "uxtab16", "sxtab", "sxtah", "sxtb16", "sxtab16",
                       "smlabb", "smlabt", "smlatb", "smlatt", "smlawb", "smlawt",
                       "smlad", "smladx", "smlsd", "smlsdx", "smulbb", "smulbt", "smultb", "smultt",
                       "smulwb", "smulwt", "smuad", "smuadx", "smusd", "smusdx",
                       "smmul", "smmulr", "smmla", "smmlar", "smmls", "smmlsr",
                       "ssat", "ssat16", "usat", "usat16", "sel",
                       "sadd16", "sadd8", "sasx", "ssax", "ssub16", "ssub8",
                       "qadd", "qsub", "qdadd", "qdsub", "qadd16", "qadd8", "qasx", "qsax", "qsub16", "qsub8",
                       "shadd16", "shadd8", "shasx", "shsax", "shsub16", "shsub8",
                       "uadd16", "uadd8", "uasx", "usax", "usub16", "usub8",
                       "uqadd16", "uqadd8", "uqasx", "uqsax", "uqsub16", "uqsub8",
                       "uhadd16", "uhadd8", "uhasx", "uhsax", "uhsub16", "uhsub8",
                       "usad8", "usada8"})
ALU_2DEST = frozenset({"umull", "smull", "umlal", "smlal", "umaal", "umulls", "smulls",
                       "umlals", "smlals", "smlalbb", "smlalbt", "smlaltb", "smlaltt",
                       "smlald", "smlaldx", "smlsld", "smlsldx"})
WRITES_NOT = NO_WRITE | STORE_SINGLE | STM_MNS | VSTM_MNS | frozenset({"strd", "push", "vpush", "vstr",
                                                                       "b", "bx", "bl", "blx", "cbz", "cbnz",
                                                                       "tbb", "tbh"})
SP_READS = ("cmp", "cmn", "tst", "teq", "str", "strb", "strh", "strd", "push", "pop", "vpush", "vpop",
            "stmia", "stmdb", "ldmia", "ldmdb", "vldr", "vstr", "vstmia", "vstmdb", "vldmia", "vldmdb")
ENTRY = -1
MASK = 0xFFFFFFFF
FN_TRAITS = ("core::ops::function::FnOnce<", "core::ops::function::FnMut<", "core::ops::function::Fn<")
ARGS = ("r0", "r1", "r2", "r3")
ENTRY_ARGS = tuple(f"entry {r}" for r in ARGS)
METHOD = re.compile(r"^[A-Za-z_][A-Za-z0-9_]*(::<.*>)?(::\{shim:[a-z]+#\d+\})?$")
THUMB1_SWITCH = {
    "__gnu_thumb1_case_uqi": (1, False),
    "__gnu_thumb1_case_sqi": (1, True),
    "__gnu_thumb1_case_uhi": (2, False),
    "__gnu_thumb1_case_shi": (2, True),
}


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
    """lsl/lsls, lsr/lsrs, asr/asrs or ror/rors of the 32-bit value a by n bits."""
    base = mn[:-1] if mn.endswith("s") else mn
    if base == "lsl":
        return (a << n) & MASK if n < 32 else 0
    if base == "lsr":
        return a >> n if n < 32 else 0
    if base == "asr":
        return (signed(a) >> min(n, 31)) & MASK
    n %= 32
    return ((a >> n) | (a << (32 - n))) & MASK


BITS = {"and": lambda a, b: a & b, "ands": lambda a, b: a & b,
        "orr": lambda a, b: a | b, "orrs": lambda a, b: a | b,
        "eor": lambda a, b: a ^ b, "eors": lambda a, b: a ^ b,
        "bic": lambda a, b: a & ~b, "bics": lambda a, b: a & ~b,
        "mul": lambda a, b: a * b, "muls": lambda a, b: a * b}
UNARY = {"mvn": lambda a: ~a, "mvns": lambda a: ~a,
         "uxtb": lambda a: a & 0xFF, "uxth": lambda a: a & 0xFFFF,
         "sxtb": lambda a: ((a & 0xFF) ^ 0x80) - 0x80, "sxth": lambda a: ((a & 0xFFFF) ^ 0x8000) - 0x8000,
         "rev": lambda a: int.from_bytes((a & MASK).to_bytes(4, "little"), "big"),
         "rev16": lambda a: ((a & 0xFF00FF00) >> 8) | ((a & 0x00FF00FF) << 8),
         "revsh": lambda a: ((((a & 0xFF) << 8) | ((a >> 8) & 0xFF)) ^ 0x8000) - 0x8000}


# Code forms a stack address from one by moving it, or adding or subtracting an offset (add, adds,
# addw, sub, subs, subw; orr/orrs on bits that are clear): compilers emit no other operation for it.
# The result of these others is not an address; a mask (and/ands, bic/bics) or conservative ALU
# may be any.
NOT_ADDRESS = frozenset({"mvn", "mvns", "neg", "negs", "rsb", "rsbs", "lsl", "lsls", "lsr", "lsrs",
                         "asr", "asrs", "ror", "rors", "mul", "muls", "sdiv", "udiv", "clz", "rbit",
                         "uxtb", "uxth", "sxtb", "sxth", "rev", "rev16", "revsh", "adc", "adcs",
                         "sbc", "sbcs", "eor", "eors", "mrs", "smulbb", "smulbt", "smultb", "smultt",
                         "umull", "smull", "umulls", "smulls"})


def reglist(ops):
    m = REGS.search(ops)
    if not m:
        return []
    out = []
    for part in m.group(1).split(","):
        part = part.strip()
        if "-" in part:
            a, b = part.split("-", 1)
            rm = re.match(r"^([rsd])(\d+)$", a.strip())
            rn = re.match(r"^([rsd])(\d+)$", b.strip())
            if not rm or not rn or rm.group(1) != rn.group(1) or int(rm.group(2)) > int(rn.group(2)):
                raise ToolError(f"malformed register range {part!r} in {ops!r}")
            out += [f"{rm.group(1)}{i}" for i in range(int(rm.group(2)), int(rn.group(2)) + 1)]
        elif part:
            out.append(part)
    return out


def vreglist(ops):
    """(unit_bytes, regs) for a vpush/vpop/vldm/vstm register list; raises ToolError if invalid."""
    regs = reglist(ops)
    if not regs or not all(VREG_RE.match(r) for r in regs):
        raise ToolError(f"invalid FPU register list in {ops!r}")
    kinds = {r[0] for r in regs}
    if len(kinds) != 1:
        raise ToolError(f"mixed FPU register widths in {ops!r}")
    return (4 if "s" in kinds else 8), regs


def nregs(ops):
    return len(reglist(ops))


def imm(text):
    m = re.search(r"#(-?(?:0x[0-9a-f]+|\d+))", text)
    return int(m.group(1), 0) if m else None


def parse_mem(ops):
    """Parse `[...]` memory operands -> (pre_regs, base, mode, arg, shift) or None.
    mode: 'pc' ([pc, #N]), 'imm' ([b] / [b, #N]), 'pre' ([b, #N]!), 'post' ([b], #N),
    or 'reg' ([b, idx] / [b, idx, lsl #k])."""
    if "[" not in ops or "]" not in ops:
        return None
    head, rest = ops.split("[", 1)
    inner, after = rest.split("]", 1)
    pre = [x.strip() for x in head.rstrip().rstrip(",").split(",") if x.strip()]
    inner, after = inner.strip(), after.strip()
    if after == "!":
        m = re.match(rf"^({CORE}|sp)(?:, #(-?(?:0x[0-9a-f]+|\d+)))?$", inner)
        return (pre, m.group(1), "pre", int(m.group(2) or "0", 0), 0) if m else None
    if after:
        mp = re.match(r"^, #(-?(?:0x[0-9a-f]+|\d+))$", after)
        mb = re.match(rf"^({CORE}|sp)$", inner)
        return (pre, mb.group(1), "post", int(mp.group(1), 0), 0) if mp and mb else None
    m = re.match(r"^pc(?:, #(-?(?:0x[0-9a-f]+|\d+)))?$", inner)
    if m:
        return pre, "pc", "pc", int(m.group(1) or "0", 0), 0
    m = re.match(rf"^({CORE}|sp)(?:, #(-?(?:0x[0-9a-f]+|\d+)))?$", inner)
    if m:
        return pre, m.group(1), "imm", int(m.group(2) or "0", 0), 0
    m = re.match(rf"^({CORE}|sp), ({CORE})(?:, lsl #(\d+))?$", inner)
    if m:
        return pre, m.group(1), "reg", m.group(2), int(m.group(3) or 0)
    return None


def strip_it_cond(mn, cond):
    """Strip expected IT condition suffix (handling VFP type suffixes and cs/hs, cc/lo aliases),
    or return None if mn does not carry cond."""
    parts = mn.split(".", 1)
    head = parts[0]
    tail = "." + parts[1] if len(parts) > 1 else ""
    for c in IT_EQUIV.get(cond, (cond,)):
        if head.endswith(c) and len(head) > len(c):
            return head[:-len(c)] + tail
    return None


def is_move(mn, ops):
    return mn in ("mov", "movs") and re.match(rf"^{CORE}, {CORE}$", ops) is not None


def is_store(mn):
    return mn in STORE_MNS


def store_src_regs(mn, ops):
    if mn == "push" or mn in STM_MNS:
        return reglist(ops)
    if mn == "vpush" or mn in VSTM_MNS:
        return vreglist(ops)[1]
    pm = parse_mem(ops)
    if pm:
        if mn == "strd":
            return pm[0]
        if mn in STORE_EX:
            return pm[0][1:2]
        return pm[0][:1]
    return [ops.split(",")[0].strip()] if ops else []


def vreg_sregs(v):
    """Expand an FP register ('sK' or 'dK') into its single-precision register names."""
    if v.startswith("d"):
        k = int(v[1:])
        return [f"s{2 * k}", f"s{2 * k + 1}"]
    return [v]


def parse_vmov(mn, ops):
    """Parse all ARMv7E-M VFPv4 vmov forms -> (dests, srcs) paired 1-to-1 with FP regs normalized
    to s-regs (srcs entries are register names or None for FP immediates); None if unmodeled."""
    parts = [x.strip() for x in ops.split(",")]
    if len(parts) == 2:
        a, b = parts
        if mn in ("vmov.f32", "vmov") and SREG_RE.match(a) and b.startswith("#"):
            return [a], [None]
        if mn in ("vmov.f64", "vmov") and DREG_RE.match(a) and b.startswith("#"):
            return vreg_sregs(a), [None, None]
        if mn in ("vmov.f32", "vmov") and SREG_RE.match(a) and SREG_RE.match(b):
            return [a], [b]
        if mn in ("vmov.f64", "vmov") and DREG_RE.match(a) and DREG_RE.match(b):
            return vreg_sregs(a), vreg_sregs(b)
        if mn == "vmov" and SREG_RE.match(a) and CORE_RE.match(b):
            return [a], [b]
        if mn == "vmov" and CORE_RE.match(a) and SREG_RE.match(b):
            return [a], [b]
        return None
    if mn == "vmov" and len(parts) == 3:
        a, b, c = parts
        if DREG_RE.match(a) and CORE_RE.match(b) and CORE_RE.match(c):
            return vreg_sregs(a), [b, c]
        if CORE_RE.match(a) and CORE_RE.match(b) and DREG_RE.match(c):
            return [a, b], vreg_sregs(c)
        return None
    if mn == "vmov" and len(parts) == 4:
        a, b, c, d = parts
        if SREG_RE.match(a) and SREG_RE.match(b) and CORE_RE.match(c) and CORE_RE.match(d):
            return [a, b], [c, d]
        if CORE_RE.match(a) and CORE_RE.match(b) and SREG_RE.match(c) and SREG_RE.match(d):
            return [a, b], [c, d]
    return None


def modifies_flags(mn, ops):
    """Whether an instruction inside an IT block may modify APSR condition flags."""
    if mn in SETS_FLAGS or (mn == "vmrs" and ops.lower().startswith("apsr")):
        return True
    return mn not in EXACT_ALU and mn not in LOAD_SINGLE and mn not in STORE_MNS and mn not in LDM_MNS \
        and mn not in VLDM_MNS and mn not in ("pop", "vpop", "ldrd", "vldr", "vmrs", "b", "bx") \
        and mn not in VMOV_MNS and not VFP_ALU_RE.match(mn) and mn not in NO_WRITE


def writes(mn, ops, reg):
    """Whether the instruction writes core register reg (the registers a call clobbers are apart)."""
    if mn == "clobber_lr":
        return reg == "lr"
    if mn == "pop" or mn in LDM_MNS:
        return reg in reglist(ops) or (mn in LDM_MNS and "!" in ops and ops.split(",")[0].rstrip("!").strip() == reg)
    if mn in STM_MNS or mn in VSTM_MNS or mn in VLDM_MNS:
        return "!" in ops and ops.split(",")[0].rstrip("!").strip() == reg
    if mn in ("ldrd", "strd") or mn in LOAD_SINGLE or mn in STORE_SINGLE or mn in STORE_EX or mn in ("vldr", "vstr"):
        pm = parse_mem(ops)
        if pm:
            wb = pm[2] in ("pre", "post") and pm[1] == reg
            if mn == "ldrd":
                return reg in pm[0] or wb
            if mn in LOAD_SINGLE or mn in STORE_EX:
                return (bool(pm[0]) and pm[0][0] == reg) or wb
            return wb
        return mn in LOAD_SINGLE and ops.split(",")[0].strip() == reg
    if mn in VMOV_MNS:
        pv = parse_vmov(mn, ops)
        return pv is not None and any(d == reg and CORE_RE.match(d) for d in pv[0])
    if mn == "vmrs":
        return bool(ops) and ops.split(",")[0].strip() == reg
    if mn in ALU_2DEST:
        return reg in [x.strip() for x in ops.split(",")[:2]]
    if mn in WRITES_NOT or mn in ("vpush", "vpop") or VFP_ALU_RE.match(mn) or COND_BRANCH.match(mn) or not ops:
        return False
    return ops.split(",")[0].strip() == reg


def validate_insn(label, insn):
    """Fail-closed classification check: every instruction must belong to an explicitly decoded
    or sound conservative-default class; unclassifiable mnemonics or unmodeled pc/sp forms stop."""
    addr, mn, ops = insn
    if mn == "clobber_lr":
        return
    if mn in ("push", "pop"):
        if mn == "pop" and "sp" in reglist(ops):
            raise ToolError(f"{label} {addr:#x}: {mn} {ops}: unmodeled load into sp")
        return
    if mn in NO_WRITE or mn in ("bl", "blx", "bx", "cbz", "cbnz", "tbb", "tbh") \
            or COND_BRANCH.match(mn):
        return
    if mn in ("vpush", "vpop"):
        vreglist(ops)
        return
    if mn in LDM_MNS or mn in STM_MNS:
        if not REGS.search(ops):
            raise ToolError(f"{label} {addr:#x}: {mn} {ops}: missing register list")
        base = ops.split(",")[0].rstrip("!").strip()
        regs = reglist(ops)
        if base == "sp" and "!" in ops and mn not in ("stmdb", "stmfd", "ldmia", "ldm", "ldmfd"):
            raise ToolError(f"{label} {addr:#x}: {mn} {ops}: unmodeled sp writeback")
        if mn in LDM_MNS and "sp" in regs:
            raise ToolError(f"{label} {addr:#x}: {mn} {ops}: unmodeled load into sp")
        if mn in LDM_MNS and "pc" in regs and not (base == "sp" and "!" in ops and mn in ("ldmia", "ldm", "ldmfd")):
            raise ToolError(f"{label} {addr:#x}: {mn} {ops}: unmodeled load into pc")
        return
    if mn in VLDM_MNS or mn in VSTM_MNS:
        vreglist(ops)
        base = ops.split(",")[0].rstrip("!").strip()
        if base == "sp" and "!" in ops and mn not in ("vstmdb", "vldmia"):
            raise ToolError(f"{label} {addr:#x}: {mn} {ops}: unmodeled sp writeback")
        return
    if mn in LOAD_SINGLE or mn in STORE_SINGLE or mn in STORE_EX or mn in ("ldrd", "strd", "vldr", "vstr"):
        pm = parse_mem(ops)
        if pm is None:
            raise ToolError(f"{label} {addr:#x}: {mn} {ops}: unmodeled memory addressing form")
        if mn in ("vldr", "vstr") and pm[2] != "imm" and not (mn == "vldr" and pm[2] == "pc"):
            raise ToolError(f"{label} {addr:#x}: {mn} {ops}: unmodeled VFP memory addressing mode")
        if mn in ("vldr", "vstr") and (len(pm[0]) != 1 or not VREG_RE.match(pm[0][0])):
            raise ToolError(f"{label} {addr:#x}: {mn} {ops}: invalid VFP register operand")
        if mn in ("ldrd", "strd") and (len(pm[0]) != 2 or "pc" in pm[0] or pm[2] == "reg"
                                       or (mn == "strd" and pm[2] == "pc")):
            raise ToolError(f"{label} {addr:#x}: {mn} {ops}: unmodeled doubleword operands")
        if (mn in STORE_EX or mn in ("ldrex", "ldrexb", "ldrexh")) and pm[2] != "imm":
            raise ToolError(f"{label} {addr:#x}: {mn} {ops}: unmodeled exclusive addressing mode")
        if pm[0] and pm[0][0] == "pc" and not (mn == "ldr" and pm[1] == "sp" and pm[2] == "post"):
            raise ToolError(f"{label} {addr:#x}: {mn} {ops}: unmodeled load into pc")
        if "sp" in pm[0] and mn in (LOAD_SINGLE | {"ldrd"}):
            raise ToolError(f"{label} {addr:#x}: {mn} {ops}: unmodeled load into sp")
        return
    if mn in VMOV_MNS:
        if parse_vmov(mn, ops) is None:
            raise ToolError(f"{label} {addr:#x}: {mn} {ops}: unmodeled vmov form")
        return
    if mn == "vmrs":
        dest = ops.split(",")[0].strip() if ops else ""
        if dest in ("sp", "pc"):
            raise ToolError(f"{label} {addr:#x}: vmrs {ops}: unmodeled sp/pc destination")
        return
    if VFP_ALU_RE.match(mn):
        dest = ops.split(",")[0].strip() if ops else ""
        if dest and not VREG_RE.match(dest):
            raise ToolError(f"{label} {addr:#x}: {mn} {ops}: unexpected destination {dest!r}")
        return
    if mn in EXACT_ALU:
        parts = [x.strip() for x in ops.split(",")]
        if not parts or not (CORE_RE.match(parts[0]) or parts[0] in ("sp", "pc")):
            raise ToolError(f"{label} {addr:#x}: {mn} {ops}: unmodeled destination")
        if ops.startswith("pc,") and not (mn in ("mov", "add") and re.match(rf"^pc, {CORE}$", ops)):
            raise ToolError(f"{label} {addr:#x}: {mn} {ops}: unmodeled write to pc")
        if mn in ("mov", "movs", "mvn", "mvns") and len(parts) == 3:
            if not (CORE_RE.match(parts[1]) and re.match(rf"^(?:(?:lsl|lsr|asr|ror) (?:#\d+|{CORE})|rrx)$", parts[2])):
                raise ToolError(f"{label} {addr:#x}: {mn} {ops}: unmodeled shifted move form")
        return
    if mn in ALU_1DEST:
        parts = [x.strip() for x in ops.split(",")]
        if "[" in ops or "{" in ops or "!" in ops or not parts or not CORE_RE.match(parts[0]):
            raise ToolError(f"{label} {addr:#x}: {mn} {ops}: unmodeled operand form")
        return
    if mn in ALU_2DEST:
        parts = [x.strip() for x in ops.split(",")]
        if "[" in ops or "{" in ops or "!" in ops or len(parts) < 2 or not (CORE_RE.match(parts[0]) and CORE_RE.match(parts[1])):
            raise ToolError(f"{label} {addr:#x}: {mn} {ops}: unmodeled 2-dest operand form")
        return
    raise ToolError(f"{label} {addr:#x}: {mn} {ops}: unclassifiable instruction")


def sp_change_kind(mn, ops):
    """Classify any sp modification as 'grow', 'release', 'other', or None (no sp change)."""
    if mn in ("push", "vpush"):
        return "grow"
    if mn in ("pop", "vpop"):
        return "release"
    if mn in (LDM_MNS | STM_MNS | VLDM_MNS | VSTM_MNS) and ops.startswith("sp!,"):
        if mn in ("stmdb", "stmfd", "vstmdb"):
            return "grow"
        if mn in ("ldmia", "ldm", "ldmfd", "vldmia"):
            return "release"
        return "other"
    if re.match(r"^sp\b", ops) and mn not in SP_READS:
        if mn in ("sub", "subs", "subw") and re.match(r"^sp, (?:sp, )?#\d+$", ops):
            return "grow"
        if mn in ("add", "adds", "addw") and re.match(r"^sp, (?:sp, )?#\d+$", ops):
            return "release"
        return "other"
    if mn in (LOAD_SINGLE | STORE_SINGLE | STORE_EX | {"ldrd", "strd", "vldr", "vstr"}):
        pm = parse_mem(ops)
        if pm and pm[1] == "sp" and pm[2] in ("pre", "post"):
            return "release" if pm[3] > 0 else "grow" if pm[3] < 0 else "other"
    return None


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


SUPPORTED_ARCH = {11: "v6-M", 12: "v6S-M", 13: "v7E-M"}  # Tag_CPU_arch (tag 6); 10 = v7-M when profile (tag 7) is 'M'


def check_arch(attrs, label):
    """Refuse an image that is not ARMv6-M, ARMv7-M or ARMv7E-M: the tool reads Thumb/Thumb-2
    and Cortex-M FPU instructions only. attrs are the image's public "aeabi" attributes
    (Tag_CPU_arch = 6, Tag_CPU_arch_profile = 7)."""
    arch = attrs.get(6)
    if arch in SUPPORTED_ARCH or (arch == 10 and attrs.get(7) == ord("M")):
        return
    raise ToolError(f"{label}: Tag_CPU_arch {arch!r} (profile {attrs.get(7)!r}), not a supported "
                    "ARMv6-M / ARMv7-M / ARMv7E-M image")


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
        self._normalize_code()

    def _index(self, funcs, labels, names=None):
        self.funcs, self.starts, self.label = funcs, sorted(funcs), labels
        self.names = names or {a: {labels[a]} for a in funcs}  # every symbol's demangled name
        self.by_name = defaultdict(list)
        for a in self.starts:
            # Every symbol at this address names the same code: weak vector
            # aliases (device.x EXTI1 -> DefaultHandler) must resolve by
            # their own name so a profile can name handlers semantically
            # and follow the address when a real handler replaces the alias.
            for n in {labels[a], funcs[a][0]} | self.names.get(a, set()):
                if a not in self.by_name[n]:
                    self.by_name[n].append(a)
        self.code = defaultdict(list)
        self.it_blocks = defaultdict(dict)
        self.it_of = defaultdict(dict)
        self.fpu_funcs = set()
        self.outlined = set()
        self.outlined_stats = {"functions": 0, "bl_sites": 0, "b_sites": 0, "sites": 0, "refused": 0}
        self.switch_helpers = {}

    def _normalize_code(self):
        """Strip .n/.w, decode and validate IT blocks, validate and inline OUTLINED_FUNCTION_*
        bodies, validate Thumb-1 switch helpers, and mark functions that touch FPU state."""
        for f, ins in self.code.items():
            ins = [(a, re.sub(r"\.(n|w)$", "", mn), ops) for a, mn, ops in ins]
            i, n = 0, len(ins)
            blocks, of = {}, {}
            while i < n:
                a, mn, ops = ins[i]
                if IT_RE.match(mn):
                    cond = ops.strip()
                    if cond not in IT_INV and not (mn == "it" and cond == "al"):
                        raise ToolError(f"{self.label[f]} {a:#x}: invalid IT condition {ops!r}")
                    pols = ["T"] + ["T" if c == "t" else "E" for c in mn[2:]]
                    if i + len(pols) >= n:
                        raise ToolError(f"{self.label[f]} {a:#x}: IT block extends past end of function")
                    ins[i] = (a, "it", cond)
                    slots = []
                    for j, pol in enumerate(pols, 1):
                        sa, smn, sops = ins[i + j]
                        if IT_RE.match(smn):
                            raise ToolError(f"{self.label[f]} {sa:#x}: nested IT block")
                        want = cond if pol == "T" else IT_INV[cond]
                        base = strip_it_cond(smn, want)
                        if base is None:
                            raise ToolError(f"{self.label[f]} {sa:#x}: {smn} inside IT block lacks condition {want}")
                        ins[i + j] = (sa, base, sops)
                        slots.append((i + j, pol))
                        of[i + j] = (i, pol)
                    blocks[i] = slots
                    i += 1 + len(pols)
                else:
                    i += 1
            self.code[f] = ins
            if blocks:
                self.it_blocks[f], self.it_of[f] = blocks, of
        self._inline_outlined()
        self._check_switch_helpers()
        for f, ins in self.code.items():
            if any(mn.startswith("v") or (mn == "msr" and ops.lower().startswith("control,"))
                   for _, mn, ops in ins):
                self.fpu_funcs.add(f)

    @staticmethod
    def _branch_target(mn, ops):
        """Target address of a direct branch/call instruction, or None."""
        if mn == "bl" and ops:
            return int(ops.split()[0], 16)
        if mn in ("cbz", "cbnz") and "," in ops:
            return int(ops.split(",", 1)[1].split()[0], 16)
        if COND_BRANCH.match(mn) and ops:
            return int(ops.split()[0], 16)
        return None

    def _validate_outlined(self, f, used_bl):
        """Validate straight-line conditions on an OUTLINED_FUNCTION_* body (fail closed);
        return exit kind: 'ret_lr', 'tail_b', 'tail_bx', or 'ret_pop'."""
        lbl, ins = self.label[f], self.code[f]
        if not ins:
            raise ToolError(f"{lbl}: empty outlined function")
        if f in self.it_blocks:
            raise ToolError(f"{lbl}: IT block in outlined function")
        last = len(ins) - 1
        for i, insn in enumerate(ins):
            a, mn, ops = insn
            validate_insn(lbl, insn)
            is_ret_pop = ((mn == "pop" and "pc" in reglist(ops))
                          or (mn in ("ldmia", "ldm", "ldmfd") and ops.startswith("sp!,") and "pc" in reglist(ops))
                          or (mn == "ldr" and (pm := parse_mem(ops)) and pm[0] == ["pc"]
                              and pm[1] == "sp" and pm[2] == "post"))
            if mn == "adr" or (re.search(r"\bpc\b", ops) and not (i == last and is_ret_pop)):
                raise ToolError(f"{lbl} {a:#x}: PC-relative instruction in outlined function: {mn} {ops}")
            if i < last:
                if mn in ("bl", "blx"):
                    raise ToolError(f"{lbl} {a:#x}: nested call in outlined function: {mn} {ops}")
                if (mn in ("bx", "cbz", "cbnz", "tbb", "tbh", "udf", "bkpt", "it") or COND_BRANCH.match(mn)
                        or (mn in ("mov", "add") and ops.startswith("pc,")) or is_ret_pop
                        or (mn in LDM_MNS and "pc" in reglist(ops)) or (mn == "ldr" and ops.startswith("pc,"))):
                    raise ToolError(f"{lbl} {a:#x}: internal branch or early exit in outlined function: {mn} {ops}")
            sp_kind = sp_change_kind(mn, ops)
            if used_bl and sp_kind is not None:
                raise ToolError(f"{lbl} {a:#x}: sp change in bl-called outlined function: {mn} {ops}")
            if sp_kind in ("grow", "other"):
                raise ToolError(f"{lbl} {a:#x}: sp growth or unmodeled sp change in outlined function: {mn} {ops}")
        la, lmn, lops = ins[last]
        if lmn in ("bl", "blx"):
            raise ToolError(f"{lbl} {la:#x}: nested call in outlined function: {lmn} {lops}")
        if lmn == "bx" and lops == "lr":
            return "ret_lr"
        if lmn == "bx" and CORE_RE.match(lops):
            return "tail_bx"
        if lmn in ("b", "bal") and lops:
            t = int(lops.split()[0], 16)
            c = enters(self, f, t, la)
            if c is None:
                raise ToolError(f"{lbl} {la:#x}: internal branch in outlined function: {lmn} {lops}")
            if c in self.outlined:
                raise ToolError(f"{lbl} {la:#x}: chained branch to outlined function {self.label[c]}")
            return "tail_b"
        if ((lmn == "pop" and "pc" in reglist(lops))
                or (lmn in ("ldmia", "ldm", "ldmfd") and lops.startswith("sp!,") and "pc" in reglist(lops))
                or (lmn == "ldr" and (pm := parse_mem(lops)) and pm[0] == ["pc"]
                    and pm[1] == "sp" and pm[2] == "post")):
            if used_bl:
                raise ToolError(f"{lbl} {la:#x}: stack-popping return in bl-called outlined function: {lmn} {lops}")
            return "ret_pop"
        raise ToolError(f"{lbl} {la:#x}: outlined function ends with unmodeled instruction: {lmn} {lops}")

    def _inline_outlined(self):
        """Validate every OUTLINED_FUNCTION_* symbol and inline all bl/b sites into their callers."""
        self.outlined = {f for f in self.starts if any(n.startswith("OUTLINED_FUNCTION_") for n in self.names[f])}
        if not self.outlined:
            return
        used_bl = set()
        for g, ins in self.code.items():
            if g in self.outlined:
                continue
            for a, mn, ops in ins:
                if mn == "bl":
                    t = self._branch_target(mn, ops)
                    if t is not None and (o := self.owner(t)) in self.outlined:
                        used_bl.add(o)
        exit_kinds = {o: self._validate_outlined(o, o in used_bl) for o in sorted(self.outlined)}
        bl_sites = b_sites = 0
        for g in self.starts:
            if g in self.outlined:
                continue
            ins = self.code[g]
            if not ins:
                continue
            new_ins, idx_map = [], {}
            for i, (a, mn, ops) in enumerate(ins):
                idx_map[i] = len(new_ins)
                t = self._branch_target(mn, ops)
                o = self.owner(t) if t is not None else None
                if o not in self.outlined:
                    new_ins.append((a, mn, ops))
                    continue
                if i in self.it_of.get(g, {}):
                    raise ToolError(f"{self.label[g]} {a:#x}: branch/call to outlined function {self.label[o]} inside an IT block")
                if t != o:
                    raise ToolError(f"{self.label[g]} {a:#x}: mid-function branch to outlined function {self.label[o]}+{t - o:#x}")
                body, ek = self.code[o], exit_kinds[o]
                if mn == "bl":
                    bl_sites += 1
                    new_ins.append((a, "clobber_lr", ""))
                    new_ins.extend((a, m, o2) for _, m, o2 in body[:-1])
                    if ek == "tail_b":
                        new_ins.append((a, "bl", body[-1][2]))
                    elif ek == "tail_bx":
                        new_ins.append((a, "blx", body[-1][2]))
                elif mn in ("b", "bal"):
                    b_sites += 1
                    new_ins.extend((a, m, o2) for _, m, o2 in body)
                else:
                    raise ToolError(f"{self.label[g]} {a:#x}: conditional branch to outlined function {self.label[o]}: {mn} {ops}")
            if len(new_ins) != len(ins) or any(x != y for x, y in zip(new_ins, ins)):
                self.code[g] = new_ins
                if g in self.it_blocks:
                    self.it_blocks[g] = {idx_map[ii]: [(idx_map[sk], pol) for sk, pol in slots]
                                         for ii, slots in self.it_blocks[g].items()}
                    self.it_of[g] = {idx_map[sk]: (idx_map[ii], pol) for sk, (ii, pol) in self.it_of[g].items()}
        for o in self.outlined:
            self.code[o] = []
        self.outlined_stats = {"functions": len(self.outlined), "bl_sites": bl_sites, "b_sites": b_sites,
                               "sites": bl_sites + b_sites, "refused": 0}

    def _check_switch_helpers(self):
        """Validate all called GCC Thumb-1 switch helpers (__gnu_thumb1_case_*); refuse unmodeled ones."""
        for f, ins in self.code.items():
            for i, (a, mn, ops) in enumerate(ins):
                t = self._branch_target(mn, ops)
                o = self.owner(t) if t is not None else None
                if o is None:
                    continue
                snames = sorted(n for n in self.names[o] if n.startswith("__gnu_thumb1_case_"))
                if not snames:
                    continue
                hname = snames[0]
                if mn != "bl" or t != o or i in self.it_of.get(f, {}):
                    raise ToolError(f"{self.label[f]} {a:#x}: unsupported call/branch to compiler switch helper {hname}: {mn} {ops}")
                if hname not in THUMB1_SWITCH:
                    raise ToolError(f"{self.label[f]} {a:#x}: unmodeled compiler switch helper {hname}")
                if o not in self.switch_helpers:
                    hins = self.code[o]
                    if (not hins or hins[-1][1:] != ("bx", "lr")
                            or any(m in ("bl", "blx") for _, m, _ in hins)
                            or any(writes(m, op, f"r{r}") for _, m, op in hins for r in range(4, 12))):
                        raise ToolError(f"{hname}: unexpected body in compiler switch helper")
                    self.switch_helpers[o] = (hname, *THUMB1_SWITCH[hname])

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


def vreg_alias_fl(may, v):
    """Floor of a stack address in FP register v (FP taint in `may` is normalized to s-regs)."""
    return functools.reduce(lower, [may[x] for x in vreg_sregs(v) if x in may], None)


def apply_wb(base, wb, consts, sp, may):
    """Apply pre/post-index writeback (+wb) to non-sp base register."""
    if base in consts:
        consts[base] = (consts[base] + wb) & MASK
    if base in sp:
        sp[base] -= wb
        may[base] = -sp[base]
    elif base in may:
        if may[base] not in (RECEIVED, MINKEY):
            may[base] += min(0, wb)


def stack_writes(insn, state):
    """The stack words that an instruction writes: a list of (key, reg, whole), key being the
    word's offset from the stack pointer at the function's entry and whole False for a byte,
    halfword, unaligned, exclusive or FPU store; or ("unknown", regs, low) for a store of regs
    through an address that may be a stack address at an offset that the tool does not know: it
    may write any word at or above the key low (the address's floor, step), None: any word. A
    store through a register that holds no stack address, or a received one (step), writes no
    stack word here: Flow.stores treats it as a store through a pointer, which may write every
    word that an escaped address reaches."""
    _, mn, ops = insn
    depth, consts, sp, may = state[0], state[1], state[2], state[3]
    if mn == "push":
        regs = reglist(ops)
        top = depth + 4 * len(regs)
        return [(4 * i - top, r, True) for i, r in enumerate(regs)]
    if mn == "vpush":
        unit, vregs = vreglist(ops)
        top = depth + unit * len(vregs)
        sregs = [sr for vr in vregs for sr in vreg_sregs(vr)]
        return [(4 * i - top, sr, False) for i, sr in enumerate(sregs)]
    if mn in STM_MNS:
        base, regs = ops.split(",")[0].rstrip("!").strip(), reglist(ops)
        is_db = mn in ("stmdb", "stmfd")
        s = depth if base == "sp" else sp.get(base)
        if s is not None:
            boff = -4 * len(regs) if is_db else 0
            return [(boff + 4 * i - s, r, True) for i, r in enumerate(regs)]
        if may.get(base, RECEIVED) != RECEIVED:
            low = MINKEY if may[base] == MINKEY else ((may[base] - 4 * len(regs) if is_db else may[base]) & ~3)
            return ("unknown", regs, low)
        return []
    if mn in VSTM_MNS:
        base = ops.split(",")[0].rstrip("!").strip()
        unit, vregs = vreglist(ops)
        s = depth if base == "sp" else sp.get(base)
        if s is not None and mn == "vstmdb" and base == "sp":
            top = depth + unit * len(vregs)
            sregs = [sr for vr in vregs for sr in vreg_sregs(vr)]
            return [(4 * i - top, sr, False) for i, sr in enumerate(sregs)]
        if s is not None or may.get(base, RECEIVED) != RECEIVED:
            fl = -s if s is not None else may[base]
            low = MINKEY if fl == MINKEY else ((fl - unit * len(vregs) if mn == "vstmdb" else fl) & ~3)
            return ("unknown", vregs, low)
        return []
    if mn not in (STORE_SINGLE | STORE_EX | {"strd", "vstr"}):
        return []
    srcs = store_src_regs(mn, ops)
    pm = parse_mem(ops)
    if pm is None:
        return ("unknown", srcs, None)
    pre, b, mode, arg, sh = pm
    if mode in ("imm", "pre", "post"):
        aoff = 0 if mode == "post" else arg
        s = depth if b == "sp" else sp.get(b)
        if s is not None:
            key = aoff - s
            if mn == "strd":
                if key % 4 == 0:
                    return [(key, pre[0], True), (key + 4, pre[1], True)]
                return [(key & ~3, pre[0], False), ((key & ~3) + 4, pre[0], False),
                        ((key + 4) & ~3, pre[1], False), (((key + 4) & ~3) + 4, pre[1], False)]
            if mn == "str":
                if key % 4 == 0:
                    return [(key, pre[0], True)]
                return [(key & ~3, pre[0], False), ((key & ~3) + 4, pre[0], False)]
            if mn == "vstr":
                sregs = vreg_sregs(pre[0])
                return [((key + 4 * i) & ~3, sr, False) for i, sr in enumerate(sregs)]
            if mn in STORE_EX:
                return [(key & ~3, srcs[0], False)]
            if mn in ("strh", "strht") and key % 4 == 3:
                return [(key & ~3, pre[0], False), ((key & ~3) + 4, pre[0], False)]
            return [(key & ~3, pre[0], False)]
        if may.get(b, RECEIVED) != RECEIVED:
            low = MINKEY if may[b] == MINKEY else ((may[b] + min(0, aoff)) & ~3)
            return ("unknown", srcs, low)
        return []
    if mode == "reg":
        pairs = ((b, arg, sh),) if sh > 0 or b == "sp" else ((b, arg, 0), (arg, b, 0))
        for br, ir, k in pairs:
            s = depth if br == "sp" else sp.get(br)
            if s is not None and ir in consts:
                off = signed((consts[ir] << k) & MASK) if k else signed(consts[ir])
                key = off - s
                if mn == "str" and key % 4 == 0:
                    return [(key, pre[0], True)]
                out = [(key & ~3, srcs[0], False)]
                if mn in ("str", "strh") and key % 4:
                    out.append(((key & ~3) + 4, srcs[0], False))
                return out
        fl = [(-depth if x == "sp" else plus(may, consts, x, y, k)) for x, y, k in pairs
              if x == "sp" or may.get(x, RECEIVED) != RECEIVED]
        if fl:
            lo = min(fl)
            return ("unknown", srcs, MINKEY if lo == MINKEY else lo & ~3)
        return []
    return ("unknown", srcs, None)


RECEIVED = math.inf  # the floor of an address received from a callee (step)


def plus(may, consts, r, i, sh=0):
    """The floor of the address r + (i << sh): r may hold a stack address (may), i is a register
    whose value is a known constant, which may be negative, or another value (taken as non-negative)."""
    if may[r] in (RECEIVED, MINKEY) or i not in consts:
        return may[r]
    off = signed((consts[i] << sh) & MASK) if sh else signed(consts[i])
    return may[r] + off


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


VCLOBBER = tuple(f"s{i}" for i in range(16))


def eval_shift_tail(val, tail):
    """Apply optional Thumb-2 shift ('lsl #N', 'lsr #N', 'asr #N', 'ror #N') to 32-bit val."""
    if val is None:
        return None
    m = re.match(r"^(lsl|lsr|asr|ror) #(\d+)$", tail.strip())
    return shift(m.group(1), val, int(m.group(2))) if m else None


def step(img, insn, state):
    """The state after one instruction (Flow): the depth; the registers that hold a known
    constant; the registers that hold a stack address on every path, each as the depth that the
    address names; the registers that may hold a stack address on some path, each with the floor
    of that address (the lowest key, stack_writes, that it may name: an address reaches the words
    at and above it); the stack words that may hold a stack address, each with its floor (keys;
    ("ge", KEY): every word at or above KEY); and out, the floor of the stack addresses that a
    path stored through a pointer (a register that holds no stack address, or a received one),
    None for none. A callee is given the stack addresses in r0-r3, FPU argument registers
    (s0-s15/d0-d7) and any stack argument (a word at or above the stack pointer, as Flow.escapes
    counts them); a direct callee (bl, or blx with a known constant function target) that reads no
    stack argument (no_stack_args) is given those in r0-r3 and FPU argument registers only. An address that a callee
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

    def reg_fl(r):
        if r == "sp":
            return -state[0]
        return vreg_alias_fl(may, r) if VREG_RE.match(r) else may.get(r)

    w = stack_writes(insn, state)
    if isinstance(w, tuple):
        fl = [f for r in w[1] if (f := reg_fl(r)) is not None]
        if fl:
            hold(("ge", MINKEY if w[2] is None else w[2]), min(fl))
    else:
        for key, reg, whole in w:
            rf = reg_fl(reg)
            if rf is not None:
                if whole:
                    spw.pop(key, None)
                hold(key, rf)
            elif whole:
                spw.pop(key, None)
        if not w and is_store(mn):  # a store through a pointer
            out = functools.reduce(lower, [rf for r in store_src_regs(mn, ops) if (rf := reg_fl(r)) is not None], out)

    # ---- Stack pointer depth updates
    if mn == "push" or (mn in ("stmdb", "stmfd") and ops.startswith("sp!,")):
        depth += 4 * nregs(ops)
    elif mn == "pop" or (mn in ("ldmia", "ldm", "ldmfd") and ops.startswith("sp!,")):
        depth = max(0, depth - 4 * nregs(ops))
    elif mn == "vpush" or (mn == "vstmdb" and ops.startswith("sp!,")):
        unit, vregs = vreglist(ops)
        depth += unit * len(vregs)
    elif mn == "vpop" or (mn == "vldmia" and ops.startswith("sp!,")):
        unit, vregs = vreglist(ops)
        depth = max(0, depth - unit * len(vregs))
    elif mn in ("add", "adds", "addw", "sub", "subs", "subw") and re.match(r"^sp, (?:sp, )?#", ops):
        depth = depth + imm(ops) if mn.startswith("sub") else max(0, depth - imm(ops))
    elif mn in ("add", "adds", "sub", "subs") and re.match(rf"^sp, (?:sp, )?{CORE}(?:, (?:lsl|lsr|asr|ror) #\d+)?$", ops):
        parts = [x.strip() for x in ops.split(",")]
        rm = parts[2] if len(parts) >= 3 and parts[1] == "sp" else parts[1]
        v = consts.get(rm)
        if parts[-1].startswith(("lsl", "lsr", "asr", "ror")):
            v = eval_shift_tail(v, parts[-1])
        if v is not None:
            depth = max(0, depth - signed(v)) if mn.startswith("add") else depth + signed(v)
    elif mn == "mov" and ops.startswith("sp,"):
        depth = sp.get(ops.split(",")[1].strip(), depth)
    elif mn in (LOAD_SINGLE | STORE_SINGLE | STORE_EX | {"ldrd", "strd", "vldr", "vstr"}):
        pm_sp = parse_mem(ops)
        if pm_sp and pm_sp[1] == "sp" and pm_sp[2] in ("pre", "post"):
            depth = max(0, depth - pm_sp[3])

    # ---- Calls
    if mn == "clobber_lr":
        consts.pop("lr", None)
        sp.pop("lr", None)
        may.pop("lr", None)
        return depth, consts, sp, may, spw, out
    if mn in ("bl", "blx"):
        if mn == "bl":
            target = int(ops.split()[0], 16)
            if target in img.switch_helpers:
                consts.pop("lr", None)
                sp.pop("lr", None)
                may.pop("lr", None)
                return depth, consts, sp, may, spw, out
        else:
            t = consts.get(ops.strip())
            target = (t & ~1) if t is not None and (t & ~1) in img.funcs else None
        quiet = target in getattr(img, "no_stack_args", ())
        given = functools.reduce(lower, [may[r] for r in ARGS + VCLOBBER if r in may]
                                 + ([] if quiet else [fl for key, fl in spw.items()
                                                      if type(key) is tuple or key >= -depth]), None)
        if given is not None:  # a callee given a stack address may store it at or above itself, or return it
            hold(("ge", given), RECEIVED)
        for r in CLOBBER + VCLOBBER:
            consts.pop(r, None)
            sp.pop(r, None)
            may.pop(r, None)
        if given is not None:
            may["r0"] = may["r1"] = RECEIVED
        return depth, consts, sp, may, spw, out

    # ---- FPU multi-reg load/store & vpush/vpop
    if mn in ("vpush", "vpop") or mn in VLDM_MNS or mn in VSTM_MNS:
        unit, vregs = vreglist(ops)
        base = "sp" if mn in ("vpush", "vpop") else ops.split(",")[0].rstrip("!").strip()
        is_db = mn in ("vpush", "vstmdb", "vldmdb")
        if mn == "vpop" or mn in VLDM_MNS:
            s = state[0] if base == "sp" else sp.get(base)
            boff = -unit * len(vregs) if is_db else 0
            sregs = [sr for vr in vregs for sr in vreg_sregs(vr)]
            for i, sr in enumerate(sregs):
                if s is not None:
                    fl = floor_of(spw, boff + 4 * i - s)
                elif base in may:
                    low = may[base] if may[base] in (RECEIVED, MINKEY) else (may[base] + boff if is_db else may[base])
                    fl = floor_from(spw, low)
                elif out is not None and mn in VLDM_MNS:
                    fl = RECEIVED
                else:
                    fl = None
                may.pop(sr, None)
                if fl is not None:
                    may[sr] = fl
        if mn in (VLDM_MNS | VSTM_MNS) and "!" in ops and base != "sp":
            apply_wb(base, -unit * len(vregs) if is_db else unit * len(vregs), consts, sp, may)
        return depth, consts, sp, may, spw, out

    # ---- Core multi-reg load/store & pop
    if mn == "pop" or mn in LDM_MNS or mn in STM_MNS:
        regs = reglist(ops) if mn == "pop" or mn in LDM_MNS else []
        base = "sp" if mn == "pop" else ops.split(",")[0].rstrip("!").strip()
        is_db = mn in ("ldmdb", "ldmea", "stmdb", "stmfd")
        boff = -4 * len(regs) if is_db else 0
        s = state[0] if (mn == "pop" or base == "sp") else sp.get(base)
        if s is not None:
            loaded = {r: floor_of(spw, boff + 4 * i - s) for i, r in enumerate(regs) if CORE_RE.match(r)}
        elif base in may:
            low = may[base] if may[base] in (RECEIVED, MINKEY) else (may[base] + boff if is_db else may[base])
            loaded = {r: floor_from(spw, low) for r in regs if CORE_RE.match(r)}
        else:
            loaded = {r: RECEIVED if out is not None and mn in LDM_MNS else None for r in regs if CORE_RE.match(r)}
        if "!" in ops and base != "sp" and base not in regs:
            n = len(regs) or nregs(ops)
            apply_wb(base, -4 * n if is_db else 4 * n, consts, sp, may)
        for r, fl in loaded.items():
            consts.pop(r, None)
            sp.pop(r, None)
            may.pop(r, None)
            if fl is not None:
                may[r] = fl
        return depth, consts, sp, may, spw, out

    # ---- Doubleword load/store (ldrd, strd)
    if mn in ("ldrd", "strd"):
        pm = parse_mem(ops)
        if pm:
            pre, b, mode, arg, _ = pm
            if mn == "ldrd":
                aoff = 0 if mode == "post" else arg
                s = state[0] if b == "sp" else sp.get(b)
                if s is not None:
                    fls = [floor_of(spw, aoff - s), floor_of(spw, aoff + 4 - s)]
                elif b in may:
                    low = may[b] if may[b] in (RECEIVED, MINKEY) else may[b] + min(0, aoff)
                    fls = [floor_from(spw, low)] * 2
                elif out is not None:
                    fls = [RECEIVED, RECEIVED]
                else:
                    fls = [None, None]
                if mode in ("pre", "post") and b != "sp" and b not in pre:
                    apply_wb(b, arg, consts, sp, may)
                for r, fl in zip(pre, fls):
                    if CORE_RE.match(r):
                        consts.pop(r, None)
                        sp.pop(r, None)
                        may.pop(r, None)
                        if fl is not None:
                            may[r] = fl
            elif mode in ("pre", "post") and b != "sp":
                apply_wb(b, arg, consts, sp, may)
        return depth, consts, sp, may, spw, out

    # ---- FPU single/double load/store, vmov (all forms), vmrs & VFP ALU
    if mn in ("vldr", "vstr"):
        pm = parse_mem(ops)
        if mn == "vldr" and pm:
            dst, b, mode, arg, _ = pm[0][0], pm[1], pm[2], pm[3], pm[4]
            sregs = vreg_sregs(dst)
            for i, sr in enumerate(sregs):
                fl = None
                if mode == "imm":
                    s = state[0] if b == "sp" else sp.get(b)
                    if s is not None:
                        fl = floor_of(spw, arg + 4 * i - s)
                    elif b in may:
                        low = may[b] if may[b] in (RECEIVED, MINKEY) else may[b] + min(0, arg)
                        fl = floor_from(spw, low)
                    elif out is not None:
                        fl = RECEIVED
                may.pop(sr, None)
                if fl is not None:
                    may[sr] = fl
        return depth, consts, sp, may, spw, out
    if mn in VMOV_MNS:
        dests, srcs = parse_vmov(mn, ops)
        vals = [may.get(s) if s is not None else None for s in srcs]
        for d, fl in zip(dests, vals):
            if CORE_RE.match(d):
                consts.pop(d, None)
                sp.pop(d, None)
            may.pop(d, None)
            if fl is not None:
                may[d] = fl
        return depth, consts, sp, may, spw, out
    if mn == "vmrs":
        d = ops.split(",")[0].strip() if ops else ""
        if CORE_RE.match(d):
            consts.pop(d, None)
            sp.pop(d, None)
            may.pop(d, None)
        return depth, consts, sp, may, spw, out
    if VFP_ALU_RE.match(mn):
        if mn.startswith(("vcmp.", "vcmpe.")):
            return depth, consts, sp, may, spw, out
        parts = [x.strip() for x in ops.split(",")]
        dest_v = parts[0]
        if mn.startswith("vabs.") and len(parts) == 2 and VREG_RE.match(parts[1]):
            vals = [may.get(s) for s in vreg_sregs(parts[1])]
            for d, fl in zip(vreg_sregs(dest_v), vals):
                may.pop(d, None)
                if fl is not None:
                    may[d] = fl
            return depth, consts, sp, may, spw, out
        src_parts = parts if mn.startswith(("vmla.", "vmls.", "vnmla.", "vnmls.", "vfma.", "vfms.", "vfnma.", "vfnms.")) else parts[1:]
        fls = [may[s] for p in src_parts if VREG_RE.match(p) for s in vreg_sregs(p) if s in may]
        fl = None if not fls else RECEIVED if all(x == RECEIVED for x in fls) else MINKEY
        for d in vreg_sregs(dest_v):
            may.pop(d, None)
            if fl is not None:
                may[d] = fl
        return depth, consts, sp, may, spw, out

    # ---- Single stores (including writeback & strex status register)
    if mn in STORE_SINGLE or mn in STORE_EX:
        pm = parse_mem(ops)
        if pm and pm[2] in ("pre", "post") and pm[1] != "sp":
            apply_wb(pm[1], pm[3], consts, sp, may)
        if mn in STORE_EX and pm and pm[0] and CORE_RE.match(pm[0][0]):
            d = pm[0][0]
            consts.pop(d, None)
            sp.pop(d, None)
            may.pop(d, None)
        return depth, consts, sp, may, spw, out

    # ---- 2-destination long multiply (conservative default)
    if mn in ALU_2DEST:
        parts = [x.strip() for x in ops.split(",")]
        d0, d1 = parts[0], parts[1]
        srcs = [x for x in re.findall(rf"\b({CORE}|sp)\b", ops) if x == "sp" or x in may]
        fls = [-state[0] if x == "sp" else may[x] for x in srcs]
        fl = None if not fls or mn in NOT_ADDRESS else RECEIVED if all(x == RECEIVED for x in fls) else MINKEY
        for d in (d0, d1):
            consts.pop(d, None)
            sp.pop(d, None)
            may.pop(d, None)
            if fl is not None:
                may[d] = fl
        return depth, consts, sp, may, spw, out

    # ---- Single-destination core instructions (LOAD_SINGLE, EXACT_ALU, ALU_1DEST)
    dest = ops.split(",")[0].strip() if ops else ""
    if not CORE_RE.match(dest) or mn in WRITES_NOT:
        return depth, consts, sp, may, spw, out
    regs = [x.strip() for x in ops.split(",")]
    src = regs[1] if len(regs) > 1 else ""
    c = s = None
    fl = ()  # the floor of a stack address that dest may hold, None for none; (): from the sources
    if mn in LOAD_SINGLE:
        pm = parse_mem(ops)
        fl = None
        if pm:
            _, b, mode, arg, sh = pm
            if mode == "pc":
                if mn == "ldr":
                    c = img.word(((addr + 4) & ~3) + arg)
            elif mode in ("imm", "pre", "post"):
                aoff = 0 if mode == "post" else arg
                if mn in ("ldr", "ldrt", "ldrex"):
                    sb = state[0] if b == "sp" else sp.get(b)
                    if sb is not None:
                        fl = floor_of(spw, aoff - sb)
                    elif b in may:
                        low = may[b] if may[b] in (RECEIVED, MINKEY) else may[b] + min(0, aoff)
                        fl = floor_from(spw, low)
                    elif out is not None:  # memory that a stack address was stored to
                        fl = RECEIVED
                if mode in ("pre", "post") and b != "sp" and b != dest:
                    apply_wb(b, arg, consts, sp, may)
            elif mode == "reg" and mn in ("ldr", "ldrt"):
                pairs = ((b, arg, sh),) if sh > 0 or b == "sp" else ((b, arg, 0), (arg, b, 0))
                matched = False
                for br, ir, k in pairs:
                    sb = state[0] if br == "sp" else sp.get(br)
                    if sb is not None and ir in consts:
                        off = signed((consts[ir] << k) & MASK) if k else signed(consts[ir])
                        fl = floor_of(spw, off - sb)
                        matched = True
                        break
                if not matched:
                    fls = [-state[0] if x == "sp" else plus(may, consts, x, y, k)
                           for x, y, k in pairs if x == "sp" or x in may]
                    if fls:
                        fl = floor_from(spw, min(fls))
                    elif out is not None:
                        fl = RECEIVED
    elif mn in ("add", "addw", "subw") and re.match(rf"^{CORE}, pc, #", ops):
        c = (((addr + 4) & ~3) + (-imm(ops) if mn == "subw" else imm(ops))) & MASK
    elif mn == "adr" and re.match(rf"^{CORE}, #", ops):
        c = (((addr + 4) & ~3) + imm(ops)) & MASK
    elif mn == "movw" and re.match(rf"^{CORE}, #", ops):
        c, fl = imm(ops) & 0xFFFF, None
    elif mn == "movt" and re.match(rf"^{CORE}, #", ops):
        c = ((consts[dest] & 0xFFFF) | ((imm(ops) & 0xFFFF) << 16)) if dest in consts else None
        fl = MINKEY if dest in may else None
    elif mn in ("movs", "mov") and re.match(rf"^{CORE}, #", ops):
        c, fl = imm(ops) & MASK, None
    elif mn in ("mvn", "mvns") and re.match(rf"^{CORE}, #", ops):
        c, fl = (~imm(ops)) & MASK, None
    elif is_move(mn, ops):
        c, s, fl = consts.get(src), sp.get(src), may.get(src)
    elif mn in ("mov", "movs", "mvn", "mvns") and len(regs) == 3 and CORE_RE.match(src):
        m_sh = re.match(rf"^(lsl|lsr|asr|ror) (?:#(\d+)|({CORE}))$", regs[2])
        if m_sh:
            op_sh, n_imm, r_sh = m_sh.group(1), m_sh.group(2), m_sh.group(3)
            n_val = int(n_imm) if n_imm is not None else (consts[r_sh] & 0xFF if r_sh in consts else None)
            if mn in ("mov", "movs") and n_val == 0:
                c, s, fl = consts.get(src), sp.get(src), may.get(src)
            elif mn in ("mov", "movs") and n_val is None:
                fl = may.get(src)
            else:
                v = shift(op_sh, consts[src], n_val) if src in consts and n_val is not None else None
                c = ((~v) & MASK if mn.startswith("mvn") else v) if v is not None else None
                fl = None
        else:
            fl = None
    elif mn == "mov" and src == "sp":
        s = depth
    elif mn in ("add", "adds", "addw", "sub", "subs", "subw") and re.match(rf"^{CORE}, sp, #", ops):
        s = depth + imm(ops) if mn.startswith("sub") else depth - imm(ops)
    elif mn in ("neg", "negs") and len(regs) == 2 and CORE_RE.match(src):
        c = (-consts[src]) & MASK if src in consts else None
    elif mn in ("rsb", "rsbs") and len(regs) == 3 and CORE_RE.match(src) and regs[2].startswith("#"):
        c = (imm(regs[2]) - consts[src]) & MASK if src in consts else None
    elif mn in ("adds", "subs", "add", "sub", "addw", "subw") and re.match(rf"^{CORE}, (?:{CORE}, )?#", ops):
        k = 1 if mn.startswith("add") else -1
        frm = src if len(regs) == 3 else dest
        c = (consts[frm] + k * imm(ops)) & MASK if frm in consts else None
        s = sp[frm] - k * imm(ops) if frm in sp else None
        if s is None and frm in may:
            delta = k * imm(ops)
            fl = may[frm] if may[frm] in (RECEIVED, MINKEY) else may[frm] + min(0, delta)
    elif mn in ("adds", "subs", "add", "sub") and len(regs) in (2, 3, 4) and re.match(rf"^(?:{CORE}|sp)$", src):
        sh_tail = regs[3] if len(regs) == 4 else None
        a, b = (regs[1], regs[2]) if len(regs) >= 3 else (dest, regs[1])
        if CORE_RE.match(b) or b == "sp":
            k = -1 if mn.startswith("sub") else 1
            va = consts.get(a)
            vb = eval_shift_tail(consts.get(b), sh_tail) if sh_tail else consts.get(b)
            sa = state[0] if a == "sp" else sp.get(a)
            sb = None if sh_tail else (state[0] if b == "sp" else sp.get(b))
            if va is not None and vb is not None:
                c = (va + k * vb) & MASK
            elif sa is not None and vb is not None:
                s = sa - k * signed(vb)
            elif k == 1 and sb is not None and va is not None:
                s = sb - signed(va)
            elif k == -1 and (a == "sp" or may.get(a, RECEIVED) != RECEIVED):
                fl = MINKEY
            elif sh_tail and (b == "sp" or may.get(b, RECEIVED) != RECEIVED):
                fl = MINKEY
            elif k == 1 and ((a in may and vb is not None) or (not sh_tail and b in may and va is not None)):
                if a in may and vb is not None:
                    fl = may[a] if may[a] in (RECEIVED, MINKEY) else may[a] + signed(vb)
                else:
                    fl = may[b] if may[b] in (RECEIVED, MINKEY) else may[b] + signed(va)
    elif mn in ("lsl", "lsls", "lsr", "lsrs", "asr", "asrs", "ror", "rors"):
        if len(regs) == 3 and CORE_RE.match(src):
            n = imm(regs[2]) if regs[2].startswith("#") else (consts[regs[2]] & 0xFF if regs[2] in consts else None)
            if n == 0:
                c, s, fl = consts.get(src), sp.get(src), may.get(src)
            elif n is None:
                fl = may.get(src)
            else:
                c = shift(mn, consts[src], n) if src in consts else None
        elif len(regs) == 2 and CORE_RE.match(src):
            n = consts[src] & 0xFF if src in consts else None
            if n == 0:
                c, s, fl = consts.get(dest), sp.get(dest), may.get(dest)
            elif n is None:
                fl = may.get(dest)
            else:
                c = shift(mn, consts[dest], n) if dest in consts else None
    elif mn in BITS:
        if len(regs) == 2 and CORE_RE.match(src):
            c = BITS[mn](consts[dest], consts[src]) & MASK if dest in consts and src in consts else None
        elif len(regs) == 3 and CORE_RE.match(src):
            vb = imm(regs[2]) & MASK if regs[2].startswith("#") else consts.get(regs[2])
            c = BITS[mn](consts[src], vb) & MASK if src in consts and vb is not None else None
        elif len(regs) == 4 and CORE_RE.match(src) and CORE_RE.match(regs[2]):
            vb = eval_shift_tail(consts.get(regs[2]), regs[3])
            c = BITS[mn](consts[src], vb) & MASK if src in consts and vb is not None else None
    elif mn in UNARY and len(regs) == 2 and CORE_RE.match(src):
        c = UNARY[mn](consts[src]) & MASK if src in consts else None
    if s is not None:
        fl = -s
    elif fl == ():
        rest = ops.split(",", 1)[1] if "," in ops else ""
        srcs = [x for x in re.findall(rf"\b({CORE}|sp)\b", rest) if x == "sp" or x in may]
        if (mn in ("bfc", "bfi") or (mn in ("adds", "add", "subs", "sub", "orrs", "orr", "ands", "and",
                                            "bics", "bic", "orns", "orn") and len(regs) == 2)) and dest in may:
            srcs.append(dest)
        fls = [-state[0] if x == "sp" else may[x] for x in srcs]
        fl = (None if not fls or mn in NOT_ADDRESS else RECEIVED if all(x == RECEIVED for x in fls)
              else min(fls) if mn in ("adds", "add", "addw", "orrs", "orr") else MINKEY)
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
    if mn == "vpop":
        unit, vregs = vreglist(ops)
        return unit * len(vregs) - depth > 0
    if mn in LDM_MNS or mn in STM_MNS:
        base = ops.split(",")[0].rstrip("!").strip()
        s = depth if base == "sp" else sp.get(base)
        hi = 0 if mn in ("ldmdb", "ldmea", "stmdb", "stmfd") else 4 * nregs(ops)
        return hi - s > 0 if s is not None else base in may
    if mn in VLDM_MNS or mn in VSTM_MNS:
        base = ops.split(",")[0].rstrip("!").strip()
        unit, vregs = vreglist(ops)
        s = depth if base == "sp" else sp.get(base)
        hi = 0 if mn in ("vldmdb", "vstmdb") else unit * len(vregs)
        return hi - s > 0 if s is not None else base in may
    if mn not in (LOAD_SINGLE | STORE_SINGLE | STORE_EX | {"ldrd", "strd", "vldr", "vstr"}):
        return False
    pm = parse_mem(ops)
    if pm is None:
        return True
    pre, b, mode, arg, sh = pm
    if mode == "pc":
        return False
    if mn in ("ldrd", "strd"):
        size = 8
    elif mn in ("vldr", "vstr"):
        size = 8 if pre and pre[0].startswith("d") else 4
    elif mn in ("ldr", "ldrt", "ldrex", "str", "strt", "strex"):
        size = 4
    elif mn in ("ldrh", "ldrsh", "ldrht", "ldrsht", "ldrexh", "strh", "strht", "strexh"):
        size = 2
    else:
        size = 1
    if mode in ("imm", "pre", "post"):
        aoff = 0 if mode == "post" else arg
        s = depth if b == "sp" else sp.get(b)
        return aoff - s + size > 0 if s is not None else b in may
    if mode == "reg":
        pairs = ((b, arg, sh),) if sh > 0 or b == "sp" else ((b, arg, 0), (arg, b, 0))
        for br, ir, k in pairs:
            s = depth if br == "sp" else sp.get(br)
            if s is not None:
                if ir not in consts:
                    return True
                off = signed((consts[ir] << k) & MASK) if k else signed(consts[ir])
                return off - s + size > 0
        return b in may or arg in may
    return True


def pc_tail_targets(img, flow, k):
    """For a pop/ldmia-sp!/ldr-post-sp into pc at k, return (const_targets, indirect_sites) when
    an explicit store wrote a non-lr value (not tracing back to entry lr) into the pc slot."""
    _, mn, ops = flow.ins[k]
    depth = flow.state[k][0]
    if mn == "pop" and "pc" in reglist(ops):
        pc_key = 4 * reglist(ops).index("pc") - depth
    elif mn in ("ldmia", "ldm", "ldmfd") and ops.startswith("sp!,") and "pc" in reglist(ops):
        pc_key = 4 * reglist(ops).index("pc") - depth
    elif mn == "ldr" and ops.startswith("pc,"):
        pm = parse_mem(ops)
        if not (pm and pm[1] == "sp" and pm[2] == "post"):
            return [], []
        pc_key = -depth
    else:
        return [], []
    seen, work = set(), [k]
    while work:
        j = work.pop()
        if j in seen:
            continue
        seen.add(j)
        for p in flow.preds[j]:
            if p != ENTRY:
                if flow.outs[p][0] != flow.state[j][0]:
                    return [], []
                work.append(p)
    consts_out, ind_out = [], []
    for x in flow.stores(k, pc_key):
        if not isinstance(x, tuple):
            continue
        si, sreg = x
        if sreg == "lr":
            continue
        origs = flow.origins(si, sreg)
        if origs and all(j == "entry lr" and add == 0 for j, add, _ in origs):
            continue
        t = flow.state[si][1].get(sreg)
        if t is not None and (t & 1) and (t & ~1) in img.funcs:
            consts_out.append(t & ~1)
        else:
            ind_out.append((sreg, si))
    return consts_out, ind_out


def no_stack_args(img, flows):
    """The functions that read no stack argument, so that a bl (or direct blx) to one gives it the
    stack addresses in r0-r3 and FPU argument registers only (step): a function whose depth is the
    same on every path, that touches its stack only below its entry stack pointer (touches_above),
    holds no address at or above it and none that it does not know exactly (a floor is a bound
    below: it may reach above), lets no stack address leave (Flow.escapes), has no unresolved
    computed jump, and whose tail calls (a branch or a computed jump into another function, or a
    bl / direct blx before it pushes a frame) enter only such functions. An indirect register tail
    call (bx rN, or indirect blx before a frame) or a function without code may read them. The
    stack arguments that a function passes to its own calls lie in its frame, below that pointer."""
    ok, tails = set(), {}
    for f in img.starts:
        flow = flows.get(f)
        if flow is None or not flow.ins or flow.state is None or not flow.exact \
                or flow.escaped is not None or flow.unresolved_jump:
            continue
        ts = set(flow.tails)
        for k, insn in enumerate(flow.ins):
            a, mn, ops = insn
            st = flow.state[k]
            out = flow.outs[k]
            if touches_above(insn, st) or any(v <= 0 for v in out[2].values()) \
                    or any(fl != RECEIVED for r, fl in out[3].items() if r not in out[2]):
                break  # an address that it does not know exactly may lie at or above its entry
            if mn == "bx" and ops != "lr":
                break
            if mn == "blx" and st[0] == 0:
                t = st[1].get(ops.strip())
                if t is None or (t & ~1) not in img.funcs:
                    break
                ts.add(enters(img, f, t & ~1, a, call=True))
            if mn == "bl" and st[0] == 0:
                ts.add(enters(img, f, int(ops.split()[0], 16), a, call=True))
            if ((mn == "pop" and "pc" in reglist(ops))
                    or (mn in ("ldmia", "ldm", "ldmfd") and ops.startswith("sp!,") and "pc" in reglist(ops))
                    or (mn == "ldr" and ops.startswith("pc,"))):
                pct, pind = pc_tail_targets(img, flow, k)
                if pind:
                    break
                for pt in pct:
                    ts.add(enters(img, f, pt, a, call=True))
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


def cycle_nodes(succ):
    """Nodes of the directed graph `succ` that lie on at least one cycle (in a strongly connected
    component of size > 1 or with a self-loop), computed by iterative Tarjan's algorithm."""
    n = len(succ)
    index = [-1] * n
    low = [0] * n
    on_stack = [False] * n
    stack = []
    cyc = set()
    next_idx = 0
    for start in range(n):
        if index[start] != -1:
            continue
        frames = [(start, 0)]
        index[start] = low[start] = next_idx
        next_idx += 1
        stack.append(start)
        on_stack[start] = True
        while frames:
            v, ei = frames[-1]
            if ei < len(succ[v]):
                frames[-1] = (v, ei + 1)
                w = succ[v][ei]
                if index[w] == -1:
                    index[w] = low[w] = next_idx
                    next_idx += 1
                    stack.append(w)
                    on_stack[w] = True
                    frames.append((w, 0))
                elif on_stack[w] and index[w] < low[v]:
                    low[v] = index[w]
            else:
                frames.pop()
                if frames:
                    p = frames[-1][0]
                    if low[v] < low[p]:
                        low[p] = low[v]
                if low[v] == index[v]:
                    comp = []
                    while True:
                        u = stack.pop()
                        on_stack[u] = False
                        comp.append(u)
                        if u == v:
                            break
                    if len(comp) > 1 or comp[0] in succ[comp[0]]:
                        cyc.update(comp)
    return cyc


class Flow:
    """The control flow graph of one function, the state at each instruction, and the queries
    that follow every path back from an instruction (module docstring)."""

    def __init__(self, img, f, ins, targets):
        self.img, self.f, self.ins = img, f, ins
        n = len(ins)
        at = {}
        for k, (a, _, _) in enumerate(ins):
            at.setdefault(a, k)  # first instruction at a (inlined outlined bodies share a)
        it_blocks = img.it_blocks.get(f, {})
        it_of = img.it_of.get(f, {})

        def inside(t, a, what):
            e = enters(img, f, t, a)
            if e is not None:  # a tail call (no_stack_args)
                self.tails.add(e)
                return []
            if t not in at:
                raise ToolError(f"{img.label[f]} {a:#x}: {what} {t:#x}, not an instruction of the function")
            j = at[t]
            if j in it_of:
                raise ToolError(f"{img.label[f]} {a:#x}: {what} {t:#x}, inside an IT block")
            return [j]

        def it_next(it_i, cur_k, pol):
            slots = it_blocks[it_i]
            for sk, sp in slots:
                if sk > cur_k and sp == pol:
                    return [sk]
            after = slots[-1][0] + 1
            return [after] if after < n else []

        self.tails = set()
        self.unresolved_jump = False
        self.succ = []
        for k, (a, mn, ops) in enumerate(ins):
            validate_insn(img.label[f], ins[k])
            if mn == "it":
                t_s = it_next(k, k, "T")
                e_s = [] if ops == "al" else it_next(k, k, "E")
                self.succ.append(sorted(set(t_s + e_s)))
                continue
            if k in it_of:
                it_i, pol = it_of[k]
                if modifies_flags(mn, ops):
                    cont = sorted(set(it_next(it_i, k, "T") + it_next(it_i, k, "E")))
                else:
                    cont = it_next(it_i, k, pol)
            else:
                cont = [k + 1] if k + 1 < n else []
            if ((mn in ("mov", "add") and ops.startswith("pc,")) or mn in ("tbb", "tbh")
                    or (mn == "bl" and ops and int(ops.split()[0], 16) in img.switch_helpers)):
                ts = targets.get(a)
                if isinstance(ts, list):
                    s = sorted({j for t in ts for j in inside(t, a, "jump table entry")})
                else:
                    self.unresolved_jump = True
                    s = []
            elif mn in ("bx", "udf", "bkpt") or (mn == "pop" and "pc" in reglist(ops)) \
                    or (mn in LDM_MNS and "pc" in reglist(ops)) or (mn == "ldr" and ops.startswith("pc,")):
                s = []
            elif mn in ("cbz", "cbnz") and "," in ops:
                tk = inside(int(ops.split(",", 1)[1].split()[0], 16), a, "branch to")
                s = cont + tk
            elif COND_BRANCH.match(mn) and ops:
                tk = inside(int(ops.split()[0], 16), a, "branch to")
                s = tk if mn in ("b", "bal") else cont + tk
            else:
                s = cont
            self.succ.append(s)
        self.preds = [[] for _ in range(n)]
        if n:
            self.preds[0].append(ENTRY)
        for k, s in enumerate(self.succ):
            for j in s:
                self.preds[j].append(k)
        self.cycle = cycle_nodes(self.succ)
        self.state = self.depth = self.consts = self.outs = None
        self.exact = False
        self.escaped = None

    def forward(self, budget=None):
        """The state before every instruction (module docstring) and after it."""
        img, ins, succ, n = self.img, self.ins, self.succ, len(self.ins)
        st = [None] * n

        changes = [0] * n
        limit = max(50000, 2000 * n) if budget is None else budget
        steps = 0

        def run(seeds):
            nonlocal steps
            work = deque(seeds)
            in_work = [False] * n
            for k in seeds:
                in_work[k] = True
            while work:
                steps += 1
                if steps > limit:
                    raise ToolError(f"{img.label[self.f]}: dataflow iteration exceeded budget ({limit} steps)")
                k = work.popleft()
                in_work[k] = False
                out = step(img, ins[k], st[k])
                for s in succ[k]:
                    new = out if st[s] is None else join(st[s], out)
                    if new != st[s]:
                        if new[0] > 0x10000:
                            raise ToolError(f"{img.label[self.f]} {ins[s][0]:#x}: the frame grows without bound")
                        if st[s] is not None and s in self.cycle:
                            changes[s] += 1
                            if changes[s] > 8:
                                new = widen(st[s], new)
                        st[s] = new
                        if not in_work[s]:
                            work.append(s)
                            in_work[s] = True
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
            if mn in ("bl", "blx") and not (mn == "bl" and ops and int(ops.split()[0], 16) in self.img.switch_helpers):
                fls += [may[r] for r in ARGS + VCLOBBER if r in may]
                fls += [fl for key, fl in spw.items() if type(key) is tuple or key >= -st[0]]
            if is_store(mn) and stack_writes(self.ins[k], st) == []:
                for r in store_src_regs(mn, ops):
                    if r == "sp":
                        fls.append(-st[0])
                    elif VREG_RE.match(r):
                        if (vf := vreg_alias_fl(may, r)) is not None:
                            fls.append(vf)
                    elif r in may:
                        fls.append(may[r])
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
            if mn == "bl" and ops and int(ops.split()[0], 16) in self.img.switch_helpers:
                return "call" if reg == "lr" else None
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
            pm = parse_mem(ops)
            if not pm or (reg is not None and pm[0][0] != reg):
                return None
            _, b, mode, arg, sh = pm
            if mode in ("imm", "pre", "post"):
                aoff = 0 if mode == "post" else arg
                s = depth if b == "sp" else sp.get(b)
                return aoff - s if s is not None else None
            if mode == "reg":
                pairs = ((b, arg, sh),) if sh > 0 or b == "sp" else ((b, arg, 0), (arg, b, 0))
                for br, ir, k in pairs:
                    s = depth if br == "sp" else sp.get(br)
                    if s is not None and ir in consts:
                        off = signed((consts[ir] << k) & MASK) if k else signed(consts[ir])
                        return off - s
            return None
        if mn == "ldrd":
            pm = parse_mem(ops)
            if not pm or reg not in pm[0] or pm[2] not in ("imm", "pre", "post"):
                return None
            aoff = 0 if pm[2] == "post" else pm[3]
            s = depth if pm[1] == "sp" else sp.get(pm[1])
            return (aoff + 4 * pm[0].index(reg) - s) if s is not None else None
        regs = reglist(ops) if (mn == "pop" or mn in LDM_MNS) else []
        if reg not in regs:
            return None
        if mn == "pop":
            return 4 * regs.index(reg) - depth
        base = ops.split(",")[0].rstrip("!").strip()
        s = depth if base == "sp" else sp.get(base)
        if s is None:
            return None
        boff = -4 * len(regs) if mn in ("ldmdb", "ldmea") else 0
        return boff + 4 * regs.index(reg) - s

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
                        return (i, reg) if whole else "a byte, halfword, unaligned, exclusive or FPU store"
            esc = self.escaped is not None and key >= self.escaped
            if esc and mn in ("bl", "blx") and not (mn == "bl" and self.ins[i][2]
                                                    and int(self.ins[i][2].split()[0], 16) in self.img.switch_helpers):
                return "a call, after a stack address at or below the word escaped"
            if esc and w == [] and is_store(mn):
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
        constants, the base written back by pre/post-indexed loads/stores or ldm/stm/vldm/vstm
        with "!" (base +/- unit*n; in a loop the chain grows past eight steps and is lost) and the
        stack words that the function wrote are followed (stores)."""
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
        if mn == "clobber_lr":
            return {("lost: lr overwritten by bl to an outlined function", 0, None)}
        regs = [x.strip() for x in ops.split(",")]
        consts = self.consts[d]
        if mn in ("adds", "subs", "add", "sub", "addw", "subw") and re.match(rf"^{CORE}, (?:{CORE}, )?#", ops):
            sign = 1 if mn.startswith("add") else -1
            src = regs[1] if len(regs) == 3 else regs[0]
            return {(j, a + sign * imm(ops), r) for j, a, r in self.origins(d, src, hops + 1)}
        if mn in ("adds", "subs", "add", "sub") and len(regs) in (2, 3, 4) and CORE_RE.match(regs[1]):
            sh_tail = regs[3] if len(regs) == 4 else None
            a, b = (regs[1], regs[2]) if len(regs) >= 3 else (regs[0], regs[1])
            if CORE_RE.match(b):
                sign = -1 if mn.startswith("sub") else 1
                vb = eval_shift_tail(consts.get(b), sh_tail) if sh_tail else consts.get(b)
                if vb is not None and a not in consts:
                    return {(j, x + sign * signed(vb), r) for j, x, r in self.origins(d, a, hops + 1)}
                if sign == 1 and not sh_tail and a in consts and b not in consts:
                    return {(j, x + signed(consts[a]), r) for j, x, r in self.origins(d, b, hops + 1)}
            return {(d, 0, reg)}
        if is_move(mn, ops):
            return self.origins(d, regs[1], hops + 1)
        if mn in (LOAD_SINGLE | STORE_SINGLE | STORE_EX | {"ldrd", "strd", "vldr", "vstr"}):
            pm = parse_mem(ops)
            if pm and pm[2] in ("pre", "post") and pm[1] == reg and (mn not in (LOAD_SINGLE | {"ldrd"}) or reg not in pm[0]):
                return {(j, a + pm[3], r) for j, a, r in self.origins(d, reg, hops + 1)}
        if mn in (LDM_MNS | STM_MNS | VLDM_MNS | VSTM_MNS) and "!" in ops:
            base = ops.split(",")[0].rstrip("!").strip()
            loaded = reglist(ops) if mn in LDM_MNS else []
            if base == reg and reg not in loaded:
                unit, n = (vreglist(ops)[0], len(vreglist(ops)[1])) if mn in (VLDM_MNS | VSTM_MNS) else (4, nregs(ops))
                wb = -unit * n if mn in ("ldmdb", "ldmea", "stmdb", "stmfd", "vldmdb", "vstmdb") else unit * n
                return {(j, a + wb, r) for j, a, r in self.origins(d, reg, hops + 1)}
        key = self.read_key(d, reg)
        if key is None:
            if mn in ("ldr", "ldrd") or mn in LDM_MNS:
                pm = parse_mem(ops) if mn in ("ldr", "ldrd") else None
                base_regs = ({pm[1]} | ({pm[3]} if pm[2] == "reg" else set())) if pm else \
                            set(re.findall(rf"\b{CORE}\b", ops.split(",")[0]))
                if base_regs & self.state[d][3].keys():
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
        `ldr rN, [rB, rI[, lsl #k]]` with rI a constant, `ldrd`, or reg's word of `ldm* rB, {...}`);
        None for another instruction or an offset that the tool does not compute."""
        if not isinstance(j, int):
            return None
        mn, ops = self.ins[j][1], self.ins[j][2]
        if mn in LDM_MNS:
            regs = reglist(ops)
            base = ops.split(",")[0].rstrip("!").strip()
            if reg not in regs or not CORE_RE.match(base):
                return None
            boff = -4 * len(regs) if mn in ("ldmdb", "ldmea") else 0
            return base, boff + 4 * regs.index(reg)
        if mn == "ldrd":
            pm = parse_mem(ops)
            if not pm or reg not in pm[0] or pm[2] not in ("imm", "pre", "post") or not CORE_RE.match(pm[1]):
                return None
            aoff = 0 if pm[2] == "post" else pm[3]
            return pm[1], aoff + 4 * pm[0].index(reg)
        if mn != "ldr":
            return None
        pm = parse_mem(ops)
        if not pm or (reg is not None and pm[0][0] != reg):
            return None
        _, b, mode, arg, sh = pm
        if mode in ("imm", "pre", "post") and CORE_RE.match(b):
            return b, (0 if mode == "post" else arg)
        if mode == "reg" and self.consts is not None:
            c = self.consts[j]
            if CORE_RE.match(b) and arg in c:
                return b, (signed((c[arg] << sh) & MASK) if sh else signed(c[arg]))
            if sh == 0 and CORE_RE.match(arg) and b in c:
                return arg, signed(c[b])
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
            if (mn in ("mov", "add") and ops.startswith("pc,")) or mn in ("tbb", "tbh"):
                reg = ops.split(",")[1].strip() if mn in ("mov", "add") else ops
                jumps.append((f, addr, depth, k, reg, mn))
            elif re.match(r"sp\b", ops) and mn not in SP_READS:
                # Every instruction that writes sp: the forms that step() models, else the tool stops.
                if mn in ("add", "adds", "addw", "sub", "subs", "subw") and re.match(r"^sp, (?:sp, )?#\d+$", ops):
                    pass
                elif mn in ("add", "adds", "sub", "subs") and re.match(rf"^sp, (?:sp, )?{CORE}(?:, (?:lsl|lsr|asr|ror) #\d+)?$", ops):
                    parts = [x.strip() for x in ops.split(",")]
                    rm = parts[2] if len(parts) >= 3 and parts[1] == "sp" else parts[1]
                    if consts.get(rm) is None:
                        raise ToolError(f"{img.label[f]} {addr:#x}: {mn} {ops}: register value unknown")
                elif mn == "mov" and re.match(rf"^sp, {CORE}$", ops):
                    r = ops.split(",")[1].strip()
                    if r not in sp and addr not in switches:
                        raise ToolError(f"{img.label[f]} {addr:#x}: mov {ops}: {r} is not derived from the stack "
                                        "pointer on every path, and the site is not a [switch] entry")
                else:
                    raise ToolError(f"{img.label[f]} {addr:#x}: {mn} {ops}: a write of sp that the tool does not model")
            elif mn == "bx":
                if ops != "lr":
                    sites.append((f, addr, depth, ops, k, "tail"))
            elif ((mn == "pop" and "pc" in reglist(ops))
                  or (mn in ("ldmia", "ldm", "ldmfd") and ops.startswith("sp!,") and "pc" in reglist(ops))
                  or (mn == "ldr" and ops.startswith("pc,"))):
                pct, pind = pc_tail_targets(img, flow, k)
                for pt in pct:
                    if pt in img.outlined:
                        raise ToolError(f"{img.label[f]} {addr:#x}: tail jump via {mn} into outlined function {img.label[pt]}")
                    calls[f].append((outs[k][0], pt, addr))
                for sreg, si in pind:
                    sites.append((f, addr, outs[k][0], sreg, si, "tail"))
            elif mn == "bl":
                c = enters(img, f, int(ops.split()[0], 16), addr, call=True)
                if c in img.outlined:
                    raise ToolError(f"{img.label[f]} {addr:#x}: uninlined call to outlined function {img.label[c]}")
                if c is not None:
                    calls[f].append((depth, c, addr))
                    if c in img.switch_helpers:
                        jumps.append((f, addr, depth, k, img.switch_helpers[c][0], mn))
            elif mn == "blx":
                t = consts.get(ops.strip())
                if t is not None and (t & ~1) in img.funcs:
                    if (t & ~1) in img.outlined:
                        raise ToolError(f"{img.label[f]} {addr:#x}: indirect call to outlined function {img.label[t & ~1]}")
                    calls[f].append((depth, t & ~1, addr))
                else:
                    sites.append((f, addr, depth, ops.strip(), k, "call"))
            elif mn in ("cbz", "cbnz") and "," in ops:
                c = enters(img, f, int(ops.split(",", 1)[1].split()[0], 16), addr)
                if c in img.outlined:
                    raise ToolError(f"{img.label[f]} {addr:#x}: uninlined branch to outlined function {img.label[c]}")
                if c is not None:
                    calls[f].append((depth, c, addr))
            elif COND_BRANCH.match(mn) and ops:
                c = enters(img, f, int(ops.split()[0], 16), addr)
                if c in img.outlined:
                    raise ToolError(f"{img.label[f]} {addr:#x}: uninlined branch to outlined function {img.label[c]}")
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


_DWARF_DYN_RE = re.compile(r"^(?:&mut |&|\*mut |\*const )?dyn (.+)$")
_DWARF_LEAF_TAGS = frozenset({"DW_TAG_base_type", "DW_TAG_enumeration_type", "DW_TAG_unspecified_type"})
_DWARF_WRAP_TAGS = frozenset({
    "DW_TAG_pointer_type", "DW_TAG_reference_type", "DW_TAG_rvalue_reference_type",
    "DW_TAG_const_type", "DW_TAG_volatile_type", "DW_TAG_restrict_type",
    "DW_TAG_atomic_type", "DW_TAG_typedef",
})
_DWARF_AGG_TAGS = frozenset({"DW_TAG_structure_type", "DW_TAG_union_type", "DW_TAG_class_type"})
_DWARF_AGG_SKIP = frozenset({
    "DW_TAG_subprogram", "DW_TAG_template_type_param", "DW_TAG_template_value_param",
    "DW_TAG_structure_type", "DW_TAG_union_type", "DW_TAG_class_type",
    "DW_TAG_enumeration_type", "DW_TAG_typedef", "DW_TAG_variable",
    "DW_TAG_imported_declaration", "DW_TAG_imported_module", "DW_TAG_GNU_template_parameter_pack",
})


def dwarf_type_traits(d, root_t):
    """All normalized `dyn` traits reachable from DWARF type DIE `root_t`. Walks nested structs,
    unions, classes, enum variants, arrays, pointers, references, qualifiers, typedefs, and
    subroutine types with a cycle-safe visited set. Fails closed with ToolError on any unhandled
    type tag or structural child tag rather than skipping it silently."""
    out, seen, stack = set(), set(), [root_t]
    while stack:
        cur = stack.pop()
        if cur is None or cur in seen:
            continue
        seen.add(cur)
        die = d.dies[cur]
        tag = die["tag"]
        mm = _DWARF_DYN_RE.match(d.name(cur))
        if mm:
            out.add(norm_trait(mm.group(1)))
            continue
        if tag in _DWARF_LEAF_TAGS:
            continue
        if tag in _DWARF_WRAP_TAGS:
            nxt = d.ref(cur)
            if nxt is not None:
                stack.append(nxt)
            continue
        if tag == "DW_TAG_array_type":
            for ch in die["children"]:
                ct = d.dies[ch]["tag"]
                if ct not in ("DW_TAG_subrange_type", "DW_TAG_enumeration_type"):
                    raise ToolError(f"dwarf_info: unhandled child tag {ct} of {tag} at DIE {cur:#x}")
            nxt = d.ref(cur)
            if nxt is not None:
                stack.append(nxt)
            continue
        if tag in _DWARF_AGG_TAGS:
            for ch in die["children"]:
                ct = d.dies[ch]["tag"]
                if ct in ("DW_TAG_member", "DW_TAG_inheritance"):
                    mt = d.ref(ch)
                    if mt is None:
                        raise ToolError(f"dwarf_info: {ct} without DW_AT_type at DIE {ch:#x}")
                    stack.append(mt)
                elif ct in ("DW_TAG_variant_part", "DW_TAG_variant"):
                    stack.append(ch)
                elif ct not in _DWARF_AGG_SKIP:
                    raise ToolError(f"dwarf_info: unhandled child tag {ct} of {tag} at DIE {cur:#x}")
            continue
        if tag in ("DW_TAG_variant_part", "DW_TAG_variant"):
            for ch in die["children"]:
                ct = d.dies[ch]["tag"]
                if ct == "DW_TAG_member":
                    mt = d.ref(ch)
                    if mt is None:
                        raise ToolError(f"dwarf_info: {ct} without DW_AT_type at DIE {ch:#x}")
                    stack.append(mt)
                elif ct in ("DW_TAG_variant", "DW_TAG_variant_part"):
                    stack.append(ch)
                else:
                    raise ToolError(f"dwarf_info: unhandled child tag {ct} of {tag} at DIE {cur:#x}")
            continue
        if tag == "DW_TAG_subroutine_type":
            nxt = d.ref(cur)
            if nxt is not None:
                stack.append(nxt)
            for ch in die["children"]:
                ct = d.dies[ch]["tag"]
                if ct == "DW_TAG_formal_parameter":
                    mt = d.ref(ch)
                    if mt is not None:
                        stack.append(mt)
                elif ct != "DW_TAG_unspecified_parameters":
                    raise ToolError(f"dwarf_info: unhandled child tag {ct} of {tag} at DIE {cur:#x}")
            continue
        raise ToolError(f"dwarf_info: unhandled DWARF type tag {tag} at DIE {cur:#x}")
    return out


def dwarf_type_ref(d, off):
    """Return DW_AT_type of DIE `off`, following DW_AT_abstract_origin / DW_AT_specification
    chains (for concrete out-of-line instances of inlined subprograms, variables, and params)."""
    t, cur, seen = d.ref(off), off, {off}
    while t is None:
        nxt = d.ref(cur, "DW_AT_abstract_origin")
        if nxt is None:
            nxt = d.ref(cur, "DW_AT_specification")
        if nxt is None or nxt in seen:
            break
        seen.add(nxt)
        cur = nxt
        t = d.ref(cur)
    return t


def dwarf_subprogram_rets(d):
    """Map each subprogram low_pc (Thumb bit cleared) to its qualified DWARF return type name,
    following DW_AT_abstract_origin / DW_AT_specification so out-of-line inlined closures keep
    their real Fn* Output type instead of collapsing to '()'."""
    def qualname(off):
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
            t = dwarf_type_ref(d, off)
            rets.setdefault(low, qualname(t) if t is not None else "()")
    return rets


def dwarf_info(dwarf_elf, img, readelf):
    """Vtable views (expand_vtables), the dyn traits of each function of img, and the verified
    static globals of img holding dyn traits."""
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
    rets = dwarf_subprogram_rets(d)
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
    # Verified static global objects: map DWARF DW_TAG_variable DW_OP_addr -> img OBJECT symbols.
    same_elf = dimg.data == img.elf.data
    dobjs = defaultdict(set)
    for sym in dimg.symbols:
        if sym.type == 1 and sym.size:
            dobjs[sym.value].add(sym.name)
    dobj_dem = size.Demangler(None).demangle(sorted({n for s in dobjs.values() for n in s}))
    iobjs = defaultdict(list)
    idem = size.Demangler(None).demangle(sorted({s.name for s in img.elf.symbols if s.type == 1 and s.size}))
    for sym in img.elf.symbols:
        if sym.type == 1 and sym.size:
            iobjs[idem.get(sym.name) or sym.name].append((sym.value, sym.size))
    globals_traits = []
    seen_glob = set()
    for off, die in d.dies.items():
        if die["tag"] == "DW_TAG_variable" and not d.name(off).endswith("::{vtable}"):
            m = re.search(r"\(DW_OP_addr: ([0-9a-f]+)\)$", die.get("DW_AT_location", ""))
            t = d.ref(off) if m else None
            if m and t is not None:
                gts = frozenset(dwarf_type_traits(d, t))
                if gts:
                    da, dsz = int(m.group(1), 16), d.size(t)
                    mapped = []
                    if same_elf and dsz:
                        mapped.append((da, dsz))
                    else:
                        for dn in dobjs.get(da, ()):
                            for ia, isz in iobjs.get(dobj_dem.get(dn) or dn, ()):
                                if not dsz or isz == dsz:
                                    mapped.append((ia, isz))
                    for ia, isz in mapped:
                        key = (ia, isz, gts)
                        if key not in seen_glob:
                            seen_glob.add(key)
                            globals_traits.append(key)
        if die["tag"] != "DW_TAG_subprogram" or "DW_AT_low_pc" not in die:
            continue
        lows = carry(int(re.match(r"(0x[0-9a-f]+)", die["DW_AT_low_pc"]).group(1), 16) & ~1)
        if not lows:
            continue
        found = set()
        rt = dwarf_type_ref(d, off)
        if rt is not None:
            found |= dwarf_type_traits(d, rt)
        stack = list(die["children"])
        while stack:
            c = stack.pop()
            cd = d.dies[c]
            stack.extend(cd["children"])
            if cd["tag"] not in ("DW_TAG_variable", "DW_TAG_formal_parameter"):
                continue
            t = dwarf_type_ref(d, c)
            if t is not None:
                found |= dwarf_type_traits(d, t)
        for low in lows:
            traits[low] |= found
    return vtables, traits, globals_traits


class Bound:
    """Call graph with the register calls resolved, and the depth queries over it."""

    def __init__(self, img, assume, vtables=(), traits=None, tables=None, globals_traits=()):
        self.img, self.assume = img, assume
        self.vtables, self.traits = list(vtables), traits or {}
        self.globals = list(globals_traits)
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
        lits = set()
        for ins in img.code.values():
            for a, mn, ops in ins:
                if mn in ("ldr", "vldr") and "[pc" in ops:
                    pm = parse_mem(ops)
                    if pm and pm[2] == "pc":
                        lits.add(((a + 4) & ~3) + pm[3])
                elif mn in ("add", "addw", "subw") and re.match(rf"^{CORE}, pc, #", ops):
                    lits.add(((a + 4) & ~3) + (-imm(ops) if mn == "subw" else imm(ops)))
                elif mn == "adr" and re.match(rf"^{CORE}, #", ops):
                    lits.add(((a + 4) & ~3) + imm(ops))
        self.literals = sorted(lits)
        self.jump_addrs = {a for ins in img.code.values() for a, mn, ops in ins
                           if (mn in ("mov", "add") and ops.startswith("pc,")) or mn in ("tbb", "tbh")
                           or (mn == "bl" and ops and int(ops.split()[0], 16) in img.switch_helpers)}
        self.jump_entries = {self.jump_key(k): v for k, v in assume.get("jump", {}).items()}
        self.switches = {self.switch_key(k) for k in assume.get("switch", {})}
        # The tables are read on the graph without their own edges, then again with them; they
        # must not change.
        targets = {}
        for _ in range(4):
            self.flow = {f: Flow(img, f, ins, targets) for f, ins in img.code.items() if f not in img.outlined}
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
        # The callees that read no stack argument narrow what a call gives (step, no_stack_args):
        # found on the flows that assume none, then on the flows that assume those found, until
        # they stay the same (fewer addresses given, fewer leave: the set only grows).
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
                if c in img.outlined:
                    raise ToolError(f"{img.label[f]} {addr:#x}: resolved call targets outlined function {img.label[c]}")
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
                    if c in img.outlined:
                        raise ToolError(f"{img.label[f]} {addr:#x}: jump table entry targets outlined function {img.label[c]}")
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
            fs = set(self.img.by_name[n])
            if fs & self.img.outlined:
                raise ToolError(f"{what}: {n} is an outlined function")
            out |= fs
        return out

    def function(self, name, key):
        fs = sorted({f for f in self.img.starts if self.img.label[f] == name} | set(self.img.by_name.get(name, [])))
        if len(fs) != 1:
            raise ToolError(f"assume site {key}: {len(fs)} functions named {name!r}")
        if fs[0] in self.img.outlined:
            raise ToolError(f"assume site {key}: {name} is an outlined function")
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
        mn, ops_j = ins[k][1], ins[k][2]
        if mn == "bl" and ops_j and (sw := img.switch_helpers.get(int(ops_j.split()[0], 16))):
            hname, w, is_signed = sw
            start = addr + 4
            end = self.inline_end(f, k, start)
            data = img.read(start, end - start) if end > start else None
            if not data:
                raise ToolError(f"{img.label[f]} {addr:#x}: inline switch table for {hname} is unreadable")
            out = [addr + 4 + 2 * int.from_bytes(data[i:i + w], "little", signed=is_signed)
                   for i in range(0, len(data) - w + 1, w)]
            while out and len(out) * w >= len(data) - 3 + w and start <= out[-1] < end:
                out.pop()
            if not out:
                raise ToolError(f"{img.label[f]} {addr:#x}: inline switch table for {hname} is empty")
            return self.first_entries(addr, out)
        if mn in ("tbb", "tbh"):
            w = 1 if mn == "tbb" else 2
            m_pc = re.match(rf"^\[pc, {CORE}\]$", ops_j) if w == 1 else re.match(rf"^\[pc, {CORE}, lsl #1\]$", ops_j)
            if m_pc:
                start = addr + 4
                end = self.inline_end(f, k, start)
                data = img.read(start, end - start) if end > start else None
                if not data:
                    return None
                out = [addr + 4 + 2 * int.from_bytes(data[i:i + w], "little") for i in range(0, len(data) - w + 1, w)]
                while out and len(out) * w >= len(data) - 3 + w and start <= out[-1] < end:
                    out.pop()
                return self.first_entries(addr, out)
            entry = self.jump_entries.get(addr)
            if entry is None:
                return None
            mb = re.match(rf"^\[({CORE}), {CORE}(?:, lsl #1)?\]$", ops_j)
            if not mb:
                return None
            jt = flow.def_index(k, mb.group(1))
            if jt is None:
                raise ToolError(f"assume jump {addr:#x}: no table base loaded before {mn}")
            jmn, jops = ins[jt][1], ins[jt][2]
            if jmn == "ldr" and "[pc" in jops:
                pm = parse_mem(jops)
                start = img.word(((ins[jt][0] + 4) & ~3) + pm[3]) if pm and pm[2] == "pc" else None
            elif jmn in ("add", "addw", "adr") and ("pc, #" in jops or jmn == "adr"):
                start = ((ins[jt][0] + 4) & ~3) + imm(jops)
            else:
                start = None
            if start is None:
                raise ToolError(f"assume jump {addr:#x}: table base unknown before {mn}")
            data = img.read(start, w * entry["entries"])
            if data is None:
                raise ToolError(f"assume jump {addr:#x}: the table at {start:#x} is not in the image")
            return [addr + 4 + 2 * int.from_bytes(data[i:i + w], "little") for i in range(0, len(data), w)]
        reg = ops_j.split(",")[1].strip()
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

    def _verified_global(self, base, off, tset):
        """Whether [base + off, base + off + 4) lies inside a DWARF-verified static global whose
        walked dyn traits are all covered by tset."""
        tkeys = {norm_trait(t) for t in tset}
        at = base + off
        return any(ga <= at and at + 4 <= ga + gs and gt and gt <= tkeys for ga, gs, gt in self.globals)

    def vt_sources(self, f, k, reg, tset, hops=0, off=None):
        """(vtable, add) pairs that the vtable pointer in reg before instruction k of f can be, add
        being the constant added to it (module docstring). Each origin of the value (origins) must
        be one whose static type is covered by tset or yields a known vtable: an argument or stack
        argument, a local stack address (as base of a load), a DWARF-verified static global whose
        walked traits lie in tset (as base of a load), a word loaded through a verified base
        (checking supertrait pointers at every hop), or a constant inside a known vtable.
        Unattributed for every other origin — a call's result, a lost/escaped origin, a constant
        outside any verified vtable or global, a chain of more than eight loads, or an unmodeled
        load or computed value — both for the vtable pointer itself and for any base pointer it is
        loaded through."""
        flow, img, out = self.flow[f], self.img, {}
        what = "the vtable pointer" if off is None else f"the base of the load at +{off}"
        for j, add, r in flow.origins(k, reg):
            why, vs = None, []
            if j == "stack argument" or j in ENTRY_ARGS:
                vs = [(v, 0) for v in self.trait_vtables(f, tset)]
            elif isinstance(j, str):
                why = {"call": "a call's result"}.get(j, j)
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
                    if not vs and not (off is not None and self._verified_global(c + add, off, tset)):
                        why = f"the constant {c:#x} at {a:#x}, inside no verified vtable or global"
                elif flow.stack_address(j, r):
                    if off is None:
                        why = f"the stack address that {a:#x} computes"
                else:
                    is_ld = mn in ("ldr", "ldrd") or mn in LDM_MNS
                    why = f"{mn} {ops} at {a:#x}, " + ("a load at an offset that the tool does not know"
                                                         if is_ld else "a value that it computes")
            if why is not None:
                raise Unattributed(f"{img.label[f]} {flow.ins[k][0]:#x}: {what} in {reg} comes from {why}")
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
        if mn == "ldr" and "[pc" in ops:
            pm = parse_mem(ops)
            w = img.word(((a + 4) & ~3) + pm[3]) if pm and pm[2] == "pc" else None
            return ([w & ~1], "literal function address") if w and (w & ~1) in img.funcs else None
        if mn in ("movw", "movt") and (w := flow.result(d, reg)) is not None and (w & 1) and (w & ~1) in img.funcs:
            return [w & ~1], "constant function address"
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
        if mn in ("ldr", "ldrd") or mn in LDM_MNS:
            pm = parse_mem(ops) if mn in ("ldr", "ldrd") else None
            base_regs = ({pm[1]} | ({pm[3]} if pm[2] == "reg" else set())) if pm else \
                        set(re.findall(rf"\b{CORE}\b", ops.split(",")[0]))
            if base_regs & flow.state[d][3].keys():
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
        # Last index per address: an inlined outlined bl->b/bx ends with its call instruction at addr.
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

    def reaches_fpu(self, start_f, skip):
        """Whether start_f or any reachable callee (under context rules, outside skip) uses FPU."""
        seen, work = set(), [(start_f, frozenset())]
        while work:
            key = work.pop()
            if key in seen:
                continue
            seen.add(key)
            f, ctx = key
            if f in self.img.fpu_funcs:
                return True
            own, sub = self.own_calls(f, ctx)
            for _, callee, _ in own:
                if callee in self.img.funcs and callee not in skip:
                    work.append((callee, sub))
        return False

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
            if a in img.outlined:
                raise ToolError(f"roots: {r} is an outlined function")
            roots[r] = {"depth": total(a), "chain": self.chain(a, best),
                        "depth_interruptible": total_int(a), "chain_interruptible": self.chain(a, best_int)}
        stacks = {}
        st = assume.get("stacks", {})
        if "psp" in st:
            c = st["psp"]
            for r in c["roots"]:
                a = img.by_name[r][0]
                lk, it = roots[r]["depth"], roots[r]["depth_interruptible"]
                fpu = self.reaches_fpu(a, gone)
                int_allow = c.get("interrupt_fpu", c["interrupt"]) if fpu else c["interrupt"]
                lk_base = c.get("locked_interrupt", 0)
                lk_allow = c.get("locked_interrupt_fpu", lk_base) if fpu else lk_base
                entry = {"size": c["size"], "locked_path": lk, "interruptible_path": it,
                         "interrupt": int_allow, "bound": max(lk + lk_allow, it + int_allow)}
                if "locked_interrupt" in c or "locked_interrupt_fpu" in c:
                    entry["locked_interrupt"] = lk_allow
                stacks[f"psp {r}"] = entry
        if "msp" in st:
            c = st["msp"]
            nest = c["nest"]
            nest_fpu = c.get("nest_fpu", nest)
            level, level_nests, total_msp = [], [], 0
            n_lv = len(c["levels"])
            for idx, lv in enumerate(c["levels"]):
                preemptable = idx < n_lv - 1
                pick = max(
                    (roots[h]["depth"] + ((nest_fpu if self.reaches_fpu(img.by_name[h][0], gone) else nest)
                                          if preemptable else 0),
                     roots[h]["depth"], h,
                     (nest_fpu if self.reaches_fpu(img.by_name[h][0], gone) else nest) if preemptable else 0)
                    for h in lv)
                total_msp += pick[0]
                level.append((pick[1], pick[2]))
                level_nests.append(pick[3])
            entry = {"size": c["size"], "levels": level, "nest": nest, "bound": total_msp}
            if "nest_fpu" in c:
                entry["nest_fpu"] = nest_fpu
                entry["level_nests"] = level_nests
            stacks["msp"] = entry
        queries = {}
        for n in through:
            targets = self.functions([n], "--through")
            tt, ch = self.through(gone, targets, total, best)
            tti, chi = self.through(self.locked | gone, targets, total_int, best_int)
            # A function below the PSP root, or the MSP root that reaches it.
            psp_roots = st.get("psp", {}).get("roots", [])
            starts = [r for r in psp_roots] + [h for lv in st.get("msp", {}).get("levels", []) for h in lv]
            best_root = max(starts, key=lambda r: tt(img.by_name[r][0]))
            a = img.by_name[best_root][0]
            lk, it = tt(a), tti(a)
            if best_root in psp_roots:
                pc = st["psp"]
                fpu = self.reaches_fpu(a, gone)
                allow_it = pc.get("interrupt_fpu", pc["interrupt"]) if fpu else pc["interrupt"]
                lk_base = pc.get("locked_interrupt", 0)
                allow_lk = pc.get("locked_interrupt_fpu", lk_base) if fpu else lk_base
            else:
                allow_it = allow_lk = 0
            queries[n] = {"root": best_root, "locked_path": lk, "interruptible_path": it,
                          "bound": max(lk + allow_lk, it + allow_it) if lk > 0 else None, "chain": ch(a), "chain_interruptible": chi(a)}
        return {"stacks": stacks, "what_if_without": list(without), "what_if_frames": dict(frames or {}), "through": queries,
                "locked": sorted(img.label[a] for a in self.locked), "roots": roots,
                "resolved": [(img.label[f], hex(a), d, [img.label[c] for c in cs], how, kind)
                             for f, a, d, cs, how, kind in self.resolved],
                "unresolved": self.unresolved,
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
    vtables, traits, globals_traits = dwarf_info(dwarf, img, arm_tool("readelf"))
    if entry := assume.get("monomorphic_dwarf_entry"):
        # A statically dispatched application may have no vtable. Require a
        # mapped Rust subprogram DIE as positive evidence for the DWARF, and
        # reject this mode as soon as any linked function or global uses dyn.
        addresses = img.by_name.get(entry, [])
        if (len(addresses) != 1 or addresses[0] not in traits or vtables
                or any(traits.values()) or globals_traits):
            raise ToolError(f"{dwarf}: expected full monomorphic Rust DWARF including {entry}")
    elif not vtables:
        raise ToolError(f"{dwarf}: no vtable in its DWARF; pass a full-DWARF build of the same commit as --dwarf")
    b = Bound(img, assume, vtables, traits, globals_traits=globals_traits)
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
        if "interrupt" in v:
            lk_part = f"{v['locked_path']} + {v['locked_interrupt']}" if v.get("locked_interrupt") else f"{v['locked_path']}"
            detail = f"deepest {lk_part}, interruptible {v['interruptible_path']} + {v['interrupt']}"
        elif "nest_fpu" in v:
            detail = ", ".join(f"{h} {d}" + (f"+{nf}" if nf else "")
                               for (d, h), nf in zip(v["levels"], v["level_nests"]))
        else:
            detail = ", ".join(f"{h} {d}" for d, h in v["levels"]) + f", nest {v['nest']}"
        state = "within" if v["bound"] <= v["size"] else f"OVER by {v['bound'] - v['size']} B"
        print(f"{k}: bound {v['bound']} B of {v['size']} B ({detail}): {state}")
        if v["bound"] > v["size"]:
            over.append(k)
    named = sum(1 for v in vtables if v.get("how") == "DWARF")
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
    def __init__(self, funcs, code, words=None, tables=None, mem=None, names=None):
        self._index({a: v for a, v in funcs.items()}, {a: v[0] for a, v in funcs.items()}, names)
        for a, ins in code.items():
            self.code[a] = [(x, mn, canon(ops)) for x, mn, ops in ins]
        self._normalize_code()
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
    # alias names: a weak-alias symbol at leaf's address resolves as a root
    alias_img = FakeImage(funcs, code, words,
                          names={a: {v[0]} | ({"leaf_alias"} if a == L else set()) for a, v in funcs.items()})
    check("root by alias name", bound({**base, "roots": ["root", "leaf_alias"]}, alias_img).run()["roots"]["leaf_alias"]["depth"], 8)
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
    controls(check, raises, failures)
    for f in failures:
        print("selftest:", f)
    print(f"selftest: {'FAILED' if failures else 'passed'} ({len(failures)} failures)")
    return 1 if failures else 0


CONTROLS = ("control_branch", "control_mov_sp", "control_vtables", "control_views", "control_join", "control_through",
            "control_provenance", "control_sp_register", "control_prefix", "control_spill_kill",
            "control_lost_base", "control_escape", "control_negative_offset", "control_arch", "control_jump_entries",
            "control_writeback", "control_writeback_count", "control_quiet_callee", "control_reading_callee",
            "control_it_block", "control_tb_jump", "control_t2_frames", "control_fpu_frame", "control_ldrd_strd",
            "control_t2_mem_wb", "control_t2_wide_ops", "control_conservative_default", "control_fpu_ext_frame",
            "control_basepri_lock", "control_t2_writeback", "control_t2_quiet_callee",
            "control_outlined_inline", "control_outlined_refuse", "control_compiler_helpers",
            "control_vmov_taint", "control_widen_cycle",
            "control_dwarf_trait_walk", "control_vtable_base_provenance",
            "control_abstract_origin_subprogram_return")


def controls(check, raises, failures):
    """The review controls. Each R46 control (control_branch to control_through) but control_views
    (a function a0cf718 lacks) fails on a0cf718, each R46c control (control_provenance to
    control_spill_kill) fails on f978625, each control of the R46c verdict c6197e65 and R46e delta
    (control_lost_base to control_reading_callee) fails on a4c865f or cd624f7, and each R46d-a
    control (control_it_block to control_t2_quiet_callee) fails on 91d052b: the defect it shows.
    All pass here."""
    for name in CONTROLS:
        globals()[name](check, raises)


C20, ROOT, W, F = 0x2000, 0x2100, 0x2200, 0x2400


def one(name, ins, extra=None, assume=None, words=None, traits=None, vtables=(), mem=None, globals_traits=()):
    """A Bound of one function `name` (code ins), the 20 B leaf c20, and extra functions
    {address: (name, code)}."""
    leaf = [(C20, "push", "{r4, r5, r6, r7, lr}"), (C20 + 2, "pop", "{r4, r5, r6, r7, pc}")]
    fs = {C20: ("c20", 0x10), ins[0][0]: (name, 0x80), **{a: (n, 0x10) for a, (n, _) in (extra or {}).items()}}
    code = {C20: leaf, ins[0][0]: ins, **{a: c for a, (_, c) in (extra or {}).items()}}
    if globals_traits:
        return Bound(FakeImage(fs, code, words or {}, mem=mem), {"roots": [], **(assume or {})},
                     vtables, traits, globals_traits=globals_traits)
    return Bound(FakeImage(fs, code, words or {}, mem=mem), {"roots": [], **(assume or {})}, vtables, traits)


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
    check("a call's result stays unresolved (R46k Fix 2)", run([("bl", f"{C20:x} <c20>"), ("ldr", "r1, [r0, #4]")]),
          ([], 1))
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
    spill = [("mov", "r6, r0"), ("ldr", "r1, [r0, #4]"), ("ldr", "r1, [r1, #20]"), ("str", "r1, [sp, #8]"), ("add", "r4, sp, #8")]
    call = ("bl", f"{C20:x} <c20>")
    check("no address left: the call's result does not taint memory",
          run(spill + [call, ("str", "r0, [r5, #0]"), ("ldr", "r1, [r6, #4]")]), ([[M1]], 0))
    check("a load through the pointer before the store", run(spill + [("ldr", "r1, [r3, #4]"), ("str", "r4, [r3, #0]")]),
          ([[M1]], 0))
    check("in a stack argument of a call", run(spill + [("str", "r4, [sp, #0]"), ("bl", f"{A0:x} <arg0>"),
                                                        ("str", "r0, [r5, #0]"), ("ldr", "r1, [r6, #4]")]), ([], 1))
    check("stored through a pointer, then a call", run(spill + [("str", "r4, [r3, #0]"), call,
                                                                ("str", "r0, [r5, #0]"), ("ldr", "r1, [r6, #4]")]),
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


def quiet_run(callee, more=None, words=None):
    """f gives c20 the address sp+8 (so every word at or above it may hold an address that c20
    stored there), calls q with r0 = its own argument and r1 = 0, stores q's result through a
    pointer [r5, #0], and calls through the vtable at +4 of its entry argument r6: if q received
    or returned a stack address, storing r0 taints memory and leaves the call unresolved; if q is
    quiet, r0 is untainted and the call resolves."""
    vts = [{**VT_T, "subs": {20: VT_S}}, VT_S]
    body = [("push", "{r4, r5, r6, r7, lr}"), ("sub", "sp, #16"), ("mov", "r6, r0"),
            ("add", "r1, sp, #8"), ("bl", f"{C20:x} <c20>"),
            ("movs", "r1, #0"), ("mov", "r0, r6"), ("bl", f"{Q:x} <q>"),
            ("str", "r0, [r5, #0]"), ("ldr", "r1, [r6, #4]"), ("ldr", "r2, [r1, #12]"), ("blx", "r2"),
            ("add", "sp, #16"), ("pop", "{r4, r5, r6, r7, pc}")]
    ins = []
    for mn, ops in body:
        ins.append((ins[-1][0] + (4 if ins[-1][1] == "bl" else 2) if ins else F, mn, ops))
    extra = {**METHODS, Q: ("_ZN1q", callee), **(more or {})}  # a Rust name: its register calls resolve by value
    b = one("_ZN1f", ins, extra, traits={F: {"T"}}, vtables=vts, words=words)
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


def control_arch(check, raises):
    """c6197e65 P4 + R46d-a: the tool reads ARMv6-M, ARMv7-M and ARMv7E-M images, and refuses
    other architectures (such as ARMv8-M Mainline, ARMv7-A) or images without Arm attributes
    (a4c865f accepted anything; 91d052b refused v7E-M)."""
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
        for name, tags in (("v6s-m", [6, 12, 7, 77]), ("v7-m", [6, 10, 7, 77]), ("v7e-m", [6, 13, 7, 77]),
                           ("v8m", [6, 17, 7, 77]), ("v7-a", [6, 10, 7, 65]), ("none", [])):
            Path(d, name).write_bytes(elf(tags))
        check("an ARMv6-M image loads", Image(Path(d, "v6s-m"), dis).funcs, {})
        check("an ARMv7-M image loads", Image(Path(d, "v7-m"), dis).funcs, {})
        check("an ARMv7E-M image loads", Image(Path(d, "v7e-m"), dis).funcs, {})
        raises("an ARMv8-M image", lambda: Image(Path(d, "v8m"), dis), "not a supported")
        raises("an ARMv7-A image", lambda: Image(Path(d, "v7-a"), dis), "not a supported")
        raises("an image without Arm attributes", lambda: Image(Path(d, "none"), dis), "not a supported")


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


def control_it_block(check, raises):
    """R46d-a IT blocks: conditional tail-call and pop epilogues preserve exact depth, ittee
    diamonds carry both definitions, mid-IT flag-setting opens both T and E continuations, and
    illegal IT structure stops the tool."""
    LA, LB = 0x2A00, 0x2B00
    # Conditional tail-call epilogue: T releases 16 B and tail-calls c20 at 0; E keeps 16 B.
    tail = [(W, "push", "{r4, r6, r7, lr}"), (W + 2, "itttt", "eq"),
            (W + 4, "moveq", "r1, r2"), (W + 6, "moveq", "r2, r4"),
            (W + 8, "ldmiaeq.w", "sp!, {r4, r6, r7, lr}"), (W + 12, "beq.w", f"{C20:x} <c20>"),
            (W + 16, "bl", f"{C20:x} <c20>"), (W + 20, "pop", "{r4, r6, r7, pc}")]
    b = one("w", tail)
    check("IT tail epilogue: exact depth", b.flow[W].exact, True)
    check("IT tail epilogue: frame 16", b.frames[W], 16)
    check("IT tail epilogue: tail call at 0", (0, C20, W + 12) in b.calls[W], True)
    check("IT tail epilogue: fall-through call at 16", (16, C20, W + 16) in b.calls[W], True)
    # Conditional pop return inside IT: E path still reaches the call at depth 8.
    cpop = [(W, "push", "{r4, lr}"), (W + 2, "it", "eq"), (W + 4, "popeq", "{r4, pc}"),
            (W + 6, "bl", f"{C20:x} <c20>"), (W + 10, "pop", "{r4, pc}")]
    check("IT conditional pop: fall-through chain 8 + 20", one("w", cpop).totals(set())[0](W), 28)
    # ittee diamond: both T and E define r3 from literals, blocking pre-IT r3.
    dia = [(F, "push", "{r4, lr}"), (F + 2, "movs", "r3, #0"), (F + 4, "ittee", "ne"),
           (F + 6, "movne", "r0, #1"), (F + 8, "ldrne", "r3, [pc, #20]"),
           (F + 10, "moveq", "r0, #2"), (F + 12, "ldreq", "r3, [pc, #20]"),
           (F + 14, "blx", "r3"), (F + 16, "pop", "{r4, pc}")]
    bd = one("_ZN1f", dia, {LA: ("la", [(LA, "bx", "lr")]), LB: ("lb", [(LB, "bx", "lr")])},
             words={((F + 12) & ~3) + 20: LA | 1, ((F + 16) & ~3) + 20: LB | 1})
    check("ittee diamond: both literals resolved", [r[3] for r in bd.resolved if r[0] == F], [[LA, LB]])
    # Mid-IT flag setter: itee ls; cmpls.w; movhi; pophi -> both fall-through and pophi reached.
    flg = [(W, "push", "{r7, lr}"), (W + 2, "itee", "ls"), (W + 4, "cmpls.w", "r3, #4"),
           (W + 8, "movhi", "r0, #5"), (W + 10, "pophi", "{r7, pc}"),
           (W + 12, "bl", f"{C20:x} <c20>"), (W + 16, "pop", "{r7, pc}")]
    bf = one("w", flg)
    check("mid-IT cmp: exact depth and fall-through call", (bf.flow[W].exact, (8, C20, W + 12) in bf.calls[W]), (True, True))
    check("mid-IT cmp: E slot reached from cmpls", 2 in bf.flow[W].preds[3], True)
    raises("branch into IT block", lambda: one("w", [
        (W, "beq", f"{W + 4:x} <w+0x4>"), (W + 2, "it", "eq"), (W + 4, "moveq", "r0, #1"), (W + 6, "bx", "lr")]),
        "inside an IT block")
    raises("mismatched IT condition", lambda: one("w", [
        (W, "it", "eq"), (W + 2, "movne", "r0, #1"), (W + 4, "bx", "lr")]), "lacks condition")


def control_tb_jump(check, raises):
    """R46d-a tbb and tbh tables: inline byte (with trailing pad trim) and halfword tables,
    out-of-function entry as a call, and vldr literal boundary."""
    # tbb at W+2: table at W+6, 3 entries + 1 zero pad byte: -> W+10, W+14, C20 (external!)
    E = W + 0x40
    tbb_code = [(W, "push", "{r4, lr}"), (W + 2, "tbb", "[pc, r0]"),
                (W + 10, "movs", "r0, #1"), (W + 12, "b", f"{W + 14:x} <w+0xe>"),
                (W + 14, "pop", "{r4, pc}")]
    tbb_mem = {W + 6: 2, W + 7: 4, W + 8: (E - (W + 6)) // 2, W + 9: 0}
    bt = one("w", tbb_code, extra={E: ("ext", [(E, "push", "{r4, r5, lr}"), (E + 2, "pop", "{r4, r5, pc}")])},
             mem=tbb_mem)
    check("tbb: 3 entries trimmed, ext target", [(n, out) for f, _, n, out in bt.jumps if f == W], [(3, [E])])
    check("tbb: external target is a call at 8", (8, E, W + 2) in bt.calls[W], True)
    # tbh at W+2: table at W+6 (2 halfwords -> W+16, W+20), pad at W+10, vldr [pc, #-8] literal at W+12
    tbh_code = [(W, "push", "{r4, lr}"), (W + 2, "tbh", "[pc, r0, lsl #1]"),
                (W + 0x10, "vldr", "s0, [pc, #-8]"), (W + 0x14, "pop", "{r4, pc}")]
    tbh_mem = {W + 6: 5, W + 7: 0, W + 8: 7, W + 9: 0, W + 10: 0, W + 11: 0, W + 12: 0x99, W + 13: 0x99}
    bh = one("w", tbh_code, mem=tbh_mem)
    check("tbh: 2 entries bounded by vldr literal", [(n, out) for f, _, n, out in bh.jumps if f == W], [(2, [])])
    check("tbh: no unresolved jumps", bh.unresolved, [])


def control_t2_frames(check, raises):
    """R46d-a Thumb-2 frames: stmdb sp!, ldmia.w sp!, subw/addw sp, pre/post str/ldr writeback
    on sp, ldr pc, [sp], #4 return, and sub rN, sp, #imm."""
    ins = [(W, "stmdb", "sp!, {r4, r5, r6, r7, r8, r9, sl, fp, lr}"),
           (W + 4, "subw", "sp, sp, #64"), (W + 8, "bl", f"{C20:x} <c20>"),
           (W + 12, "addw", "sp, sp, #64"),
           (W + 16, "ldmia.w", "sp!, {r4, r5, r6, r7, r8, r9, sl, fp, pc}")]
    b = one("w", ins)
    check("stmdb sp! + subw sp: frame 100", b.frames[W], 100)
    check("stmdb sp! + subw sp: chain 120", b.totals(set())[0](W), 120)
    wb = [(W, "str.w", "lr, [sp, #-4]!"), (W + 4, "str.w", "fp, [sp, #-4]!"),
          (W + 8, "sub.w", "ip, sp, #8"), (W + 12, "bl", f"{C20:x} <c20>"),
          (W + 16, "ldr.w", "fp, [sp], #4"), (W + 20, "ldr.w", "pc, [sp], #4"),
          (W + 24, "nop", "")]
    bw = one("w", wb)
    check("sp writeback: frame 8", bw.frames[W], 8)
    check("ldr pc, [sp], #4: return terminates CFG", bw.flow[W].succ[5], [])
    check("sp writeback: call at 8", (8, C20, W + 12) in bw.calls[W], True)
    check("sub ip, sp, #8: stack alias at depth 16", bw.flow[W].outs[2][2].get("r12"), 16)
    raises("non-sp ldmia into pc fails", lambda: one("w", [(W, "ldmia", "r0, {r4, pc}")]), "unmodeled load into pc")


def control_fpu_frame(check, raises):
    """R46d-a FPU frame push/pop: vpush/vpop count 8 B per d-reg and 4 B per s-reg; malformed
    register lists stop the tool."""
    ins = [(W, "push", "{r4, lr}"), (W + 2, "vpush", "{d8-d10}"), (W + 6, "vpush", "{s16-s31}"),
           (W + 10, "bl", f"{C20:x} <c20>"), (W + 14, "vpop", "{s16-s31}"),
           (W + 18, "bl", f"{C20:x} <c20>"), (W + 22, "vpop", "{d8-d10}"),
           (W + 26, "bl", f"{C20:x} <c20>"), (W + 30, "pop", "{r4, pc}")]
    b = one("w", ins)
    check("vpush d8-d10 + s16-s31: frame 96", b.frames[W], 96)
    check("vpush/vpop call depths 96, 32, 8", [d for d, _, _ in b.calls[W]], [96, 32, 8])
    raises("mixed FPU register widths", lambda: one("w", [(W, "vpush", "{s0, d1}"), (W + 4, "bx", "lr")]),
           "mixed FPU register widths")


def control_ldrd_strd(check, raises):
    """R46d-a ldrd/strd: pre-indexed writeback on sp, zero-offset 2-word spill & reload of
    function pointers, and spill kill of one word without disturbing the other."""
    LA, LB = 0x2A00, 0x2B00
    extra = {LA: ("la", [(LA, "bx", "lr")]), LB: ("lb", [(LB, "bx", "lr")])}
    words = {F + 0x40: LA | 1, F + 0x44: LB | 1}

    def run(mid):
        ins = [(F, "strd", "ip, lr, [sp, #-16]!"),
               (F + 4, "ldr", f"r2, [pc, #{(F + 0x40) - ((F + 8) & ~3)}]"),
               (F + 6, "ldr", f"r3, [pc, #{(F + 0x44) - ((F + 10) & ~3)}]"),
               (F + 8, "strd", "r2, r3, [sp]")]
        for mn, ops in mid + [("ldrd", "r4, r5, [sp]"), ("blx", "r4"), ("blx", "r5"),
                              ("add", "sp, #16"), ("bx", "lr")]:
            ins.append((ins[-1][0] + 4, mn, ops))
        b = one("_ZN1f", ins, extra, words=words)
        return b.frames[F], [r[3] for r in b.resolved if r[0] == F], len(b.unresolved)
    check("ldrd/strd clean: frame 16 and both words resolved", run([]), (16, [[LA], [LB]], 0))
    check("byte store kills second word only", run([("strb", "r4, [sp, #5]")]), (16, [[LA]], 1))


def control_t2_mem_wb(check, raises):
    """R46d-a Thumb-2 addressing: shifted-index load, negative offset with pre/post writeback
    updating base (and stopping defs), stmia sp no-wb, and str sp escaping stack pointer."""
    # Shifted-index vtable slot: r3 = 4 -> [r1, r3, lsl #2] = [r1, #16] -> M2
    sh = [(F, "push", "{r4, lr}"), (F + 2, "ldr", "r1, [r0, #4]"), (F + 4, "movs", "r3, #4"),
          (F + 6, "ldr.w", "r2, [r1, r3, lsl #2]"), (F + 10, "blx", "r2"), (F + 12, "pop", "{r4, pc}")]
    check("shifted-index vtable load", [r[3] for r in one("_ZN1f", sh, METHODS, traits={F: {"T"}}, vtables=[VT_T]).resolved
                                        if r[0] == F], [[M2]])
    # Pre/post writeback with negative offset on stack alias
    LA, lit = 0x2A00, F + 0x40
    wb = [(F, "push", "{r4, lr}"), (F + 2, "sub", "sp, #16"),
          (F + 4, "ldr", f"r3, [pc, #{lit - ((F + 8) & ~3)}]"),
          (F + 6, "add", "r4, sp, #8"), (F + 8, "str.w", "r3, [r4, #-4]!"),
          (F + 12, "ldr.w", "r2, [r4], #4"), (F + 16, "blx", "r2"),
          (F + 18, "add", "sp, #16"), (F + 20, "pop", "{r4, pc}")]
    bw = one("_ZN1f", wb, {LA: ("la", [(LA, "bx", "lr")])}, words={lit: LA | 1})
    check("neg pre-index store + post-index load", [r[3] for r in bw.resolved if r[0] == F], [[LA]])
    check("post-index updates r4 to sp+8", bw.flow[F].outs[5][2].get("r4"), 16)
    # stmia sp (no writeback) writes words without changing depth; str sp escapes stack pointer
    st = [(F, "push", "{r4, lr}"), (F + 2, "sub", "sp, #8"),
          (F + 4, "ldr", f"r0, [pc, #{lit - ((F + 8) & ~3)}]"),
          (F + 6, "stmia.w", "sp, {r0, r1}"), (F + 10, "ldr", "r2, [sp]"),
          (F + 12, "blx", "r2"), (F + 14, "add", "sp, #8"), (F + 16, "pop", "{r4, pc}")]
    bs = one("_ZN1f", st, {LA: ("la", [(LA, "bx", "lr")])}, words={lit: LA | 1})
    check("stmia sp no-wb: frame 16 and spill resolved", (bs.frames[F], [r[3] for r in bs.resolved if r[0] == F]),
          (16, [[LA]]))
    esc = [(F, "push", "{r4, lr}"), (F + 2, "sub", "sp, #8"),
           (F + 4, "ldr", f"r0, [pc, #{lit - ((F + 8) & ~3)}]"),
           (F + 6, "str", "r0, [sp, #4]"), (F + 8, "str.w", "sp, [r5, #12]"),
           (F + 12, "str", "r1, [r6]"), (F + 14, "ldr", "r2, [sp, #4]"),
           (F + 16, "blx", "r2"), (F + 18, "add", "sp, #8"), (F + 20, "pop", "{r4, pc}")]
    check("str sp escapes stack pointer: spill killed", len(one("_ZN1f", esc, {LA: ("la", [(LA, "bx", "lr")])},
                                                                words={lit: LA | 1}).unresolved), 1)


def control_t2_wide_ops(check, raises):
    """R46d-a wide Thumb-2 ops: cbz/cbnz CFG, movw+movt 32-bit constant into add sp, addw/subw
    and shifted mov."""
    # cbz skips epilogue into cold call at full depth 208
    cbz = [(W, "push", "{r7, lr}"), (W + 2, "sub", "sp, #200"), (W + 4, "cbz", f"r0, {W + 12:x} <w+0xc>"),
           (W + 6, "add", "sp, #200"), (W + 8, "pop", "{r7, pc}"), (W + 10, "nop", ""),
           (W + 12, "bl", f"{C20:x} <c20>"), (W + 16, "add", "sp, #200"), (W + 18, "pop", "{r7, pc}")]
    check("cbz cold call at 208", (208, C20, W + 12) in one("w", cbz).calls[W], True)
    # movw + movt forming -1024 (0xfffffc00) for add sp, r3
    mw = [(W, "push", "{r7, lr}"), (W + 2, "mov", "r7, sp"), (W + 4, "movw", "r3, #64512"),
          (W + 8, "movt", "r3, #65535"), (W + 12, "add", "sp, r3"),
          (W + 14, "bl", f"{C20:x} <c20>"), (W + 18, "mov", "sp, r7"), (W + 20, "pop", "{r7, pc}")]
    bm = one("w", mw)
    check("movw+movt add sp: frame 1032", bm.frames[W], 1032)
    check("movw+movt add sp: call at 1032", (1032, C20, W + 14) in bm.calls[W], True)
    # addw + shifted mov computing vtable slot 16 (M2)
    vt = [(F, "push", "{r4, lr}"), (F + 2, "ldr", "r1, [r0, #4]"), (F + 4, "addw", "r1, r1, #4"),
          (F + 8, "movs", "r4, #3"), (F + 10, "mov.w", "r3, r4, lsl #2"),
          (F + 14, "ldr", "r2, [r1, r3]"), (F + 16, "blx", "r2"), (F + 18, "pop", "{r4, pc}")]
    check("addw + shifted mov vtable slot", [r[3] for r in one("_ZN1f", vt, METHODS, traits={F: {"T"}}, vtables=[VT_T]).resolved
                                             if r[0] == F], [[M2]])


def control_conservative_default(check, raises):
    """R46d-a conservative default & fail-closed: 1-dest ALU clears dest and taints may, 2-dest
    long multiply clears RdHi too, vmov propagates may across FP regs, vstr kills stack spills,
    and an unclassifiable instruction stops the tool."""
    LA, lit = 0x2A00, F + 0x40
    extra = {LA: ("la", [(LA, "bx", "lr")])}

    def spill(mid):
        ins = [(F, "push", "{r4, r5, r6, r7, lr}"), (F + 2, "sub", "sp, #8"),
               (F + 4, "ldr", f"r3, [pc, #{lit - ((F + 8) & ~3)}]"), (F + 6, "str", "r3, [sp, #4]")]
        for mn, ops in mid + [("ldr", "r3, [sp, #4]"), ("blx", "r3"), ("add", "sp, #8"), ("pop", "{r4, r5, r6, r7, pc}")]:
            ins.append((ins[-1][0] + 4, mn, ops))
        b = one("_ZN1f", ins, extra, words={lit: LA | 1})
        return [r[3] for r in b.resolved if r[0] == F], len(b.unresolved)
    # 1-dest conservative ALU kills literal in r3
    k1 = [(F, "push", "{r4, lr}"), (F + 2, "ldr", f"r3, [pc, #{lit - ((F + 6) & ~3)}]"),
          (F + 4, "ubfx", "r3, r0, #0, #4"), (F + 8, "blx", "r3"), (F + 10, "pop", "{r4, pc}")]
    check("1-dest ALU (ubfx) clears literal", len(one("_ZN1f", k1, extra, words={lit: LA | 1}).unresolved), 1)
    # 2-dest long multiply (umull) clears RdHi (r3) as well as RdLo (r2)
    k2 = [(F, "push", "{r4, lr}"), (F + 2, "ldr", f"r3, [pc, #{lit - ((F + 6) & ~3)}]"),
          (F + 4, "umull", "r2, r3, r0, r1"), (F + 8, "blx", "r3"), (F + 10, "pop", "{r4, pc}")]
    check("2-dest umull clears RdHi", len(one("_ZN1f", k2, extra, words={lit: LA | 1}).unresolved), 1)
    # 1-dest conservative ALU (bfi) preserves stack-address taint into store -> kills spill
    check("bfi taints may -> store kills spill",
          spill([("add", "r5, sp, #4"), ("bfi", "r4, r5, #0, #8"), ("str", "r1, [r4]")]), ([], 1))
    # vmov propagates stack-address taint through an FP register -> store kills spill
    check("vmov propagates may through s0 -> store kills spill",
          spill([("add", "r4, sp, #4"), ("vmov", "s0, r4"), ("vmov", "r5, s0"), ("str", "r1, [r5]")]), ([], 1))
    # vstr onto [sp, #4] kills spilled function pointer
    check("vstr kills stack spill", spill([("vstr", "s0, [sp, #4]")]), ([], 1))
    # clrex clears only the local exclusive monitor: no register, flag, memory
    # or stack write, so a spilled literal survives it (Embassy atomics emit it).
    check("clrex is a no-write barrier", spill([("clrex", "")]), ([[LA]], 0))
    # Unclassifiable instruction raises ToolError
    raises("unclassifiable instruction fails", lambda: one("w", [
        (W, "push", "{r4, lr}"), (W + 2, "mcr", "p15, 0, r0, c1, c0, 0"), (W + 6, "pop", "{r4, pc}")]),
        "unclassifiable instruction")


def control_fpu_ext_frame(check, raises):
    """R46d-a extended FPU exception frame: [stacks.msp] nest_fpu adds the extended frame when a
    preemptable handler reaches FPU instructions and nest otherwise (top level adds no nest frame);
    [stacks.psp] interrupt_fpu selects the extended allowance for FPU-using roots."""
    HP, HF, HT, FL, RF = 0x3000, 0x3100, 0x3200, 0x3300, 0x3400
    extra = {
        HP: ("h_plain", [(HP, "push", "{r4, lr}"), (HP + 2, "sub", "sp, #92"), (HP + 4, "add", "sp, #92"), (HP + 6, "pop", "{r4, pc}")]),
        HF: ("h_fpu", [(HF, "push", "{r4, lr}"), (HF + 2, "sub", "sp, #64"), (HF + 4, "bl", f"{FL:x} <fpu_leaf>"),
                       (HF + 8, "add", "sp, #64"), (HF + 10, "pop", "{r4, pc}")]),
        FL: ("fpu_leaf", [(FL, "push", "{r4, lr}"), (FL + 2, "vadd.f32", "s0, s0, s1"), (FL + 6, "pop", "{r4, pc}")]),
        HT: ("h_top", [(HT, "push", "{r4, lr}"), (HT + 2, "sub", "sp, #32"), (HT + 4, "vadd.f32", "s0, s0, s1"),
                       (HT + 8, "add", "sp, #32"), (HT + 10, "pop", "{r4, pc}")]),
        RF: ("root_fpu", [(RF, "push", "{r4, lr}"), (RF + 2, "bl", f"{FL:x} <fpu_leaf>"), (RF + 6, "pop", "{r4, pc}")]),
    }
    root_plain = [(ROOT, "push", "{r4, lr}"), (ROOT + 2, "bl", f"{C20:x} <c20>"), (ROOT + 6, "pop", "{r4, pc}")]
    assume = {"roots": ["root", "root_fpu", "h_plain", "h_fpu", "h_top"],
              "stacks": {"msp": {"size": 400, "levels": [["h_plain", "h_fpu"], ["h_top"]], "nest": 36, "nest_fpu": 108},
                         "psp": {"size": 400, "roots": ["root", "root_fpu"], "interrupt": 68, "interrupt_fpu": 212}}}
    r = one("root", root_plain, extra, assume=assume).run()
    # Level 0: h_plain = 100 + 36 = 136 vs h_fpu = (72 + 8) + 108 = 188 -> picks h_fpu (188); level 1: h_top = 40 + 0
    check("msp nest_fpu picks FPU handler (188 + 40)", r["stacks"]["msp"]["bound"], 228)
    check("msp nest_fpu level picks", r["stacks"]["msp"]["levels"], [(80, "h_fpu"), (40, "h_top")])
    check("psp plain root uses interrupt (28 + 68)", r["stacks"]["psp root"]["bound"], 96)
    check("psp FPU root uses interrupt_fpu (16 + 212)", r["stacks"]["psp root_fpu"]["bound"], 228)


def control_basepri_lock(check, raises):
    """R46d-a ARMv7-M BASEPRI lock model: [stacks.psp] locked_interrupt adds the frame of an
    above-BASEPRI interrupt to locked chains, competing with interruptible + interrupt in both
    stack bounds and --through; omitting it defaults to 0 (ARMv6-M)."""
    LK, UN = 0x3500, 0x3600
    extra = {
        LK: ("locked_I", [(LK, "push", "{r4, lr}"), (LK + 2, "sub", "sp, #164"), (LK + 4, "add", "sp, #164"), (LK + 6, "pop", "{r4, pc}")]),
        UN: ("unlocked", [(UN, "push", "{r4, lr}"), (UN + 2, "sub", "sp, #36"), (UN + 4, "add", "sp, #36"), (UN + 6, "pop", "{r4, pc}")]),
    }
    root = [(ROOT, "push", "{r4, lr}"), (ROOT + 2, "bl", f"{LK:x} <locked_I>"),
            (ROOT + 6, "bl", f"{UN:x} <unlocked>"), (ROOT + 10, "pop", "{r4, pc}")]
    # locked chain = 8 + 172 = 180; interruptible chain = 8 + 44 = 52
    base_a = {"roots": ["root"], "interrupts": {"locked": ["_I$"]},
              "stacks": {"psp": {"size": 400, "roots": ["root"], "interrupt": 212}}}
    r0 = one("root", root, extra, assume=base_a).run(through=["locked_I"])
    check("without locked_interrupt (ARMv6-M): max(180, 52+212)=264", r0["stacks"]["psp root"]["bound"], 264)
    check("through without locked_interrupt: 180", r0["through"]["locked_I"]["bound"], 180)
    bp_a = {**base_a, "stacks": {"psp": {**base_a["stacks"]["psp"], "locked_interrupt": 108}}}
    r1 = one("root", root, extra, assume=bp_a).run(through=["locked_I"])
    check("with locked_interrupt=108: max(180+108, 52+212)=288", r1["stacks"]["psp root"]["bound"], 288)
    check("through with locked_interrupt=108: 180+108=288", r1["through"]["locked_I"]["bound"], 288)


def control_t2_writeback(check, raises):
    """R46d-a + 91d052b: 32-bit Thumb-2 ldm/stm/vldm writebacks (ldmia.w, ldmdb, stmia.w, stmdb,
    vldmia on high register r8!) follow base +/- unit*n in Flow.origin_of; a ldmdb writeback in a
    loop grows past eight hops and stays unresolved."""
    vts = [{**VT_T, "subs": {20: VT_S}}, VT_S]

    def run(body):
        ins = [(F, "push", "{r4, r5, r6, r7, lr}")]
        for mn, ops in body + [("ldr", "r2, [r1, #12]"), ("blx", "r2"), ("pop", "{r4, r5, r6, r7, pc}")]:
            ins.append((ins[-1][0] + 4, mn, ops))
        b = one("_ZN1f", ins, METHODS, traits={F: {"T"}}, vtables=vts)
        return [r[3] for r in b.resolved if r[0] == F], len(b.unresolved)
    check("ldmia.w r8! writeback + sub.w #8",
          run([("mov", "r8, r0"), ("ldmia.w", "r8!, {r0, r1}"), ("sub.w", "r8, r8, #8"), ("ldmia.w", "r8!, {r0, r1}")]),
          ([[M1]], 0))
    check("ldmdb r8! walking vtable to supertrait +20",
          run([("ldr", "r8, [r0, #4]"), ("add.w", "r8, r8, #28"), ("ldmdb", "r8!, {r2, r3}"), ("ldr", "r1, [r8, #0]")]),
          ([[M1, SM]], 0))
    check("stmdb r8! writeback + add.w #8",
          run([("mov", "r8, r0"), ("stmdb", "r8!, {r2, r3}"), ("add.w", "r8, r8, #8"), ("ldr", "r1, [r8, #4]")]),
          ([[M1]], 0))
    check("stmia.w r8! writeback + sub.w #4",
          run([("mov", "r8, r0"), ("stmia.w", "r8!, {r2}"), ("sub.w", "r8, r8, #4"), ("ldr", "r1, [r8, #4]")]),
          ([[M1]], 0))
    check("vldmia r8! {d0} walking vtable to supertrait +20",
          run([("ldr", "r8, [r0, #4]"), ("vldmia", "r8!, {d0}"), ("ldr", "r1, [r8, #12]")]),
          ([[M1, SM]], 0))
    loop = [(F, "push", "{r4, r5, r6, r7, lr}"), (F + 2, "mov", "r8, r0"), (F + 4, "ldmdb", "r8!, {r0, r1}"),
            (F + 8, "cmp", "r0, #0"), (F + 10, "bne", f"{F + 4:x} <f+0x4>"), (F + 12, "ldr", "r2, [r1, #12]"),
            (F + 14, "blx", "r2"), (F + 16, "pop", "{r4, r5, r6, r7, pc}")]
    bl = one("_ZN1f", loop, METHODS, traits={F: {"T"}}, vtables=vts)
    check("ldmdb r8! in a loop stays unresolved", ([r[3] for r in bl.resolved if r[0] == F], len(bl.unresolved)),
          ([], 1))


def control_t2_quiet_callee(check, raises):
    """R46d-a + 91d052b: quiet-callee r0-r3/VFP rule at bl.w and direct constant blx, Thumb-2/FPU
    touches_above (ldrd, vldr d0, vpop, ldmia.w sp!, post-indexed ldr.w, shifted-index ldr.w),
    cbz and depth-0 blx tail calls, and VFP argument escape (vmov s0)."""
    vts = [{**VT_T, "subs": {20: VT_S}}, VT_S]
    q_ok = [(Q, "ldr", "r0, [r0, #0]"), (Q + 2, "bx", "lr")]
    q2_ok = [(Q2, "ldr", "r0, [r0, #0]"), (Q2 + 2, "bx", "lr")]
    q2_rd = [(Q2, "ldr", "r0, [sp, #0]"), (Q2 + 2, "bx", "lr")]

    def run(callee, call_seq=(("bl.w", f"{Q:x} <q>"),), more=None, pre_call=()):
        body = ([("push", "{r4, r5, r6, r7, lr}"), ("sub", "sp, #16"), ("mov", "r6, r0"),
                 ("add", "r1, sp, #8"), ("bl", f"{C20:x} <c20>"),
                 ("movs", "r1, #0"), ("mov", "r0, r6")]
                + list(pre_call) + list(call_seq)
                + [("str", "r0, [r5, #0]"), ("ldr", "r1, [r6, #4]"), ("ldr", "r2, [r1, #12]"), ("blx", "r2"),
                   ("add", "sp, #16"), ("pop", "{r4, r5, r6, r7, pc}")])
        ins = [(F + 4 * i, mn, ops) for i, (mn, ops) in enumerate(body)]
        extra = {**METHODS, Q: ("_ZN1q", callee), **(more or {})}
        b = one("_ZN1f", ins, extra, traits={F: {"T"}}, vtables=vts)
        return [r[3] for r in b.resolved if r[0] == F], len(b.unresolved)

    q_t2 = [(Q, "push", "{r4, lr}"), (Q + 2, "vpush", "{d8}"), (Q + 4, "ldrd", "r2, r3, [sp, #0]"),
            (Q + 6, "vldr", "s0, [sp, #8]"), (Q + 8, "ldr", "r0, [r0, #0]"),
            (Q + 10, "vpop", "{d8}"), (Q + 12, "pop", "{r4, pc}")]
    check("bl.w to Thumb-2/FPU quiet callee", run(q_t2), ([[M1]], 0))
    check("direct constant blx to quiet callee",
          run(q_ok, call_seq=[("movw", f"r3, #{Q | 1}"), ("blx", "r3")]), ([[M1]], 0))
    check("depth-0 constant blx to quiet q2",
          run([(Q, "movw", f"r3, #{Q2 | 1}"), (Q + 4, "blx", "r3"), (Q + 6, "bx", "lr")], more={Q2: ("q2", q2_ok)}),
          ([[M1]], 0))
    check("indirect blx stays unresolved", run(q_ok, call_seq=[("ldr", "r3, [r6, #0]"), ("blx", "r3")]), ([], 2))
    check("direct constant blx to reading callee",
          run([(Q, "ldr", "r0, [sp, #0]"), (Q + 2, "bx", "lr")],
              call_seq=[("movw", f"r3, #{Q | 1}"), ("blx", "r3")]), ([], 1))
    check("q reads above entry via ldrd",
          run([(Q, "push", "{r4}"), (Q + 2, "ldrd", "r0, r1, [sp, #0]"), (Q + 6, "pop", "{r4}"), (Q + 8, "bx", "lr")]),
          ([], 1))
    check("q reads above entry via vldr d0",
          run([(Q, "push", "{r4}"), (Q + 2, "vldr", "d0, [sp, #0]"), (Q + 6, "pop", "{r4}"), (Q + 8, "bx", "lr")]),
          ([], 1))
    check("q reads above entry via vpop d0",
          run([(Q, "vpop", "{d0}"), (Q + 4, "sub", "sp, #8"), (Q + 6, "bx", "lr")]), ([], 1))
    check("q reads above entry via ldmia.w sp!",
          run([(Q, "ldmia.w", "sp!, {r0}"), (Q + 4, "sub", "sp, #4"), (Q + 6, "bx", "lr")]), ([], 1))
    check("q reads above entry via post-indexed ldr.w",
          run([(Q, "ldr.w", "r0, [sp], #4"), (Q + 4, "sub", "sp, #4"), (Q + 6, "bx", "lr")]), ([], 1))
    check("q reads above entry via shifted ldr.w",
          run([(Q, "push", "{r4, lr}"), (Q + 2, "mov", "r1, sp"), (Q + 4, "movs", "r2, #2"),
               (Q + 6, "ldr.w", "r0, [r1, r2, lsl #2]"), (Q + 10, "pop", "{r4, pc}")]), ([], 1))
    check("q tail-calls reading q2 via cbz",
          run([(Q, "cbz", f"r0, {Q2:x} <q2>"), (Q + 2, "bx", "lr")], more={Q2: ("q2", q2_rd)}), ([], 1))
    check("q calls reading q2 via depth-0 constant blx",
          run([(Q, "movw", f"r3, #{Q2 | 1}"), (Q + 4, "blx", "r3"), (Q + 6, "bx", "lr")], more={Q2: ("q2", q2_rd)}),
          ([], 1))
    check("caller passes stack address in VFP s0 to quiet callee",
          run(q_ok, pre_call=[("add", "r4, sp, #8"), ("vmov", "s0, r4")]), ([], 1))


def control_outlined_inline(check, raises):
    """P1 / R46h finding 1: OUTLINED_FUNCTION_* inlining for all three forms:
    (1) bl -> bx lr (R46h repro a: r4 overwrite; repro b: [sp, #4] overwrite; lr clobber; positive
    r6 vtable write; FPU propagation), (2) bl -> b target and bl -> bx rN (call returning to next
    insn in caller, direct self-recursion, caller DWARF traits), (3) b -> outlined epilogue/tail."""
    LA, O1, O2 = 0x2A00, 0x3800, 0x3900
    la_fn = {LA: ("la", [(LA, "bx", "lr")])}
    lit = F + 0x60
    # Case 1a (R46h repro a): bl OUTLINED_FUNCTION_16 writes callee-saved r4 -> blx r4 unresolved
    o16 = {O1: ("OUTLINED_FUNCTION_16", [(O1, "ldrd", "r4, r6, [r5]"), (O1 + 4, "bx", "lr")])}
    c1a = [(F, "push", "{r4, r5, r6, lr}"), (F + 2, "ldr", f"r4, [pc, #{lit - ((F + 6) & ~3)}]"),
           (F + 4, "bl", f"{O1:x} <OUTLINED_FUNCTION_16>"), (F + 8, "blx", "r4"),
           (F + 10, "pop", "{r4, r5, r6, pc}")]
    check("bl->bx lr overwrites r4 (R46h repro a): unresolved",
          len(one("_ZN1f", c1a, {**la_fn, **o16}, words={lit: LA | 1}).unresolved), 1)
    # Positive: bl -> bx lr loads vtable into callee-saved r6 -> caller resolves through r6
    ov = {O1: ("OUTLINED_FUNCTION_v", [(O1, "ldr", "r6, [r0, #4]"), (O1 + 2, "bx", "lr")])}
    cv = [(F, "push", "{r4, r6, lr}"), (F + 2, "bl", f"{O1:x} <OUTLINED_FUNCTION_v>"),
          (F + 6, "ldr", "r2, [r6, #12]"), (F + 8, "blx", "r2"), (F + 10, "pop", "{r4, r6, pc}")]
    check("bl->bx lr writes r6 vtable: resolved in caller",
          [r[3] for r in one("_ZN1f", cv, {**METHODS, **ov}, traits={F: {"T"}}, vtables=[VT_T]).resolved
           if r[0] == F], [[M1]])
    # Case 1b (R46h repro b): bl OUTLINED_FUNCTION_35 writes caller [sp, #4] -> spill killed
    o35 = {O1: ("OUTLINED_FUNCTION_35", [(O1, "strd", "r2, r0, [sp, #4]"), (O1 + 4, "bx", "lr")])}
    c1b = [(F, "push", "{r4, lr}"), (F + 2, "sub", "sp, #16"),
           (F + 4, "ldr", f"r3, [pc, #{lit - ((F + 8) & ~3)}]"), (F + 6, "str", "r3, [sp, #4]"),
           (F + 8, "bl", f"{O1:x} <OUTLINED_FUNCTION_35>"), (F + 12, "ldr", "r3, [sp, #4]"),
           (F + 14, "blx", "r3"), (F + 16, "add", "sp, #16"), (F + 18, "pop", "{r4, pc}")]
    check("bl->bx lr writes caller [sp, #4] (R46h repro b): unresolved",
          len(one("_ZN1f", c1b, {**la_fn, **o35}, words={lit: LA | 1}).unresolved), 1)
    # Case 1c: bl clobbers lr, so a function pointer kept in lr is lost
    onop = {O1: ("OUTLINED_FUNCTION_n", [(O1, "movs", "r0, #1"), (O1 + 2, "bx", "lr")])}
    c1c = [(F, "push", "{r4, lr}"), (F + 2, "ldr", f"r3, [pc, #{lit - ((F + 6) & ~3)}]"),
           (F + 4, "mov", "lr, r3"), (F + 6, "bl", f"{O1:x} <OUTLINED_FUNCTION_n>"),
           (F + 10, "blx", "lr"), (F + 12, "pop", "{r4, pc}")]
    check("bl clobbers lr: value kept in lr is lost",
          len(one("_ZN1f", c1c, {**la_fn, **onop}, words={lit: LA | 1}).unresolved), 1)
    # Case 2a: bl -> b target becomes call returning to next insn (and direct self-recursion!)
    ob = {O1: ("OUTLINED_FUNCTION_b", [(O1, "movs", "r0, #1"), (O1 + 2, "b", f"{C20:x} <c20>")])}
    c2a = [(W, "push", "{r4, lr}"), (W + 2, "sub", "sp, #16"),
           (W + 4, "bl", f"{O1:x} <OUTLINED_FUNCTION_b>"), (W + 8, "bl", f"{C20:x} <c20>"),
           (W + 12, "add", "sp, #16"), (W + 14, "pop", "{r4, pc}")]
    b2a = one("w", c2a, ob)
    check("bl->b target calls at depth 24 and falls through to next bl",
          ((24, C20, W + 4) in b2a.calls[W], (24, C20, W + 8) in b2a.calls[W], b2a.totals(set())[0](W)),
          (True, True, 44))
    oself = {O1: ("OUTLINED_FUNCTION_rec", [(O1, "movs", "r0, #0"), (O1 + 2, "b", f"{W:x} <w>")])}
    crec = [(W, "push", "{r4, lr}"), (W + 2, "bl", f"{O1:x} <OUTLINED_FUNCTION_rec>"), (W + 6, "pop", "{r4, pc}")]
    raises("bl->b self surfaces direct recursion",
           lambda: one("w", crec, oself, assume={"roots": ["w"]}).run(), "calls itself")
    # Case 2b: bl -> bx r1 resolves through caller DWARF traits, returns to next insn (call, not tail)
    obx = {O1: ("OUTLINED_FUNCTION_bx", [(O1, "ldr", "r1, [r1, #12]"), (O1 + 2, "bx", "r1")])}
    c2b = [(F, "push", "{r4, lr}"), (F + 2, "ldr", "r4, [r0, #4]"), (F + 4, "mov", "r1, r4"),
           (F + 6, "bl", f"{O1:x} <OUTLINED_FUNCTION_bx>"), (F + 10, "ldr", "r2, [r4, #16]"),
           (F + 12, "blx", "r2"), (F + 14, "pop", "{r4, pc}")]
    b2b = one("_ZN1f", c2b, {**METHODS, **obx}, traits={F: {"T"}}, vtables=[VT_T])
    check("bl->bx r1 resolves vtable in caller as call and reaches following vtable call",
          [(r[3], r[5]) for r in b2b.resolved if r[0] == F], [([M1], "call"), ([M2], "call")])
    # Case 3a & 3b: b -> outlined epilogue (return) and b -> outlined tail call
    oep = {O1: ("OUTLINED_FUNCTION_ep", [(O1, "add", "sp, #16"), (O1 + 2, "pop", "{r4, pc}")])}
    c3a = [(W, "push", "{r4, lr}"), (W + 2, "sub", "sp, #16"), (W + 4, "beq", f"{W + 10:x} <w+0xa>"),
           (W + 6, "b", f"{O1:x} <OUTLINED_FUNCTION_ep>"),
           (W + 10, "bl", f"{C20:x} <c20>"), (W + 14, "b", f"{O1:x} <OUTLINED_FUNCTION_ep>")]
    b3a = one("w", c3a, oep)
    check("b->outlined epilogue: exact depth, frame 24, no outlined call",
          (b3a.flow[W].exact, b3a.frames[W], b3a.calls[W]), (True, 24, [(24, C20, W + 10)]))
    otail = {O2: ("OUTLINED_FUNCTION_tl", [(O2, "add", "sp, #16"), (O2 + 2, "pop", "{r4, lr}"),
                                           (O2 + 4, "b", f"{C20:x} <c20>")])}
    c3b = [(W, "push", "{r4, lr}"), (W + 2, "sub", "sp, #16"), (W + 4, "b", f"{O2:x} <OUTLINED_FUNCTION_tl>")]
    b3b = one("w", c3b, otail)
    check("b->outlined tail call runs at depth 0",
          (b3b.frames[W], b3b.calls[W], b3b.totals(set())[0](W)), (24, [(0, C20, W + 4)], 24))
    # FPU propagation through inlined outlined body
    ofpu = {O1: ("OUTLINED_FUNCTION_fpu", [(O1, "vadd.f32", "s0, s0, s1"), (O1 + 4, "bx", "lr")])}
    cfpu = [(W, "push", "{r4, lr}"), (W + 2, "bl", f"{O1:x} <OUTLINED_FUNCTION_fpu>"), (W + 6, "pop", "{r4, pc}")]
    check("inlined FPU outlined marks caller in fpu_funcs", W in one("w", cfpu, ofpu).img.fpu_funcs, True)


def control_outlined_refuse(check, raises):
    """P1 D1a/D1c: fail closed (ToolError) on every OUTLINED_FUNCTION_* form that breaks the
    straight-line conditions or attempts an AAPCS/indirect call to an outlined symbol."""
    O1, O2 = 0x3800, 0x3900

    def bl_to(body, extra=None):
        ins = [(W, "push", "{r4, lr}"), (W + 2, "bl", f"{O1:x} <OUTLINED_FUNCTION_bad>"), (W + 6, "pop", "{r4, pc}")]
        return lambda: one("w", ins, {O1: ("OUTLINED_FUNCTION_bad", body), **(extra or {})})

    def b_to(body, extra=None):
        ins = [(W, "push", "{r4, lr}"), (W + 2, "b", f"{O1:x} <OUTLINED_FUNCTION_bad>")]
        return lambda: one("w", ins, {O1: ("OUTLINED_FUNCTION_bad", body), **(extra or {})})

    raises("outlined internal conditional branch",
           bl_to([(O1, "beq", f"{O1 + 4:x}"), (O1 + 2, "movs", "r0, #1"), (O1 + 4, "bx", "lr")]), "internal branch")
    raises("outlined internal self-loop branch",
           bl_to([(O1, "movs", "r0, #1"), (O1 + 2, "b", f"{O1:x}")]), "internal branch")
    raises("outlined nested bl",
           bl_to([(O1, "bl", f"{C20:x} <c20>"), (O1 + 4, "bx", "lr")]), "nested call")
    raises("outlined nested blx",
           bl_to([(O1, "blx", "r3"), (O1 + 2, "bx", "lr")]), "nested call")
    raises("outlined PC-relative ldr",
           bl_to([(O1, "ldr", "r0, [pc, #4]"), (O1 + 2, "bx", "lr")]), "PC-relative")
    raises("outlined PC-relative adr",
           bl_to([(O1, "adr", "r0, #4"), (O1 + 2, "bx", "lr")]), "PC-relative")
    raises("outlined sp change under bl (sub sp)",
           bl_to([(O1, "sub", "sp, #8"), (O1 + 2, "add", "sp, #8"), (O1 + 4, "bx", "lr")]), "sp change")
    raises("outlined sp release under bl (pop pc)",
           bl_to([(O1, "pop", "{r4, pc}")]), "sp change")
    raises("outlined sp growth under b (push)",
           b_to([(O1, "push", "{r4}"), (O1 + 2, "pop", "{r4, pc}")]), "sp growth")
    raises("outlined unmodeled sp change under b (mov sp)",
           b_to([(O1, "mov", "sp, r7"), (O1 + 2, "pop", "{r4, pc}")]), "unmodeled sp change")
    raises("outlined IT block inside body",
           bl_to([(O1, "it", "eq"), (O1 + 2, "moveq", "r0, #1"), (O1 + 4, "bx", "lr")]), "IT block")
    raises("outlined non-terminating exit",
           bl_to([(O1, "movs", "r0, #1")]), "unmodeled instruction")
    raises("outlined chained tail to outlined",
           b_to([(O1, "b", f"{O2:x} <OUTLINED_FUNCTION_2>")],
                {O2: ("OUTLINED_FUNCTION_2", [(O2, "pop", "{r4, pc}")])}), "chained branch")
    raises("outlined called inside caller IT block",
           lambda: one("w", [(W, "push", "{r4, lr}"), (W + 2, "it", "eq"),
                             (W + 4, "bleq", f"{O1:x} <OUTLINED_FUNCTION_bad>"), (W + 8, "pop", "{r4, pc}")],
                       {O1: ("OUTLINED_FUNCTION_bad", [(O1, "movs", "r0, #1"), (O1 + 2, "bx", "lr")])}),
           "inside an IT block")
    raises("conditional branch to outlined",
           lambda: one("w", [(W, "push", "{r4, lr}"), (W + 2, "beq", f"{O1:x} <OUTLINED_FUNCTION_bad>"),
                             (W + 4, "pop", "{r4, pc}")],
                       {O1: ("OUTLINED_FUNCTION_bad", [(O1, "pop", "{r4, pc}")])}), "conditional branch")
    raises("mid-function branch into outlined",
           lambda: one("w", [(W, "push", "{r4, lr}"), (W + 2, "bl", f"{O1 + 2:x}")],
                       {O1: ("OUTLINED_FUNCTION_bad", [(O1, "movs", "r0, #1"), (O1 + 2, "bx", "lr")])}),
           "mid-function branch")
    raises("indirect constant blx to outlined refused",
           lambda: one("w", [(W, "push", "{r4, lr}"), (W + 2, "movw", f"r3, #{O1 | 1}"),
                             (W + 6, "blx", "r3"), (W + 8, "pop", "{r4, pc}")],
                       {O1: ("OUTLINED_FUNCTION_bad", [(O1, "movs", "r0, #1"), (O1 + 2, "bx", "lr")])}),
           "outlined function")


def control_compiler_helpers(check, raises):
    """P1 D1d: GCC Thumb-1 switch helpers (__gnu_thumb1_case_*) and pop-pc computed tail jumps
    (__aeabi_uldivmod): modeled switch table reaches all arms with live may taint and counts the
    helper frame + external targets; unmodeled switch helpers raise ToolError; str+pop pc tail
    jumps add constant targets and flag unknown ones as unresolved."""
    LA, SW, SWSI, E = 0x2A00, 0x3A00, 0x3A20, 0x2460
    lit = F + 0x50
    uqi = {SW: ("__gnu_thumb1_case_uqi", [(SW, "push", "{r1}"), (SW + 2, "pop", "{r1}"), (SW + 4, "bx", "lr")])}
    # bl __gnu_thumb1_case_uqi at F+10 -> table at F+14: [2, 4, (E-(F+14))//2, 0] -> F+18, F+22, E
    # Arm 0 (F+18): nop -> F+24; Arm 1 (F+22): str r1, [r4] kills spill at [sp, #4] (r4 = sp+4!)
    sw_ins = [(F, "push", "{r4, lr}"), (F + 2, "sub", "sp, #8"),
              (F + 4, "ldr", f"r3, [pc, #{lit - ((F + 8) & ~3)}]"), (F + 6, "str", "r3, [sp, #4]"),
              (F + 8, "add", "r4, sp, #4"), (F + 10, "bl", f"{SW:x} <__gnu_thumb1_case_uqi>"),
              (F + 18, "b", f"{F + 24:x} <f+0x18>"), (F + 22, "str", "r1, [r4, #0]"),
              (F + 24, "ldr", "r3, [sp, #4]"), (F + 26, "blx", "r3"),
              (F + 28, "add", "sp, #8"), (F + 30, "pop", "{r4, pc}")]
    sw_mem = {F + 14: 2, F + 15: 4, F + 16: (E - (F + 14)) // 2, F + 17: 0}
    extra = {LA: ("la", [(LA, "bx", "lr")]),
             E: ("ext", [(E, "push", "{r4, r5, lr}"), (E + 2, "pop", "{r4, r5, pc}")]), **uqi}
    bs = one("_ZN1f", sw_ins, extra, words={lit: LA | 1}, mem=sw_mem)
    check("thumb1_case_uqi: arm 1 kills spill via live r4 (unresolved)", len(bs.unresolved), 1)
    check("thumb1_case_uqi: counts helper 4 B call and external arm target",
          ((16, SW, F + 10) in bs.calls[F], (16, E, F + 10) in bs.calls[F],
           [(n, out) for fn, _, n, out in bs.jumps if fn == F]),
          (True, True, [(3, [E])]))
    raises("unmodeled __gnu_thumb1_case_si refused",
           lambda: one("w", [(W, "push", "{lr}"), (W + 2, "bl", f"{SWSI:x} <__gnu_thumb1_case_si>"),
                             (W + 6, "pop", "{pc}")],
                       {SWSI: ("__gnu_thumb1_case_si", [(SWSI, "bx", "lr")])}), "unmodeled compiler switch helper")
    # str + pop {r0, r1, pc} computed tail jump (as in Thumb-1 __aeabi_uldivmod)
    pop_c = [(W, "push", "{r0, r1, r2}"), (W + 2, "ldr", f"r0, [pc, #{(W + 0x40) - ((W + 6) & ~3)}]"),
             (W + 4, "str", "r0, [sp, #8]"), (W + 6, "pop", "{r0, r1, pc}")]
    bp = one("w", pop_c, words={W + 0x40: C20 | 1})
    check("str+pop pc constant tail jump adds callee at depth 0", (0, C20, W + 6) in bp.calls[W], True)
    pop_u = [(W, "push", "{r0, r1, r2}"), (W + 2, "str", "r3, [sp, #8]"), (W + 4, "pop", "{r0, r1, pc}")]
    check("str+pop pc unknown target is unresolved tail site", len(one("w", pop_u).unresolved), 1)


def control_vmov_taint(check, raises):
    """R46h finding 2 & step() taint-preservation audit: vmov.f32/f64 and all VFP/core register
    and memory move forms (vmov all 10 shapes, vabs/vneg, vpush/vpop, vldr/vstr, vldm/vstm,
    IT-conditional moves, zero/unknown shifts, bfc/bfi, ldrex/strex) preserve stack-address may
    taint; unmodeled forms fail closed (ToolError)."""
    LA, lit = 0x2A00, F + 0x70
    extra = {LA: ("_ZN1a", [(LA, "bx", "lr")])}

    def run(mid):
        body = ([("push", "{r4, r5, lr}"), ("sub", "sp, #16"),
                 ("ldr", f"r3, [pc, #{lit - ((F + 12) & ~3)}]"), ("str", "r3, [sp, #4]"),
                 ("add", "r4, sp, #4"), ("movs", "r0, #0"), ("movs", "r1, #0")]
                + list(mid)
                + [("bl", f"{C20:x} <c20>"), ("ldr", "r3, [sp, #4]"), ("blx", "r3"),
                   ("add", "sp, #16"), ("pop", "{r4, r5, pc}")])
        ins = [(F + 4 * i, mn, ops) for i, (mn, ops) in enumerate(body)]
        b = one("_ZN1f", ins, extra, words={lit: LA | 1})
        return [r[3] for r in b.resolved if r[0] == F], len(b.unresolved)

    # Baseline clean: r0=0 -> bl c20 does not see sp+4 -> resolves LA
    check("baseline without passing sp+4: resolves", run([]), ([[LA]], 0))
    # Exact R46h finding 2 repro: vmov s16, r4; vmov.f32 s2, s16; vmov r0, s2 -> unresolved!
    check("vmov.f32 s2, s16 keeps may taint (R46h repro)",
          run([("vmov", "s16, r4"), ("vmov.f32", "s2, s16"), ("vmov", "r0, s2")]), ([], 1))
    check("vmov.f32 s17, s16 (callee-saved FP->FP) -> vmov r0, s17 keeps taint",
          run([("vmov", "s16, r4"), ("vmov.f32", "s17, s16"), ("vmov", "r0, s17")]), ([], 1))
    # vmov.f32 immediate clears taint -> resolves!
    check("vmov.f32 s2, #0 clears taint",
          run([("vmov", "s16, r4"), ("vmov.f32", "s2, s16"), ("vmov.f32", "s2, #0"), ("vmov", "r0, s2")]),
          ([[LA]], 0))
    # Two core <-> d + vmov.f64 d1, d8 (both low and high lanes!)
    check("vmov d8, r4, r1 -> vmov.f64 d1, d8 -> vmov r0, r1, d1 (low lane)",
          run([("vmov", "d8, r4, r1"), ("vmov.f64", "d1, d8"), ("vmov", "r0, r1, d1")]), ([], 1))
    check("vmov d8, r1, r4 -> vmov.f64 d1, d8 -> vmov r0, r1, d1 (high lane)",
          run([("vmov", "d8, r1, r4"), ("vmov.f64", "d1, d8"), ("vmov", "r0, r1, d1")]), ([], 1))
    # Two core <-> two consecutive s registers
    check("vmov s16, s17, r1, r4 -> vmov r0, r1, s16, s17",
          run([("vmov", "s16, s17, r1, r4"), ("vmov", "r0, r1, s16, s17")]), ([], 1))
    # vabs.f32 (identity on 0x2000xxxx) and double vneg.f32 keep taint
    check("vabs.f32 preserves stack-address taint",
          run([("vmov", "s16, r4"), ("vabs.f32", "s2, s16"), ("vmov", "r0, s2")]), ([], 1))
    check("vneg.f32 preserves stack-address taint",
          run([("vmov", "s16, r4"), ("vneg.f32", "s2, s16"), ("vneg.f32", "s3, s2"), ("vmov", "r0, s3")]),
          ([], 1))
    # VFP memory ops: vpush/vpop, vstr/vldr, vstmia/vldmia
    check("vpush {d8}; vpop {d1} keeps taint",
          run([("vmov", "d8, r4, r1"), ("vpush", "{d8}"), ("vpop", "{d1}"), ("vmov", "r0, s2")]), ([], 1))
    check("vstr d8, [sp, #8]; vldr d1, [sp, #8] keeps taint",
          run([("vmov", "d8, r4, r1"), ("vstr", "d8, [sp, #8]"), ("vldr", "d1, [sp, #8]"), ("vmov", "r0, s2")]),
          ([], 1))
    check("vstmia r5, {d8}; vldmia r5, {d1} escapes via pointer",
          run([("vmov", "d8, r4, r1"), ("vstmia", "r5, {d8}"), ("vldmia", "r5, {d1}"), ("vmov", "r0, s2")]),
          ([], 1))
    # IT-conditional FP and core moves
    check("IT-conditional vmoveq.f32 keeps taint",
          run([("vmov", "s16, r4"), ("it", "eq"), ("vmoveq.f32", "s2, s16"), ("vmov", "r0, s2")]), ([], 1))
    check("IT-conditional moveq keeps taint",
          run([("it", "eq"), ("moveq", "r0, r4")]), ([], 1))
    # Shifted mov (#0 and unknown reg) and lsl unknown reg
    check("mov r0, r4, lsl #0 keeps taint", run([("mov", "r0, r4, lsl #0")]), ([], 1))
    check("mov r0, r4, lsl r5 (unknown shift) keeps taint", run([("mov", "r0, r4, lsl r5")]), ([], 1))
    check("lsls r0, r4, r5 (unknown shift) keeps taint", run([("lsls", "r0, r4, r5")]), ([], 1))
    # bfc and bfi preserve dest taint
    check("bfc r4, #0, #4 keeps taint on r4", run([("bfc", "r4, #0, #4"), ("mov", "r0, r4")]), ([], 1))
    check("bfi r4, r1, #0, #2 keeps taint on r4", run([("bfi", "r4, r1, #0, #2"), ("mov", "r0, r4")]), ([], 1))
    # strex / ldrex preserve escape & taint
    check("strex escapes sp+4 through pointer -> ldrex keeps RECEIVED",
          run([("strex", "r2, r4, [r5, #0]"), ("ldrex", "r0, [r5, #0]")]), ([], 1))
    # Fail closed on unmodeled forms
    raises("unmodeled vmov.32 lane form refused",
           lambda: one("w", [(W, "vmov.32", "d0[0], r0"), (W + 4, "bx", "lr")]), "unclassifiable")
    raises("unmodeled vmov sp refused",
           lambda: one("w", [(W, "vmov", "sp, s0"), (W + 4, "bx", "lr")]), "unmodeled vmov form")
    raises("unmodeled vldr reg-offset refused",
           lambda: one("w", [(W, "vldr", "s0, [r4, r5]"), (W + 4, "bx", "lr")]), "unmodeled VFP memory")
    raises("unmodeled ldrex reg-offset refused",
           lambda: one("w", [(W, "ldrex", "r0, [r4, r5]"), (W + 4, "bx", "lr")]), "unmodeled exclusive")


def control_widen_cycle(check, raises):
    """P2 D2c: widen only at nodes on a cycle (Tarjan SCCs over the whole CFG including jump
    tables and inlined outlined bodies), with a fixed-budget ToolError:
    (1) an acyclic merge with >8 predecessors keeps its exact floor;
    (2) a single-entry loop still widens to MINKEY and terminates;
    (3) an irreducible loop entered at two distinct nodes still widens to MINKEY and terminates;
    (4) exceeding the iteration budget raises ToolError."""
    LA, lit = 0x2A00, F + 0x70
    extra = {LA: ("la", [(LA, "bx", "lr")])}
    # (1) Acyclic 10-way fan-in via inline tbb: arms 0..9 load sp+56, sp+52, ..., sp+20 (all > sp+4)
    # into r4, meeting at merge M (outside any cycle). M keeps floor -52 > -68, so str [r4, r2]
    # does not kill the literal stored at [sp, #4] (key -68) and blx r3 resolves to LA.
    # Setup: F..F+12, tbb at F+12 -> table at F+16 (10 bytes: F+16..F+25, pad F+26..F+27)
    arms_start = F + 0x1C
    merge_addr = arms_start + 10 * 4
    ins_acyc = [
        (F, "push", "{r4, lr}"), (F + 2, "sub", "sp, #64"),
        (F + 4, "ldr", f"r3, [pc, #{lit - ((F + 8) & ~3)}]"), (F + 6, "str", "r3, [sp, #4]"),
        (F + 8, "nop", ""), (F + 12, "tbb", "[pc, r0]"),
    ]
    mem = {}
    for i in range(10):
        arm_a = arms_start + 4 * i
        mem[F + 16 + i] = (arm_a - (F + 16)) // 2
        ins_acyc.append((arm_a, "add", f"r4, sp, #{56 - 4 * i}"))
        ins_acyc.append((arm_a + 2, "b", f"{merge_addr:x} <f+{merge_addr - F:#x}>"))
    mem[F + 26] = mem[F + 27] = 0
    ins_acyc += [
        (merge_addr, "str", "r1, [r4, r2]"), (merge_addr + 2, "ldr", "r3, [sp, #4]"),
        (merge_addr + 4, "blx", "r3"), (merge_addr + 6, "add", "sp, #64"),
        (merge_addr + 8, "pop", "{r4, pc}"),
    ]
    ba = one("_ZN1f", ins_acyc, extra, words={lit: LA | 1}, mem=mem)
    m_idx = next(k for k, x in enumerate(ba.flow[F].ins) if x[0] == merge_addr)
    check("acyclic 10-way merge: merge not on cycle and keeps exact floor -52",
          (m_idx in ba.flow[F].cycle, ba.flow[F].state[m_idx][3].get("r4")), (False, -52))
    check("acyclic 10-way merge: spill at [sp, #4] survives -> resolves LA",
          ([r[3] for r in ba.resolved if r[0] == F], len(ba.unresolved)), ([[LA]], 0))
    # (2) Real single-entry loop decrements r4 -> widens to MINKEY, kills [sp, #4]
    ins_loop = [
        (F, "push", "{r4, lr}"), (F + 2, "sub", "sp, #64"),
        (F + 4, "ldr", f"r3, [pc, #{lit - ((F + 8) & ~3)}]"), (F + 6, "str", "r3, [sp, #4]"),
        (F + 8, "add", "r4, sp, #56"),
        (F + 12, "subs", "r4, r4, #4"), (F + 16, "cmp", "r0, #0"),
        (F + 20, "bne", f"{F + 12:x} <f+0xc>"),
        (F + 24, "str", "r1, [r4, #0]"), (F + 28, "ldr", "r3, [sp, #4]"),
        (F + 32, "blx", "r3"), (F + 36, "add", "sp, #64"), (F + 40, "pop", "{r4, pc}"),
    ]
    bl = one("_ZN1f", ins_loop, extra, words={lit: LA | 1})
    check("single-entry loop widens r4 to MINKEY and kills spill",
          (5 in bl.flow[F].cycle, bl.flow[F].state[5][3].get("r4"), len(bl.unresolved)),
          (True, MINKEY, 1))
    # (3) Irreducible loop entered at two distinct nodes (A and B) -> both in SCC, widens to MINKEY
    # Entry branches either to A (F+16) or to B (F+28); A <-> B form an irreducible 2-entry cycle.
    ins_irr = [
        (F, "push", "{r4, lr}"), (F + 2, "sub", "sp, #64"),
        (F + 4, "ldr", f"r3, [pc, #{lit - ((F + 8) & ~3)}]"), (F + 6, "str", "r3, [sp, #4]"),
        (F + 8, "add", "r4, sp, #56"), (F + 12, "beq", f"{F + 28:x} <f+0x1c>"),
        (F + 16, "subs", "r4, r4, #4"), (F + 20, "cbz", f"r1, {F + 36:x} <f+0x24>"),
        (F + 24, "b", f"{F + 28:x} <f+0x1c>"),
        (F + 28, "subs", "r4, r4, #4"), (F + 32, "bne", f"{F + 16:x} <f+0x10>"),
        (F + 36, "str", "r1, [r4, #0]"), (F + 40, "ldr", "r3, [sp, #4]"),
        (F + 44, "blx", "r3"), (F + 48, "add", "sp, #64"), (F + 52, "pop", "{r4, pc}"),
    ]
    bi = one("_ZN1f", ins_irr, extra, words={lit: LA | 1})
    check("irreducible 2-entry loop: both A & B in cycle, widens to MINKEY, kills spill",
          (6 in bi.flow[F].cycle and 9 in bi.flow[F].cycle,
           bi.flow[F].state[6][3].get("r4"), len(bi.unresolved)),
          (True, MINKEY, 1))
    # (4) Exceeding the fixed iteration budget raises ToolError
    raises("exceeding dataflow iteration budget raises ToolError",
           lambda: bl.flow[F].forward(budget=5), "exceeded budget")


def control_dwarf_trait_walk(check, raises):
    """R46k Fix 1: full recursive fail-closed DWARF type walk (dwarf_type_traits):
    (1) trait objects 3 levels deep (Wire -> RefCell -> UnsafeCell -> &mut dyn Cdc/Serial);
    (2) enum variant_part/variant, array, cyclic struct pointer, and subroutine_type signatures;
    (3) unhandled DWARF type tag or structural child tag or typeless member raises ToolError."""
    class FakeDwarf:
        def __init__(self, dies):
            self.dies = dies
        def name(self, off):
            return self.dies[off].get("name", "")
        def ref(self, off, attr="DW_AT_type"):
            return self.dies[off].get(attr)
    # (1) 3 levels deep: &Wire -> Wire { clock: &dyn Monotonic, usb: RefCell<UnsafeCell<&mut dyn Cdc>>,
    #                                    serial: RefCell<UnsafeCell<&mut dyn Serial>> }
    d3 = FakeDwarf({
        1: {"tag": "DW_TAG_pointer_type", "DW_AT_type": 2, "children": []},
        2: {"tag": "DW_TAG_structure_type", "name": "Wire", "children": [3, 4, 5, 6]},
        3: {"tag": "DW_TAG_member", "DW_AT_type": 10, "children": []},
        4: {"tag": "DW_TAG_member", "DW_AT_type": 20, "children": []},
        5: {"tag": "DW_TAG_member", "DW_AT_type": 30, "children": []},
        6: {"tag": "DW_TAG_subprogram", "children": []},
        10: {"tag": "DW_TAG_structure_type", "name": "&dyn vna_hal::Monotonic", "children": []},
        20: {"tag": "DW_TAG_structure_type", "name": "RefCell", "children": [21]},
        21: {"tag": "DW_TAG_member", "DW_AT_type": 22, "children": []},
        22: {"tag": "DW_TAG_structure_type", "name": "UnsafeCell", "children": [23]},
        23: {"tag": "DW_TAG_member", "DW_AT_type": 24, "children": []},
        24: {"tag": "DW_TAG_structure_type", "name": "&mut dyn vna_hal::Cdc", "children": []},
        30: {"tag": "DW_TAG_structure_type", "name": "RefCell", "children": [31]},
        31: {"tag": "DW_TAG_member", "DW_AT_type": 32, "children": []},
        32: {"tag": "DW_TAG_structure_type", "name": "UnsafeCell", "children": [33]},
        33: {"tag": "DW_TAG_member", "DW_AT_type": 34, "children": []},
        34: {"tag": "DW_TAG_structure_type", "name": "&mut dyn vna_core::console::wire::Serial", "children": []},
    })
    check("trait objects 3 levels deep (Wire -> RefCell -> UnsafeCell -> dyn)",
          sorted(dwarf_type_traits(d3, 1)),
          ["vna_core::console::wire::Serial", "vna_hal::Cdc", "vna_hal::Monotonic"])
    # (2) Cyclic struct + enum variant_part + array + subroutine_type
    dc = FakeDwarf({
        1: {"tag": "DW_TAG_structure_type", "name": "Node", "children": [2, 3, 4]},
        2: {"tag": "DW_TAG_member", "DW_AT_type": 10, "children": []},
        3: {"tag": "DW_TAG_member", "DW_AT_type": 20, "children": []},
        4: {"tag": "DW_TAG_member", "DW_AT_type": 30, "children": []},
        10: {"tag": "DW_TAG_pointer_type", "DW_AT_type": 1, "children": []},  # cycle!
        20: {"tag": "DW_TAG_structure_type", "name": "Opt", "children": [21]},
        21: {"tag": "DW_TAG_variant_part", "children": [22]},
        22: {"tag": "DW_TAG_variant", "children": [23]},
        23: {"tag": "DW_TAG_member", "DW_AT_type": 24, "children": []},
        24: {"tag": "DW_TAG_array_type", "DW_AT_type": 26, "children": [25]},
        25: {"tag": "DW_TAG_subrange_type", "children": []},
        26: {"tag": "DW_TAG_structure_type", "name": "&mut dyn T", "children": []},
        30: {"tag": "DW_TAG_pointer_type", "DW_AT_type": 31, "children": []},
        31: {"tag": "DW_TAG_subroutine_type", "children": [32]},
        32: {"tag": "DW_TAG_formal_parameter", "DW_AT_type": 33, "children": []},
        33: {"tag": "DW_TAG_structure_type", "name": "&mut dyn U", "children": []},
    })
    check("cyclic struct + enum variant + array + fn pointer", sorted(dwarf_type_traits(dc, 1)), ["T", "U"])
    # (3) Fail closed on unhandled type tag, child tag, or typeless member
    raises("unhandled DWARF type tag raises ToolError",
           lambda: dwarf_type_traits(FakeDwarf({1: {"tag": "DW_TAG_ptr_to_member_type", "children": []}}), 1),
           "unhandled DWARF type tag")
    raises("unhandled struct child tag raises ToolError",
           lambda: dwarf_type_traits(FakeDwarf({1: {"tag": "DW_TAG_structure_type", "children": [2]},
                                                2: {"tag": "DW_TAG_friend", "children": []}}), 1),
           "unhandled child tag")
    raises("member without DW_AT_type raises ToolError",
           lambda: dwarf_type_traits(FakeDwarf({1: {"tag": "DW_TAG_structure_type", "children": [2]},
                                                2: {"tag": "DW_TAG_member", "children": []}}), 1),
           "without DW_AT_type")


def control_vtable_base_provenance(check, raises):
    """R46k Fix 2: vtable base provenance must prove traits[f] covers the loaded object:
    (1) must-pass positive cases: entry arg, nested field of entry arg, DWARF-verified static global;
    (2) load through call-returned pointer (Thumb-1 ldr and Thumb-2 ldrd) -> unresolved;
    (3) all three spilled forms of a call-returned pointer (method spilled = 7th H site, vtable
        spilled, base pointer spilled) -> unresolved;
    (4) unverified constant RAM global, mismatched global trait, out-of-bounds offset in global,
        and lost base with no supertrait pointers in image -> unresolved."""
    GLOB, lit = 0x20001000, F + 0x50
    vts = [VT_T]  # no supertrait pointers (self.super_at is empty)

    def run(body, globals_traits=()):
        ins = [(F, "push", "{r4, r5, r6, r7, lr}"), (F + 2, "sub", "sp, #16")]
        for mn, ops in body + [("add", "sp, #16"), ("pop", "{r4, r5, r6, r7, pc}")]:
            step = 4 if ins[-1][1] in ("bl", "ldrd") else 2
            ins.append((ins[-1][0] + step, mn, ops))
        b = one("_ZN1f", ins, METHODS, traits={F: {"T"}}, vtables=vts, words={lit: GLOB},
                globals_traits=globals_traits)
        return [r[3] for r in b.resolved if r[0] == F], len(b.unresolved)

    # (1) Must-pass positive cases (entry arg & nested field load)
    check("entry arg field load resolves",
          run([("ldr", "r1, [r0, #4]"), ("ldr", "r2, [r1, #12]"), ("blx", "r2")]), ([[M1]], 0))
    check("nested entry arg field load resolves",
          run([("ldr", "r0, [r0, #8]"), ("ldr", "r1, [r0, #4]"), ("ldr", "r2, [r1, #12]"), ("blx", "r2")]),
          ([[M1]], 0))
    # (2) Load through call-returned pointer (Thumb-1 ldr and Thumb-2 ldrd)
    check("call-returned pointer (ldr) is unresolved",
          run([("bl", f"{C20:x} <c20>"), ("ldr", "r1, [r0, #4]"), ("ldr", "r2, [r1, #12]"), ("blx", "r2")]),
          ([], 1))
    check("call-returned pointer (ldrd) is unresolved",
          run([("bl", f"{C20:x} <c20>"), ("ldrd", "r0, r1, [r0]"), ("ldr", "r2, [r1, #12]"), ("blx", "r2")]),
          ([], 1))
    # (3) All three spilled forms of a call-returned pointer
    check("spilled method pointer from call-returned base (7th H site form) is unresolved",
          run([("bl", f"{C20:x} <c20>"), ("ldr", "r0, [r0, #4]"), ("ldr", "r0, [r0, #12]"),
               ("str", "r0, [sp, #4]"), ("ldr", "r5, [sp, #4]"), ("blx", "r5")]), ([], 1))
    check("spilled vtable pointer from call-returned base is unresolved",
          run([("bl", f"{C20:x} <c20>"), ("ldr", "r1, [r0, #4]"), ("str", "r1, [sp, #4]"),
               ("ldr", "r1, [sp, #4]"), ("ldr", "r2, [r1, #12]"), ("blx", "r2")]), ([], 1))
    check("spilled call-returned base pointer is unresolved",
          run([("bl", f"{C20:x} <c20>"), ("str", "r0, [sp, #4]"), ("ldr", "r0, [sp, #4]"),
               ("ldr", "r1, [r0, #4]"), ("ldr", "r2, [r1, #12]"), ("blx", "r2")]), ([], 1))
    # (4) Unverified RAM global, lost base with empty super_at, and verified DWARF static global
    g_load = [("ldr", f"r5, [pc, #{lit - ((F + 8) & ~3)}]"), ("ldr", "r1, [r5, #4]"),
              ("ldr", "r2, [r1, #12]"), ("blx", "r2")]
    check("unverified constant RAM global is unresolved", run(g_load), ([], 1))
    check("lost base with empty super_at is unresolved",
          run([("ldr", "r1, [r4, r5]"), ("ldr", "r1, [r1, #4]"), ("ldr", "r2, [r1, #12]"), ("blx", "r2")]),
          ([], 1))
    check("DWARF-verified static global resolves",
          run(g_load, globals_traits=[(GLOB, 12, frozenset({"T"}))]), ([[M1]], 0))
    check("verified global with trait outside traits[f] is unresolved",
          run(g_load, globals_traits=[(GLOB, 12, frozenset({"U"}))]), ([], 1))
    check("out-of-bounds offset in verified global is unresolved",
          run([("ldr", f"r5, [pc, #{lit - ((F + 8) & ~3)}]"), ("ldr", "r1, [r5, #12]"),
               ("ldr", "r2, [r1, #12]"), ("blx", "r2")], globals_traits=[(GLOB, 12, frozenset({"T"}))]),
          ([], 1))


def control_abstract_origin_subprogram_return(check, raises):
    """Concrete out-of-line subprograms with DW_AT_abstract_origin / DW_AT_specification must
    recover DW_AT_type so Fn* vtables keep their real Output type instead of collapsing to None
    and spuriously matching incompatible Output bindings (e.g. false self-recursion on 2115ab5)."""
    class FakeDwarf:
        def __init__(self, dies):
            self.dies = dies
        def name(self, off):
            return self.dies[off].get("name", "")
        def ref(self, off, attr="DW_AT_type"):
            return self.dies[off].get(attr)

    C_RES, C_RES_SHIM, C_BOOL, C_BOOL_SHIM = 0x3100, 0x3140, 0x3200, 0x3240
    VT_RES, VT_BOOL = 0x8000, 0x8040
    d = FakeDwarf({
        1: {"tag": "DW_TAG_namespace", "name": "core", "parent": None, "children": []},
        2: {"tag": "DW_TAG_namespace", "name": "result", "parent": 1, "children": []},
        30: {"tag": "DW_TAG_structure_type", "name": "Result<(), Err>", "parent": 2, "children": []},
        40: {"tag": "DW_TAG_base_type", "name": "bool", "parent": None, "children": []},
        10: {"tag": "DW_TAG_subprogram", "DW_AT_low_pc": f"{C_RES:#x}", "DW_AT_abstract_origin": 20, "parent": None, "children": []},
        20: {"tag": "DW_TAG_subprogram", "name": "{closure#0}", "DW_AT_type": 30, "parent": None, "children": []},
        11: {"tag": "DW_TAG_subprogram", "DW_AT_low_pc": f"{C_RES_SHIM:#x}", "DW_AT_type": 30, "parent": None, "children": []},
        12: {"tag": "DW_TAG_subprogram", "DW_AT_low_pc": f"{C_BOOL:#x}", "DW_AT_type": 40, "parent": None, "children": []},
        13: {"tag": "DW_TAG_subprogram", "DW_AT_low_pc": f"{C_BOOL_SHIM:#x}", "DW_AT_type": 40, "parent": None, "children": []},
        14: {"tag": "DW_TAG_subprogram", "DW_AT_low_pc": "0x3300", "DW_AT_specification": 15, "parent": None, "children": []},
        15: {"tag": "DW_TAG_subprogram", "DW_AT_type": 40, "parent": None, "children": []},
        100: {"tag": "DW_TAG_subprogram", "DW_AT_abstract_origin": 101, "parent": None, "children": []},
        101: {"tag": "DW_TAG_subprogram", "DW_AT_abstract_origin": 100, "parent": None, "children": []},
    })
    rets = dwarf_subprogram_rets(d)
    check("abstract_origin subprogram recovers return type", rets.get(C_RES), "core::result::Result<(), Err>")
    check("specification subprogram recovers return type", rets.get(0x3300), "bool")
    check("cyclic abstract_origin terminates safely", dwarf_type_ref(d, 100), None)

    vt_words = {
        VT_RES: [0, 8, 4, C_RES_SHIM | 1, C_RES | 1],
        VT_BOOL: [0, 8, 4, C_BOOL_SHIM | 1, C_BOOL | 1],
    }
    def dword(a):
        for base, ws in vt_words.items():
            if base <= a < base + 4 * len(ws):
                return ws[(a - base) // 4]
        return None
    names = {
        C_RES_SHIM: {"<ResClos as core::ops::function::FnOnce<(&[u8],)>>::call_once::{shim:vtable#0}"},
        C_RES: {"ResClos"},
        C_BOOL_SHIM: {"<BoolClos as core::ops::function::FnOnce<(&[u8],)>>::call_once::{shim:vtable#0}"},
        C_BOOL: {"BoolClos"},
    }
    raw = [
        {"addr": VT_RES, "type": "ResClos", "trait": "core::ops::function::FnMut<(&[u8])>", "n": 5, "supers": []},
        {"addr": VT_BOOL, "type": "BoolClos", "trait": "core::ops::function::FnMut<(&[u8])>", "n": 5, "supers": []},
    ]
    vts = expand_vtables(raw, dword, lambda a: names.get(a, set()), lambda a: [a], rets.get)
    res_mut = next(v for v in vts if v["addr"] == VT_RES and v["base"] == "core::ops::function::FnMut<(&[u8])>")
    check("FnMut vtable keeps Result Output via abstract_origin", res_mut["output"], "core::result::Result<(), Err>")

    # Closure C_RES invokes captured &mut dyn FnMut<(&[u8]), Output=bool>; must resolve ONLY to C_BOOL (no self-edge).
    code_res = [(C_RES, "push", "{r7, lr}"), (C_RES + 2, "ldrd", "r0, r3, [r0]"),
                (C_RES + 6, "ldr", "r3, [r3, #16]"), (C_RES + 8, "blx", "r3"), (C_RES + 10, "pop", "{r7, pc}")]
    code_bool = [(C_BOOL, "push", "{r7, lr}"), (C_BOOL + 2, "pop", "{r7, pc}")]
    b = one("ResClos", code_res, extra={C_BOOL: ("BoolClos", code_bool), C_RES_SHIM: ("ResShim", code_bool), C_BOOL_SHIM: ("BoolShim", code_bool)},
            vtables=vts, traits={C_RES: {"core::ops::function::FnMut<(&[u8]), Output=bool>"}})
    res_targets = [r[3] for r in b.resolved if r[0] == C_RES]
    check("Output=bool call inside Output=Result closure resolves only to BoolClos (no self-recursion)",
          (res_targets, len(b.unresolved)), ([[C_BOOL]], 0))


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
