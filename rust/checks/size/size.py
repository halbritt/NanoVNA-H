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
import hashlib
import io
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
from contextlib import redirect_stderr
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
        return bool(self.flags & EF_ARM_ABI_FLOAT_HARD) or self.arm_attributes().get(28) == 1

    def arm_attributes(self) -> dict[int, int | str]:
        """The public "aeabi" file attributes (Tag_CPU_arch = 6, Tag_ABI_VFP_args = 28)."""
        sec = next((s for s in self.sections if s.name == ".ARM.attributes" and s.size), None)
        if sec is None or self.data[sec.offset] != 0x41:
            return {}
        data, pos, end, tags = self.data, sec.offset + 1, sec.offset + sec.size, {}

        def uleb(at):
            value = shift = 0
            while True:
                byte = data[at]
                at += 1
                value |= (byte & 0x7F) << shift
                shift += 7
                if byte < 0x80:
                    return value, at
        while pos + 4 <= end:
            (length,) = struct.unpack_from("<I", data, pos)
            vendor = cstr(data, pos + 4)
            if vendor == "aeabi" and length:
                at, stop = pos + 4 + len(vendor) + 1, pos + length
                while at < stop:
                    kind, at = uleb(at)
                    (size,) = struct.unpack_from("<I", data, at - 1 + 1)
                    body, sub_end = at + 4, min(at - 1 + size, stop)
                    while kind == 1 and body < sub_end:  # Tag_File: attributes of the whole file
                        tag, body = uleb(body)
                        if tag in (4, 5, 67) or (tag > 32 and tag % 2):
                            text = cstr(data, body)
                            tags[tag], body = text, body + len(text) + 1
                        elif tag == 32:  # Tag_compatibility: ULEB128 then a string
                            _, body = uleb(body)
                            body += len(cstr(data, body)) + 1
                        else:
                            tags[tag], body = uleb(body)
                    at = sub_end
            if not length:
                break
            pos += length
        return tags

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


FILL = "*fill*"  # origin and name of the padding a GNU ld map lists as *fill*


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
            if name == "*fill*" and size:
                # The linker's own padding: a range of its own, so that it neither joins
                # the input before it nor reads as uncovered merged strings.
                inputs.append(Input(int(match[2], 16), size, FILL, FILL))
            elif owner and name and size:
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
    if not all((s.name, s.addr, s.size) in listed for s in elf.sections if s.loadable):
        return False
    # Same sections can come from another link order: every input section named after a
    # function (-ffunction-sections) must start where the ELF has that function.
    functions = defaultdict(set)
    for sym in elf.symbols:
        if sym.type == STT_FUNC and sym.size:
            functions[sym.value & ~1].add(sym.name)
    loads = [s for s in elf.sections if s.loadable]
    for inp in parse_map(path):
        if not inp.size or not inp.name.startswith(".text.") or not any(s.addr <= inp.addr < s.end for s in loads):
            continue
        at = functions.get(inp.addr)  # GCC also writes .text.startup.main, .text.unlikely.NAME
        if at and not any(inp.name.endswith("." + name) for name in at):
            return False
    # And every sized symbol lies inside one listed input (inputs of another link order
    # straddle the ELF's symbols unless the swapped inputs have equal sizes).
    ranges = sorted((i.addr, i.addr + i.size) for i in parse_map(path)
                    if i.size and i.origin != FILL and any(s.addr <= i.addr < s.end for s in loads))
    starts, reach, best = [r[0] for r in ranges], [], 0
    for _, end in ranges:
        best = max(best, end)
        reach.append(best)
    load_index = {s.index for s in loads}
    for sym in elf.symbols:
        if sym.size and sym.shndx in load_index and sym.type in (STT_FUNC, STT_OBJECT):
            start = sym.value & ~1 if sym.type == STT_FUNC else sym.value
            k = bisect.bisect_right(starts, start) - 1
            if k < 0 or reach[k] < start + sym.size:
                return False
    return True


def find_map(elf: Elf, elf_path: Path, given: str | None) -> Path | None:
    """The map for a linked image: as given (checked), or with `auto` the one
    firmware.map among the target directory's build-script outputs that matches."""
    if given is None:
        return None
    if given != "auto":
        if not map_matches(elf, Path(given)):
            raise ToolError(f"{given} does not describe {elf_path}: rebuild them as a pair")
        return Path(given)
    # Build-script outputs: build/<package>-<hash>/out, or build/<package>/<hash>/out
    # in newer Cargo layouts.
    patterns = (f"build/{elf_path.name}-*/out/*.map", f"build/{elf_path.name}/*/out/*.map")
    candidates = sorted({c for p in patterns for c in elf_path.parent.glob(p)})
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


HEX_MEMBER = re.compile(r"[0-9a-f]{16}-[\w.]+\.o")
HEX_MEMBERS: dict[str, bool] = {}  # `<hash>-name.o` member -> whether its symbols are compiler-rt's


def note_hex_member(member: str, names) -> None:
    """The cc crate names both compiler-rt's objects (in compiler-builtins) and other build
    scripts' C objects `<hash>-name.o`; only compiler-rt defines nothing but `__` names."""
    if HEX_MEMBER.fullmatch(member):
        names = [n for n in names if n and not n.startswith("$")]
        if names:
            HEX_MEMBERS[member] = HEX_MEMBERS.get(member, True) and all(n.startswith("__") for n in names)


def is_builtins_member(member: str) -> bool:
    """compiler-builtins' Rust objects, and the compiler-rt C objects it bundles (`<hash>-name.o`
    whose symbols are all compiler-rt's)."""
    return member.startswith("compiler_builtins-") or (HEX_MEMBER.fullmatch(member) is not None
                                                        and HEX_MEMBERS.get(member, True))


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
    std_path: str = ""  # the standard-library path of an item charged to its callers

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
        self.ranges, self.fill, self.overlap, self.extended = self._disjoint_inputs()
        self._origins()
        for item in self.items:
            if item.named and item.origin:
                note_hex_member(member_of(item.origin), item.names)
        self.owner_categories: dict[str, str] = {}
        self.folded = 0  # probe-glue line bytes charged to modules by --fold-wrappers
        self.export_split: dict[int, dict] = {}  # item -> its line shares and folded wrapper bytes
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

    def _disjoint_inputs(self):
        """Input ranges that do not overlap. GNU ld lists merged string inputs with their
        sizes before merging, so listed ranges can overlap the next input: each range is
        clipped at the next start. Uncovered bytes after an input that are not small fill
        (zeros, LLD's 0xd4) are its merged strings and extend it. An input that runs past
        its output section is an error."""
        ranges, fill, overlap, extended = [], 0, 0, 0
        for sec in self.loads:
            # Of inputs listed at one address the larger covers the smaller. Padding listed
            # at the address of an input comes first: that input emitted no bytes there (a
            # merged string section whose strings all went to another input).
            inside = sorted((i for i in self.inputs if sec.addr <= i.addr < sec.end and i.size),
                            key=lambda i: (i.addr, i.origin != FILL, -i.size))
            starts = sorted({i.addr for i in inside})
            for inp in inside:
                if inp.addr + inp.size > sec.end:
                    raise ToolError(f"map input {inp.name} of {inp.origin} runs {inp.addr + inp.size - sec.end} B "
                                    f"past {sec.name}: the map does not describe this image")
            cursor, previous = sec.addr, None
            for k, inp in enumerate(inside):
                later = bisect.bisect_right(starts, inp.addr)
                end = min(inp.addr + inp.size, starts[later] if later < len(starts) else sec.end)
                start = max(inp.addr, cursor)
                if start > cursor:  # bytes no input lists
                    gap = self.elf.data[sec.offset + cursor - sec.addr:sec.offset + start - sec.addr]
                    if previous is not None and not (len(gap) < 8 and set(gap) <= {0x00, 0xD4}):
                        previous[1], extended = start, extended + len(gap)
                    else:
                        fill += len(gap)
                overlap += inp.size - max(0, end - start)
                if inp.origin == FILL:
                    # Listed padding is fill; bytes no input lists after it do not join
                    # the input before the padding.
                    fill += max(0, end - start)
                    previous = None
                elif end > start:
                    previous = [start, end, inp]
                    ranges.append(previous)
                cursor = max(cursor, end)
            if cursor < sec.end:
                gap = self.elf.data[sec.offset + cursor - sec.addr:sec.offset + sec.end - sec.addr]
                if previous is not None and not (len(gap) < 8 and set(gap) <= {0x00, 0xD4}):
                    previous[1], extended = sec.end, extended + len(gap)
                else:
                    fill += len(gap)
        return [tuple(r) for r in ranges], fill, overlap, extended

    def _origins(self) -> None:
        if not self.ranges:
            return
        starts = [r[0] for r in self.ranges]
        for item in self.items:
            k = bisect.bisect_right(starts, item.start) - 1
            if k >= 0 and item.start < self.ranges[k][1]:
                item.origin, item.input = self.ranges[k][2].origin, self.ranges[k][2].name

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

    def charge_std(self) -> None:
        """Standard-library items take the modules that call or reference them, as anonymous
        data does: one module, else shared. Reached only from glue, exports or helpers,
        they stay standard library."""
        incoming: dict[int, set[int]] = defaultdict(set)
        for table in (self.calls, self.edges):
            for src, targets in table.items():
                for tgt in targets:
                    incoming[tgt].add(src)
        std = [k for k, i in enumerate(self.items) if i.category == "std"]
        labels: dict[int, set[str]] = {k: set() for k in std}

        def modules_of(k):
            item = self.items[k]
            if k in labels:
                return labels[k]
            if item.category == "rust":
                return {item.owner}
            if item.category == "shared":
                return set(item.owner.removeprefix("shared: ").split(" + "))
            return set()
        changed = True
        while changed:
            changed = False
            for k in std:
                new = set(labels[k])
                for src in incoming.get(k, ()):
                    new |= modules_of(src)
                if new != labels[k]:
                    labels[k], changed = new, True
        for k in std:
            item, found = self.items[k], labels[k]
            item.std_path = item.owner
            if len(found) == 1:
                item.owner, item.category = next(iter(found)), "rust"
            elif found:
                item.owner, item.category = "shared: " + " + ".join(sorted(found)), "shared"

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
    image.charge_std()
    return line_split


def split_exports_by_lines(image: Image, export_items: list[int], elf_path: Path, opts: Options) -> dict:
    """Charge bytes of unmangled Rust functions (probe exports, C entry points) to the
    workspace module whose source the innermost inlined frame names (DWARF lines)."""
    if not opts.lines or not image.elf.has_section(".debug_line"):
        if opts.lines:
            size = sum(image.items[k].size for k in export_items)
            print(f"size.py: {len(export_items)} exported functions ({size} B) stay in the exports row: "
                  "no line tables (build with CARGO_PROFILE_RELEASE_DEBUG=line-tables-only)", file=sys.stderr)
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
        folded = 0
        if modules:
            main = max(modules, key=modules.get)
            # Bytes without line information belong to the function they sit in.
            # With --fold-wrappers (probes whose exports each wrap one operation)
            # the wrapper's own lines, its entry, exit and argument handling, are
            # charged too: they stand in for the out-of-line function C has.
            shares[main] += shares.pop("exports", 0)
            if opts.fold_wrappers:
                folded = shares.pop("probe glue", 0)
                image.folded += folded
                shares[main] += folded
            item.owner = main  # constant data this function references follows it
            image.owner_categories.setdefault(main, "rust")
        image.export_split[k] = {"shares": dict(shares), "folded": folded}
        split[k] = dict(shares)
    unsplit = [k for k in export_items if k not in split]
    if unsplit:
        # An image can have line tables (a prebuilt core, say) and still none for these.
        print(f"size.py: {len(unsplit)} exported functions ({sum(image.items[k].size for k in unsplit)} B) stay "
              "in the exports row: no line information for them", file=sys.stderr)
    return split


def display_name(item: Item, demangled: dict) -> str:
    plain = [n for n in item.names if not demangled.get(n)]
    return plain[0] if plain else demangled.get(item.names[0]) or item.names[0] if item.names else f"{item.start:#x}"


RUST_HASH = re.compile(r"\[[0-9a-f]+\]|::h[0-9a-f]{16}$")


def identity(item: Item, image: Image, demangled: dict) -> str | None:
    """What makes two probes' copies of an item one copy in the firmware: a symbol's name
    (crate disambiguators and legacy hashes dropped), or the bytes of unnamed constant data.
    Unnamed code has no identity."""
    if item.names:
        return "symbol " + RUST_HASH.sub("", display_name(item, demangled))
    if item.section.kind == "text":
        return None
    sec = item.section
    body = image.elf.data[sec.offset + item.start - sec.addr:sec.offset + item.end - sec.addr]
    return f"data {hashlib.sha256(body).hexdigest()[:20]} {item.size}"


def rust_report(image: Image, line_split: dict, demangled: dict) -> dict:
    rows: dict[str, dict[str, int]] = defaultdict(lambda: defaultdict(int))
    categories = dict(image.owner_categories)
    helpers: dict[str, dict] = {}
    # owner -> standard-library path -> bytes charged to that owner by charge_std
    std_charged = defaultdict(lambda: defaultdict(lambda: defaultdict(int)))
    identities: dict[str, dict] = {}  # identity -> module bytes of the items that have it
    incoming: dict[int, set[int]] = defaultdict(set)
    for table in (image.calls, image.edges):
        for src, targets in table.items():
            for tgt in targets:
                incoming[tgt].add(src)

    def callers_of(k):
        """Owners that reach a helper, through other helpers."""
        seen, stack, found = {k}, [k], set()
        while stack:
            for src in incoming.get(stack.pop(), ()):
                if src not in seen:
                    seen.add(src)
                    if image.items[src].category == "helper":
                        stack.append(src)
                    else:
                        found.add(image.items[src].owner)
        return found
    for k, item in enumerate(image.items):
        kind = item.section.kind
        if item.category == "helper":
            label = display_name(item, demangled) if item.names else f"({member_of(item.origin)})"
            entry = helpers.setdefault(label, {"size": 0, "origin": item.owner.removeprefix("helper "),
                                               "callers": []})
            entry["size"] += item.size
            entry["callers"] = sorted(set(entry["callers"]) | callers_of(k))
            continue
        if k in line_split:
            for label, n in line_split[k].items():
                rows[label][kind] += n
                categories.setdefault(label, "glue" if label == "probe glue" else
                                      "exports" if label == "exports" else "rust")
            continue
        rows[item.owner][kind] += item.size
        categories.setdefault(item.owner, item.category)
        if item.std_path and item.std_path != item.owner:
            std_charged[item.owner][item.std_path][kind] += item.size
        if item.category in ("rust", "std", "shared") and (key := identity(item, image, demangled)):
            entry = identities.setdefault(key, {"size": 0, "kind": kind, "owner": item.owner})
            entry["size"] += item.size
    gaps = image.elf.load_extent() - sum(image.flash_sections.values())
    if gaps > 0:
        rows[GAPS]["text"] += gaps
        categories[GAPS] = "alignment"
    checks = run_checks(image, demangled)
    categories = {o: c for o, c in categories.items() if o in rows}  # charge_std emptied some owners
    counted = sum(sum(v.values()) for v in rows.values()) + sum(h["size"] for h in helpers.values())
    if counted != image.elf.load_extent():
        raise ToolError(f"rows and helpers add up to {counted} B, the load extent is {image.elf.load_extent()} B")
    return {
        "std_charged": {o: {p: dict(c) for p, c in paths.items()} for o, paths in std_charged.items()},
        "identities": identities,
        "rows": {k: dict(v) for k, v in rows.items()},
        "categories": categories,
        "helpers": dict(sorted(helpers.items(), key=lambda kv: -kv[1]["size"])),
        "checks": checks,
        "folded_wrapper_lines": image.folded,
        # Exported functions split by line tables: bytes per owner, and the wrapper's
        # own lines among them that --fold-wrappers charged to the module.
        "exports_split": {display_name(image.items[k], demangled): {**v, "size": image.items[k].size}
                          for k, v in image.export_split.items()},
    }


# Path matches start at a path boundary: `vna_core::fmt::format` is not core::fmt.
CORE_FMT = re.compile(r"(?<![\w$])core::fmt::")
PANIC_PATH = re.compile(r"(?<![\w$])(?:core::panicking::|core::panic::)"
                        r"|panic_bounds_check|unwrap_failed|expect_failed|slice_\w+_fail|rust_begin_unwind")


def run_checks(image: Image, demangled: dict) -> dict:
    fmt, panic_paths, strings = [], [], []
    for item in image.items:
        if item.category in ("c", "helper"):
            continue
        for name in item.names:
            text = demangled.get(name) or name
            if CORE_FMT.search(text):
                fmt.append({"name": text, "size": item.size})
            elif PANIC_PATH.search(text):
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
                elf = Elf(body, f"{path}({name})")
                note_hex_member(name, [y.name for y in elf.symbols if y.shndx and y.bind != STB_LOCAL])
                yield name, elf
    else:
        yield path.name, Elf(data, str(path))


def target_of(elf: Elf) -> str:
    """thumbv6m or thumbv7em-hf from the object's attributes; refuse to guess."""
    attrs = elf.arm_attributes()
    if elf.hard_float:
        return "thumbv7em-none-eabihf"
    if attrs.get(6) in (11, 12):  # Tag_CPU_arch: ARMv6-M, ARMv6S-M
        return "thumbv6m-none-eabi"
    raise ToolError(f"{elf.label}: cannot tell the target from its attributes (Tag_CPU_arch "
                    f"{attrs.get(6)}, Tag_ABI_VFP_args {attrs.get(28)}): give --target")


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
        target = target_of(own[0][2])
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
    if archives:
        # LLD resolves --undefined before it reads any input, so a runtime archive ahead of
        # the probe would supply a symbol the probe defines itself (strchr). The probe's own
        # objects go first, as in a firmware link; the runtime archives still come before
        # the staticlib, so libgcc wins over the compiler-builtins objects bundled in it.
        first = []
        for k, (path, name, elf) in enumerate(own):
            if path.suffix == ".a":
                obj = work / f"own-{k}-{name}"
                obj.write_bytes(elf.data)
                first.append(str(obj))
            else:
                first.append(str(path))
        cmd += first + archives + [str(p) for p in inputs if p.suffix == ".a"]
    else:
        cmd += [str(p) for p in inputs]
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
        if map_path is None:
            raise ToolError(f"{artifact}: a linked image needs its linker map (--map FILE, or --map auto for "
                            "a firmware.map among the build-script outputs); without one C code is not told apart")
        target = args.target or target_of(elf)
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
    for start, end, inp in image.ranges:
        sec = image.section_at(start)
        groups[c_group(inp.origin, inp.name)][sec.kind] += end - start
        counted += end - start
    total = sum(s.size for s in image.loads)
    fill = elf.load_extent() - counted
    return {"groups": {k: dict(v) for k, v in groups.items()}, "fill": fill, "extent": elf.load_extent(),
            "sections": total, "overlap": image.overlap, "merged_tails": image.extended}


def object_label(origin: str | None) -> str:
    """`chprintf.o` for build/H/obj/chprintf.o, `_udivsi3.o` for libgcc.a(_udivsi3.o)."""
    if not origin:
        return "?"
    member = re.search(r"\(([^()]+)\)$", origin)
    return Path(member.group(1) if member else origin).name


CLONE_SUFFIX = re.compile(r"\.(?:constprop|isra|part|cold|lto_priv|localalias)(?:\.\d+)?$|\.\d+$")


def c_base(name: str) -> str:
    """GCC's clones and local-static numbering fold into the base name:
    snp_parse_line.constprop.51 and rev_nibble.7673 are snp_parse_line and rev_nibble."""
    while (stripped := CLONE_SUFFIX.sub("", name)) != name:
        name = stripped
    return name


def c_symbols(elf: Elf, inputs: list[Input], wanted: list[str]) -> dict:
    """Each wanted C symbol with the anonymous constant data only it references, plus the
    data that only wanted symbols use: named data (a Rust module row includes its statics
    too) and anonymous data several of them share, each counted once, to its first user."""
    image = Image(elf, inputs)

    def base(item):
        return c_base(item.names[0])
    objects = defaultdict(set)  # symbol name -> objects that define it
    for item in image.items:
        if item.named:
            objects[base(item)].add(object_label(item.origin))
    for item in image.items:
        if item.named:
            name = base(item)
            item.owner = name if len(objects[name]) == 1 else f"{object_label(item.origin)}:{name}"
            item.category = "c"
        elif item.origin and runtime_of(item.origin):
            item.owner, item.category = "helper", "helper"
    image.owner_categories = {}
    image.propagate()
    by_name: dict[str, list[Item]] = defaultdict(list)
    for item in image.items:
        by_name[item.owner].append(item)
    # Named data whose users are all wanted (or data already joined), when it is not wanted itself.
    keys = {}
    for name in wanted:
        obj, _, bare = name.rpartition(":")
        bare = c_base(bare)
        keys[name] = bare if not obj or objects.get(bare) == {obj} else f"{obj}:{bare}"
    users: dict[str, set[str]] = defaultdict(set)
    for src, targets in image.edges.items():
        for tgt in targets:
            if image.items[tgt].named and image.items[tgt].section.kind != "text":
                users[image.items[tgt].owner].add(image.items[src].owner)
    wanted_keys = set(keys.values())
    member = {k: k for k in wanted_keys}  # owner -> the wanted key whose figure counts it
    changed = True
    while changed:
        changed = False
        for data_owner, by in sorted(users.items()):
            by.discard(data_owner)
            if data_owner not in member and by and all(b in member for b in by):
                member[data_owner], changed = member[min(by)], True
    joins: dict[str, list[str]] = defaultdict(list)  # wanted key -> named data owners it absorbs
    for owner, key in member.items():
        if owner != key:
            joins[key].append(owner)
    shared_in_set: dict[str, list[Item]] = defaultdict(list)
    for item in image.items:
        if item.category == "shared":
            among = item.owner.removeprefix("shared: ").split(" + ")
            if all(u in member for u in among):
                shared_in_set[member[min(among)]].append(item)
    result = {}
    for name in wanted:
        obj, _, bare = name.rpartition(":")
        bare = c_base(bare)
        if not obj and len(objects.get(bare, ())) > 1:
            raise ToolError(f"C symbol {bare} is defined in {', '.join(sorted(objects[bare]))}:"
                            f" select one as OBJECT:{bare}")
        key = keys[name]
        own = [i for i in by_name.get(key, []) if i.named]
        if not own:
            result[name] = None
            continue
        cols = defaultdict(int)
        named_data = {}
        for owner in [key] + sorted(joins.get(key, [])):
            for item in by_name[owner]:
                cols[item.section.kind] += item.size
            if owner != key:
                named_data[owner] = sum(i.size for i in by_name[owner])
        for item in shared_in_set.get(key, []):
            cols[item.section.kind] += item.size
        shared = sorted({i.owner.removeprefix("shared: ") for i in image.items if i.category == "shared"
                         and key in i.owner.removeprefix("shared: ").split(" + ")
                         and not all(u in member for u in i.owner.removeprefix("shared: ").split(" + "))})
        result[name] = {"columns": dict(cols), "origin": own[0].origin, "shared_with": shared,
                        "group": c_group(own[0].origin, own[0].input),
                        "anonymous": sum(i.size for i in by_name[key] if not i.named),
                        "named_data": named_data,
                        "shared_in_set": sum(i.size for i in shared_in_set.get(key, []))}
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
    print(f"map inputs: {tables['overlap']} B listed twice (merged strings, each range clipped at the next "
          f"input); {tables['merged_tails']} B listed by no input after one and counted to it")
    wanted = [s for chunk in args.symbol for s in chunk.split(",") if s]
    if args.symbol_file:
        wanted += Path(args.symbol_file).read_text().split()
    if wanted:
        sym = c_symbols(elf, inputs, wanted)
        out["symbols"] = sym["symbols"]
        print(f"C symbols with the constant data only selected symbols use, named data after `with` "
              f"(references from {sym['references']}):")
        totals = defaultdict(int)
        for name, entry in sym["symbols"].items():
            if entry is None:
                print(f"  {name}: not in the image")
                continue
            cols = entry["columns"]
            for c, n in cols.items():
                totals[c] += n
            print(f"  {name:32s}" + "".join(f" {c} {cols.get(c, 0):5d}" for c in ("text", "rodata", "data"))
                  + (f"  with {', '.join(f'{d} {n}' for d, n in entry['named_data'].items())}"
                     if entry["named_data"] else "")
                  + (f"  shared: {', '.join(entry['shared_with'])}" if entry["shared_with"] else ""))
        print("  total" + "".join(f" {c} {totals.get(c, 0)}" for c in ("text", "rodata", "data"))
              + f" = {sum(totals.values())}")
    if args.json:
        Path(args.json).write_text(json.dumps(out, indent=1) + "\n")
    return 0


# ------------------------------------------------------------------ table

PROBES = HERE / "probes"
LEVERS = RUST / "toolchain" / "levers.toml"
MODULE_CATEGORIES = ("rust", "std", "shared", "unreferenced", "alignment", "linker")
GAPS = "gaps between output sections"


def load_config(name: str) -> dict:
    """A build configuration of rust/toolchain/levers.toml, with `inherits` resolved."""
    configs = tomllib.loads(LEVERS.read_text())
    if name not in configs:
        raise ToolError(f"no configuration {name!r} in {LEVERS}: {', '.join(configs)}")
    config, seen = dict(configs[name]), {name}
    while (parent := config.pop("inherits", None)):
        if parent in seen:
            raise ToolError(f"{LEVERS}: inheritance loop at {parent}")
        seen.add(parent)
        config = {**configs[parent], **config}
    config.setdefault("toolchain", toolchain_channel())
    return config


def load_probes(keys: list[str]) -> dict[str, dict]:
    probes = {}
    for path in sorted(PROBES.glob("*.toml")):
        if not keys or path.stem in keys:
            probes[path.stem] = tomllib.loads(path.read_text())
    missing = set(keys) - set(probes)
    if missing:
        raise ToolError(f"no probe manifest for {', '.join(sorted(missing))} in {PROBES}")
    return probes


def link_firmware(tree: Path, baseline: Path) -> None:
    for entry in baseline.iterdir():
        (tree / entry.name).symlink_to(entry)


def materialize(commit: str, root: Path, baseline: Path) -> Path:
    """Stage a probe's Rust sources beside the verified firmware inputs."""
    if not re.fullmatch(r"[0-9a-fA-F]{4,40}", commit):
        raise ToolError(f"probe commit {commit!r} must be a Git object id")
    full = subprocess.run(["git", "-C", str(RUST), "rev-parse", "--verify", f"{commit}^{{commit}}"],
                          capture_output=True, text=True)
    if full.returncode:
        raise ToolError(f"commit {commit} is not in this repository")
    full_id = full.stdout.strip()
    if not full_id.startswith(commit.lower()):
        raise ToolError(f"{commit} does not identify commit {full_id}")
    # Old cache entries contain private copies of firmware files. A different
    # baseline or cache location also needs its own set of links.
    root = root / hashlib.sha256(os.fsencode(baseline)).hexdigest()
    tree = root / full_id
    if not (tree / ".complete").exists():
        root.mkdir(parents=True, exist_ok=True)
        with tempfile.TemporaryDirectory(dir=root) as temp:
            stage = Path(temp) / "tree"
            (stage / "rust").mkdir(parents=True)
            archive = ["git", "-C", str(RUST.parent), "archive", f"{full_id}:rust"]  # c-source-guard: allow (only the pinned Rust subtree)
            data = subprocess.run(archive, capture_output=True, check=True).stdout
            subprocess.run(["tar", "-x", "-C", str(stage / "rust")], input=data, check=True)
            link_firmware(stage, baseline)
            (stage / ".complete").write_text(full_id + "\n")
            try:
                stage.rename(tree)
            except OSError:
                if not (tree / ".complete").is_file():
                    raise
    return tree


def toml_list(values) -> str:
    return "[" + ", ".join(json.dumps(v) for v in values) + "]"


def write_probe_crate(key: str, spec: dict, tree: Path, crate: Path, opt_level: str, crate_opt: dict) -> str:
    """Cargo package for one probe: its source as a staticlib, path dependencies
    on the candidate's crates, the workspace release profile with line tables."""
    name = f"probe-{key}"
    source = spec["source"]
    source = tree / source.removeprefix("tree:") if source.startswith("tree:") else PROBES / source
    lines = [
        "# Written by rust/checks/size/size.py table; scratch only.",
        "[package]", f'name = "{name}"', 'version = "0.0.0"', 'edition = "2024"', "publish = false", "",
        "[lib]", 'crate-type = ["staticlib"]', f"path = {json.dumps(str(source))}",
        "test = false", "doctest = false", "bench = false", "",
        "[features]",
    ]
    lines += [f"{json.dumps(f)} = []" for f in spec.get("probe_features_declared", spec.get("probe_features", []))]
    lines += ["", "[dependencies]"]
    for dep in spec["crates"]:
        features = spec.get("dependency_features", {}).get(dep, [])
        extra = ", default-features = false" if spec.get("no_default_features", {}).get(dep) else ""
        lines.append(f'{dep} = {{ path = {json.dumps(str(tree / "rust/crates" / dep))}'
                     + (f", features = {toml_list(features)}" if features else "") + extra + " }")
    lines += ["", "[profile.release]", f"opt-level = {json.dumps(opt_level) if not opt_level.isdigit() else opt_level}",
              "lto = true", "codegen-units = 1", 'panic = "abort"', 'debug = "line-tables-only"']
    for dep, level in crate_opt.items():
        lines += ["", f'[profile.release.package."{dep}"]',
                  f"opt-level = {json.dumps(level) if not level.isdigit() else level}"]
    lines += ["", "[workspace]", ""]
    crate.mkdir(parents=True, exist_ok=True)
    (crate / "Cargo.toml").write_text("\n".join(lines))
    lock = tree / "rust/Cargo.lock"
    if lock.exists():  # the candidate's locked versions; cargo adds the probe package
        shutil.copyfile(lock, crate / "Cargo.lock")
    return name


def build_probe(crate: Path, name: str, spec: dict, config: dict, target_dir: Path) -> Path:
    target = spec.get("target", "thumbv6m-none-eabi")
    target_arg, target_name = target, target
    if config.get("target_spec") and target.startswith("thumbv6m"):
        spec_path = RUST / "toolchain" / config["target_spec"]
        target_arg, target_name = str(spec_path), spec_path.stem
    cmd = ["cargo", f"+{config['toolchain']}", "build", "--offline", "--release", "--target", target_arg,
           "--manifest-path", str(crate / "Cargo.toml")]
    if spec.get("probe_features"):
        cmd += ["--features", ",".join(spec["probe_features"])]
    if config.get("build_std"):
        cmd.append(f"-Zbuild-std={config['build_std']}")
        if config.get("build_std_features"):
            cmd.append(f"-Zbuild-std-features={config['build_std_features']}")
    if config.get("cargo_z"):
        cmd += [f"-Z{z}" for z in config["cargo_z"]]
    env = {k: v for k, v in os.environ.items() if not k.startswith(("RUSTFLAGS", "CARGO_ENCODED_RUSTFLAGS"))}
    env["CARGO_TARGET_DIR"] = str(target_dir)
    if config.get("rustflags"):
        env["CARGO_ENCODED_RUSTFLAGS"] = "\x1f".join(config["rustflags"])
    result = subprocess.run(cmd, cwd=crate, env=env, capture_output=True, text=True)
    if result.returncode:
        raise ToolError(f"probe build failed: {' '.join(cmd)}\n{result.stderr[-4000:]}")
    lib = target_dir / target_name / "release" / f"lib{name.replace('-', '_')}.a"
    if not lib.exists():
        raise ToolError(f"build gave no {lib}")
    return lib


def lld_for(toolchain: str) -> str:
    sysroot = subprocess.run(["rustc", f"+{toolchain}", "--print", "sysroot"], capture_output=True, text=True,
                             check=True).stdout.strip()
    host = re.search(r"^host: (\S+)", subprocess.run(["rustc", f"+{toolchain}", "-vV"], capture_output=True,
                                                      text=True, check=True).stdout, re.M)[1]
    return str(Path(sysroot) / "lib/rustlib" / host / "bin/rust-lld")


def measure_probe(key: str, spec: dict, args, config: dict, c_image, root: Path, tree: Path) -> dict:
    crate_opt = dict(kv.split("=", 1) for kv in args.crate_opt)
    label = args.label or args.config
    crate = root / "crates" / label / key
    name = write_probe_crate(key, spec, tree, crate, args.opt_level, crate_opt)
    lib = build_probe(crate, name, spec, config, root / "target" / label)
    ns = argparse.Namespace(
        artifact=str(lib), map=None, target=None, root=[], extra=[], runtime=args.runtime, depth=args.depth,
        glue_crate=[name.replace("-", "_")] + spec.get("glue_crates", []), glue_path=spec.get("glue_paths", []),
        fold_wrappers=spec.get("fold_wrappers", True), no_lines=False, items=False,
        work=str(root / "link" / label / key), lld=lld_for(config["toolchain"]), arm_bin=args.arm_bin,
        addr2line=None, cxxfilt=None)
    report = measure_rust(ns)
    rows, cats = report["rows"], report["categories"]
    gaps = sum(rows.get(GAPS, {}).values())  # a property of the probe link, not of the module

    def in_module(o):
        return cats.get(o) in MODULE_CATEGORIES and o != GAPS
    module = {o: sum(c.values()) for o, c in rows.items() if in_module(o)}
    module_code = sum(c.get("text", 0) for o, c in rows.items() if in_module(o))
    glue = sum(sum(c.values()) for o, c in rows.items() if cats.get(o) in ("glue", "exports"))
    # Exports whose C counterpart is not in the C set (inlined into a C function that
    # stays unported): the projection counts that work in the unported C, so their bytes
    # leave the module total and the ratio.
    outside: dict[str, int] = {}
    wrapper_lines = report["folded_wrapper_lines"]
    for name in spec.get("outside_c_set", []):
        entry = report["exports_split"].get(name)
        if entry is None:
            raise ToolError(f"{key}: outside_c_set names {name}, which is not an export split by line tables")
        for owner, n in entry["shares"].items():
            if in_module(owner):
                module[owner] -= n
                module_code -= n
                outside[name] = outside.get(name, 0) + n
        wrapper_lines -= entry["folded"]
    c_side = None
    if c_image and spec.get("c_symbols"):
        elf, inputs = c_image
        symbols = c_symbols(elf, inputs, spec["c_symbols"])["symbols"]
        missing = [n for n, e in symbols.items() if e is None]
        if missing:
            raise ToolError(f"{key}: C symbols not in the baseline image: {', '.join(missing)}")
        columns = defaultdict(int)
        for e in symbols.values():
            for column, n in e["columns"].items():
                columns[column] += n
        c_side = {"total": sum(sum(e["columns"].values()) for e in symbols.values()),
                  "code": columns["text"], "const": sum(n for c, n in columns.items() if c != "text"),
                  "symbols": {n: sum(e["columns"].values()) for n, e in symbols.items()},
                  "named_data": {d: n for e in symbols.values() for d, n in e["named_data"].items()},
                  "per_symbol": {n: {"group": e["group"], "code": e["columns"].get("text", 0),
                                     "const": sum(v for k, v in e["columns"].items() if k != "text")}
                                 for n, e in symbols.items()},
                  "shared": sorted({x for e in symbols.values() for x in e["shared_with"]})}
    return {"key": key, "title": spec.get("title", key), "commit": spec["commit"], "tree": str(tree),
            "library": str(lib), "module": module, "module_total": sum(module.values()),
            "module_code": module_code, "module_const": sum(module.values()) - module_code, "glue": glue,
            "wrapper_lines": wrapper_lines, "outside": outside, "gaps": gaps,
            "in_ratio": spec.get("in_ratio", True),
            "helpers": report["helpers"], "helpers_total": sum(h["size"] for h in report["helpers"].values()),
            "checks": {k: len(v) for k, v in report["checks"].items()}, "check_items": report["checks"],
            "c": c_side,
            "author": spec.get("author", {}), "rows": rows, "categories": cats,
            "std_charged": report["std_charged"], "identities": report["identities"]}


def cmd_table(args) -> int:
    config = load_config(args.config)
    probes = load_probes(args.probe)
    overrides = dict(t.split("=", 1) for t in args.tree_dir)
    root = Path(args.work).resolve() if args.work else Path(default_work_root()) / "table"
    root.mkdir(parents=True, exist_ok=True)
    baseline = Path(subprocess.check_output([RUST / "checks" / "c-baseline"], text=True).strip())
    c_image = None
    if args.c_elf:
        elf = Elf(Path(args.c_elf).read_bytes(), args.c_elf)
        c_image = (elf, parse_map(find_map(elf, Path(args.c_elf), args.c_map or str(Path(args.c_elf).with_suffix(".map")))))
    results, failed = [], []
    with tempfile.TemporaryDirectory(dir=root) as temp:
        def exclude_builds(directory, names):
            # The caller may put --work inside the supplied Rust tree.
            return [n for n in names if n == "target" or Path(directory, n) in (root, Path(temp))]

        for key, spec in probes.items():
            if key in overrides:
                # Keep the supplied Rust edits; historical build scripts find
                # their firmware inputs relative to the crate directory.
                tree = Path(temp) / key
                rust_sources = Path(overrides[key]).resolve() / "rust"
                if not rust_sources.is_dir():
                    raise ToolError(f"{key}: missing Rust sources at {rust_sources}")
                shutil.copytree(rust_sources, tree / "rust", symlinks=True, ignore=exclude_builds)
                link_firmware(tree, baseline)
            else:
                tree = materialize(spec["commit"], root / "trees", baseline)
            result = measure_probe(key, spec, args, config, c_image, root, tree)
            if key in overrides:
                result["tree"] = overrides[key]
            results.append(result)
            if result["checks"]["core_fmt"] or result["checks"]["panic_strings"]:
                failed.append(key)
    label = args.label or args.config
    print(f"configuration {label}: toolchain {config['toolchain']}, runtime {args.runtime}, opt-level "
          f"{args.opt_level}" + (f", per crate {' '.join(args.crate_opt)}" if args.crate_opt else "")
          + (f", target spec {config['target_spec']}" if config.get("target_spec") else "")
          + (f", build-std {config['build_std']}" if config.get("build_std") else ""))
    print(f"{'probe':14s} {'Rust':>6s} {'C':>6s} {'delta':>6s} {'ratio':>6s} {'wrap':>5s} {'glue':>5s} "
          f"{'helpers':>7s} {'outside':>7s}  title")
    for r in results:
        c = r["c"]["total"] if r["c"] else None
        print(f"{r['key']:14s} {r['module_total']:6d} " + (f"{c:6d} {r['module_total'] - c:+6d} "
              f"{r['module_total'] / c:6.3f}" if c else f"{'-':>6s} {'-':>6s} {'-':>6s}")
              + f" {r['wrapper_lines']:5d} {r['glue']:5d} {r['helpers_total']:7d}"
              f" {sum(r.get('outside', {}).values()):7d}  {r['title']}")
    print("Rust: module total, wrappers folded; wrap: probe lines folded into it (Rust - wrap = wrapper lines as glue);"
          " glue: pure probe code; helpers: apart; outside: exports whose C is not in the C set (manifest"
          " outside_c_set), not in Rust")
    for r in results:
        if r.get("outside"):
            print(f"  {r['key']} outside the C set: " + ", ".join(f"{n} {b}" for n, b in r["outside"].items()))
    if args.detail:
        for r in results:
            print(f"\n{r['key']}: {r['title']} at {r['commit']}")
            print_rows({o: c for o, c in r["rows"].items()}, r["categories"], "owner (module path)")
            print("helpers: " + ", ".join(f"{n} {h['size']}" for n, h in r["helpers"].items()))
            if r["c"]:
                print("C: " + ", ".join(f"{n} {b}" for n, b in r["c"]["symbols"].items())
                      + (f"; data shared with {', '.join(r['c']['shared'])}" if r["c"]["shared"] else ""))
    if args.json:
        Path(args.json).write_text(json.dumps({"configuration": label, "config": config, "runtime": args.runtime,
                                               "opt_level": args.opt_level, "crate_opt": args.crate_opt,
                                               "results": results}, indent=1) + "\n")
    if failed:
        for r in results:
            if r["key"] in failed:
                for kind in ("core_fmt", "panic_strings"):
                    for entry in r["check_items"][kind][:12]:
                        print(f"  {r['key']} {kind}: " + (entry.get("name") or f"{entry['owner']} "
                              f"{entry['address']} {entry['text']!r}"), file=sys.stderr)
        print("FAIL: core::fmt or panic strings in " + ", ".join(failed), file=sys.stderr)
        return 3
    return 0


# --------------------------------------------------------------- project

RETAINED_C = {"Startup, vectors and board", "ChibiOS kernel, CPU port and OSAL", "HAL and MCU support except USB",
              "USB", "FatFs", "libgcc", "libg_nano", "hardware.o"}

# The blocking board at 80f18a9 implements these operations of the C image.
BOARD_C = ("spi_RxBuffer,spi_TxBuffer,spi_DropRx,spi_RxByte,spi_TxByte,dmaChannelWaitCompletionRxTx,"
           "SD_Select_SPI,SD_Unselect_SPI,dummy_tx,i2s_lld_serve_rx_interrupt,handle_button_interrupt,"
           "handle_touch_interrupt")


def named_bytes(spec: str) -> tuple[str, int]:
    label, separator, number = spec.rpartition("=")
    if not separator or not label or not re.fullmatch(r"[+-]?\d+", number):
        raise ToolError(f"expected LABEL=BYTES, got {spec!r}")
    return label, int(number)


def cmd_project(args) -> int:
    """DECISION section 7, E6: F + ported Rust + unported C code x measured code ratio
    + unported C constant data, against the gate."""
    results: dict[str, dict] = {}
    labels, builds = [], {}
    for path in args.table:
        data = json.loads(Path(path).read_text())
        labels.append(data["configuration"])
        build = {k: data.get(k) for k in ("runtime", "opt_level", "crate_opt")}
        build["config"] = {k: v for k, v in data.get("config", {}).items() if k != "description"}
        for r in data["results"]:
            results[r["key"]] = r
            builds[r["key"]] = build
    if not results:
        raise ToolError("no table results")
    boot = json.loads(Path(args.boot).read_text()) if args.boot else None
    boot_ref = json.loads(Path(args.boot_ref).read_text()) if args.boot_ref else None
    if boot_ref and not boot:
        raise ToolError("--boot-ref needs the corresponding --boot image")
    reference_extent = boot_ref["flash"]["extent"] if boot_ref else None
    if args.f is None:
        if boot is None:
            evidence = json.loads((HERE / "e1-80f18a9.json").read_text())
            profiles = [p for p in evidence["profiles"] if all(v == p["build"] for v in builds.values())]
            if not profiles:
                raise ToolError("no measured 80f18a9 boot for this combination of builds. Supply matching "
                                "--boot and --boot-ref reports, or select a custom --f")
            boot = profiles[0]["boot"]
            reference_extent = profiles[0]["reference_extent"]
        # E1 measured 28,828 bytes including its 658-byte probe. The stable build
        # paired with the nightly measurement of the same board occupied 28,844.
        if ((reference_extent or boot["flash"]["extent"]) not in (28828, 28844)
                or not any(o.startswith("vna_fatfs::") for o in boot["rows"])):
            raise ToolError("the default 80f18a9 projection needs its blocking-board --boot report "
                            "(and matching stable --boot-ref for a lever). Use --f for another fixed cost")
        for key in ("e7-lcd-cell", "t04", "t05b-cal"):
            if key in results and "outside" not in results[key]:
                raise ToolError(f"{key}: rerun table to separate exports whose C is outside the probe")
        if results.get("t07", {}).get("commit", "").startswith("94c596d"):
            raise ToolError("t07: rerun table with the landed formatter for the blocking-board projection")
        args.f = 28170
        args.f_source = args.f_source or "80f18a9 blocking board: 28,828 B less the 658 B E1 probe"
        args.dedupe_boot = True
        if "t09a-fatfs" in results:
            args.f_drop.extend(["row:vna_fatfs::*", "helper:strchr"])
        if "t06" in results:
            args.f_drop.append("row:exports")  # the 116-byte config in this board
        args.c_in_f.insert(0, BOARD_C)
    # Probes that replace no C, or whose manifest sets in_ratio = false (seam code to
    # retained C, such as a safe wrapper of FatFs), add their Rust in full and stay out
    # of the code ratio: the unported C needs no second copy of them.
    seam = [k for k, r in results.items() if not r.get("c") or not r.get("in_ratio", True)]
    elf = Elf(Path(args.c_elf).read_bytes(), args.c_elf)
    c_inputs = parse_map(find_map(elf, Path(args.c_elf), args.c_map or str(Path(args.c_elf).with_suffix(".map"))))
    tables = c_tables(elf, c_inputs)
    replaced = {g: c for g, c in tables["groups"].items() if g not in RETAINED_C}
    c_code = sum(c.get("text", 0) for c in replaced.values())
    c_const = sum(n for c in replaced.values() for k, n in c.items() if k != "text")
    seen: dict[str, str] = {}
    for key, r in results.items():
        c = r.get("c") or {}
        for name in list(c.get("symbols", {})) + list(c.get("named_data", {})):
            # Match c_symbols' GCC clone grouping and retain any object qualifier.
            symbol = c_base(name)
            if symbol in seen:
                raise ToolError(f"C symbol {name} is counted by both {seen[symbol]} and {key}")
            seen[symbol] = key
    ported = [r for r in results.values() if r.get("c")]
    # A module linked by several probes is counted once, in the probe where it is largest;
    # the smaller instances are assumed to be subsets of it (both bounds are printed).
    # A function or constant that several probes link is one copy in the firmware: each
    # identity (symbol name, or the bytes of unnamed constant data) counts once, in the
    # probe where it is largest. Inlined copies and unnamed code are not matched.
    copies = defaultdict(list)
    for r in results.values():
        for ident, e in r.get("identities", {}).items():
            copies[ident].append((e["size"], r["key"], e["kind"], e["owner"]))
    dropped = defaultdict(lambda: [0, 0])  # probe -> [code, constant data] counted elsewhere
    by_owner = defaultdict(lambda: [0, set()])  # (probe, owner) -> [bytes, probes that keep them]
    # Parts of F that a probe also counts (vna-fatfs, which the seam probe measures in
    # full; the config table that t06 defines; newlib's strchr, which vna-fatfs replaces),
    # measured on the boot image of the configuration.
    f_drops, f_drop_total, dropped_rows = [], 0, set()
    for spec in dict.fromkeys(args.f_drop):
        kind, _, name = spec.partition(":")
        if not boot:
            raise ToolError("--f-drop needs --boot, the size.py rust JSON of F's image")
        if kind == "row":
            owners = [o for o in boot["rows"] if o == name or (name.endswith("::*") and o.startswith(name[:-1]))]
            if dropped_rows.intersection(owners):
                raise ToolError(f"--f-drop {spec} counts a boot row already subtracted")
            n = sum(sum(boot["rows"][o].values()) for o in owners)
        elif kind == "helper":
            owners = []
            n = boot["helpers"].get(name, {}).get("size", 0)
        else:
            raise ToolError(f"--f-drop {spec}: use row:OWNER, row:PREFIX::* or helper:NAME")
        if not n:
            raise ToolError(f"--f-drop {spec}: nothing of that name in the boot report")
        f_drops.append(f"{spec} {n}")
        dropped_rows.update(owners)
        f_drop_total += n
    # F's identities, less those of rows F drops (their probe copies stay counted).
    boot_identities = {i: e for i, e in boot.get("identities", {}).items()
                       if e["owner"] not in dropped_rows} if boot and args.dedupe_boot else {}
    in_f = []
    for ident, found in sorted(copies.items()):
        found.sort(key=lambda t: (-t[0], t[1]))
        for size, key, kind, owner in found[1:]:
            dropped[key][0 if kind == "text" else 1] += size
            by_owner[(key, owner)][0] += size
            by_owner[(key, owner)][1].add(found[0][1])
        if ident in boot_identities:
            size, key, kind, owner = found[0]
            overlap = min(size, boot_identities[ident]["size"])
            dropped[key][0 if kind == "text" else 1] += overlap
            in_f.append(f"{owner} {overlap} B in {key}")
    duplicates = [f"{owner} {n} B in {key} (also in {', '.join(sorted(kept))})"
                  for (key, owner), (n, kept) in sorted(by_owner.items())]
    dropped_code = sum(d[0] for d in dropped.values())
    dropped_const = sum(d[1] for d in dropped.values())

    def code(r):
        # --wrap drop: the wrapper's own lines (entry, exit, arguments) count as probe glue.
        return r["module_code"] - dropped[r["key"]][0] - (r["wrapper_lines"] if args.wrap == "drop" else 0)

    def const(r):
        return r["module_const"] - dropped[r["key"]][1]
    in_ratio = [r for r in ported if r["key"] not in seam]
    seam_rust = sum(code(r) + const(r) for r in results.values() if r["key"] in seam)
    rust_code = sum(code(r) for r in in_ratio)
    rust_const = sum(const(r) for r in in_ratio)
    ported_c_code = sum(r["c"]["code"] for r in ported)
    ported_c_const = sum(r["c"]["const"] for r in ported)
    measured_c = sum(r["c"]["code"] for r in in_ratio)
    if not measured_c:
        raise ToolError("a code ratio needs at least one probe with measured counterpart C code")
    ratio = rust_code / measured_c
    # Only C of the replaced groups leaves the replaced total: a probe may replace a retained
    # function too (t09a-fatfs's newlib strchr), which F holds.
    from_replaced = [e for r in ported for e in r["c"]["per_symbol"].values() if e["group"] not in RETAINED_C]
    unported_code = c_code - sum(e["code"] for e in from_replaced)
    unported_const = c_const - sum(e["const"] for e in from_replaced)
    # C of the replaced groups whose job F's board layer does (lcd.o's SPI bus for
    # spi_bus.o, say): it leaves the unported C, F holds its replacement.
    c_in_f, c_in_f_code, c_in_f_const = {}, 0, 0
    # SYMBOL:BYTES takes BYTES of the function's code only (a part of main(), say).
    parts = {}
    for spec in args.c_in_f:
        for field in spec.split(","):
            name, delimiter, count = field.rpartition(":")
            if not (delimiter and count.isdecimal()):
                name, count = field, ""  # object-qualified symbols also contain a colon
            if name in parts and count != parts[name]:
                raise ToolError(f"--c-in-f: conflicting sizes for {name}")
            parts[name] = count
    if parts:
        found = c_symbols(elf, c_inputs, list(parts))["symbols"]
        credited = set()
        for name, e in found.items():
            if e is None:
                raise ToolError(f"--c-in-f: {name} is not in the C baseline image")
            if e["group"] in RETAINED_C:
                raise ToolError(f"--c-in-f: {name} is in {e['group']}, which F already holds")
            bare = c_base(name.rpartition(":")[2])
            qualified = f"{object_label(e['origin'])}:{bare}"
            if qualified in credited:
                raise ToolError(f"--c-in-f: {name} repeats the same C symbol")
            credited.add(qualified)
            for alias in (bare, qualified):
                if alias in seen:
                    raise ToolError(f"--c-in-f: {name} is in the C set of {seen[alias]}")
            code_n = e["columns"].get("text", 0)
            const_n = sum(n for k, n in e["columns"].items() if k != "text")
            if parts[name]:
                if not 0 < int(parts[name]) <= code_n:
                    raise ToolError(f"--c-in-f {name}:{parts[name]}: the function has {code_n} B of code")
                code_n, const_n = int(parts[name]), 0
                name = f"{name} (part)"
            c_in_f[name] = code_n + const_n
            c_in_f_code += code_n
            c_in_f_const += const_n
    unported_code -= c_in_f_code
    unported_const -= c_in_f_const
    f_delta = 0
    if reference_extent is not None:
        f_delta = boot["flash"]["extent"] - reference_extent
    f_adjust = sum(named_bytes(spec)[1] for spec in args.f_adjust)
    f = args.f + f_delta - f_drop_total + f_adjust
    # F holds one copy of each helper it links. Helpers a probe needs that the boot image
    # lacks, and runtime functions of the C baseline (which the unported C still calls)
    # that it lacks, are added: by name, so the boot image and the tables must use the
    # same arithmetic runtime. Unnamed runtime pieces are not compared.
    helper_gap, helper_gap_items, c_gap, c_gap_items = 0, [], 0, []
    if boot:
        have = set(boot["helpers"])
        need: dict[str, int] = {}
        for r in results.values():
            for name, h in r["helpers"].items():
                if not name.startswith("("):
                    need[name] = max(need.get(name, 0), h["size"])
        for name, size in sorted(need.items()):
            if name not in have:
                helper_gap += size
                helper_gap_items.append(f"{name} {size}")
        # Runtime functions the C code references, and what they call in the runtime, when
        # the boot image has none of their names.
        image = Image(elf, c_inputs)
        runtime = {k for k, i in enumerate(image.items) if c_group(i.origin, i.input) in ("libgcc", "libg_nano")}
        incoming = defaultdict(set)
        for table in (image.calls, image.edges):
            for src, targets in table.items():
                for tgt in targets:
                    incoming[tgt].add(src)

        at_address = defaultdict(set)  # libgcc's __aeabi_idiv is a size-0 alias of __divsi3
        for sym in elf.symbols:
            if sym.name and sym.shndx != SHN_UNDEF and sym.bind != STB_LOCAL:
                at_address[sym.value & ~1].add(sym.name)

        def missing(k):
            item = image.items[k]
            return item.named and not (set(item.names) | at_address[item.start]) & (have | set(need))
        stack = [k for k in runtime if missing(k) and any(src not in runtime for src in incoming.get(k, ()))]
        seen = set(stack)
        while stack:
            k = stack.pop()
            for tgt in image.calls.get(k, set()) | image.edges.get(k, set()):
                if tgt in runtime and tgt not in seen and missing(tgt):
                    seen.add(tgt)
                    stack.append(tgt)
        for k in sorted(seen, key=lambda k: image.items[k].start):
            c_gap += image.items[k].size
            c_gap_items.append(f"{image.items[k].names[0]} {image.items[k].size}")
    projected = (f + rust_code + rust_const + seam_rust + round(unported_code * ratio) + unported_const
                 + helper_gap + c_gap)
    rows = [
        ("F, fixed cost (E1)", args.f, args.f_source or "supplied fixed cost"),
        ("  lever delta on the boot image", f_delta, "measured" if boot else "none"),
        ("  parts of F that a probe also counts (--f-drop)", -f_drop_total, "measured" if f_drops else "none"),
        *[(f"  {spec.rpartition('=')[0][:56]}", int(spec.rpartition("=")[2]), "--f-adjust") for spec in args.f_adjust],
        (f"ported Rust, code ({len(in_ratio)} probes" + (", wrapper lines as glue)" if args.wrap == "drop" else ")"),
         rust_code, "measured"),
        ("ported Rust, constant data", rust_const, "measured"),
        (f"seam Rust outside the ratio ({', '.join(seam) or 'none'})", seam_rust, "measured"),
        (f"unported C code {unported_code} x code ratio {ratio:.3f}", round(unported_code * ratio), "extrapolated"),
        ("unported C constant data", unported_const, "measured (C, counted 1:1)"),
        ("helpers the probes need that the boot image lacks", helper_gap, "measured" if boot else "none"),
        ("C runtime functions the boot image lacks", c_gap, "measured" if boot else "none"),
    ]
    print(f"E6 projection for {', '.join(sorted(set(labels)))} (C replaced: code {c_code}, constant data {c_const};"
          f" ported C: code {ported_c_code}, constant data {ported_c_const})")
    for label, n, kind in rows:
        print(f"  {label:58s} {n:8d}  {kind}")
    print(f"  {'projected':58s} {projected:8d}  gate {args.gate}, margin {args.gate - projected:+d}")
    if f_drops:
        print(f"  F also counted by a probe: {', '.join(f_drops)}")
    if c_in_f:
        print(f"  C whose job F does, out of the unported C ({c_in_f_code} code, {c_in_f_const} constant data): "
              + ", ".join(f"{n} {b}" for n, b in c_in_f.items()))
    if helper_gap_items or c_gap_items:
        print(f"  helpers: {', '.join(helper_gap_items) or 'none'}; C runtime: {', '.join(c_gap_items) or 'none'}")

    def needed_at(gate):
        if unported_code:
            return (gate - f - rust_code - rust_const - seam_rust - unported_const - helper_gap - c_gap) / unported_code
        return None
    needed = needed_at(args.gate)
    if needed is not None:
        print(f"  the unported C code meets the gate if it ports at a code ratio of {needed:.3f} or less")
    # Every module at the size of the C it replaces (seam Rust as measured): what the
    # port costs before any density loss.
    parity = (f + seam_rust + helper_gap + c_gap + unported_code + unported_const
              + sum(e["code"] + e["const"] for r in in_ratio for e in r["c"]["per_symbol"].values()
                    if e["group"] not in RETAINED_C))
    print(f"  every ported module at the size of its C: {parity} B, gate margin {args.gate - parity:+d}")
    gains = {}
    for spec in args.gain:
        name, n = named_bytes(spec)
        gains[name] = {"bytes": n, "gate": args.gate + n, "margin": args.gate + n - projected,
                       "ratio_needed": needed_at(args.gate + n), "parity_margin": args.gate + n - parity}
        g = gains[name]
        ratio_text = f"code ratio needed {g['ratio_needed']:.3f}, " if g["ratio_needed"] is not None else ""
        print(f"  with {name} ({n:+d} B of program space): gate {g['gate']}, margin {g['margin']:+d}, "
              f"{ratio_text}parity margin {g['parity_margin']:+d}")
    if duplicates or in_f:
        print(f"  functions and constants linked by several probes, or by F, counted once "
              f"({dropped_code + dropped_const} B not counted):")
        for line in duplicates:
            print(f"    {line}")
        for line in in_f:
            print(f"    {line} (also in F)")
    if args.json:
        Path(args.json).write_text(json.dumps({
            "configurations": labels, "f": args.f, "f_source": args.f_source, "f_effective": f,
            "f_delta": f_delta, "f_drops": f_drops,
            "f_drop_total": f_drop_total, "f_adjust": args.f_adjust, "wrap": args.wrap, "rust_code": rust_code,
            "rust_const": rust_const, "ported_c_code": ported_c_code, "ported_c_const": ported_c_const,
            "ratio": ratio, "unported_code": unported_code, "unported_const": unported_const,
            "c_in_f": c_in_f, "c_in_f_code": c_in_f_code, "c_in_f_const": c_in_f_const,
            "projected": projected, "parity": parity, "gate": args.gate, "ratio_needed": needed,
            "gains": gains, "seam": seam, "seam_rust": seam_rust, "helper_gap": helper_gap,
            "helper_gap_items": helper_gap_items, "c_runtime_gap": c_gap, "c_runtime_gap_items": c_gap_items,
            "duplicates_dropped": dropped_code + dropped_const, "duplicates": duplicates, "in_f": in_f},
            indent=1) + "\n")
    return 0 if projected <= args.gate else 4


# ---------------------------------------------------------------- selftest

SELFTEST = {  # variant: (core::fmt expected, panic strings expected)
    "clean": (False, False),
    "fmt": (True, False),
    "panic-strings": (False, True),
}


def nm_owners(elf_path: Path, demangled_of, std_caller: str) -> tuple[dict[str, int], int]:
    """Expected code per owner of the clean fixture, from the symbol table alone: each sized
    Rust function counts to its module (depth 2); core's to `std_caller`, the fixture's only
    caller of standard-library code. Also the number of core functions (unnamed data such as
    core's UTF-8 width table has no symbol size, so only code is compared)."""
    elf = Elf(elf_path.read_bytes(), str(elf_path))
    loads = {s.index: s for s in elf.sections if s.loadable}
    expected: dict[str, int] = defaultdict(int)
    seen, std_functions = set(), 0
    for sym in elf.symbols:
        if not sym.size or sym.shndx not in loads or sym.type != STT_FUNC:
            continue
        key = (sym.value & ~1, sym.size)
        text = demangled_of.get(sym.name)
        if not text or key in seen:
            continue
        seen.add(key)
        module = rust_module(text, 2)
        crate = module.split("::")[0]
        if crate == "compiler_builtins":
            continue
        owner = std_caller if crate in STD_CRATES else module
        std_functions += crate in STD_CRATES
        expected[owner] += sym.size
    return expected, std_functions


def cmd_selftest(args) -> int:
    """Build the fixtures in selftest/ and check that each density check fires only where it
    should, that rows and helpers add up to the image (a ToolError otherwise) and, on the clean
    fixture, that every module row equals the symbol sizes of that module."""
    channel = toolchain_channel()
    root = Path(default_work_root())
    failures = []
    for variant, (want_fmt, want_panic) in SELFTEST.items():
        target_dir = root / f"selftest-{variant}"  # cargo locks it; the link directory is per run
        cmd = ["cargo"] + ([f"+{channel}"] if channel else []) + [
            "build", "--offline", "--locked", "--release", "--target", "thumbv6m-none-eabi",
            "--manifest-path", str(HERE / "selftest/Cargo.toml")]
        if variant != "clean":
            cmd += ["--features", variant]
        build = subprocess.run(cmd, env=dict(os.environ, CARGO_TARGET_DIR=str(target_dir)),
                               capture_output=True, text=True)
        if build.returncode:
            raise ToolError(f"selftest build {variant} failed:\n{build.stderr}")
        lib = target_dir / "thumbv6m-none-eabi/release/libselftest_core.a"
        work = Path(tempfile.mkdtemp(prefix=f"selftest-{variant}-", dir=root))
        ns = argparse.Namespace(
            artifact=str(lib), map=None, target=None, root=[], extra=[], runtime="builtins", depth=2,
            glue_crate=[], glue_path=[], fold_wrappers=False, no_lines=False, items=False, work=str(work),
            lld=args.lld, arm_bin=args.arm_bin, addr2line=None, cxxfilt=None)
        diagnostics = io.StringIO()
        with redirect_stderr(diagnostics):
            report = measure_rust(ns)
        messages = diagnostics.getvalue()
        sys.stderr.write(messages)
        got_fmt, got_panic = bool(report["checks"]["core_fmt"]), bool(report["checks"]["panic_strings"])
        total = sum(sum(r.values()) for r in report["rows"].values())
        problems = []
        if (got_fmt, got_panic) != (want_fmt, want_panic):
            problems.append("density checks")
        if variant == "clean":
            elf_path = Path(report["link"]["elf"])
            names = [y.name for y in Elf(elf_path.read_bytes(), str(elf_path)).symbols if y.name]
            unresolved = report["rows"].get("exports", {}).get("text", 0)
            if unresolved and f"({unresolved} B) stay in the exports row" not in messages:
                problems.append(f"no line-attribution warning for {unresolved} unresolved export bytes")
            expected, std_functions = nm_owners(elf_path, Demangler(None).demangle(names), "selftest_core::alpha")
            for owner, code in sorted(expected.items()):
                got = report["rows"].get(owner, {}).get("text", 0)
                if got != code:
                    problems.append(f"{owner}: code {got} B in the rows, {code} B in the symbol table")
            if not {"selftest_core::fmt", "selftest_core::alpha"} <= set(expected):
                problems.append(f"fixture modules missing from the image: {sorted(expected)}")
            if not std_functions:
                problems.append("the fixture links no out-of-line core function to charge")
            stray = [o for o, c in report["categories"].items() if c == "std"]
            if stray:
                problems.append(f"standard-library rows left uncharged: {stray}")
        verdict = "ok" if not problems else "FAILED: " + "; ".join(problems)
        print(f"{variant:14s} {total:6d} B  core::fmt {'linked' if got_fmt else 'none':6s}  "
              f"panic strings {'linked' if got_panic else 'none':6s}  {verdict}")
        if problems:
            failures.append(variant)
    if failures:
        print("FAIL: " + ", ".join(failures), file=sys.stderr)
        return 1
    return 0


# -------------------------------------------------------------------- main


class Dwarf:
    """Type layouts from `readelf --debug-dump=info` (DWARF 4): enough to list the members
    of a static and their sizes."""

    def __init__(self, elf_path: Path, readelf: str):
        text = subprocess.run([readelf, "--debug-dump=info", str(elf_path)], capture_output=True, text=True,
                              check=True).stdout
        self.dies: dict[int, dict] = {}
        stack: list[int] = []
        current = None
        for line in text.splitlines():
            if (m := re.match(r"\s*<(\d+)><([0-9a-f]+)>: Abbrev Number: \d+(?: \((DW_TAG_\w+)\))?", line)):
                depth, off = int(m[1]), int(m[2], 16)
                del stack[depth:]
                if not m[3]:
                    current = None
                    continue
                current = {"tag": m[3], "children": [], "parent": stack[-1] if stack else None}
                self.dies[off] = current
                if stack:
                    self.dies[stack[-1]]["children"].append(off)
                stack.append(off)
            elif current is not None and (m := re.match(r"\s*<[0-9a-f]+>\s+(DW_AT_\w+)\s*: (.*)$", line)):
                current[m[1]] = m[2].strip()
        self.variables: dict[str, int] = {}
        for off, die in self.dies.items():
            if die["tag"] == "DW_TAG_variable" and "DW_AT_location" in die and (n := self.name(off)):
                self.variables.setdefault(n, off)
                if (link := die.get("DW_AT_linkage_name")):
                    self.variables.setdefault(link.rsplit(": ", 1)[-1], off)

    def name(self, off: int) -> str:
        value = self.dies[off].get("DW_AT_name", "")
        return value.rsplit("): ", 1)[-1] if value.startswith("(") else value

    def origin_name(self, off: int) -> str:
        """The name of a DIE, or of the abstract origin or declaration it completes."""
        for attr in (None, "DW_AT_abstract_origin", "DW_AT_specification"):
            target = off if attr is None else self.ref(off, attr)
            if target is not None and (n := self.name(target)):
                return n
        return ""

    def local_type(self, function: str, var: str) -> int | None:
        """Type DIE of local `var` in the function named `function` (not in a function inlined into it)."""
        for off, die in self.dies.items():
            if die["tag"] not in ("DW_TAG_variable", "DW_TAG_formal_parameter") or self.origin_name(off) != var:
                continue
            up = die["parent"]
            while up is not None and self.dies[up]["tag"] not in ("DW_TAG_subprogram", "DW_TAG_inlined_subroutine"):
                up = self.dies[up]["parent"]
            if up is not None and self.origin_name(up) == function:
                t = self.ref(off)
                if t is None and (o := self.ref(off, "DW_AT_abstract_origin")) is not None:
                    t = self.ref(o)
                return t
        return None

    def ref(self, off: int, attr: str = "DW_AT_type") -> int | None:
        m = re.match(r"<0x([0-9a-f]+)>", self.dies[off].get(attr, ""))
        return int(m[1], 16) if m else None

    @staticmethod
    def number(text: str) -> int | None:
        m = re.match(r"(0x[0-9a-f]+|\d+)", text or "")
        return int(m[1], 0) if m else None

    def size(self, off: int | None) -> int:
        if off is None:
            return 0
        die = self.dies[off]
        if (n := self.number(die.get("DW_AT_byte_size", ""))) is not None:
            return n
        if die["tag"] == "DW_TAG_array_type":
            count = 1
            for child in die["children"]:
                sub = self.dies[child]
                if (c := self.number(sub.get("DW_AT_count", ""))) is not None:
                    count *= c
                elif (u := self.number(sub.get("DW_AT_upper_bound", ""))) is not None:
                    count *= u + 1
            return count * self.size(self.ref(off))
        if die["tag"] == "DW_TAG_pointer_type":
            return 4
        return self.size(self.ref(off))

    def type_name(self, off: int | None) -> str:
        if off is None:
            return "?"
        die = self.dies[off]
        if die["tag"] == "DW_TAG_array_type":
            counts = [self.number(self.dies[c].get("DW_AT_count", "")) for c in die["children"]]
            return f"[{self.type_name(self.ref(off))}; {' x '.join(str(c) for c in counts)}]"
        return self.name(off) or die["tag"].removeprefix("DW_TAG_")

    def members(self, off: int) -> list[tuple[str, int, int, int]]:
        """(name, offset, size, type DIE) of a struct's or union's data members."""
        out = []
        for child in self.dies[off]["children"]:
            die = self.dies[child]
            if die["tag"] == "DW_TAG_member":
                where = self.number(die.get("DW_AT_data_member_location", "0")) or 0
                out.append((self.name(child), where, self.size(self.ref(child)), self.ref(child)))
            elif die["tag"] == "DW_TAG_variant_part":
                # A Rust enum: the variant with the most member bytes stands for the storage
                # (Some of an Option). Each variant's struct declares the whole enum's size.
                variants = [m for v in die["children"] for m in self.dies[v]["children"]
                            if self.dies[m]["tag"] == "DW_TAG_member"]

                def content(m):
                    t = self.ref(m)
                    if t is not None and self.dies[t]["tag"] == "DW_TAG_structure_type":
                        return sum(self.size(self.ref(c)) for c in self.dies[t]["children"]
                                   if self.dies[c]["tag"] == "DW_TAG_member")
                    return self.size(t)
                if variants:
                    m = max(variants, key=content)
                    where = self.number(self.dies[m].get("DW_AT_data_member_location", "0")) or 0
                    out.append((self.name(m), where, self.size(self.ref(m)), self.ref(m)))
        return out

    def breakdown(self, var: str, min_size: int, depth: int = 1, stop=lambda path, offset, size: False,
                  small: int = 16, type_off: int | None = None) -> list[dict]:
        """Members of a static, `depth` levels down; a member of min_size or more is broken
        down further while levels remain and `stop(path, offset, size)` is false. Wrappers (one member
        that covers the type, or a union such as MaybeUninit) are passed through. Members of
        `small` bytes or less are summed per parent."""
        out: list[dict] = []

        def walk(type_off, path, base, level):
            while type_off is not None and self.dies[type_off]["tag"] in (
                    "DW_TAG_typedef", "DW_TAG_const_type", "DW_TAG_volatile_type"):
                type_off = self.ref(type_off)
            if type_off is None:
                return False
            die, total = self.dies[type_off], self.size(type_off)
            if die["tag"] not in ("DW_TAG_structure_type", "DW_TAG_union_type") or level >= depth:
                return False
            members = [m for m in self.members(type_off) if m[2]]
            if not members:
                return False
            if die["tag"] == "DW_TAG_union_type" or (len(members) == 1 and members[0][2] * 10 >= total * 9):
                big = max(members, key=lambda m: m[2])  # a wrapper: go through it
                return walk(big[3], path, base + big[1], level)
            covered, rest, count = 0, 0, 0
            for name, where, size_, tdie in sorted(members, key=lambda m: m[1]):
                sub = f"{path}.{name}"
                covered += size_
                if size_ >= min_size and level + 1 < depth and not stop(sub, base + where, size_) and \
                        walk(tdie, sub, base + where, level + 1):
                    continue
                if size_ <= small:
                    rest, count = rest + size_, count + 1
                    continue
                out.append({"path": sub, "offset": base + where, "size": size_, "type": self.type_name(tdie)})
            if rest:
                out.append({"path": f"{path}.({count} members of {small} B or less)", "offset": base, "size": rest,
                            "type": ""})
            if total > covered:
                out.append({"path": f"{path}.(padding)", "offset": base, "size": total - covered, "type": ""})
            return True
        if type_off is None:
            off = self.variables.get(var)
            type_off = None if off is None else self.ref(off)
        if type_off is None or not walk(type_off, var, 0, 0):
            return []
        return out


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

    tab = sub.add_parser("table", help="build and measure the probes of probes/*.toml under one configuration")
    tab.add_argument("--probe", action="append", default=[], help="probe key (default: all)")
    tab.add_argument("--config", default="stable", help="configuration in rust/toolchain/levers.toml")
    tab.add_argument("--label", help="name of this run's build directories (default: the configuration)")
    tab.add_argument("--runtime", choices=("builtins", "libgcc"), default="builtins")
    tab.add_argument("--opt-level", default="z", help="release opt-level of the probe build (default z)")
    tab.add_argument("--crate-opt", action="append", default=[], help="CRATE=LEVEL per-package opt-level")
    tab.add_argument("--tree-dir", action="append", default=[], help="use the Rust sources from KEY=DIR for a probe")
    tab.add_argument("--c-elf", help="C baseline ELF built with --emit-relocs, for the C columns")
    tab.add_argument("--c-map", help="its map (default: the .map beside it, checked)")
    tab.add_argument("--depth", type=int, default=2)
    tab.add_argument("--detail", action="store_true", help="print each probe's rows")
    tab.add_argument("--json")
    tab.add_argument("--work", help="root of trees, crates, targets and links (default under ~/.cache)")
    tab.add_argument("--arm-bin", default=os.environ.get("ARM_GCC_BIN", str(DEFAULT_ARM_BIN)))
    tab.set_defaults(func=cmd_table)

    proj = sub.add_parser("project", help="E6 whole-image projection from table results")
    proj.add_argument("table", nargs="+", help="JSON written by size.py table (later files override probes)")
    proj.add_argument("--c-elf", required=True, help="C baseline ELF (built with --emit-relocs)")
    proj.add_argument("--c-map")
    proj.add_argument("--f", type=int, help="custom fixed cost in bytes (default: measured 80f18a9 blocking "
                      "board, 28,170 B, with its --boot report and board overlaps)")
    proj.add_argument("--f-source", help="source of the fixed cost")
    proj.add_argument("--boot", help="size.py rust --json of the boot image built with the lever")
    proj.add_argument("--boot-ref", help="the same for the boot image of the reference configuration")
    proj.add_argument("--gate", type=int, default=97304)
    proj.add_argument("--f-drop", action="append", default=[], metavar="row:OWNER|row:PREFIX::*|helper:NAME",
                      help="a part of F's boot image (--boot) that a probe also counts")
    proj.add_argument("--c-in-f", action="append", default=[], metavar="SYMBOL[:BYTES][,...]",
                      help="C of a replaced group whose job F does: out of the unported C (BYTES: that much "
                           "of the function's code only)")
    proj.add_argument("--f-adjust", action="append", default=[], metavar="LABEL=BYTES",
                      help="an adjustment of F that no image measures yet, printed with its label")
    proj.add_argument("--dedupe-boot", action="store_true",
                      help="a function or constant that F's boot image and a probe both link counts in F")
    proj.add_argument("--wrap", choices=("keep", "drop"), default="keep",
                      help="drop: the wrappers' own lines in probe exports count as probe glue, not module code")
    proj.add_argument("--gain", action="append", default=[], metavar="NAME=BYTES",
                      help="also report the margin with BYTES more program space (a storage layout)")
    proj.add_argument("--json")
    proj.set_defaults(func=cmd_project)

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
