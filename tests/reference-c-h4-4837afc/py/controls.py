#!/usr/bin/env python3
"""Positive and executable negative controls for the H4 4837afc RF/DMA recovery oracle."""
import json
import os
import shutil
import subprocess
import sys
import tempfile
from pathlib import Path

import verify

ROOT = Path(__file__).resolve().parent.parent
CC = os.environ.get("CC", "cc")
CFLAGS = [
    "-std=c11", "-O2", "-Wall", "-Wextra", "-Werror", "-Wundef",
    "-fsanitize=undefined", "-fno-sanitize-recover=all", "-DNANOVNA_F303",
]


def build_and_run(pin_dir: Path, src_name: str, out_dir: Path, extra_inc: Path | None = None) -> tuple[int, str, str]:
    bin_path = out_dir / Path(src_name).stem
    cmd = [CC, *CFLAGS]
    if extra_inc is not None:
        cmd.append(f"-I{extra_inc}")
    cmd.extend([
        f"-I{ROOT / 'stubs'}",
        f"-I{pin_dir}",
        f"-I{pin_dir / 'NANOVNA_STM32_F303'}",
        str(ROOT / "src" / src_name),
        "-lm", "-o", str(bin_path),
    ])
    subprocess.run(cmd, check=True)
    proc = subprocess.run([str(bin_path)], capture_output=True, text=True)
    return proc.returncode, proc.stdout, proc.stderr


def run_mutant(
    pin_dir: Path,
    work_base: Path,
    name: str,
    c_file: str,
    old_text: str,
    new_text: str,
    oracle_src: str,
    fixture_path: Path,
    expected_case: str,
) -> None:
    mdir = Path(tempfile.mkdtemp(prefix=f"{name}.", dir=work_base))
    try:
        overlay = mdir / "overlay"
        overlay.mkdir()
        orig = (pin_dir / c_file).read_text(encoding="utf-8")
        if old_text not in orig:
            raise AssertionError(f"{name}: target snippet not found in {c_file}")
        (overlay / c_file).write_text(orig.replace(old_text, new_text, 1), encoding="utf-8")
        rc, out, err = build_and_run(pin_dir, oracle_src, mdir, extra_inc=overlay)
        if rc != 0:
            print(f"NEG PASS {name}: mutant aborted at runtime (rc={rc}): {(err.strip() or out.strip())[:120]}")
            return
        cand = json.loads(out)
        fix = verify.load_json(fixture_path)
        errs = verify.compare_docs(fix, cand)
        if not errs:
            raise AssertionError(f"{name}: mutant unexpectedly passed all fixture checks!")
        if not any(expected_case in e for e in errs):
            raise AssertionError(f"{name}: failed, but did not flag {expected_case}: {errs}")
        print(f"NEG PASS {name}: caught {len(errs)} mismatch(es), first={errs[0]}")
    finally:
        shutil.rmtree(mdir, ignore_errors=True)


def main() -> int:
    pin_dir = Path(subprocess.check_output([str(ROOT / "pin-source.sh")], text=True).strip())
    work_base = Path(
        os.environ.get(
            "H4_ORACLE_BUILD_DIR",
            str(Path.home() / ".cache/build/nanovna-rust-port/h4-4837afc-controls"),
        )
    )
    work_base.mkdir(parents=True, exist_ok=True)
    pos_dir = Path(tempfile.mkdtemp(prefix="pos.", dir=work_base))
    try:
        for src, fix_name in [
            ("i2c_v2_oracle.c", "h4-4837afc-i2c-v2.json"),
            ("rf_dma_recovery_oracle.c", "h4-4837afc-rf-dma-recovery.json"),
        ]:
            rc, out, err = build_and_run(pin_dir, src, pos_dir)
            if rc != 0:
                raise AssertionError(f"positive {src} failed rc={rc}: {err}")
            fix_path = ROOT / "fixtures" / fix_name
            errs = verify.compare_docs(verify.load_json(fix_path), json.loads(out))
            if errs:
                raise AssertionError(f"positive {src} mismatch: {errs}")
            print(f"POS PASS {src}: exact match against {fix_name}")

        # Negative M1 (0a0134a): abort on spurious master-mode BERR instead of clearing BERRCF.
        run_mutant(
            pin_dir, work_base, "M1_abort_on_spurious_berr", "i2c_v2.c",
            "    if (status & I2C_ISR_BERR) VNA_I2C->ICR = I2C_ICR_BERRCF;\n"
            "    if (status & (I2C_ISR_NACKF | I2C_ISR_ARLO | I2C_ISR_OVR)) break;",
            "    if (status & (I2C_ISR_NACKF | I2C_ISR_BERR | I2C_ISR_ARLO | I2C_ISR_OVR)) break;",
            "i2c_v2_oracle.c", ROOT / "fixtures/h4-4837afc-i2c-v2.json", "spurious_berr_on_txis_succeeds",
        )
        # Negative M2 (95247c4): mark_imported_sweep clears recovery_grid to IDLE instead of VERIFY_DMA.
        run_mutant(
            pin_dir, work_base, "M2_import_clears_dma_recovery", "main.c",
            "  if (recovery_grid != RECOVERY_IDLE) recovery_grid = RECOVERY_VERIFY_DMA;",
            "  recovery_grid = RECOVERY_IDLE;",
            "rf_dma_recovery_oracle.c", ROOT / "fixtures/h4-4837afc-rf-dma-recovery.json",
            "valid_s2p_import_while_dma_stopped_paused",
        )
        # Negative M3 (0a0134a): omit paused generator replay after RF I2C re-init.
        run_mutant(
            pin_dir, work_base, "M3_skip_paused_generator_replay", "main.c",
            "        if (recovery_grid == RECOVERY_VERIFY_DMA && !(sweep_mode & SWEEP_ENABLE))\n"
            "          si5351_set_power(current_props._power);",
            "        /* mutant: omitted paused generator replay */",
            "rf_dma_recovery_oracle.c", ROOT / "fixtures/h4-4837afc-rf-dma-recovery.json",
            "rf_i2c_paused_generator_freq_and_power_replay",
        )
        # Negative M4 (5e425ac): allow live reacquisition on paused export while recovery is pending.
        run_mutant(
            pin_dir, work_base, "M4_export_reacquires_during_recovery", "main.c",
            "  if (recovery_grid != RECOVERY_IDLE || !reacquire_sweep(0)) return TOUCHSTONE_UNAVAILABLE;",
            "  if (!reacquire_sweep(0)) return TOUCHSTONE_UNAVAILABLE;",
            "rf_dma_recovery_oracle.c", ROOT / "fixtures/h4-4837afc-rf-dma-recovery.json",
            "paused_export_gate_and_power_breaks_sweep",
        )
        # Negative M5 (judge sensitivity): +1 tick drift in candidate JSON must fail verify.py.
        fix_path = ROOT / "fixtures/h4-4837afc-rf-dma-recovery.json"
        mutated = verify.load_json(fix_path)
        mutated["cases"][0]["retry_elapsed_ticks"] += 1
        cand_path = pos_dir / "mutated_cand.json"
        cand_path.write_text(json.dumps(mutated, indent=2) + "\n", encoding="utf-8")
        res = subprocess.run(
            [sys.executable, "-B", str(ROOT / "py/verify.py"), "--fixture", str(fix_path), "--candidate", str(cand_path)],
            capture_output=True, text=True,
        )
        if res.returncode == 0:
            raise AssertionError("M5_judge_scalar_drift unexpectedly passed verify.py")
        print(f"NEG PASS M5_judge_scalar_drift: verify.py rejected rc={res.returncode}: {res.stderr.strip()}")
    finally:
        shutil.rmtree(pos_dir, ignore_errors=True)
    print("All positive (2/2) and negative (5/5) controls passed.")
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
