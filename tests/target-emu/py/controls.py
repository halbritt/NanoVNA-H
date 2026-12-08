"""Runnable negative controls for the target-emu harness and judge.

Every control MUST produce FAIL (non-zero exit from verify.py). If any control
unexpectedly passes, the control suite fails the run.
"""

import shutil
import subprocess
import sys
from pathlib import Path

from subjects import replace_outputs, tok_x32, write_candidate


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
