"""Execute functions from the linked NanoVNA ARM production images under Unicorn.

The images are the unmodified production ELF files built from the C baseline
(see tests/reference-c/run.sh).  Functions are called directly: arguments go in
the registers of the target's procedure call standard, globals are read and
written at their ELF symbol addresses, and the call returns to a sentinel
address.  Nothing in the image is patched.

F072 (H):  Cortex-M0, ARMv6-M, AAPCS base (soft float: float arguments and
           results travel as bit patterns in core registers).
F303 (H4): Cortex-M4F, ARMv7E-M with FPv4-SP, AAPCS-VFP (hard float: float
           arguments in s0-s15, float result in s0).  FPSCR is 0, as left by
           the ChibiOS start-up code (crt0_v7m.s: "FPU FPSCR initially cleared").
"""

import struct

from unicorn import Uc, UcError, UC_ARCH_ARM, UC_MODE_THUMB, UC_MODE_MCLASS, UC_PROT_ALL
from unicorn import UC_HOOK_CODE, UC_HOOK_MEM_WRITE
from unicorn import arm_const as A

PAGE = 0x1000

# Address map for the harness itself (inside the Cortex-M SRAM region, above the
# device's real SRAM, so it cannot alias any variable of the image).
SCRATCH_BASE = 0x2F000000
SCRATCH_SIZE = 0x00100000
STACK_BASE = 0x2FF00000
STACK_SIZE = 0x00010000
RETURN_ADDR = 0x2FFF0000       # sentinel return address (holds a BKPT)
INSN_LIMIT = 50_000_000


def _align_down(v):
    return v & ~(PAGE - 1)


def _align_up(v):
    return (v + PAGE - 1) & ~(PAGE - 1)


class Elf32:
    """Just enough ELF32 little-endian parsing for loading and symbols."""

    def __init__(self, path):
        with open(path, "rb") as fh:
            self.data = fh.read()
        d = self.data
        if d[:4] != b"\x7fELF" or d[4] != 1 or d[5] != 1:
            raise ValueError(f"{path}: not a little-endian ELF32 file")
        (self.e_type, self.e_machine, _ver, self.e_entry, self.e_phoff, self.e_shoff,
         self.e_flags, _ehsize, self.e_phentsize, self.e_phnum, self.e_shentsize,
         self.e_shnum, self.e_shstrndx) = struct.unpack_from("<HHIIIIIHHHHHH", d, 16)
        if self.e_machine != 40:
            raise ValueError(f"{path}: not an ARM ELF file")
        self.segments = []
        for i in range(self.e_phnum):
            p_type, p_offset, p_vaddr, p_paddr, p_filesz, p_memsz, p_flags, _p_align = \
                struct.unpack_from("<IIIIIIII", d, self.e_phoff + i * self.e_phentsize)
            if p_type == 1:  # PT_LOAD
                self.segments.append((p_offset, p_vaddr, p_paddr, p_filesz, p_memsz))
        self.sections = []
        for i in range(self.e_shnum):
            self.sections.append(struct.unpack_from("<IIIIIIIIII", d, self.e_shoff + i * self.e_shentsize))
        self.symbols = {}
        for sec in self.sections:
            sh_type, sh_offset, sh_size, sh_link, sh_entsize = sec[1], sec[4], sec[5], sec[6], sec[9]
            if sh_type != 2:  # SHT_SYMTAB
                continue
            strtab = self.sections[sh_link]
            str_off = strtab[4]
            for off in range(sh_offset, sh_offset + sh_size, sh_entsize):
                st_name, st_value, st_size, st_info, _st_other, st_shndx = struct.unpack_from("<IIIBBH", d, off)
                if st_name == 0 or st_shndx == 0:
                    continue
                end = d.index(b"\0", str_off + st_name)
                name = d[str_off + st_name:end].decode("ascii")
                kind = st_info & 0xF   # 1 OBJECT, 2 FUNC
                if kind not in (1, 2):
                    continue
                self.symbols.setdefault(name, []).append((st_value, st_size, kind, st_info >> 4, st_shndx))

    def symbol(self, name, kind=None):
        entries = self.symbols.get(name)
        if not entries:
            raise KeyError(f"symbol {name!r} not found")
        if kind is not None:
            entries = [e for e in entries if e[2] == kind]
        if len(entries) != 1:
            raise KeyError(f"symbol {name!r} is ambiguous or missing: {entries}")
        return entries[0]

    def symbol_bytes(self, name):
        """Initial contents of a data symbol (relocatable object or image)."""
        value, size, _kind, _bind, shndx = self.symbol(name, kind=1)
        if self.e_type == 1:  # ET_REL: value is the offset in its section
            sec = self.sections[shndx]
            if sec[1] == 8:   # SHT_NOBITS
                return bytes(size)
            return self.data[sec[4] + value:sec[4] + value + size]
        for off, vaddr, paddr, filesz, _memsz in self.segments:
            if vaddr <= value < vaddr + filesz:
                return self.data[off + value - vaddr:off + value - vaddr + size]
        raise KeyError(f"{name}: no file contents")


CALLEE_SAVED = [A.UC_ARM_REG_R4, A.UC_ARM_REG_R5, A.UC_ARM_REG_R6, A.UC_ARM_REG_R7,
                A.UC_ARM_REG_R8, A.UC_ARM_REG_R9, A.UC_ARM_REG_R10, A.UC_ARM_REG_R11]
CALLEE_SAVED_VFP = [getattr(A, f"UC_ARM_REG_S{i}") for i in range(16, 32)]


class ArmImage:
    """One production image loaded into a fresh Unicorn instance."""

    def __init__(self, elf_path, target):
        if target not in ("F072", "F303"):
            raise ValueError(target)
        self.target = target
        self.hard_float = target == "F303"
        self.elf = Elf32(elf_path)
        self.uc = Uc(UC_ARCH_ARM, UC_MODE_THUMB | UC_MODE_MCLASS)
        self.uc.ctl_set_cpu_model(A.UC_CPU_ARM_CORTEX_M4 if self.hard_float else A.UC_CPU_ARM_CORTEX_M0)
        regions = []
        for _off, vaddr, paddr, _fs, memsz in self.elf.segments:
            for base in (vaddr, paddr):
                regions.append((_align_down(base), _align_up(base + max(memsz, 1))))
        regions += [(SCRATCH_BASE, SCRATCH_BASE + SCRATCH_SIZE), (STACK_BASE, STACK_BASE + STACK_SIZE),
                    (_align_down(RETURN_ADDR), _align_down(RETURN_ADDR) + PAGE)]
        for lo, hi in self._merge(regions):
            self.uc.mem_map(lo, hi - lo, UC_PROT_ALL)
        for off, vaddr, paddr, filesz, _memsz in self.elf.segments:
            blob = self.elf.data[off:off + filesz]
            # Load address (flash image) and run address (RAM copy of .data):
            # equivalent to the start-up code's .data copy and .bss clear.
            self.uc.mem_write(paddr, blob)
            if vaddr != paddr:
                self.uc.mem_write(vaddr, blob)
        self.uc.mem_write(RETURN_ADDR, b"\x00\xbe\x00\xbe")  # bkpt #0 (never executed)
        if self.hard_float:
            # CPACR: full access to CP10/CP11, as crt0_v7m.s CRT0_CPACR_INIT (0x00F00000).
            # The Cortex-M4 model starts with the FPU usable; FPSCR is set to the
            # firmware's value explicitly (crt0_v7m.s: "FPU FPSCR initially cleared").
            self.uc.reg_write(A.UC_ARM_REG_FPSCR, 0)
            if self.uc.reg_read(A.UC_ARM_REG_FPSCR) & 0x07C00000:
                raise RuntimeError("FPSCR rounding/flush/default-NaN bits are not clear")
        self._scratch_top = SCRATCH_BASE
        self._poison_count = 0

    @staticmethod
    def _merge(regions):
        out = []
        for lo, hi in sorted(regions):
            if out and lo <= out[-1][1]:
                out[-1] = (out[-1][0], max(out[-1][1], hi))
            else:
                out.append((lo, hi))
        return out

    # -- memory ---------------------------------------------------------
    def addr(self, name):
        return self.elf.symbol(name)[0]

    def sym_size(self, name):
        return self.elf.symbol(name)[1]

    def read(self, addr, n):
        return bytes(self.uc.mem_read(addr, n))

    def write(self, addr, data):
        self.uc.mem_write(addr, bytes(data))

    def scratch_reset(self):
        self._scratch_top = SCRATCH_BASE

    def alloc(self, data_or_size, align=8):
        size = data_or_size if isinstance(data_or_size, int) else len(data_or_size)
        self._scratch_top = (self._scratch_top + align - 1) & ~(align - 1)
        addr = self._scratch_top
        self._scratch_top += size
        if self._scratch_top > SCRATCH_BASE + SCRATCH_SIZE:
            raise MemoryError("scratch exhausted")
        if not isinstance(data_or_size, int):
            self.write(addr, data_or_size)
        else:
            self.write(addr, b"\0" * size)
        return addr

    def poison(self, n):
        """Fill pattern for an output buffer: different bytes on every call
        (a counter through the SplitMix64 finalizer), so an output the
        function leaves unwritten cannot repeat an earlier call's value."""
        self._poison_count += 1
        out = bytearray()
        z = (self._poison_count * 0x9E3779B97F4A7C15) & 0xFFFFFFFFFFFFFFFF
        while len(out) < n:
            z = (z + 0x9E3779B97F4A7C15) & 0xFFFFFFFFFFFFFFFF
            x = ((z ^ (z >> 30)) * 0xBF58476D1CE4E5B9) & 0xFFFFFFFFFFFFFFFF
            x = ((x ^ (x >> 27)) * 0x94D049BB133111EB) & 0xFFFFFFFFFFFFFFFF
            out += (x ^ (x >> 31)).to_bytes(8, "little")
        return bytes(out[:n])

    # -- calls ----------------------------------------------------------
    def call(self, name, iargs=(), fargs=(), result=None, writable=None, must_write=(), entries=None):
        """Call a function.

        iargs: integer/pointer arguments (core registers, in order).
        fargs: float arguments, given as IEEE-754 binary32 bit patterns.  Soft
               float: they follow iargs in core registers.  Hard float: s0...
        result: None, 'u32' (r0) or 'f32' (r0 soft / s0 hard, as bit pattern).
        writable: optional list of (address, length) ranges the call may write
               besides its own stack; any other store raises.
        must_write: (address, length) ranges every byte of which the call
               must store to (its outputs); fill them with poison() first.
        entries: optional {symbol: count}: each function must be entered
               exactly that many times during the call.
        Mixed argument orders are not needed by the functions under test.

        Harness checks on every call: the instruction at the function's entry
        point executes exactly once (a code hook); the function returns to
        the sentinel with SP restored, within INSN_LIMIT instructions, and
        leaves the AAPCS callee-saved registers (r4-r11, and s16-s31 on F303)
        unchanged; it stores only inside `writable` and the stack, and to
        every byte of `must_write`.
        """
        func = self.elf.symbol(name, kind=2)[0] & ~1
        regs = [A.UC_ARM_REG_R0, A.UC_ARM_REG_R1, A.UC_ARM_REG_R2, A.UC_ARM_REG_R3]
        core = list(iargs) + ([] if self.hard_float else list(fargs))
        if len(core) > 4:
            raise ValueError("stack-passed arguments are not supported")
        for reg, val in zip(regs, core):
            self.uc.reg_write(reg, val & 0xFFFFFFFF)
        if self.hard_float:
            for i, bits in enumerate(fargs):
                self.uc.reg_write(getattr(A, f"UC_ARM_REG_S{i}"), bits & 0xFFFFFFFF)
        sp0 = STACK_BASE + STACK_SIZE - 64
        self.uc.reg_write(A.UC_ARM_REG_SP, sp0)
        self.uc.reg_write(A.UC_ARM_REG_LR, RETURN_ADDR | 1)
        saved = CALLEE_SAVED + (CALLEE_SAVED_VFP if self.hard_float else [])
        canaries = [(0xC0DE0000 | (i * 0x111)) & 0xFFFFFFFF for i in range(len(saved))]
        for reg, val in zip(saved, canaries):
            self.uc.reg_write(reg, val)
        hooks = []
        bad_writes = []
        must = [(lo, n) for lo, n in must_write]
        written = set()
        allowed = None if writable is None else list(writable) + [(STACK_BASE, STACK_SIZE)] + must

        def on_write(_uc, _access, address, size, _value, _user):
            if allowed is not None and not any(lo <= address and address + size <= lo + n for lo, n in allowed):
                bad_writes.append((address, size))
            for lo, n in must:
                if address < lo + n and lo < address + size:
                    written.update(range(max(lo, address), min(lo + n, address + size)))
        if allowed is not None or must:
            hooks.append(self.uc.hook_add(UC_HOOK_MEM_WRITE, on_write))
        want = {name: 1}
        want.update(entries or {})
        counts = {sym: 0 for sym in want}

        def on_entry(_uc, _address, _size, sym):
            counts[sym] += 1
        for sym in want:
            entry = self.elf.symbol(sym, kind=2)[0] & ~1
            hooks.append(self.uc.hook_add(UC_HOOK_CODE, on_entry, user_data=sym, begin=entry, end=entry))
        try:
            self.uc.emu_start(func | 1, RETURN_ADDR, count=INSN_LIMIT)
        except UcError as exc:
            pc = self.uc.reg_read(A.UC_ARM_REG_PC)
            raise RuntimeError(f"{self.target} {name}: emulation error {exc} at pc=0x{pc:08x}") from exc
        finally:
            for h in hooks:
                self.uc.hook_del(h)
        for sym, n in want.items():
            if counts[sym] != n:
                raise RuntimeError(f"{self.target} {name}: entry of {sym} executed {counts[sym]} times, expected {n}")
        pc = self.uc.reg_read(A.UC_ARM_REG_PC)
        if pc != RETURN_ADDR:
            raise RuntimeError(f"{self.target} {name}: did not return (pc=0x{pc:08x})")
        if self.uc.reg_read(A.UC_ARM_REG_SP) != sp0:
            raise RuntimeError(f"{self.target} {name}: stack pointer not restored")
        for reg, val in zip(saved, canaries):
            if self.uc.reg_read(reg) & 0xFFFFFFFF != val:
                raise RuntimeError(f"{self.target} {name}: callee-saved register clobbered")
        if bad_writes:
            raise RuntimeError(f"{self.target} {name}: writes outside the allowed ranges: "
                               + ", ".join(f"0x{a:08x}+{n}" for a, n in bad_writes[:4]))
        missing = sum(n for _lo, n in must) - len(written)
        if missing:
            raise RuntimeError(f"{self.target} {name}: {missing} output bytes were not written")
        if result is None:
            return None
        if result == "u32":
            return self.uc.reg_read(A.UC_ARM_REG_R0) & 0xFFFFFFFF
        if result == "f32":
            reg = A.UC_ARM_REG_S0 if self.hard_float else A.UC_ARM_REG_R0
            return self.uc.reg_read(reg) & 0xFFFFFFFF
        raise ValueError(result)
