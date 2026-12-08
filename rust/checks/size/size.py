#!/usr/bin/env python3
"""Flash bytes by Rust module, with compiler helpers apart and the C baseline beside it.

  size.py rust ARTIFACT   a linked Arm ELF; or a static library or relocatable
                          object, which the tool links first with rust-lld
                          (section GC, emitted relocations, link map)
  size.py c ELF --map MAP the C baseline per linked object (the BASELINE.md
                          method), split into code and constant data, and per
                          function with the constant data each function uses

The method, its limits and the commands behind each published figure are in
README.md beside this file.
"""

from __future__ import annotations

import argparse
import bisect
import json
import os
import re
import shutil
import struct
import subprocess
import sys
import tempfile
import tomllib
from collections import defaultdict
from dataclasses import dataclass, field
from pathlib import Path

HERE = Path(__file__).resolve().parent
RUST = HERE.parent.parent
DEFAULT_ARM_BIN = Path.home() / ".cache/toolchains/gcc-arm-none-eabi-8-2018-q4-major/bin"


class ToolError(Exception):
    """The measurement cannot be trusted. Reported without a traceback."""


# ------------------------------------------------------------------- ELF, ar

SHT_SYMTAB, SHT_RELA, SHT_NOBITS, SHT_REL, SHT_ARM_EXIDX = 2, 4, 8, 9, 0x70000001
SHF_WRITE, SHF_ALLOC, SHF_EXECINSTR = 0x1, 0x2, 0x4
STT_NOTYPE, STT_OBJECT, STT_FUNC, STT_SECTION, STT_FILE = 0, 1, 2, 3, 4
STB_LOCAL = 0
SHN_UNDEF = 0
EF_ARM_ABI_FLOAT_HARD = 0x400

R_ARM_ABS32, R_ARM_REL32, R_ARM_THM_CALL = 2, 3, 10
R_ARM_THM_JUMP24, R_ARM_TARGET1 = 30, 38
R_ARM_THM_MOVW_ABS_NC, R_ARM_THM_MOVT_ABS, R_ARM_THM_JUMP19 = 47, 48, 51
R_ARM_THM_JUMP11, R_ARM_THM_JUMP8 = 102, 103


def cstr(data: bytes, offset: int) -> str:
    return data[offset:data.index(b"\0", offset)].decode("utf-8", "replace")


@dataclass
class Section:
    index: int
    name: str
    type: int
    flags: int
    addr: int
    offset: int
    size: int
    link: int
    info: int

    @property
    def end(self) -> int:
        return self.addr + self.size

    @property
    def loadable(self) -> bool:
        return bool(self.flags & SHF_ALLOC) and self.type != SHT_NOBITS and self.size > 0

    @property
    def kind(self) -> str:
        """Report column: text, rodata, data (flash initializer), vectors or exidx."""
        if self.type == SHT_ARM_EXIDX or self.name.startswith(".ARM.ex"):
            return "exidx"
        if self.name in ("vectors", ".vectors", ".vector_table", ".isr_vector"):
            return "vectors"
        if self.flags & SHF_EXECINSTR:
            return "text"
        if self.flags & SHF_WRITE:
            return "data"
        return "rodata"


@dataclass
class Symbol:
    name: str
    value: int
    size: int
    type: int
    bind: int
    shndx: int


class Elf:
    def __init__(self, data: bytes, label: str):
        if data[:4] != b"\x7fELF":
            raise ToolError(f"{label}: not an ELF file")
        if data[4] != 1 or data[5] != 1:
            raise ToolError(f"{label}: not a little-endian ELF32 file")
        self.label, self.data = label, data
        self.type, machine = struct.unpack_from("<HH", data, 16)
        if machine != 40:
            raise ToolError(f"{label}: not an Arm ELF file")
        (self.flags,) = struct.unpack_from("<I", data, 36)
        (shoff,) = struct.unpack_from("<I", data, 32)
        shentsize, shnum, shstrndx = struct.unpack_from("<HHH", data, 46)
        raw = [struct.unpack_from("<10I", data, shoff + i * shentsize) for i in range(shnum)]
        names = raw[shstrndx][4] if raw else 0
        self.sections = [
            Section(i, cstr(data, names + h[0]), h[1], h[2], h[3], h[4], h[5], h[6], h[7])
            for i, h in enumerate(raw)
        ]
        self.symbols: list[Symbol] = []
        for sec in self.sections:
            if sec.type == SHT_SYMTAB:
                strings = self.sections[sec.link].offset
                for i in range(sec.size // 16):
                    name, value, size, info, _, shndx = struct.unpack_from(
                        "<IIIBBH", data, sec.offset + 16 * i)
                    self.symbols.append(
                        Symbol(cstr(data, strings + name), value, size, info & 15, info >> 4, shndx))
                break
        # (index of the section the relocation applies to, offset or address, symbol, type)
        self.relocations: list[tuple[int, int, int, int]] = []
        for sec in self.sections:
            if sec.type in (SHT_REL, SHT_RELA):
                step = 8 if sec.type == SHT_REL else 12
                for i in range(sec.size // step):
                    offset, info = struct.unpack_from("<II", data, sec.offset + step * i)
                    self.relocations.append((sec.info, offset, info >> 8, info & 0xFF))

    @property
    def hard_float(self) -> bool:
        return bool(self.flags & EF_ARM_ABI_FLOAT_HARD)

    def has_section(self, name: str) -> bool:
        return any(s.name == name and s.size for s in self.sections)

    def load_extent(self) -> int:
        """Distance from the first to the last file-backed load byte (the BIN size)."""
        (phoff,) = struct.unpack_from("<I", self.data, 28)
        phentsize, phnum = struct.unpack_from("<HH", self.data, 42)
        loads = []
        for i in range(phnum):
            kind, _, _, paddr, filesz, *_ = struct.unpack_from("<8I", self.data, phoff + i * phentsize)
            if kind == 1 and filesz:
                loads.append((paddr, paddr + filesz))
        return max(b for _, b in loads) - min(a for a, _ in loads) if loads else 0


def ar_members(data: bytes, label: str):
    """Yield (member name, bytes) of a GNU ar archive."""
    if data[:8] != b"!<arch>\n":
        raise ToolError(f"{label}: not an ar archive")
    pos, longnames = 8, b""
    while pos + 60 <= len(data):
        header = data[pos:pos + 60]
        name = header[:16].decode("ascii", "replace").rstrip()
        size = int(header[48:58].decode("ascii").strip())
        body = data[pos + 60:pos + 60 + size]
        pos += 60 + size + (size & 1)
        if name == "//":
            longnames = body
            continue
        if name in ("/", "/SYM64/"):
            continue
        if name.startswith("/") and name[1:].isdigit():
            start = int(name[1:])
            name = longnames[start:longnames.index(b"\n", start)].decode().rstrip("/")
        else:
            name = name.rstrip("/")
        yield name, body


# --------------------------------------------------------------- link maps

@dataclass
class Input:
    """One input section of the link, as the linker map lists it."""
    addr: int
    size: int
    origin: str
    name: str


def parse_map(path: Path) -> list[Input]:
    text = path.read_text(errors="replace")
    if "Linker script and memory map" in text:
        return parse_gnu_map(text)
    return parse_lld_map(text)


def parse_lld_map(text: str) -> list[Input]:
    inputs = []
    for line in text.splitlines():
        fields = line.split(maxsplit=4)
        if len(fields) != 5:
            continue
        try:
            addr, size = int(fields[0], 16), int(fields[2], 16)
        except ValueError:
            continue
        match = re.fullmatch(r"(.+):\((.+)\)", fields[4])
        if match and size:
            inputs.append(Input(addr, size, match[1], match[2]))
    return inputs


def parse_gnu_map(text: str) -> list[Input]:
    """Input sections of a GNU ld map, read as BASELINE.md's map-flash.py reads them."""
    inputs, pending, started = [], "", False
    for line in text.splitlines():
        if line.startswith("Linker script and memory map"):
            started = True
            continue
        if not started:
            continue
        if line and not line[0].isspace():
            pending = ""
            continue
        if match := re.fullmatch(r" (\.\S+|COMMON)\s*", line):
            pending = match[1]
            continue
        match = re.fullmatch(
            r"\s*(?:(\.\S+|\*fill\*|COMMON)\s+)?0x([0-9a-f]+)\s+0x([0-9a-f]+)(?:\s+(\S+))?\s*", line)
        if match:
            name, owner, size = match[1] or pending, match[4], int(match[3], 16)
            if owner and name and name != "*fill*" and size:
                inputs.append(Input(int(match[2], 16), size, owner, name))
            pending = ""
    return inputs


def map_matches(elf: Elf, path: Path) -> bool:
    """Whether a linker map describes this ELF: every loadable output section
    appears in it with the same name, address and size."""
    text = path.read_text(errors="replace")
    listed, pending = set(), None
    for line in text.splitlines():
        fields = line.split()
        if len(fields) == 5 and not fields[4].endswith(")"):  # LLD: VMA LMA Size Align Out
            try:
                listed.add((fields[4], int(fields[0], 16), int(fields[2], 16)))
            except ValueError:
                pass
            continue
        # GNU ld: an output section starts in column 0, "name 0xaddr 0xsize", or
        # its name alone when long, with the numbers on the next line.
        if line and not line[0].isspace():
            if len(fields) == 1:
                pending = fields[0]
                continue
            name, numbers = fields[0], fields[1:3]
        elif pending and len(fields) >= 2:
            name, numbers = pending, fields[:2]
        else:
            pending = None
            continue
        pending = None
        if len(numbers) == 2 and all(n.startswith("0x") for n in numbers):
            listed.add((name, int(numbers[0], 16), int(numbers[1], 16)))
    return all((s.name, s.addr, s.size) in listed for s in elf.sections if s.loadable)


def find_map(elf: Elf, elf_path: Path, given: str | None) -> Path | None:
    """The map for a linked image: as given (checked), or with `auto` the one
    firmware.map among the target directory's build-script outputs that matches."""
    if given is None:
        return None
    if given != "auto":
        if not map_matches(elf, Path(given)):
            raise ToolError(f"{given} does not describe {elf_path}: rebuild them as a pair")
        return Path(given)
    candidates = sorted(elf_path.parent.glob(f"build/{elf_path.name}-*/out/*.map"))
    matching = [c for c in candidates if map_matches(elf, c)]
    if len(matching) != 1:
        raise ToolError(f"--map auto found {len(matching)} matching maps among {len(candidates)} "
                        f"under {elf_path.parent}/build; pass --map")
    return matching[0]


# ---------------------------------------------------------- classification

STD_CRATES = {"core", "alloc", "std", "compiler_builtins"}
RUNTIME_ARCHIVES = {"libgcc", "libc_nano", "libg_nano", "libc", "libg", "libm", "libnosys"}
# Compiler and C runtime entry points. They are listed apart: an image links one
# copy, whichever module first needs it (DECISION section 7, E1).
HELPER = re.compile(
    r"__aeabi_\w+|__gnu_thumb1_case_\w+|__gnu_[fh]2[fh]\w*"
    r"|__(?:u?div|u?mod|u?divmod|mul|ash[lr]|lsh[lr]|neg|u?cmp)[sdt]i[234]"
    r"|__(?:add|sub|mul|div|neg)[sdt]f3|__(?:eq|ne|lt|le|gt|ge|unord|cmp)[sdt]f2"
    r"|__fix(?:uns)?[sdt]f[sdt]i|__float(?:un)?[sdt]i[sdt]f|__(?:extend|trunc)[sdt]f[sdt]f2"
    r"|__(?:clz|ctz|ffs|popcount|parity|bswap)[sdt]i2|__u?divmod[sd]i4"
    r"|mem(?:cpy|move|set|cmp)|bcmp|strlen")
PANIC_HANDLERS = re.compile(r"(?:.*::)?rust_begin_unwind|__rustc.*|rust_panic|__rust_\w+")
# Text that only panic paths carry: core's messages and source locations.
PANIC_TEXT = re.compile(
    r"attempt to (?:add|subtract|multiply|divide|calculate the remainder|negate|shift left|shift right)"
    r"|index out of bounds|called `(?:Option|Result)::(?:unwrap|expect)\(\)`|explicit panic"
    r"|assertion failed|entered unreachable code|slice index starts at|range (?:start|end) index"
    r"|out of range for slice|is not a char boundary|capacity overflow|panicked at|divide by zero"
    r"|/rustc/[0-9a-f]{40}/|[\w./-]*\w\.rs\b")

C_LAYOUT = {"board", "crt0_v6m", "crt0_v7m", "crt1", "vectors"}
C_HAL = {"nvic", "stm32_dma"}
C_USB = {"hal_serial_usb", "hal_usb", "hal_usb_lld", "usbcfg"}
C_FATFS = {"ff", "ffunicode"}
C_STREAMS = {"chprintf", "memstreams", "nullstreams"}


def member_of(origin: str) -> str:
    """Archive member or object file name of a map origin."""
    if origin.endswith(")") and "(" in origin:
        return origin.rsplit("(", 1)[1][:-1]
    return Path(origin).name


def is_builtins_member(member: str) -> bool:
    """compiler-builtins' Rust objects, and the compiler-rt C objects it bundles (`<hash>-name.o`)."""
    return member.startswith("compiler_builtins-") or re.fullmatch(r"[0-9a-f]{16}-[\w.]+\.o", member) is not None


def runtime_of(origin: str) -> str | None:
    """Arithmetic or C runtime library that supplied an input section, if any."""
    if "compiler_builtins" in origin or is_builtins_member(member_of(origin)):
        return "compiler-builtins"
    match = re.search(r"(?:^|/)(lib[\w+-]+?)\.a\(", origin)
    if match and match[1] in RUNTIME_ARCHIVES:
        return match[1]
    return None


def is_rust_origin(origin: str) -> bool:
    return member_of(origin).endswith(".rcgu.o")


def c_group(origin: str, section: str) -> str:
    """Owner of a C input section as BASELINE.md's 'Flash by linked input' names it."""
    runtime = runtime_of(origin)
    if runtime:
        return runtime
    obj = Path(member_of(origin)).stem
    if obj in C_LAYOUT:
        return "Startup, vectors and board"
    if obj in C_USB:
        return "USB"
    if obj.startswith("hal") or obj in C_HAL:
        return "HAL and MCU support except USB"
    if obj in C_FATFS:
        return "FatFs"
    if obj in C_STREAMS:
        return "ChibiOS streams and formatter"
    if obj.startswith("ch") or obj == "osal":
        return "ChibiOS kernel, CPU port and OSAL"
    if obj.startswith(("Font", "numfont")) or section == ".rodata.button_icons":
        return "Fonts and button icons"
    return f"{obj}.o"


def normalize_rust(text: str) -> str:
    text = re.sub(r"\[[0-9a-f]+\]", "", text)  # v0 crate disambiguators
    return re.sub(r"::h[0-9a-f]{16}$", "", text)  # legacy hash


def split_top(text: str, sep: str) -> list[str]:
    parts, depth, start, i = [], 0, 0, 0
    while i < len(text):
        ch = text[i]
        if ch in "<([":
            depth += 1
        elif ch in ")]" or (ch == ">" and text[i - 1:i] != "-"):
            depth -= 1
        elif depth == 0 and text.startswith(sep, i):
            parts.append(text[start:i])
            i += len(sep)
            start = i
            continue
        i += 1
    parts.append(text[start:])
    return parts


def leading_path(text: str) -> str | None:
    text = re.sub(r'^(?:&(?:mut )?|\*(?:const|mut) |dyn |unsafe |extern "[^"]*" )+', "", text.strip())
    if text.startswith("<"):
        return qualified_owner(text)
    match = re.match(r"[A-Za-z_]\w*(?:::[A-Za-z_]\w*)*", text)
    return match[0] if match and "::" in match[0] else None


def qualified_owner(text: str) -> str | None:
    """Type or trait path that owns `<Self as Trait>::item` or `<Self>::item`.

    A workspace path wins over a standard library one; among standard library
    paths the trait wins (so `<u32 as core::fmt::Display>::fmt` is core::fmt).
    """
    depth = 0
    for i, ch in enumerate(text):
        if ch == "<":
            depth += 1
        elif ch == ">" and text[i - 1:i] != "-":
            depth -= 1
            if depth == 0:
                break
    else:
        return None
    parts = split_top(text[1:i], " as ")
    candidates = [leading_path(p) for p in parts[:2]]
    for path in candidates:
        if path and path.split("::")[0] not in STD_CRATES:
            return path
    for path in reversed(candidates):
        if path:
            return path
    return "core::primitive::_"


def rust_module(name: str, depth: int) -> str:
    """Module path of a demangled Rust item, cut to `depth` components."""
    text = name
    while (stripped := re.sub(r"::\{[^{}]*\}", "", text)) != text:
        text = stripped
    owner = qualified_owner(text) if text.startswith("<") else leading_path(text)
    parts = (owner or text).split("::")[:-1]  # drop the type, trait, function or static
    return "::".join(parts[:depth]) if parts else (owner or text)


GLUE_SOURCE = re.compile(r"/rust/(?:checks|.*?/(?:tests|examples|benches))/")


def source_owner(path: str, depth: int) -> tuple[str, str]:
    """('rust', module), ('std', module) or ('glue', path) for a source file.

    Workspace crates and registry crates give `crate::module`; other workspace
    files (a board's bin source outside src/) give their path below rust/.
    Probe and test sources (under rust/checks, or a tests, examples or benches
    directory) and anything unknown are glue.
    """
    def module(crate: str, rest: str, roots: tuple[str, ...]) -> str:
        parts = rest.split("/")
        if parts[-1] in roots:
            parts = parts[:-1]
        return "::".join([crate.replace("-", "_"), *parts][:depth])

    if GLUE_SOURCE.search(path):
        return "glue", path
    if match := re.search(r"/rust/(?:crates|boards)/([A-Za-z0-9_-]+)/src/(.+)\.rs$", path):
        return "rust", module(match[1], match[2], ("mod", "lib", "main"))
    if match := re.search(r"/library/([\w-]+)/src/(.+)\.rs$", path):
        return "std", module(match[1], match[2], ("mod", "lib"))
    if match := re.search(r"/registry/src/[^/]+/([A-Za-z0-9_-]+?)-\d[^/]*/src/(.+)\.rs$", path):
        return "rust", module(match[1], match[2], ("mod", "lib"))
    if match := re.search(r"/rust/((?:crates|boards)/.+\.rs)$", path):
        return "rust", match[1]
    return "glue", path


class Demangler:
    def __init__(self, program: str | None = None):
        self.program = program or os.environ.get("CXXFILT") or shutil.which("c++filt")
        if not self.program:
            raise ToolError("c++filt not found: install GNU binutils 2.36 or later, or set CXXFILT")
        self.cache: dict[str, str | None] = {}
        test = "_RNvNtCs1234_7mycrate3fmt5write"
        if self.demangle([test])[test] != "mycrate::fmt::write":
            raise ToolError(f"{self.program} does not demangle Rust v0 symbols; binutils 2.36 or later is needed")

    def demangle(self, names) -> dict[str, str | None]:
        todo = sorted({n for n in names if n.startswith(("_R", "_ZN")) and n not in self.cache})
        if todo:
            out = subprocess.run([self.program], input="\n".join(todo) + "\n", capture_output=True,
                                 text=True, check=True).stdout.splitlines()
            if len(out) != len(todo):
                raise ToolError("c++filt returned a different number of lines than it was given")
            for name, text in zip(todo, out):
                self.cache[name] = None if text == name else normalize_rust(text)
        return {n: self.cache.get(n) for n in names}


# ------------------------------------------------------------- references

def thumb_branch_target(data: bytes, pos: int, address: int) -> int | None:
    """Target of the Thumb BL, B.W or B<c>.W at `address` (bytes at file offset `pos`)."""
    hi, lo = struct.unpack_from("<HH", data, pos)
    if hi >> 11 != 0b11110:
        if hi >> 11 == 0b11100:  # B T2, 11-bit
            off = (hi & 0x7FF) << 1
            return address + 4 + (off - 0x1000 if off & 0x800 else off)
        if hi >> 12 == 0b1101:  # B<c> T1, 8-bit
            off = (hi & 0xFF) << 1
            return address + 4 + (off - 0x200 if off & 0x100 else off)
        return None
    s = (hi >> 10) & 1
    j1, j2 = (lo >> 13) & 1, (lo >> 11) & 1
    if lo & 0x1000:  # BL, B.W (T4)
        i1, i2 = 1 - (j1 ^ s), 1 - (j2 ^ s)
        off = (s << 24) | (i1 << 23) | (i2 << 22) | ((hi & 0x3FF) << 12) | ((lo & 0x7FF) << 1)
        return address + 4 + (off - (1 << 25) if s else off)
    off = (s << 20) | (j2 << 19) | (j1 << 18) | ((hi & 0x3F) << 12) | ((lo & 0x7FF) << 1)  # B<c>.W
    return address + 4 + (off - (1 << 21) if s else off)


def thumb_mov16(data: bytes, pos: int) -> tuple[int, int] | None:
    """(imm16, Rd) of a Thumb-2 MOVW or MOVT."""
    hi, lo = struct.unpack_from("<HH", data, pos)
    if hi & 0xFB70 not in (0xF240, 0xF2C0):
        return None
    imm = ((hi & 0xF) << 12) | (((hi >> 10) & 1) << 11) | (((lo >> 12) & 7) << 8) | (lo & 0xFF)
    return imm, (lo >> 8) & 0xF


# ------------------------------------------------------------------ image

@dataclass
class Item:
    start: int
    size: int
    section: Section
    names: list[str] = field(default_factory=list)
    named: bool = False
    origin: str = ""
    input: str = ""
    owner: str = ""
    category: str = ""  # rust, std, glue, exports, c, helper, linker, shared, unreferenced, alignment, exidx

    @property
    def end(self) -> int:
        return self.start + self.size


class Image:
    """Items covering every loadable byte of a linked image, and their references."""

    def __init__(self, elf: Elf, inputs: list[Input] | None):
        self.elf = elf
        self.inputs = sorted(inputs or [], key=lambda i: i.addr)
        self.loads = [s for s in elf.sections if s.loadable]
        self.flash_sections = {s.name: s.size for s in self.loads}
        self.method = "relocations" if any(
            r[0] in {s.index for s in self.loads} for r in elf.relocations) else "literal pools"
        raw = self._references()
        self.items: list[Item] = []
        targets = sorted({t for _, t, _ in raw})
        for sec in self.loads:
            self.items.extend(self._section_items(sec, targets))
        self.items.sort(key=lambda i: i.start)
        self.starts = [i.start for i in self.items]
        self._origins()
        self.owner_categories: dict[str, str] = {}
        self.edges: dict[int, set[int]] = defaultdict(set)  # item index -> referenced item indexes
        self.calls: dict[int, set[int]] = defaultdict(set)
        for src, tgt, kind in raw:
            a, b = self.find(src), self.find(tgt)
            if a is not None and b is not None and a != b:
                (self.calls if kind == "call" else self.edges)[a].add(b)

    # -- construction

    def section_at(self, address: int) -> Section | None:
        for sec in self.loads:
            if sec.addr <= address < sec.end:
                return sec
        return None

    def _word(self, sec: Section, address: int) -> int:
        return struct.unpack_from("<I", self.elf.data, sec.offset + address - sec.addr)[0]

    def _normalize(self, target: int) -> int:
        """Clear the Thumb bit of a code address."""
        sec = self.section_at(target & ~1)
        return target & ~1 if sec is not None and sec.kind == "text" else target

    def _references(self) -> list[tuple[int, int, str]]:
        return self._relocation_refs() if self.method == "relocations" else self._literal_refs()

    def _relocation_refs(self) -> list[tuple[int, int, str]]:
        refs, data = [], self.elf.data
        by_index = {s.index: s for s in self.loads}
        movw: dict[tuple[int, int, int], int] = {}
        for sec_index, address, sym, rtype in sorted(self.elf.relocations):
            sec = by_index.get(sec_index)
            if sec is None or not sec.addr <= address < sec.end:
                continue
            pos = sec.offset + address - sec.addr
            if rtype in (R_ARM_ABS32, R_ARM_TARGET1):
                refs.append((address, self._normalize(self._word(sec, address)), "data"))
            elif rtype == R_ARM_REL32:
                value = self._word(sec, address)
                refs.append((address, self._normalize((address + value) & 0xFFFFFFFF), "data"))
            elif rtype in (R_ARM_THM_CALL, R_ARM_THM_JUMP24, R_ARM_THM_JUMP19, R_ARM_THM_JUMP11, R_ARM_THM_JUMP8):
                target = thumb_branch_target(data, pos, address)
                if target is not None:
                    refs.append((address, target, "call"))
            elif rtype == R_ARM_THM_MOVW_ABS_NC:
                if (decoded := thumb_mov16(data, pos)):
                    movw[(sec_index, sym, decoded[1])] = decoded[0]
            elif rtype == R_ARM_THM_MOVT_ABS:
                if (decoded := thumb_mov16(data, pos)) and (sec_index, sym, decoded[1]) in movw:
                    low = movw.pop((sec_index, sym, decoded[1]))
                    refs.append((address, self._normalize(decoded[0] << 16 | low), "data"))
        return refs

    def _literal_refs(self) -> list[tuple[int, int, str]]:
        """Without relocations: words in literal pools ($d) that hold an image address."""
        marks = defaultdict(list)
        for sym in self.elf.symbols:
            if sym.name[:2] in ("$t", "$d", "$a") and (not sym.name[2:] or sym.name[2] == "."):
                marks[sym.shndx].append((sym.value, sym.name[1]))
        refs = []
        for sec in self.loads:
            if sec.kind != "text":
                continue
            points = sorted(marks.get(sec.index, []))
            if not points:
                raise ToolError(f"{self.elf.label}: no relocations and no mapping symbols; relink with --emit-relocs")
            for k, (start, kind) in enumerate(points):
                end = points[k + 1][0] if k + 1 < len(points) else sec.end
                if kind == "d":
                    for word_at in range((start + 3) & ~3, end - 3, 4):
                        value = self._word(sec, word_at)
                        if self.section_at(value & ~1) is not None:
                            refs.append((word_at, self._normalize(value), "data"))
                else:
                    pending: dict[int, int] = {}
                    pos = start
                    while pos + 4 <= end:
                        hw = struct.unpack_from("<H", self.elf.data, sec.offset + pos - sec.addr)[0]
                        wide = hw >> 11 in (0b11101, 0b11110, 0b11111)
                        if wide and (decoded := thumb_mov16(self.elf.data, sec.offset + pos - sec.addr)):
                            imm, rd = decoded
                            if hw & 0xFB70 == 0xF240:
                                pending[rd] = imm
                            elif rd in pending:
                                value = imm << 16 | pending.pop(rd)
                                if self.section_at(value & ~1) is not None:
                                    refs.append((pos, self._normalize(value), "data"))
                        pos += 4 if wide else 2
        # Pointer words in constant data count only when they hit a symbol or a code-referenced address.
        anchors = {s.value & ~1 if s.type == STT_FUNC else s.value for s in self.elf.symbols
                   if s.size and s.type in (STT_FUNC, STT_OBJECT)} | {t for _, t, _ in refs}
        for sec in self.loads:
            if sec.kind in ("rodata", "data"):
                for word_at in range((sec.addr + 3) & ~3, sec.end - 3, 4):
                    value = self._normalize(self._word(sec, word_at))
                    if value in anchors:
                        refs.append((word_at, value, "data"))
        return refs

    def _section_items(self, sec: Section, targets: list[int]) -> list[Item]:
        syms = []
        for sym in self.elf.symbols:
            if sym.shndx != sec.index or not sym.size or sym.name.startswith("$"):
                continue
            if sym.type not in (STT_FUNC, STT_OBJECT) and not (sym.type == STT_NOTYPE and sym.bind != STB_LOCAL):
                continue
            start = sym.value & ~1 if sym.type == STT_FUNC else sym.value
            syms.append((start, -sym.size, sym.name))
        items: list[Item] = []
        for start, neg, name in sorted(syms):
            end = start - neg
            if items and start < items[-1].end:  # alias or nested symbol: one item
                items[-1].names.append(name)
                items[-1].size = max(items[-1].end, end) - items[-1].start
                continue
            items.append(Item(start, end - start, sec, [name], named=True))
        # Bytes no symbol covers: split at input section starts and at referenced addresses.
        cuts = sorted({i.addr for i in self.inputs if sec.addr <= i.addr < sec.end}
                      | {t for t in targets if sec.addr <= t < sec.end})
        gaps, cursor = [], sec.addr
        for item in items:
            if item.start > cursor:
                gaps.append((cursor, item.start))
            cursor = max(cursor, item.end)
        if cursor < sec.end:
            gaps.append((cursor, sec.end))
        for lo, hi in gaps:
            points = [lo] + [c for c in cuts[bisect.bisect_right(cuts, lo):bisect.bisect_left(cuts, hi)]] + [hi]
            for a, b in zip(points, points[1:]):
                if b > a:
                    items.append(Item(a, b - a, sec))
        return items

    def _origins(self) -> None:
        if not self.inputs:
            return
        starts = [i.addr for i in self.inputs]
        for item in self.items:
            k = bisect.bisect_right(starts, item.start) - 1
            if k >= 0 and item.start < self.inputs[k].addr + self.inputs[k].size:
                item.origin, item.input = self.inputs[k].origin, self.inputs[k].name

    def find(self, address: int) -> int | None:
        k = bisect.bisect_right(self.starts, address) - 1
        if k >= 0 and address < self.items[k].end:
            return k
        return None

    # -- attribution

    def propagate(self) -> None:
        """Anonymous items take the owners of the items that reference them."""
        incoming: dict[int, set[int]] = defaultdict(set)
        for src, targets in self.edges.items():
            for tgt in targets:
                incoming[tgt].add(src)
        owners: dict[int, set[str]] = {k: {i.owner} for k, i in enumerate(self.items) if i.owner}
        anonymous = [k for k, i in enumerate(self.items) if not i.owner]
        changed = True
        while changed:
            changed = False
            for k in anonymous:
                labels = set(owners.get(k, ()))
                for src in incoming.get(k, ()):
                    labels |= owners.get(src, set())
                if labels != owners.get(k, set()):
                    owners[k], changed = labels, True
        for k in anonymous:
            item, labels = self.items[k], owners.get(k, set())
            if len(labels) == 1:
                item.owner = next(iter(labels))
                item.category = self.category_of(item.owner)
            elif labels:
                item.owner, item.category = "shared: " + " + ".join(sorted(labels)), "shared"
            elif self.is_padding(item, incoming.get(k)):
                item.owner = item.category = "alignment"
            else:
                item.owner = item.category = "unreferenced"

    def is_padding(self, item: Item, referrers) -> bool:
        """Unreferenced fill between items: LLD's 0xd4 trap fill in code, zeros in data."""
        if referrers or item.named:
            return False
        body = set(self.bytes_of(item))
        return item.size < 8 and body <= {0x00, 0xD4}

    def category_of(self, owner: str) -> str:
        return self.owner_categories.get(owner, "rust")

    def bytes_of(self, item: Item) -> bytes:
        off = item.section.offset + item.start - item.section.addr
        return self.elf.data[off:off + item.size]


# ---------------------------------------------------------------- Rust side

@dataclass
class Options:
    depth: int = 2
    glue_crates: tuple[str, ...] = ()
    glue_paths: tuple[str, ...] = ()
    fold_wrappers: bool = False
    addr2line: str | None = None
    lines: bool = True


def classify_rust(image: Image, elf_path: Path, demangled: dict, opts: Options) -> dict:
    """Owners for every item of a Rust (or mixed Rust and C) image."""
    categories: dict[str, str] = {}
    export_items = []
    for k, item in enumerate(image.items):
        if not item.named:
            if item.section.kind == "exidx":
                item.owner = item.category = "exidx"
            elif item.origin == "<internal>":
                if item.section.kind == "text":  # thunks and other synthesized code
                    item.owner = item.category = "linker"
                # merged strings and constants: owners come from their referrers
            elif item.origin and (runtime := runtime_of(item.origin)):
                item.owner, item.category = f"helper {runtime}", "helper"
            elif item.origin and not is_rust_origin(item.origin):
                item.owner, item.category = "C: " + c_group(item.origin, item.input), "c"
            continue
        texts = [demangled.get(n) for n in item.names]
        rust_names = [t for t in texts if t]
        runtime = runtime_of(item.origin) if item.origin else None
        if runtime or any(HELPER.fullmatch(n) for n in item.names) or any(
                t.startswith("compiler_builtins::") for t in rust_names):
            item.owner, item.category = "helper " + (runtime or "?"), "helper"
        elif item.section.kind == "exidx":
            item.owner = item.category = "exidx"
        elif rust_names:
            module = rust_module(rust_names[0], opts.depth)
            crate = module.split("::")[0]
            if crate in opts.glue_crates:
                item.owner, item.category = "probe glue", "glue"
            elif crate in STD_CRATES:
                item.owner, item.category = module, "std"
            else:
                item.owner, item.category = module, "rust"
        elif item.origin and not is_rust_origin(item.origin) and item.origin != "<internal>":
            item.owner, item.category = "C: " + c_group(item.origin, item.input), "c"
        elif item.origin == "<internal>":
            item.owner = item.category = "linker"
        else:
            item.owner, item.category = "exports", "exports"
            if item.section.kind == "text":
                export_items.append(k)
        categories[item.owner] = item.category
    image.owner_categories = categories
    line_split = split_exports_by_lines(image, export_items, elf_path, opts) if export_items else {}
    image.propagate()
    return line_split


def split_exports_by_lines(image: Image, export_items: list[int], elf_path: Path, opts: Options) -> dict:
    """Charge bytes of unmangled Rust functions (probe exports, C entry points) to the
    workspace module whose source the innermost inlined frame names (DWARF lines)."""
    if not opts.lines or not image.elf.has_section(".debug_line"):
        return {}
    tool = opts.addr2line or str(DEFAULT_ARM_BIN / "arm-none-eabi-addr2line")
    # Files of mangled Rust functions name their module: a bin crate's sources
    # outside src/ then get the same module path as its mangled items.
    known = [k for k, i in enumerate(image.items) if i.category == "rust" and i.named and i.section.kind == "text"]
    addresses = [a for k in export_items for a in range(image.items[k].start, image.items[k].end, 2)]
    addresses += [image.items[k].start for k in known]
    out = subprocess.run([tool, "-a", "-i", "-e", str(elf_path)], input="".join(f"{a:#x}\n" for a in addresses),
                         capture_output=True, text=True, check=True).stdout.splitlines()
    frames: dict[int, list[str]] = {}
    current = None
    for line in out:
        if line.startswith("0x"):
            current = int(line, 16)
            frames[current] = []
        elif current is not None:
            path = re.sub(r":(?:\d+|\?)(?: \(discriminator \d+\))?$", "", line)
            if path.endswith(".rs") and "/" in path:  # skip "??" and compile-unit names without lines
                frames[current].append(os.path.normpath(path))
    votes: dict[str, dict[str, int]] = defaultdict(lambda: defaultdict(int))
    for k in known:
        if (chain := frames.get(image.items[k].start)):
            votes[chain[-1]][image.items[k].owner] += 1  # outermost frame: the function's own file
    learned = {f: max(v, key=v.get) for f, v in votes.items()}

    def owner_of(path: str) -> tuple[str, str]:
        if any(re.search(g, path) for g in opts.glue_paths):
            return "glue", path
        kind, label = source_owner(path, opts.depth)
        if kind == "rust" and label.endswith(".rs") and path in learned:
            return "rust", learned[path]
        return kind, label

    split: dict[int, dict[str, int]] = {}
    for k in export_items:
        item = image.items[k]
        shares: dict[str, int] = defaultdict(int)
        for a in range(item.start, item.end, 2):
            owners = [owner_of(f) for f in frames.get(a, [])]
            chosen = next((o for o in owners if o[0] == "rust" and o[1].split("::")[0] not in opts.glue_crates),
                          None) or next((o for o in owners if o[0] in ("glue", "rust")), None)
            label = chosen[1] if chosen and chosen[0] == "rust" and chosen[1].split("::")[0] not in \
                opts.glue_crates else "probe glue" if chosen else "exports"
            shares[label] += min(2, item.end - a)
        if set(shares) == {"exports"}:
            continue  # no line information for this function
        modules = {m: n for m, n in shares.items() if m not in ("exports", "probe glue")}
        if modules:
            main = max(modules, key=modules.get)
            # Bytes without line information belong to the function they sit in.
            # With --fold-wrappers (probes whose exports each wrap one operation)
            # the wrapper's own lines, its entry, exit and argument handling, are
            # charged too: they stand in for the out-of-line function C has.
            shares[main] += shares.pop("exports", 0)
            if opts.fold_wrappers:
                shares[main] += shares.pop("probe glue", 0)
            item.owner = main  # constant data this function references follows it
            image.owner_categories.setdefault(main, "rust")
        split[k] = dict(shares)
    return split


def display_name(item: Item, demangled: dict) -> str:
    plain = [n for n in item.names if not demangled.get(n)]
    return plain[0] if plain else demangled.get(item.names[0]) or item.names[0] if item.names else f"{item.start:#x}"


def rust_report(image: Image, line_split: dict, demangled: dict) -> dict:
    rows: dict[str, dict[str, int]] = defaultdict(lambda: defaultdict(int))
    categories = dict(image.owner_categories)
    helpers: dict[str, dict] = {}
    for k, item in enumerate(image.items):
        kind = item.section.kind
        if item.category == "helper":
            label = display_name(item, demangled) if item.names else f"({member_of(item.origin)})"
            entry = helpers.setdefault(label, {"size": 0, "origin": item.owner.removeprefix("helper ")})
            entry["size"] += item.size
            continue
        if k in line_split:
            for label, n in line_split[k].items():
                rows[label][kind] += n
                categories.setdefault(label, "glue" if label == "probe glue" else
                                      "exports" if label == "exports" else "rust")
            continue
        rows[item.owner][kind] += item.size
        categories.setdefault(item.owner, item.category)
    gaps = image.elf.load_extent() - sum(image.flash_sections.values())
    if gaps > 0:
        rows["gaps between output sections"]["text"] += gaps
        categories["gaps between output sections"] = "alignment"
    checks = run_checks(image, demangled)
    return {
        "rows": {k: dict(v) for k, v in rows.items()},
        "categories": categories,
        "helpers": dict(sorted(helpers.items(), key=lambda kv: -kv[1]["size"])),
        "checks": checks,
    }


def run_checks(image: Image, demangled: dict) -> dict:
    fmt, panic_paths, strings = [], [], []
    for item in image.items:
        if item.category in ("c", "helper"):
            continue
        for name in item.names:
            text = demangled.get(name) or name
            if "core::fmt" in text:
                fmt.append({"name": text, "size": item.size})
            elif re.search(r"core::panicking|panic_bounds_check|unwrap_failed|expect_failed|slice_\w+_fail"
                           r"|rust_begin_unwind|core::panic::", text):
                panic_paths.append({"name": text, "size": item.size})
        if item.section.kind in ("rodata", "data") and item.category not in ("c", "helper"):
            for match in re.finditer(rb"[\x20-\x7e]{4,}", image.bytes_of(item)):
                text = match.group().decode()
                if PANIC_TEXT.search(text):
                    strings.append({"owner": item.owner, "address": f"{item.start + match.start():#010x}",
                                    "text": text[:80]})
    return {"core_fmt": fmt, "panic_strings": strings, "panic_paths": panic_paths}



# -------------------------------------------------------------- linking

LINK_SCRIPT = """\
/* Flat layout written by rust/checks/size/size.py: one flash region, one RAM region. */
MEMORY {
  FLASH (rx) : ORIGIN = 0x08000000, LENGTH = 1M
  RAM (rwx) : ORIGIN = 0x20000000, LENGTH = 256K
}
SECTIONS {
  .text : { *(.text .text.*) } > FLASH
  .rodata : { *(.rodata .rodata.*) *(.ARM.extab .ARM.extab.*) } > FLASH
  .ARM.exidx : { *(.ARM.exidx .ARM.exidx.*) } > FLASH
  .data : { *(.data .data.*) } > RAM AT > FLASH
  .bss (NOLOAD) : { *(.bss .bss.* COMMON) } > RAM
}
"""
# Unresolved externals (C hooks of a probe) resolve here: within BL range of the
# flash region, odd so that calls stay Thumb. They are not part of the image.
STUB_ADDRESS = 0x08800001


def toolchain_channel() -> str | None:
    try:
        return tomllib.loads((RUST / "rust-toolchain.toml").read_text())["toolchain"]["channel"]
    except (OSError, KeyError, tomllib.TOMLDecodeError):
        return None


def find_lld(explicit: str | None) -> str:
    if explicit:
        return explicit
    if os.environ.get("RUST_LLD"):
        return os.environ["RUST_LLD"]
    channel = toolchain_channel()
    rustc = ["rustc"] + ([f"+{channel}"] if channel else [])
    sysroot = subprocess.run(rustc + ["--print", "sysroot"], capture_output=True, text=True, check=True).stdout.strip()
    host = re.search(r"^host: (\S+)", subprocess.run(rustc + ["-vV"], capture_output=True, text=True,
                                                      check=True).stdout, re.M)[1]
    path = Path(sysroot) / "lib/rustlib" / host / "bin/rust-lld"
    if not path.exists():
        raise ToolError(f"rust-lld not found at {path}; pass --lld")
    return str(path)


def gcc_runtime(target: str, arm_bin: Path) -> list[str]:
    """GNU libgcc and newlib-nano for the target's multilib, as the firmware links them."""
    flags = ["-mcpu=cortex-m0", "-mthumb"] if target.startswith("thumbv6m") else [
        "-mcpu=cortex-m4", "-mthumb", "-mfloat-abi=hard", "-mfpu=fpv4-sp-d16"]
    gcc = str(arm_bin / "arm-none-eabi-gcc")
    out = []
    for query in ("-print-libgcc-file-name", "-print-file-name=libc_nano.a"):
        path = subprocess.run([gcc, *flags, query], capture_output=True, text=True, check=True).stdout.strip()
        if not Path(path).is_file():
            raise ToolError(f"{gcc} {query} gave {path!r}, which does not exist")
        out.append(path)
    return out


def objects_of(path: Path):
    data = path.read_bytes()
    if data[:8] == b"!<arch>\n":
        for name, body in ar_members(data, str(path)):
            if body[:4] == b"\x7fELF":
                yield name, Elf(body, f"{path}({name})")
    else:
        yield path.name, Elf(data, str(path))


def link(inputs: list[Path], target: str | None, roots: list[str], runtime: str, work: Path,
         lld: str, arm_bin: Path) -> dict:
    """Link a probe library or object like firmware: only what its exports reach."""
    members = [(path, name, elf) for path in inputs for name, elf in objects_of(path)]
    # Roots come from the probe's own objects: a staticlib also carries
    # compiler-builtins and its compiler-rt C objects, which only resolve references.
    own = [(p, n, e) for p, n, e in members
           if not is_builtins_member(n) and (n.endswith(".rcgu.o") or p.suffix != ".a")]
    if not own:
        raise ToolError("no objects of the probe crate in the input")
    if target is None:
        target = "thumbv7em-none-eabihf" if own[0][2].hard_float else "thumbv6m-none-eabi"
    archives = gcc_runtime(target, arm_bin) if runtime == "libgcc" else []
    defined, undefined, exports = set(), set(), set()
    for _, name, elf in members + [m for a in archives for m in
                                   ((Path(a), n, e) for n, e in objects_of(Path(a)))]:
        for sym in elf.symbols:
            if sym.bind == STB_LOCAL or not sym.name:
                continue
            if sym.shndx == SHN_UNDEF:
                undefined.add(sym.name)
            else:
                defined.add(sym.name)
    for _, _, elf in own:
        for sym in elf.symbols:
            if (sym.bind != STB_LOCAL and sym.shndx != SHN_UNDEF and sym.type in (STT_FUNC, STT_OBJECT)
                    and not PANIC_HANDLERS.fullmatch(sym.name)):
                exports.add(sym.name)
    roots = roots or sorted(exports)
    if not roots:
        raise ToolError("the input exports no symbols to keep; pass --root")
    stubs = sorted(undefined - defined)
    work.mkdir(parents=True, exist_ok=True)
    script, elf_path, map_path = work / "flat.ld", work / "linked.elf", work / "linked.map"
    script.write_text(LINK_SCRIPT)
    cmd = [lld, "-flavor", "gnu", "--gc-sections", "--emit-relocs", "-T", str(script),
           f"-Map={map_path}", "-o", str(elf_path)]
    cmd += [f"--undefined={r}" for r in roots]
    cmd += [f"--defsym={s}={STUB_ADDRESS:#x}" for s in stubs]
    cmd += archives + [str(p) for p in inputs]
    result = subprocess.run(cmd, capture_output=True, text=True)
    if result.returncode:
        raise ToolError("rust-lld failed:\n" + result.stderr)
    return {"elf": elf_path, "map": map_path, "command": cmd, "roots": roots, "stubs": stubs,
            "target": target, "runtime": runtime}


# ------------------------------------------------------------- reporting

COLUMNS = ("text", "rodata", "data", "vectors", "exidx")
ORDER = {"rust": 0, "glue": 1, "exports": 2, "std": 3, "c": 4, "linker": 5, "shared": 6,
         "unreferenced": 7, "alignment": 8, "exidx": 9}


def print_rows(rows: dict, categories: dict, title: str, out=sys.stdout) -> dict[str, int]:
    used = [c for c in COLUMNS if any(r.get(c) for r in rows.values())] or ["text", "rodata"]
    width = max([len(k) for k in rows] + [len(title), 24])
    print(f"{title:<{width}}" + "".join(f"{c:>8}" for c in used) + f"{'total':>8}", file=out)
    totals = defaultdict(int)

    def key(kv):
        return ORDER.get(categories.get(kv[0], "rust"), 5), -sum(kv[1].values()), kv[0]

    for owner, cols in sorted(rows.items(), key=key):
        total = sum(cols.values())
        note = "  (std)" if categories.get(owner) == "std" else ""
        print(f"{owner:<{width}}" + "".join(f"{cols.get(c, 0):8d}" for c in used) + f"{total:8d}{note}",
              file=out)
        for c, n in cols.items():
            totals[c] += n
    print(f"{'total excluding helpers':<{width}}" + "".join(f"{totals.get(c, 0):8d}" for c in used)
          + f"{sum(totals.values()):8d}", file=out)
    return dict(totals)


def report_text(report: dict, out=sys.stdout) -> None:
    print(f"{report['artifact']}: {report['target']}, references from {report['references']}", file=out)
    if report.get("link"):
        link_info = report["link"]
        print(f"linked by size.py: rust-lld --gc-sections, runtime {link_info['runtime']}, "
              f"{len(link_info['roots'])} roots, {len(link_info['stubs'])} external stubs", file=out)
    flash = report["flash"]
    print("flash sections: " + ", ".join(f"{k} {v}" for k, v in flash["sections"].items())
          + f"; load extent {flash['extent']} B", file=out)
    print_rows(report["rows"], report["categories"], "owner (module path)", out)
    helpers = report["helpers"]
    if helpers:
        total = sum(h["size"] for h in helpers.values())
        print(f"helpers, one copy per image, not in the total ({total} B): " + ", ".join(
            f"{n} {h['size']} {h['origin']}" for n, h in helpers.items()), file=out)
    checks = report["checks"]
    print("core::fmt: " + ("none" if not checks["core_fmt"] else "LINKED: " + ", ".join(
        f"{c['name']} {c['size']}" for c in checks["core_fmt"])), file=out)
    print("panic message strings: " + ("none" if not checks["panic_strings"] else "LINKED: " + "; ".join(
        f"{s['owner']} {s['address']} {s['text']!r}" for s in checks["panic_strings"])), file=out)
    if checks["panic_paths"]:
        print("panic entry points (listed, not a failure): " + ", ".join(
            f"{p['name']} {p['size']}" for p in checks["panic_paths"]), file=out)


def measure_rust(args) -> dict:
    artifact = Path(args.artifact)
    data = artifact.read_bytes()
    opts = Options(depth=args.depth, glue_crates=tuple(args.glue_crate), glue_paths=tuple(args.glue_path),
                   fold_wrappers=args.fold_wrappers, addr2line=args.addr2line,
                   lines=not args.no_lines)
    link_info = None
    if data[:8] == b"!<arch>\n" or Elf(data, str(artifact)).type == 1:
        work = Path(args.work) if args.work else Path(tempfile.mkdtemp(prefix="size-", dir=default_work_root()))
        link_info = link([artifact] + [Path(p) for p in args.extra], args.target, args.root, args.runtime, work,
                         find_lld(args.lld), Path(args.arm_bin))
        elf_path, map_path, target = link_info["elf"], link_info["map"], link_info["target"]
    else:
        elf = Elf(data, str(artifact))
        elf_path, map_path = artifact, find_map(elf, artifact, args.map)
        target = args.target or ("thumbv7em-none-eabihf" if elf.hard_float else "thumbv6m-none-eabi")
    elf = Elf(elf_path.read_bytes(), str(elf_path))
    image = Image(elf, parse_map(map_path) if map_path else None)
    demangled = Demangler(args.cxxfilt).demangle([n for item in image.items for n in item.names])
    line_split = classify_rust(image, elf_path, demangled, opts)
    report = rust_report(image, line_split, demangled)
    report.update({
        "artifact": str(artifact),
        "target": target,
        "references": image.method,
        "flash": {"sections": image.flash_sections, "extent": elf.load_extent()},
        "link": None if link_info is None else {
            k: (str(v) if isinstance(v, Path) else v) for k, v in link_info.items()},
        "depth": opts.depth,
    })
    if args.items:
        report["items"] = [{"start": f"{i.start:#010x}", "size": i.size, "kind": i.section.kind,
                            "owner": i.owner, "names": [demangled.get(n) or n for n in i.names],
                            "origin": i.origin, "input": i.input} for i in image.items]
    return report


def default_work_root() -> str:
    root = Path(os.environ.get("XDG_CACHE_HOME", Path.home() / ".cache")) / "build/nanovna-rust-port/size"
    root.mkdir(parents=True, exist_ok=True)
    return str(root)


def cmd_rust(args) -> int:
    report = measure_rust(args)
    if args.json:
        Path(args.json).write_text(json.dumps(report, indent=1) + "\n")
    report_text(report)
    if args.items:
        for item in report["items"]:
            print(f"  {item['start']} {item['size']:6d} {item['kind']:7s} {item['owner']}: "
                  + " = ".join(item["names"]) + (f"  [{item['input']}]" if not item["names"] else ""))
    failed = []
    if report["checks"]["core_fmt"] and not args.allow_fmt:
        failed.append("core::fmt is linked")
    if report["checks"]["panic_strings"] and not args.allow_panic_strings:
        failed.append("panic message strings are linked")
    if failed:
        print("FAIL: " + "; ".join(failed), file=sys.stderr)
        return 3
    return 0


# ----------------------------------------------------------------- C side

def c_tables(elf: Elf, inputs: list[Input]) -> dict:
    """Per BASELINE.md owner: bytes by column, from the map's input sections."""
    image = Image(elf, inputs)
    groups: dict[str, dict[str, int]] = defaultdict(lambda: defaultdict(int))
    counted = 0
    for inp in inputs:
        sec = image.section_at(inp.addr)
        if sec is None:
            continue
        groups[c_group(inp.origin, inp.name)][sec.kind] += inp.size
        counted += inp.size
    total = sum(s.size for s in image.loads)
    fill = elf.load_extent() - counted
    return {"groups": {k: dict(v) for k, v in groups.items()}, "fill": fill, "extent": elf.load_extent(),
            "sections": total}


def c_symbols(elf: Elf, inputs: list[Input], wanted: list[str]) -> dict:
    """Each wanted C symbol with the anonymous constant data only it references."""
    image = Image(elf, inputs)
    for item in image.items:
        if item.named:
            item.owner = re.sub(r"\.\d+$", "", item.names[0])
            item.category = "c"
        elif item.origin and runtime_of(item.origin):
            item.owner, item.category = "helper", "helper"
    image.owner_categories = {}
    image.propagate()
    by_name: dict[str, list[Item]] = defaultdict(list)
    for item in image.items:
        by_name[item.owner].append(item)
    result = {}
    for name in wanted:
        own = [i for i in by_name.get(name, []) if i.named]
        if not own:
            result[name] = None
            continue
        cols = defaultdict(int)
        for item in by_name[name]:
            cols[item.section.kind] += item.size
        shared = sorted({i.owner.removeprefix("shared: ") for i in image.items if i.category == "shared"
                         and name in i.owner.removeprefix("shared: ").split(" + ")})
        result[name] = {"columns": dict(cols), "origin": own[0].origin, "shared_with": shared,
                        "anonymous": sum(i.size for i in by_name[name] if not i.named)}
    return {"symbols": result, "references": image.method}


def cmd_c(args) -> int:
    elf = Elf(Path(args.elf).read_bytes(), args.elf)
    inputs = parse_map(find_map(elf, Path(args.elf), args.map))
    tables = c_tables(elf, inputs)
    out = {"elf": args.elf, "map": args.map, **tables}
    print(f"{args.elf}: load extent {tables['extent']} B")
    rows = dict(tables["groups"])
    rows["Linker fill and alignment"] = {"text": tables["fill"]}
    print_rows(rows, {}, "C owner (BASELINE.md)")
    wanted = [s for chunk in args.symbol for s in chunk.split(",") if s]
    if args.symbol_file:
        wanted += Path(args.symbol_file).read_text().split()
    if wanted:
        sym = c_symbols(elf, inputs, wanted)
        out["symbols"] = sym["symbols"]
        print(f"C symbols with the anonymous constant data only they reference (references from {sym['references']}):")
        totals = defaultdict(int)
        for name, entry in sym["symbols"].items():
            if entry is None:
                print(f"  {name}: not in the image")
                continue
            cols = entry["columns"]
            for c, n in cols.items():
                totals[c] += n
            print(f"  {name:32s}" + "".join(f" {c} {cols.get(c, 0):5d}" for c in ("text", "rodata", "data"))
                  + (f"  shared: {', '.join(entry['shared_with'])}" if entry["shared_with"] else ""))
        print("  total" + "".join(f" {c} {totals.get(c, 0)}" for c in ("text", "rodata", "data"))
              + f" = {sum(totals.values())}")
    if args.json:
        Path(args.json).write_text(json.dumps(out, indent=1) + "\n")
    return 0


# ---------------------------------------------------------------- selftest

SELFTEST = {  # variant: (core::fmt expected, panic strings expected)
    "clean": (False, False),
    "fmt": (True, False),
    "panic-strings": (False, True),
}


def cmd_selftest(args) -> int:
    """Build the fixtures in selftest/ and check that each density check fires only where it should."""
    channel = toolchain_channel()
    root = Path(default_work_root())
    failures = []
    for variant, (want_fmt, want_panic) in SELFTEST.items():
        target_dir = root / f"selftest-{variant}"
        cmd = ["cargo"] + ([f"+{channel}"] if channel else []) + [
            "build", "--offline", "--locked", "--release", "--target", "thumbv6m-none-eabi",
            "--manifest-path", str(HERE / "selftest/Cargo.toml")]
        if variant != "clean":
            cmd += ["--features", variant]
        build = subprocess.run(cmd, env=dict(os.environ, CARGO_TARGET_DIR=str(target_dir)),
                               capture_output=True, text=True)
        if build.returncode:
            raise ToolError(f"selftest build {variant} failed:\n{build.stderr}")
        lib = target_dir / "thumbv6m-none-eabi/release/libsize_selftest.a"
        ns = argparse.Namespace(
            artifact=str(lib), map=None, target=None, root=[], extra=[], runtime="builtins", depth=2,
            glue_crate=[], glue_path=[], fold_wrappers=False, no_lines=False, items=False, work=str(root / f"selftest-{variant}-link"),
            lld=args.lld, arm_bin=args.arm_bin, addr2line=None, cxxfilt=None)
        report = measure_rust(ns)
        got_fmt, got_panic = bool(report["checks"]["core_fmt"]), bool(report["checks"]["panic_strings"])
        total = sum(sum(r.values()) for r in report["rows"].values())
        verdict = "ok" if (got_fmt, got_panic) == (want_fmt, want_panic) and total > 0 else "FAILED"
        print(f"{variant:14s} {total:6d} B  core::fmt {'linked' if got_fmt else 'none':6s}  "
              f"panic strings {'linked' if got_panic else 'none':6s}  {verdict}")
        if verdict != "ok":
            failures.append(variant)
    if failures:
        print("FAIL: " + ", ".join(failures), file=sys.stderr)
        return 1
    return 0


# -------------------------------------------------------------------- main

def main(argv=None) -> int:
    parser = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    sub = parser.add_subparsers(dest="command", required=True)

    rust = sub.add_parser("rust", help="flash bytes by Rust module of a linked ELF, static library or object")
    rust.add_argument("artifact")
    rust.add_argument("--map", help="linker map of the same link (linked ELF input), checked against the ELF; "
                      "'auto' finds a board build's firmware.map")
    rust.add_argument("--target", help="thumbv6m-none-eabi or thumbv7em-none-eabihf (default: from the ELF flags)")
    rust.add_argument("--root", action="append", default=[], help="symbol to keep when linking (default: all exports)")
    rust.add_argument("--extra", action="append", default=[], help="further object or archive for the link")
    rust.add_argument("--runtime", choices=("builtins", "libgcc"), default="builtins",
                      help="arithmetic for a link: compiler-builtins, or GNU libgcc and newlib-nano as the firmware")
    rust.add_argument("--depth", type=int, default=2, help="module path components per row (default 2)")
    rust.add_argument("--glue-crate", action="append", default=[], help="crate whose code is probe glue")
    rust.add_argument("--glue-path", action="append", default=[],
                      help="regular expression for source files whose inlined lines are probe glue")
    rust.add_argument("--no-lines", action="store_true", help="do not split exported functions by DWARF lines")
    rust.add_argument("--fold-wrappers", action="store_true",
                      help="charge an export's own lines to the module it inlines most (probes of thin wrappers)")
    rust.add_argument("--items", action="store_true", help="list every item with its owner")
    rust.add_argument("--json", help="write the report as JSON")
    rust.add_argument("--allow-fmt", action="store_true", help="report core::fmt without failing")
    rust.add_argument("--allow-panic-strings", action="store_true", help="report panic strings without failing")
    rust.add_argument("--work", help="directory for the link (default: a new one under ~/.cache)")
    rust.add_argument("--lld", help="rust-lld to link with (default: from the pinned toolchain)")
    rust.add_argument("--arm-bin", default=os.environ.get("ARM_GCC_BIN", str(DEFAULT_ARM_BIN)))
    rust.add_argument("--addr2line", help="addr2line for DWARF lines (default: GCC Arm's)")
    rust.add_argument("--cxxfilt", help="c++filt with Rust v0 support (default: from PATH)")
    rust.set_defaults(func=cmd_rust)

    c = sub.add_parser("c", help="C baseline per linked object and per function")
    c.add_argument("elf")
    c.add_argument("--map", required=True)
    c.add_argument("--symbol", action="append", default=[], help="C symbols, comma-separated (repeatable)")
    c.add_argument("--symbol-file", help="file with C symbol names")
    c.add_argument("--json")
    c.set_defaults(func=cmd_c)

    selftest = sub.add_parser("selftest", help="check the density checks on the fixtures in selftest/")
    selftest.add_argument("--lld", help="rust-lld to link with (default: from the pinned toolchain)")
    selftest.add_argument("--arm-bin", default=os.environ.get("ARM_GCC_BIN", str(DEFAULT_ARM_BIN)))
    selftest.set_defaults(func=cmd_selftest)

    args = parser.parse_args(argv)
    try:
        return args.func(args)
    except ToolError as error:
        print(f"size.py: {error}", file=sys.stderr)
        return 1


if __name__ == "__main__":
    sys.exit(main())
