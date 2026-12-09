"""Unicorn ARM Cortex-M0 (F072) and Cortex-M4F (F303) target executor.

Implements explicit per-target AAPCS / AAPCS-VFP marshalling, callee-saved
register canaries, FPSCR=0 enforcement, write-range guarding, and optional
stack-depth and instruction-count instrumentation.
"""

import struct

from unicorn import (
    UC_ARCH_ARM,
    UC_HOOK_CODE,
    UC_HOOK_MEM_WRITE,
    UC_MODE_MCLASS,
    UC_MODE_THUMB,
    UC_PROT_ALL,
    Uc,
    UcError,
)
from unicorn import arm_const as A

PAGE = 0x1000
SCRATCH_BASE = 0x2F000000
SCRATCH_SIZE = 0x00100000
STACK_BASE = 0x2FF00000
STACK_SIZE = 0x00010000
RETURN_ADDR = 0x2FFF0000
INSN_LIMIT = 50_000_000

CORE_ARG_REGS = (
    A.UC_ARM_REG_R0,
    A.UC_ARM_REG_R1,
    A.UC_ARM_REG_R2,
    A.UC_ARM_REG_R3,
)
VFP_ARG_REGS = tuple(getattr(A, f"UC_ARM_REG_S{i}") for i in range(16))
CALLEE_SAVED_CORE = (
    A.UC_ARM_REG_R4,
    A.UC_ARM_REG_R5,
    A.UC_ARM_REG_R6,
    A.UC_ARM_REG_R7,
    A.UC_ARM_REG_R8,
    A.UC_ARM_REG_R9,
    A.UC_ARM_REG_R10,
    A.UC_ARM_REG_R11,
)
CALLEE_SAVED_VFP = tuple(getattr(A, f"UC_ARM_REG_S{i}") for i in range(16, 32))


def _align_down(v):
    return v & ~(PAGE - 1)


def _align_up(v):
    return (v + PAGE - 1) & ~(PAGE - 1)


class Elf32:
    """Minimal little-endian ARM ELF32 loader for PT_LOAD segments and SHT_SYMTAB."""

    def __init__(self, path):
        with open(path, "rb") as fh:
            self.data = fh.read()
        d = self.data
        if d[:4] != b"\x7fELF" or d[4] != 1 or d[5] != 1:
            raise ValueError(f"{path}: not a little-endian ELF32")
        (
            self.e_type,
            self.e_machine,
            _ver,
            self.e_entry,
            self.e_phoff,
            self.e_shoff,
            self.e_flags,
            _ehsize,
            self.e_phentsize,
            self.e_phnum,
            self.e_shentsize,
            self.e_shnum,
            self.e_shstrndx,
        ) = struct.unpack_from("<HHIIIIIHHHHHH", d, 16)
        if self.e_machine != 40:
            raise ValueError(f"{path}: not an ARM ELF")
        self.segments = []
        for i in range(self.e_phnum):
            p_type, p_off, p_vaddr, p_paddr, p_filesz, p_memsz, _fl, _al = (
                struct.unpack_from("<IIIIIIII", d, self.e_phoff + i * self.e_phentsize)
            )
            if p_type == 1:  # PT_LOAD
                self.segments.append((p_off, p_vaddr, p_paddr, p_filesz, p_memsz))
        self.sections = [
            struct.unpack_from("<IIIIIIIIII", d, self.e_shoff + i * self.e_shentsize)
            for i in range(self.e_shnum)
        ]
        self.symbols = {}
        for sec in self.sections:
            sh_type, sh_off, sh_size, sh_link, sh_entsize = (
                sec[1],
                sec[4],
                sec[5],
                sec[6],
                sec[9],
            )
            if sh_type != 2:  # SHT_SYMTAB
                continue
            str_off = self.sections[sh_link][4]
            for off in range(sh_off, sh_off + sh_size, sh_entsize):
                st_name, st_val, st_size, st_info, _other, st_shndx = struct.unpack_from(
                    "<IIIBBH", d, off
                )
                if st_name == 0 or st_shndx == 0:
                    continue
                end = d.index(b"\0", str_off + st_name)
                name = d[str_off + st_name : end].decode("ascii", errors="replace")
                kind = st_info & 0xF
                if kind in (1, 2):  # STT_OBJECT, STT_FUNC
                    self.symbols.setdefault(name, []).append(
                        (st_val, st_size, kind, st_info >> 4, st_shndx)
                    )

    def func_addr(self, name):
        entries = [e for e in self.symbols.get(name, ()) if e[2] == 2]
        if len(entries) != 1:
            raise KeyError(f"function symbol {name!r} missing or ambiguous: {entries}")
        return entries[0][0] & ~1

    def resolve_func(self, spec):
        """Resolve an exact STT_FUNC name or unique substring to (symbol_name, addr)."""
        exact = [e for e in self.symbols.get(spec, ()) if e[2] == 2]
        if len(exact) == 1:
            return spec, exact[0][0] & ~1
        matches = [
            (sym, e[0] & ~1)
            for sym, elist in self.symbols.items()
            if spec in sym
            for e in elist
            if e[2] == 2
        ]
        if len(matches) != 1:
            raise KeyError(f"callee spec {spec!r} matched {len(matches)} function(s): {matches[:4]}")
        return matches[0]


class TargetEmu:
    """One loaded ARM ELF running under Unicorn with strict ABI and memory checks."""

    def __init__(self, elf_path, target, measure_metrics=False, symbol_map=None, is_linked_elf=False):
        if target not in ("F072", "F303"):
            raise ValueError(f"unsupported target: {target}")
        self.target = target
        self.hard_float = target == "F303"
        self.measure_metrics = measure_metrics
        self.symbol_map = dict(symbol_map or {})
        self.is_linked_elf = is_linked_elf
        self.elf = Elf32(elf_path)
        self.uc = Uc(UC_ARCH_ARM, UC_MODE_THUMB | UC_MODE_MCLASS)
        self.uc.ctl_set_cpu_model(
            A.UC_CPU_ARM_CORTEX_M4 if self.hard_float else A.UC_CPU_ARM_CORTEX_M0
        )

        regions = [
            (SCRATCH_BASE, SCRATCH_BASE + SCRATCH_SIZE),
            (STACK_BASE, STACK_BASE + STACK_SIZE),
            (_align_down(RETURN_ADDR), _align_down(RETURN_ADDR) + PAGE),
        ]
        for _off, vaddr, paddr, _fs, memsz in self.elf.segments:
            sz = max(memsz, 1)
            for base in (vaddr, paddr):
                regions.append((_align_down(base), _align_up(base + sz)))
        for lo, hi in self._merge(regions):
            self.uc.mem_map(lo, hi - lo, UC_PROT_ALL)

        for off, vaddr, paddr, filesz, _memsz in self.elf.segments:
            blob = self.elf.data[off : off + filesz]
            self.uc.mem_write(paddr, blob)
            if vaddr != paddr:
                self.uc.mem_write(vaddr, blob)

        self.uc.mem_write(RETURN_ADDR, b"\x00\xbe\x00\xbe")  # bkpt #0 sentinel
        self._scratch_top = SCRATCH_BASE
        self._allowed_writes = []
        self._out_masks = []
        self._bad_writes = []
        self._metrics_log = {}
        self._sp_entry = STACK_BASE + STACK_SIZE - 64
        self._min_stack_write = self._sp_entry
        self._min_sp = self._sp_entry
        self._insn_count = 0
        self._counting = False
        self._call_seq = 0
        self._entry_hooks = {}
        self._entry_hits = {}
        self._verified_callees = {}

        # Persistent write-range guard active on every emulated store.
        self.uc.hook_add(UC_HOOK_MEM_WRITE, self._on_write)
        if self.measure_metrics:
            self.uc.hook_add(UC_HOOK_CODE, self._on_code)

    @staticmethod
    def _merge(regions):
        out = []
        for lo, hi in sorted(regions):
            if out and lo <= out[-1][1]:
                out[-1] = (out[-1][0], max(out[-1][1], hi))
            else:
                out.append((lo, hi))
        return out

    def _on_code(self, uc, _addr, _size, _user):
        if self._counting:
            self._insn_count += 1
            sp = uc.reg_read(A.UC_ARM_REG_SP) & 0xFFFFFFFF
            if STACK_BASE <= sp < self._min_sp:
                self._min_sp = sp

    def _on_write(self, _uc, _access, address, size, _value, _user):
        if STACK_BASE <= address < self._sp_entry and address < self._min_stack_write:
            self._min_stack_write = address
        end = address + size
        for lo, hi, mask in self._out_masks:
            if address < hi and end > lo:
                a = max(address, lo) - lo
                b = min(end, hi) - lo
                mask[a:b] = b"\x01" * (b - a)
        for lo, hi in self._allowed_writes:
            if lo <= address and end <= hi:
                return
        self._bad_writes.append((address, size))

    def _ensure_entry_hook(self, func):
        if func not in self._entry_hooks:
            self._entry_hits[func] = 0

            def _on_entry(_uc, _addr, _size, _user, _f=func):
                self._entry_hits[_f] += 1

            self._entry_hooks[func] = self.uc.hook_add(
                UC_HOOK_CODE, _on_entry, begin=func, end=func
            )

    def _poison_bytes(self, length, salt=0):
        seq = self._call_seq
        seed = (seq * 2654435761 + salt * 40503) & 0xFFFFFFFF
        return bytes(
            ((seed >> ((i & 3) * 8)) ^ ((i * 73 + seq * 13 + 0xA5) & 0xFF)) & 0xFF
            for i in range(length)
        )

    def scratch_reset(self):
        self._scratch_top = SCRATCH_BASE

    def alloc(self, data_or_size, align=8, poison=0xA5):
        size = data_or_size if isinstance(data_or_size, int) else len(data_or_size)
        self._scratch_top = (self._scratch_top + align - 1) & ~(align - 1)
        addr = self._scratch_top
        self._scratch_top += max(size, 1)
        if self._scratch_top > SCRATCH_BASE + SCRATCH_SIZE:
            raise MemoryError("emulator scratch exhausted")
        if isinstance(data_or_size, int):
            self.uc.mem_write(addr, bytes([poison]) * size)
        else:
            self.uc.mem_write(addr, bytes(data_or_size))
        return addr

    def read(self, addr, n):
        return bytes(self.uc.mem_read(addr, n))

    def write(self, addr, data):
        self.uc.mem_write(addr, bytes(data))

    def verified_callees_summary(self):
        return {
            caller: dict(sorted(callees.items()))
            for caller, callees in sorted(self._verified_callees.items())
        }

    def metrics_summary(self):
        out = {}
        for name, m in sorted(self._metrics_log.items()):
            rec = dict(m)
            if rec["calls"] > 0 and rec["total_insns"] is not None:
                rec["mean_insns"] = round(rec["total_insns"] / rec["calls"], 2)
            out[name] = rec
        return out

    def _record_metric(self, name, stack_bytes, write_stack_bytes, sp_stack_bytes, insns):
        cur = self._metrics_log.get(name)
        if cur is None:
            self._metrics_log[name] = {
                "calls": 1,
                "min_stack_bytes": stack_bytes,
                "max_stack_bytes": stack_bytes,
                "max_stack_write_bytes": write_stack_bytes,
                "max_sp_descent_bytes": sp_stack_bytes,
                "min_insns": insns,
                "max_insns": insns,
                "total_insns": insns,
            }
        else:
            cur["calls"] += 1
            if stack_bytes < cur["min_stack_bytes"]:
                cur["min_stack_bytes"] = stack_bytes
            if stack_bytes > cur["max_stack_bytes"]:
                cur["max_stack_bytes"] = stack_bytes
            if write_stack_bytes > cur["max_stack_write_bytes"]:
                cur["max_stack_write_bytes"] = write_stack_bytes
            if sp_stack_bytes is not None and (
                cur["max_sp_descent_bytes"] is None or sp_stack_bytes > cur["max_sp_descent_bytes"]
            ):
                cur["max_sp_descent_bytes"] = sp_stack_bytes
            if insns is not None:
                if insns < cur["min_insns"]:
                    cur["min_insns"] = insns
                if insns > cur["max_insns"]:
                    cur["max_insns"] = insns
                cur["total_insns"] += insns

    def call(
        self,
        name,
        args=(),
        result=None,
        writable=(),
        outputs=(),
        abi_override=None,
        entries=None,
    ):
        """Invoke `name` under the target's explicit ABI.

        args: sequence of (kind, value) where kind is 'u32'/'ptr' or 'f32'
              (IEEE-754 binary32 bit pattern as int).
        result: None, 'u32', 'f32', or 'f32x2' (FloatPair returned by value).
        writable: sequence of (addr, length) read-modify-write / scratch regions
                  permitted for writes besides the stack.
        outputs: sequence of (addr, length) pure output buffers; pre-filled with
                 per-call varying poison and checked that every byte is written.
        abi_override: None (strict target ABI) or a negative-control override:
                      'f303_float_arg_in_r0', 'f303_read_result_from_r0'.
        entries: optional {symbol_or_substr: expected_count} mapping; each named
                 callee is hooked via ranged UC_HOOK_CODE and must be entered
                 exact expected_count times during this call (VERIFICATION.md §6).
        """
        actual_name = self.symbol_map.get(name, name)
        func = self.elf.func_addr(actual_name)
        uc = self.uc
        self._call_seq += 1

        # Poison caller-saved registers with per-call varying patterns so stale
        # values can never mask ABI bugs or skipped returns.
        core_poison = (0xCAFE0000 ^ ((self._call_seq * 0x01010101) & 0xFFFFFFFF)) & 0xFFFFFFFF
        for i, r in enumerate(CORE_ARG_REGS + (A.UC_ARM_REG_R12,)):
            uc.reg_write(r, (core_poison ^ (i * 0x11111111)) & 0xFFFFFFFF)
        if self.hard_float:
            # Finite non-zero poison in [0.25, 0.28125) that varies per call.
            vfp_base = 0x3E800000 | ((self._call_seq * 17) & 0x000FFFFF)
            for i, sr in enumerate(VFP_ARG_REGS):
                uc.reg_write(sr, (vfp_base ^ (i << 12)) & 0x3EFFFFFF)
            uc.reg_write(A.UC_ARM_REG_FPSCR, 0)
            if uc.reg_read(A.UC_ARM_REG_FPSCR) != 0:
                raise RuntimeError(f"{self.target} {name}: failed to clear FPSCR at entry")

        sret_addr = None
        core_vals = []
        vfp_vals = []
        out_ranges = list(outputs)

        if result == "f32x2" and not self.hard_float:
            # Base AAPCS: 8-byte composite returned via hidden pointer in r0.
            sret_addr = self.alloc(8, align=8)
            core_vals.append(sret_addr)
            out_ranges.append((sret_addr, 8))

        # Pre-fill every declared output buffer with per-call varying poison.
        out_masks = []
        for idx, (addr, length) in enumerate(out_ranges):
            uc.mem_write(addr, self._poison_bytes(length, salt=idx + 1))
            out_masks.append((addr, addr + length, bytearray(length)))

        for kind, val in args:
            val &= 0xFFFFFFFF
            if kind in ("u32", "ptr"):
                core_vals.append(val)
            elif kind == "f32":
                if self.hard_float and abi_override != "f303_float_arg_in_r0":
                    vfp_vals.append(val)
                else:
                    core_vals.append(val)
            else:
                raise ValueError(f"unknown arg kind: {kind}")

        if len(vfp_vals) > len(VFP_ARG_REGS):
            raise ValueError("stack-passed VFP arguments not supported")

        for reg, val in zip(CORE_ARG_REGS, core_vals[:4]):
            uc.reg_write(reg, val)
        for reg, val in zip(VFP_ARG_REGS, vfp_vals):
            uc.reg_write(reg, val)

        stack_args = core_vals[4:]
        sp0 = STACK_BASE + STACK_SIZE - 64  # 8-byte aligned
        if stack_args:
            frame = ((len(stack_args) * 4) + 7) & ~7  # preserve 8-byte SP alignment
            sp_entry = sp0 - frame
            uc.mem_write(
                sp_entry,
                struct.pack(f"<{len(stack_args)}I", *stack_args),
            )
        else:
            sp_entry = sp0

        uc.reg_write(A.UC_ARM_REG_SP, sp_entry)
        uc.reg_write(A.UC_ARM_REG_LR, RETURN_ADDR | 1)

        saved_regs = CALLEE_SAVED_CORE + (CALLEE_SAVED_VFP if self.hard_float else ())
        canaries = [(0xC0DE0000 | (i * 0x111)) & 0xFFFFFFFF for i in range(len(saved_regs))]
        for reg, val in zip(saved_regs, canaries):
            uc.reg_write(reg, val)

        allowed = [(STACK_BASE, STACK_BASE + STACK_SIZE)]
        for addr, length in writable:
            allowed.append((addr, addr + length))
        for addr, length in out_ranges:
            allowed.append((addr, addr + length))
        self._allowed_writes = allowed
        self._out_masks = out_masks
        self._bad_writes = []
        self._sp_entry = sp_entry
        self._min_stack_write = sp_entry
        self._min_sp = sp_entry
        self._insn_count = 0
        self._counting = self.measure_metrics
        want_entries = {func: (actual_name, 1, False)}
        if entries:
            for spec, expected in entries.items():
                sym_name, sym_addr = self.elf.resolve_func(spec)
                want_entries[sym_addr] = (sym_name, expected, True)
        for addr in want_entries:
            self._ensure_entry_hook(addr)
            self._entry_hits[addr] = 0

        try:
            uc.emu_start(func | 1, RETURN_ADDR, count=INSN_LIMIT)
        except UcError as exc:
            pc = uc.reg_read(A.UC_ARM_REG_PC)
            raise RuntimeError(
                f"{self.target} {name}: emulation fault {exc} at pc=0x{pc:08x}"
            ) from exc
        finally:
            self._counting = False
            self._out_masks = []

        pc = uc.reg_read(A.UC_ARM_REG_PC)
        if pc != RETURN_ADDR:
            raise RuntimeError(
                f"{self.target} {name}: did not return to sentinel (pc=0x{pc:08x})"
            )
        for addr, (sym_name, expected, is_callee) in want_entries.items():
            hits = self._entry_hits[addr]
            if hits != expected:
                kind = "callee" if is_callee else "entry point"
                raise RuntimeError(
                    f"{self.target} {name}: {kind} {sym_name} @0x{addr:08x} executed {hits} time(s), expected {expected}"
                )
            if is_callee:
                rec = self._verified_callees.setdefault(name, {})
                rec[sym_name] = rec.get(sym_name, 0) + hits
        if uc.reg_read(A.UC_ARM_REG_SP) != sp_entry:
            raise RuntimeError(
                f"{self.target} {name}: SP mismatch (got 0x{uc.reg_read(A.UC_ARM_REG_SP):08x}, want 0x{sp_entry:08x})"
            )
        for reg, val in zip(saved_regs, canaries):
            got = uc.reg_read(reg) & 0xFFFFFFFF
            if got != val:
                raise RuntimeError(
                    f"{self.target} {name}: callee-saved register clobbered (got 0x{got:08x}, want 0x{val:08x})"
                )
        if self.hard_float and (uc.reg_read(A.UC_ARM_REG_FPSCR) & 0x07C00000):
            raise RuntimeError(
                f"{self.target} {name}: FPSCR control bits modified (0x{uc.reg_read(A.UC_ARM_REG_FPSCR):08x})"
            )
        if self._bad_writes:
            bad = ", ".join(f"0x{a:08x}+{n}" for a, n in self._bad_writes[:4])
            raise RuntimeError(f"{self.target} {name}: writes outside allowed ranges: {bad}")
        for lo, hi, mask in out_masks:
            if 0 in mask:
                missing = mask.count(0)
                raise RuntimeError(
                    f"{self.target} {name}: output 0x{lo:08x}+{hi - lo} had {missing} unwritten byte(s)"
                )

        write_stack_bytes = sp_entry - self._min_stack_write
        sp_stack_bytes = (sp_entry - self._min_sp) if self.measure_metrics else None
        stack_bytes = (
            max(write_stack_bytes, sp_stack_bytes)
            if sp_stack_bytes is not None
            else write_stack_bytes
        )
        self._record_metric(
            name,
            stack_bytes,
            write_stack_bytes,
            sp_stack_bytes,
            self._insn_count if self.measure_metrics else None,
        )

        if result is None:
            return None
        if result == "u32":
            return uc.reg_read(A.UC_ARM_REG_R0) & 0xFFFFFFFF
        if result == "f32":
            if self.hard_float and abi_override != "f303_read_result_from_r0":
                return uc.reg_read(A.UC_ARM_REG_S0) & 0xFFFFFFFF
            return uc.reg_read(A.UC_ARM_REG_R0) & 0xFFFFFFFF
        if result == "f32x2":
            if self.hard_float:
                if abi_override == "f303_read_result_from_r0":
                    return (
                        uc.reg_read(A.UC_ARM_REG_R0) & 0xFFFFFFFF,
                        uc.reg_read(A.UC_ARM_REG_R1) & 0xFFFFFFFF,
                    )
                return (
                    uc.reg_read(A.UC_ARM_REG_S0) & 0xFFFFFFFF,
                    uc.reg_read(A.UC_ARM_REG_S1) & 0xFFFFFFFF,
                )
            return struct.unpack("<II", bytes(uc.mem_read(sret_addr, 8)))
        raise ValueError(f"unknown result kind: {result}")
