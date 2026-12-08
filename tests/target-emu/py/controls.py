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


def control_flip_one_output_bit(
    verify_py, fixture_py_mod, fixture_path, candidate_path, work_dir, label
):
    """Flip 1 bit in one output token of a passing candidate; verify.py must FAIL."""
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
    return {
        "name": f"flip-one-output-bit ({label})",
        "expected": "FAIL",
        "actual": "FAIL" if rc != 0 else "PASS",
        "ok": rc != 0,
        "exit_code": rc,
        "judge_output": out,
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
