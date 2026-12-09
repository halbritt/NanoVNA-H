#!/usr/bin/env python3
"""Positive and executable negative controls for the H4 4837afc RF/DMA recovery oracle."""
import copy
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
    pin_dir: Path, work_base: Path, name: str, c_file: str,
    old_text: str, new_text: str, oracle_src: str, fixture_path: Path,
    expected_cases: str | list[str], require_fixture_diff: bool = False,
) -> None:
    expected_list = [expected_cases] if isinstance(expected_cases, str) else expected_cases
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
            if require_fixture_diff:
                raise AssertionError(f"{name}: expected fixture diff (rc=0), but mutant crashed rc={rc}: {err}")
            print(f"NEG PASS {name}: mutant aborted at runtime (rc={rc}): {(err.strip() or out.strip())[:140]}")
            return
        cand_p = mdir / f"{name}.json"
        cand_p.write_text(out, encoding="utf-8")
        res = subprocess.run(
            [sys.executable, "-B", str(ROOT / "py/verify.py"), "--fixture", str(fixture_path), "--candidate", str(cand_p)],
            capture_output=True, text=True,
        )
        if res.returncode == 0:
            raise AssertionError(f"{name}: mutant unexpectedly passed CLI verify.py!")
        errs = [line for line in res.stderr.strip().splitlines() if line]
        for exp in expected_list:
            if not any(exp in e for e in errs):
                raise AssertionError(f"{name}: verify.py failed, but did not flag {exp!r}: {errs}")
        print(f"NEG PASS {name}: CLI verify.py caught {len(errs)} mismatch(es), first={errs[0]}")
    finally:
        shutil.rmtree(mdir, ignore_errors=True)


def run_cli_reject(name: str, args: list[str], expected_substr: str) -> None:
    res = subprocess.run([sys.executable, "-B", str(ROOT / "py/verify.py"), *args], capture_output=True, text=True)
    if res.returncode == 0:
        raise AssertionError(f"{name}: verify.py unexpectedly exited 0!")
    if expected_substr not in res.stderr:
        raise AssertionError(f"{name}: stderr {res.stderr!r} missing expected {expected_substr!r}")
    first_line = res.stderr.strip().splitlines()[0]
    print(f"NEG PASS {name}: verify.py rejected rc={res.returncode}: {first_line}")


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
        i2c_fix = ROOT / "fixtures/h4-4837afc-i2c-v2.json"
        rf_fix = ROOT / "fixtures/h4-4837afc-rf-dma-recovery.json"
        manifest_path = ROOT / "fixtures/MANIFEST.json"

        for src, fix_path in [("i2c_v2_oracle.c", i2c_fix), ("rf_dma_recovery_oracle.c", rf_fix)]:
            rc, out, err = build_and_run(pin_dir, src, pos_dir)
            if rc != 0:
                raise AssertionError(f"positive {src} failed rc={rc}: {err}")
            cand_p = pos_dir / f"pos_{fix_path.name}"
            cand_p.write_text(out, encoding="utf-8")
            subprocess.run(
                [sys.executable, "-B", str(ROOT / "py/verify.py"), "--fixture", str(fix_path), "--candidate", str(cand_p)],
                check=True,
            )
            print(f"POS PASS {src}: CLI verify.py exact match against {fix_path.name}")

        # --- C-source overlay negative controls (M1-M4, M13) ---
        run_mutant(
            pin_dir, work_base, "M1_abort_on_spurious_berr", "i2c_v2.c",
            "    if (status & I2C_ISR_BERR) VNA_I2C->ICR = I2C_ICR_BERRCF;\n"
            "    if (status & (I2C_ISR_NACKF | I2C_ISR_ARLO | I2C_ISR_OVR)) break;",
            "    if (status & (I2C_ISR_NACKF | I2C_ISR_BERR | I2C_ISR_ARLO | I2C_ISR_OVR)) break;",
            "i2c_v2_oracle.c", i2c_fix, "spurious_berr_on_txis_succeeds",
        )
        run_mutant(
            pin_dir, work_base, "M2_import_clears_dma_recovery", "main.c",
            "  if (recovery_grid != RECOVERY_IDLE) recovery_grid = RECOVERY_VERIFY_DMA;",
            "  recovery_grid = RECOVERY_IDLE;",
            "rf_dma_recovery_oracle.c", rf_fix, "valid_s2p_import_while_dma_stopped_paused",
        )
        run_mutant(
            pin_dir, work_base, "M3_skip_paused_generator_replay", "main.c",
            "        if (recovery_grid == RECOVERY_VERIFY_DMA && !(sweep_mode & SWEEP_ENABLE))\n"
            "          si5351_set_power(current_props._power);",
            "        /* mutant: omitted paused generator replay */",
            "rf_dma_recovery_oracle.c", rf_fix, "rf_i2c_paused_generator_freq_and_power_replay",
        )
        run_mutant(
            pin_dir, work_base, "M4_export_reacquires_during_recovery", "main.c",
            "  if (recovery_grid != RECOVERY_IDLE || !reacquire_sweep(0)) return TOUCHSTONE_UNAVAILABLE;",
            "  if (!reacquire_sweep(0)) return TOUCHSTONE_UNAVAILABLE;",
            "rf_dma_recovery_oracle.c", rf_fix, "paused_export_gate_and_power_breaks_sweep",
        )
        run_mutant(
            pin_dir, work_base, "M13_repeated_start_wrong_addr", "i2c_v2.c",
            "  VNA_I2C->CR2 = request | (rn << I2C_CR2_NBYTES_SHIFT) | I2C_CR2_RD_WRN | I2C_CR2_AUTOEND;",
            "  VNA_I2C->CR2 = (((addr ^ 1u) << I2C_CR2_SADD_7BIT_SHIFT) | I2C_CR2_START) | (rn << I2C_CR2_NBYTES_SHIFT) | I2C_CR2_RD_WRN | I2C_CR2_AUTOEND;",
            "i2c_v2_oracle.c", i2c_fix, "rx_repeated_start",
        )
        run_mutant(
            pin_dir, work_base, "M16_discard_rx_byte_on_stopf_timeout", "i2c_v2.c",
            "  do {\n"
            "    if (!i2c_wait(I2C_ISR_RXNE, I2C_ISR_RXNE, start)) return false;\n"
            "    *r++ = VNA_I2C->RXDR;\n"
            "  } while (--rn);\n"
            "  return i2c_wait(I2C_ISR_STOPF, I2C_ISR_STOPF, start);",
            "  uint8_t staged[255]; size_t n = 0;\n"
            "  do {\n"
            "    if (!i2c_wait(I2C_ISR_RXNE, I2C_ISR_RXNE, start)) return false;\n"
            "    staged[n++] = (uint8_t)VNA_I2C->RXDR;\n"
            "  } while (--rn);\n"
            "  if (!i2c_wait(I2C_ISR_STOPF, I2C_ISR_STOPF, start)) return false;\n"
            "  for (size_t i = 0; i < n; ++i) r[i] = staged[i];\n"
            "  return true;",
            "i2c_v2_oracle.c", i2c_fix,
            [
                "case timeout_stopf_20ms.rx_bytes",
                "case timeout_stopf_20ms.rx_buf_after",
                "case timeout_stopf_20ms_rx_zero.rx_bytes",
                "case timeout_stopf_20ms_rx_zero.rx_buf_after",
                "case timeout_rxne_20ms_partial_prefix.rx_bytes",
                "case timeout_rxne_20ms_partial_prefix.rx_buf_after",
            ],
            require_fixture_diff=True,
        )
        run_mutant(
            pin_dir, work_base, "M17_zero_rx_buf_on_timeout", "i2c_v2.c",
            "  if (!i2c_begin(start)) return false;",
            "  for (size_t i = 0; i < rn; ++i) r[i] = 0;\n"
            "  if (!i2c_begin(start)) return false;",
            "i2c_v2_oracle.c", i2c_fix,
            [
                "case timeout_busy_20ms.rx_buf_after",
                "case timeout_rxne_20ms.rx_buf_after",
                "case timeout_rxne_20ms_partial_prefix.rx_buf_after",
                "case nack_on_tc_before_repeated_start.rx_buf_after",
            ],
            require_fixture_diff=True,
        )

        # --- CLI judge negative controls (M5-M9, M14-M15, M18-M19) ---
        rf_doc = verify.load_doc(rf_fix)
        i2c_doc = verify.load_doc(i2c_fix)

        def write_cand(fname: str, obj: object) -> Path:
            p = pos_dir / fname
            p.write_text(json.dumps(obj, indent=2) + "\n", encoding="utf-8")
            return p

        m5 = copy.deepcopy(rf_doc)
        m5["cases"][0]["retry_elapsed_ticks"] += 1
        run_cli_reject("M5_judge_scalar_drift", ["--fixture", str(rf_fix), "--candidate", str(write_cand("m5.json", m5))], "retry_elapsed_ticks")

        m6 = copy.deepcopy(i2c_doc)
        m6["cases"][0]["ok"] = 1
        run_cli_reject("M6_judge_bool_to_int", ["--fixture", str(i2c_fix), "--candidate", str(write_cand("m6.json", m6))], "type mismatch")

        m7 = copy.deepcopy(i2c_doc)
        m7["cases"][0]["polls"] = 1.0
        run_cli_reject("M7_judge_int_to_float", ["--fixture", str(i2c_fix), "--candidate", str(write_cand("m7.json", m7))], "type mismatch")

        m8_text = i2c_fix.read_text(encoding="utf-8").replace('"ok": true,', '"ok": false,\n      "ok": true,', 1)
        m8_p = pos_dir / "m8.json"
        m8_p.write_text(m8_text, encoding="utf-8")
        run_cli_reject("M8_judge_duplicate_key", ["--fixture", str(i2c_fix), "--candidate", str(m8_p)], "duplicate JSON key")

        m9 = copy.deepcopy(i2c_doc)
        del m9["cases"][0]["elapsed_ticks"]
        run_cli_reject("M9_judge_missing_field", ["--fixture", str(i2c_fix), "--candidate", str(write_cand("m9.json", m9))], "missing key")

        m14 = copy.deepcopy(i2c_doc)
        rx_rep = next(c for c in m14["cases"] if c["id"] == "rx_repeated_start")
        rx_rep["start_events"][1]["addr_7bit"] = "0x19"
        run_cli_reject("M14_judge_repeated_start_addr_drift", ["--fixture", str(i2c_fix), "--candidate", str(write_cand("m14.json", m14))], "addr_7bit")

        m15 = copy.deepcopy(i2c_doc)
        nack_c = next(c for c in m15["cases"] if c["id"] == "late_final_byte_nack_stopf")
        nack_c["recovery_retry"]["ok"] = False
        run_cli_reject("M15_judge_recovery_retry_fail", ["--fixture", str(i2c_fix), "--candidate", str(write_cand("m15.json", m15))], "recovery_retry.ok")

        m18 = copy.deepcopy(i2c_doc)
        stopf_c = next(c for c in m18["cases"] if c["id"] == "timeout_stopf_20ms")
        stopf_c["rx_bytes"] = []
        stopf_c["rx_buf_after"] = ["0xaa"]
        run_cli_reject("M18_judge_stopf_discarded_rx_byte", ["--fixture", str(i2c_fix), "--candidate", str(write_cand("m18.json", m18))], "timeout_stopf_20ms.rx_bytes")

        m19 = copy.deepcopy(i2c_doc)
        stopf_z = next(c for c in m19["cases"] if c["id"] == "timeout_stopf_20ms_rx_zero")
        stopf_z["rx_bytes"] = []
        stopf_z["rx_buf_after"] = ["0xaa"]
        run_cli_reject("M19_judge_stopf_zero_vs_untouched", ["--fixture", str(i2c_fix), "--candidate", str(write_cand("m19.json", m19))], "timeout_stopf_20ms_rx_zero.rx_bytes")

        # --- CLI manifest negative controls (M10-M12) ---
        man = verify.load_json_strict(manifest_path)

        m10 = copy.deepcopy(man)
        m10["target"] = "NANOVNA_F072"
        run_cli_reject("M10_manifest_wrong_target", ["--manifest", str(write_cand("m10.json", m10)), "--root", str(ROOT)], "manifest.target")

        m11 = copy.deepcopy(man)
        m11["c_tree"] = "0" * 40
        m11["c_listing_sha256"] = "0" * 64
        run_cli_reject("M11_manifest_false_tree_listing", ["--manifest", str(write_cand("m11.json", m11)), "--root", str(ROOT)], "manifest.c_tree")

        m12 = copy.deepcopy(man)
        m12["files"] = {}
        run_cli_reject("M12_manifest_empty_files", ["--manifest", str(write_cand("m12.json", m12)), "--root", str(ROOT)], "missing required entry")
    finally:
        shutil.rmtree(pos_dir, ignore_errors=True)
    print("All positive (2/2) and negative (19/19) controls passed.")
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
