"""Runnable negative controls for the target-emu harness and judge.

Every control MUST produce FAIL (non-zero exit from verify.py). If any control
unexpectedly passes, the control suite fails the run.
"""

import re
import shutil
import struct
import subprocess
import sys
from pathlib import Path

from emu import Elf32, TargetEmu
from subjects import SUBJECTS, replace_outputs, tok_x32, write_candidate


def _run_verify(verify_py, args):
    res = subprocess.run(
        [sys.executable, "-I", "-B", str(verify_py), *args],
        text=True,
        capture_output=True,
    )
    return res.returncode, (res.stdout + res.stderr).strip()


def _failure_lines(judge_output):
    return {l.strip() for l in judge_output.splitlines() if l.strip().startswith("verify.py: row ")}


def control_flip_one_output_bit(
    verify_py,
    fixture_py_mod,
    fixture_path,
    candidate_path,
    work_dir,
    label,
    baseline_output="",
):
    """Flip 1 bit in one output token of a candidate; verify.py must report a new FAIL."""
    header, columns, crows = fixture_py_mod.parse(str(candidate_path))
    if not crows:
        raise RuntimeError(f"control {label}: empty candidate")
    subject = header["subject"]
    out_col = {
        "storage.checksum": "checksum",
        "math.sincos": "sin",
        "dsp.gamma": "gamma",
    }[subject]

    mutated = []
    for i, row in enumerate(crows):
        v = fixture_py_mod.split_row(columns, row)
        if i == 0:
            val = v[out_col]
            if isinstance(val, list):
                b = int(val[0], 16) ^ 1
                mut_val = [tok_x32(b)] + val[1:]
            else:
                b = int(val, 16) ^ 1
                mut_val = tok_x32(b)
            mutated.append({out_col: mut_val})
        else:
            mutated.append({out_col: v[out_col]})

    lines = replace_outputs(
        columns, crows, fixture_py_mod.split_row, (out_col,), mutated
    )
    bad_cand = Path(work_dir) / f"ctrl-flip1bit-{label}.vec"
    write_candidate(fixture_path, bad_cand, lines)
    rc, out = _run_verify(
        verify_py, ["--fixture", str(fixture_path), "--candidate", str(bad_cand)]
    )
    new_fails = _failure_lines(out) - _failure_lines(baseline_output)
    ok = (rc != 0) and bool(new_fails)
    return {
        "name": f"flip-one-output-bit ({label})",
        "expected": "FAIL",
        "actual": "FAIL" if rc != 0 else "PASS",
        "ok": ok,
        "new_failure_rows": len(new_fails),
        "exit_code": rc,
        "judge_output": out.splitlines()[0] if out else "",
    }


def control_modified_fixture_refused(verify_py, fixtures_dir, work_dir):
    """Tamper with 1 byte of a copied fixture; verify.py --self-check must FAIL."""
    tampered = Path(work_dir) / "tampered-fixtures"
    if tampered.exists():
        shutil.rmtree(tampered)
    shutil.copytree(fixtures_dir, tampered)
    target_vec = tampered / "storage" / "checksum.vec"
    data = bytearray(target_vec.read_bytes())
    data[-2] ^= 0x01
    target_vec.write_bytes(bytes(data))
    rc, out = _run_verify(
        verify_py, ["--fixtures", str(tampered), "--self-check"]
    )
    return {
        "name": "modified-fixture-refused (verify.py --self-check)",
        "expected": "FAIL",
        "actual": "FAIL" if rc != 0 else "PASS",
        "ok": rc != 0,
        "exit_code": rc,
        "judge_output": out,
    }


def control_swapped_output_columns(
    verify_py,
    fixture_py_mod,
    fixture_path,
    candidate_path,
    work_dir,
    label,
    baseline_output="",
):
    """Swap two output columns/elements in a candidate; verify.py must report new FAILs."""
    header, columns, crows = fixture_py_mod.parse(str(candidate_path))
    subject = header["subject"]
    mutated = []
    if subject == "math.sincos":
        out_cols = ("sin", "cos")
        for row in crows:
            v = fixture_py_mod.split_row(columns, row)
            mutated.append({"sin": v["cos"], "cos": v["sin"]})
    elif subject == "dsp.gamma":
        out_cols = ("gamma",)
        for row in crows:
            v = fixture_py_mod.split_row(columns, row)
            mutated.append({"gamma": [v["gamma"][1], v["gamma"][0]]})
    elif subject == "storage.layout":
        out_cols = ("offset", "size")
        for row in crows:
            v = fixture_py_mod.split_row(columns, row)
            mutated.append({"offset": v["size"], "size": v["offset"]})
    else:
        raise ValueError(f"swapped-columns control unsupported for {subject}")

    lines = replace_outputs(
        columns, crows, fixture_py_mod.split_row, out_cols, mutated
    )
    bad_cand = Path(work_dir) / f"ctrl-swapped-{label}.vec"
    write_candidate(fixture_path, bad_cand, lines)
    rc, out = _run_verify(
        verify_py, ["--fixture", str(fixture_path), "--candidate", str(bad_cand)]
    )
    new_fails = _failure_lines(out) - _failure_lines(baseline_output)
    ok = (rc != 0) and bool(new_fails)
    return {
        "name": f"swapped-output-columns ({label})",
        "expected": "FAIL",
        "actual": "FAIL" if rc != 0 else "PASS",
        "ok": ok,
        "new_failure_rows": len(new_fails),
        "exit_code": rc,
        "judge_output": out.splitlines()[0] if out else "",
    }


def control_wrong_abi_f303(
    verify_py,
    fixture_py_mod,
    fixture_path,
    emu_f303,
    work_dir,
    abi_override,
    baseline_output="",
):
    """Run emu_sincosf on F303 with an intentionally wrong ABI; verify.py must report new FAILs."""
    from subjects import run_math_sincos

    _header, columns, frows = fixture_py_mod.parse(str(fixture_path))
    computed = run_math_sincos(
        emu_f303, columns, frows, fixture_py_mod.split_row, abi_override=abi_override
    )
    lines = replace_outputs(
        columns, frows, fixture_py_mod.split_row, ("sin", "cos"), computed
    )
    bad_cand = Path(work_dir) / f"ctrl-abi-{abi_override}.vec"
    write_candidate(fixture_path, bad_cand, lines)
    rc, out = _run_verify(
        verify_py, ["--fixture", str(fixture_path), "--candidate", str(bad_cand)]
    )
    new_fails = _failure_lines(out) - _failure_lines(baseline_output)
    ok = (rc != 0) and bool(new_fails)
    return {
        "name": f"wrong-abi-convention ({abi_override})",
        "expected": "FAIL",
        "actual": "FAIL" if rc != 0 else "PASS",
        "ok": ok,
        "new_failure_rows": len(new_fails),
        "exit_code": rc,
        "judge_output": out.splitlines()[0] if out else "",
    }


def control_f303_accumulator_on_f072(
    verify_py, fixture_py_mod, fixture_path, emu_f072, work_dir
):
    """Run F303Accumulator on the F072 accumulate fixture; verify.py must FAIL."""
    from subjects import run_dsp_accumulate

    _header, columns, frows = fixture_py_mod.parse(str(fixture_path))
    computed = run_dsp_accumulate(
        emu_f072,
        columns,
        frows,
        fixture_py_mod.split_row,
        target="F072",
        use_f303_on_f072=True,
    )
    lines = replace_outputs(
        columns, frows, fixture_py_mod.split_row, ("acc",), computed
    )
    bad_cand = Path(work_dir) / "ctrl-f303-acc-on-f072.vec"
    write_candidate(fixture_path, bad_cand, lines)
    rc, out = _run_verify(
        verify_py, ["--fixture", str(fixture_path), "--candidate", str(bad_cand)]
    )
    return {
        "name": "f303-accumulator-on-f072-fixture",
        "expected": "FAIL",
        "actual": "FAIL" if rc != 0 else "PASS",
        "ok": rc != 0,
        "exit_code": rc,
        "judge_output": out.splitlines()[0] if out else "",
    }


def control_unwritten_output_rejected(emu, sym, args, label):
    """Declare a 4-byte output buffer the callee never writes; TargetEmu must FAIL."""
    emu.scratch_reset()
    dummy = emu.alloc(4, align=4)
    try:
        emu.call(sym, args=args, result="u32", outputs=[(dummy, 4)])
    except RuntimeError as exc:
        msg = str(exc)
        ok = "unwritten byte(s)" in msg
        return {
            "name": f"unwritten-output-rejected ({label})",
            "expected": "FAIL",
            "actual": "FAIL" if ok else "ERROR",
            "ok": ok,
            "exit_code": 1 if ok else 0,
            "judge_output": msg,
        }
    return {
        "name": f"unwritten-output-rejected ({label})",
        "expected": "FAIL",
        "actual": "PASS",
        "ok": False,
        "exit_code": 0,
        "judge_output": "TargetEmu did not reject unwritten output buffer",
    }


def control_callee_entry_count_rejected(emu, sym, args, result, entries, label):
    """Expect an incorrect named-callee entry count; TargetEmu must FAIL."""
    emu.scratch_reset()
    try:
        emu.call(sym, args=args, result=result, entries=entries)
    except RuntimeError as exc:
        msg = str(exc)
        ok = "callee " in msg and "expected " in msg
        return {
            "name": f"callee-entry-count-rejected ({label})",
            "expected": "FAIL",
            "actual": "FAIL" if ok else "ERROR",
            "ok": ok,
            "exit_code": 1 if ok else 0,
            "judge_output": msg,
        }
    return {
        "name": f"callee-entry-count-rejected ({label})",
        "expected": "FAIL",
        "actual": "PASS",
        "ok": False,
        "exit_code": 0,
        "judge_output": "TargetEmu did not reject wrong callee entry count",
    }


# Code-level ELF instruction mutations tying candidate output directly to
# executed machine code for every subject and target (16/16 pairs, R20 B2/C2).
ELF_CODE_MUTATIONS = {
    ("storage.checksum", "F072"): (
        "checksum_step",
        r"movs\s+r3,\s*#31\b",
        (0x231E,),
        "movs r3,#31->#30",
    ),
    ("storage.checksum", "F303"): (
        "checksum_step",
        r"add\.w\s+r0,\s*r3,\s*r0,\s*ror #31\b",
        (0xEB03, 0x70B0),
        "ror #31->#30",
    ),
    ("storage.layout", "F072"): (
        "emu_layout_entry",
        r"str\s+r3,\s*\[r2,\s*#4\]",
        (0x6051,),
        "str r3->r1 (size)",
    ),
    ("storage.layout", "F303"): (
        "emu_layout_entry",
        r"str\s+r3,\s*\[r2,\s*#4\]",
        (0x6051,),
        "str r3->r1 (size)",
    ),
    ("storage.constants", "F072"): (
        "emu_constant",
        r"movs\s+r3,\s*#101\b",
        (0x2364,),
        "SWEEP_POINTS_MAX 101->100",
    ),
    ("storage.constants", "F303"): (
        "emu_constant",
        r"movw\s+r6,\s*#401\b",
        (0xF240, 0x1690),
        "SWEEP_POINTS_MAX 401->400",
    ),
    ("storage.device", "F072"): (
        "6recall",
        r"movs\s+r0,\s*#255\b",
        (0x2000,),
        "recall Ok->Err",
    ),
    ("storage.device_fields", "F072"): (
        "emu_device_read_config_field",
        r"ldr\s+r0,\s*\[r0,\s*#4\]",
        (0x6800,),
        "ldr [r0,#4]->[r0,#0]",
    ),
    ("dsp.table", "F072"): (
        "emu_dsp_table",
        r"movs\s+r1,\s*#63\b",
        (0x213E,),
        "0.5f->0.125f",
    ),
    ("dsp.table", "F303"): (
        "emu_dsp_table",
        r"vmov\.f32\s+s0,\s*#96\b",
        (0xEEB7, 0x0A00),
        "0.5f->1.0f",
    ),
    ("dsp.accumulate", "F072"): (
        "correlate_f072",
        r"cmp\s+r4,\s*#192\b",
        (0x2CBC,),
        "48->47 frames",
    ),
    ("dsp.accumulate", "F303"): (
        "emu_f303_acc_process",
        r"cmp\s+r3,\s*#48\b",
        (0x2B2F,),
        "48->47 frames",
    ),
    ("dsp.gamma", "F072"): (
        "accumulator5gamma",
        r"ldr\s+r0,\s*\[r1,\s*#8\]",
        (0x68C8,),
        "load ref_c instead of ref_s",
    ),
    ("dsp.gamma", "F303"): (
        "accumulator5gamma",
        r"vmla\.f32\s+s4,\s*s2,\s*s2\b",
        (0xEE01, 0x2A41),
        "vmla->vmls",
    ),
    ("math.sincos", "F072"): (
        "trig7sincosf",
        r"movs\s+r1,\s*#17\b",
        (0x2110,),
        "movs r1,#17->#16",
    ),
    ("math.sincos", "F303"): (
        "trig7sincosf",
        r"vmla\.f32\s+s2,\s*s0,\s*s4\b",
        (0xEE00, 0x1A42),
        "vmla->vmls",
    ),
}


def _patch_elf_instruction(elf_path, arm_bin, sym_substr, insn_re, new_halfwords, out_elf):
    objdump = Path(arm_bin) / "arm-none-eabi-objdump"
    dis = subprocess.check_output([str(objdump), "-d", str(elf_path)], text=True)
    in_func = False
    match_info = None
    pat = re.compile(insn_re)
    insn_line_re = re.compile(r"^\s*([0-9a-f]+):\s+([0-9a-f]{4})(?:\s+([0-9a-f]{4}))?\s+(.+)$")
    for line in dis.splitlines():
        if line.endswith(">:"):
            sym = line.split("<", 1)[1].split(">", 1)[0]
            in_func = sym_substr in sym
            continue
        if not in_func:
            continue
        m = insn_line_re.match(line)
        if m and pat.search(m.group(4)):
            vaddr = int(m.group(1), 16)
            hws = [int(m.group(2), 16)]
            if m.group(3):
                hws.append(int(m.group(3), 16))
            match_info = (vaddr, tuple(hws), m.group(4).strip())
            break
    if match_info is None:
        raise RuntimeError(f"ELF patch target not found: sym~{sym_substr!r}, re={insn_re!r}")
    vaddr, orig_hws, orig_asm = match_info
    if len(orig_hws) != len(new_halfwords):
        raise RuntimeError(f"halfword count mismatch at 0x{vaddr:08x}: {orig_hws} vs {new_halfwords}")
    orig_bytes = struct.pack(f"<{len(orig_hws)}H", *orig_hws)
    new_bytes = struct.pack(f"<{len(new_halfwords)}H", *new_halfwords)
    elf = Elf32(elf_path)
    file_off = None
    for off, seg_vaddr, _paddr, filesz, _memsz in elf.segments:
        if seg_vaddr <= vaddr and vaddr + len(orig_bytes) <= seg_vaddr + filesz:
            file_off = off + (vaddr - seg_vaddr)
            break
    if file_off is None:
        raise RuntimeError(f"vaddr 0x{vaddr:08x} not in any PT_LOAD segment of {elf_path}")
    raw = bytearray(Path(elf_path).read_bytes())
    if bytes(raw[file_off : file_off + len(orig_bytes)]) != orig_bytes:
        raise RuntimeError(f"ELF bytes at 0x{vaddr:08x} did not match disassembly {orig_bytes.hex()}")
    raw[file_off : file_off + len(orig_bytes)] = new_bytes
    out_elf.write_bytes(bytes(raw))
    return vaddr, orig_asm


def control_elf_code_patch(
    verify_py,
    fixture_py_mod,
    fixture_path,
    fixtures_dir,
    elf_path,
    arm_bin,
    subject,
    target,
    work_dir,
    baseline_output="",
):
    """Mutate one target instruction in a copy of the built ELF, re-execute under
    Unicorn via the real subject driver, and require at least one NEW FAIL row."""
    sym_substr, insn_re, new_hws, desc = ELF_CODE_MUTATIONS[(subject, target)]
    tag = f"{subject.replace('.', '-')}-{target}"
    patched_elf = Path(work_dir) / f"ctrl-code-{tag}.elf"
    vaddr, _asm = _patch_elf_instruction(elf_path, arm_bin, sym_substr, insn_re, new_hws, patched_elf)
    patched_emu = TargetEmu(patched_elf, target)
    spec = SUBJECTS[subject]
    _hdr, cols, rows = fixture_py_mod.parse(str(fixture_path))
    computed = spec["driver"](
        patched_emu,
        cols,
        rows,
        fixture_py_mod.split_row,
        target=target,
        fixtures_dir=fixtures_dir,
    )
    cand_lines = replace_outputs(cols, rows, fixture_py_mod.split_row, spec["outputs"], computed)
    mut_cand = Path(work_dir) / f"ctrl-code-{tag}.vec"
    write_candidate(fixture_path, mut_cand, cand_lines)
    rc, out = _run_verify(
        verify_py, ["--fixture", str(fixture_path), "--candidate", str(mut_cand)]
    )
    new_fails = _failure_lines(out) - _failure_lines(baseline_output)
    ok = rc != 0 and bool(new_fails)
    first_new = sorted(new_fails)[0] if new_fails else (out.splitlines()[0] if out else "")
    return {
        "name": f"elf-code-patch ({subject}-{target}: {desc} @0x{vaddr:08x})",
        "expected": "FAIL",
        "actual": "FAIL" if ok else "PASS",
        "ok": ok,
        "exit_code": rc,
        "judge_output": first_new,
    }
