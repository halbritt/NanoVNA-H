"""Main CLI driver for tests/target-emu/run."""

import argparse
import hashlib
import importlib.util
import json
import os
import shutil
import subprocess
import sys
from pathlib import Path

import unicorn

HERE = Path(__file__).resolve().parent
sys.path.insert(0, str(HERE))

import build as bld  # noqa: E402
import controls as ctrls  # noqa: E402
from emu import TargetEmu  # noqa: E402
from subjects import (
    SUBJECTS,
    replace_outputs,
    validate_candidate_strict,
    write_candidate,
)  # noqa: E402

DEFAULT_FIXTURES_REV = "fa85aba"
DEFAULT_STORAGE_REV = "fa85aba"
DEFAULT_MATH_REV = "fa85aba"


def _load_fixture_mod(fixture_py):
    spec = importlib.util.spec_from_file_location("t02_fixture", str(fixture_py))
    mod = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(mod)
    return mod


def _run_verify(verify_py, args):
    res = subprocess.run(
        [sys.executable, "-I", "-B", str(verify_py), *args],
        text=True,
        capture_output=True,
    )
    return res.returncode, (res.stdout + res.stderr).strip()


def _tool_versions(arm_bin):
    gcc = Path(arm_bin) / "arm-none-eabi-gcc"
    gcc_ver = bld.run_cmd([str(gcc), "--version"]).splitlines()[0].strip()
    return {
        "python": sys.version.split()[0],
        "unicorn": unicorn.__version__,
        "arm_gcc": gcc_ver,
    }


def _harness_hashes(harness_root):
    files = sorted(
        p
        for p in harness_root.rglob("*")
        if p.is_file() and "__pycache__" not in p.parts
    )
    per_file = {
        str(p.relative_to(harness_root)): hashlib.sha256(p.read_bytes()).hexdigest()
        for p in files
    }
    combined = hashlib.sha256(
        "".join(f"{k}:{v}\n" for k, v in per_file.items()).encode("utf-8")
    ).hexdigest()
    return {"combined": combined, "files": per_file}


def parse_args(argv):
    ap = argparse.ArgumentParser(
        prog="tests/target-emu/run",
        description="Run target-built production Rust under Unicorn and judge against T02 fixtures.",
    )
    ap.add_argument("--rust-rev", default=None, help="Git commit for all Rust subjects")
    ap.add_argument(
        "--storage-rev",
        default=None,
        help=f"Git commit for storage subjects (default: --rust-rev or {DEFAULT_STORAGE_REV})",
    )
    ap.add_argument(
        "--math-rev",
        default=None,
        help=f"Git commit for math/DSP subjects (default: --rust-rev or {DEFAULT_MATH_REV})",
    )
    ap.add_argument(
        "--fixtures-rev",
        default=DEFAULT_FIXTURES_REV,
        help=f"Git commit providing rust/fixtures and verify.py (default: {DEFAULT_FIXTURES_REV})",
    )
    ap.add_argument(
        "--subject",
        action="append",
        dest="subjects",
        help="Subject to run (repeatable; default: all implemented subjects)",
    )
    ap.add_argument(
        "--target",
        action="append",
        dest="targets",
        choices=["F072", "F303"],
        help="Target to run (repeatable; default: F072 and F303)",
    )
    ap.add_argument("--out", default=None, help="Output directory (must not be under /tmp)")
    ap.add_argument("--clean", action="store_true", help="Remove output/build dir before running")
    ap.add_argument("--controls", action="store_true", help="Run negative controls")
    ap.add_argument("--no-controls", action="store_true", help="Skip negative controls")
    ap.add_argument("--metrics", action="store_true", help="Measure per-call stack depth and insn count")
    ap.add_argument(
        "--linked-elf",
        default=None,
        help=(
            "Run C-ABI emu_* exports inside a pre-linked target ELF (requires single --target; "
            "Rust-ABI symbols do not match on F072; do not cite until a real firmware image runs)"
        ),
    )
    ap.add_argument(
        "--symbol-map",
        default=None,
        help="Optional JSON mapping shim entry names to linked-image ELF symbol names (for --linked-elf)",
    )
    ap.add_argument(
        "--check-repro",
        action="store_true",
        help="Run twice from two separate clean build dirs and assert identical candidates & verdicts",
    )
    return ap.parse_args(argv)


def _execute_once(args, repo, arm_bin, out_dir):
    if str(out_dir).startswith("/tmp/"):
        raise SystemExit(f"refusing build/output directory under /tmp: {out_dir}")
    if args.clean and out_dir.exists():
        shutil.rmtree(out_dir)
    out_dir.mkdir(parents=True, exist_ok=True)

    targets = args.targets or ["F072", "F303"]
    subjects = args.subjects or list(SUBJECTS.keys())
    for s in subjects:
        if s not in SUBJECTS:
            raise SystemExit(f"unknown subject: {s!r} (valid: {', '.join(SUBJECTS)})")

    group_revs = {
        "storage": args.storage_rev or args.rust_rev or DEFAULT_STORAGE_REV,
        "math-dsp": args.math_rev or args.rust_rev or DEFAULT_MATH_REV,
    }

    # 1. Extract fixtures + judge unchanged and run verify.py --self-check FIRST.
    fx_bundle = bld.extract_fixtures_and_judge(
        repo, args.fixtures_rev, out_dir / "fixtures-checkout"
    )
    sc_rc, sc_out = _run_verify(
        fx_bundle["verify_py"],
        ["--fixtures", str(fx_bundle["fixtures_dir"]), "--self-check"],
    )
    print(f"[self-check] rc={sc_rc}: {sc_out}")
    if sc_rc != 0:
        raise SystemExit("fixture self-check FAILED; refusing to proceed")

    fixture_mod = _load_fixture_mod(fx_bundle["fixture_py"])
    shim_src = HERE.parent / "shim"
    tools = _tool_versions(arm_bin)

    # 2. Build needed (group, target) shims OR load pre-linked image (--linked-elf).
    needed_builds = sorted(
        {(SUBJECTS[s]["group"], t) for s in subjects for t in targets if t in SUBJECTS[s]["fixtures"]}
    )
    builds = {}
    emus = {}
    symbol_map = {}
    if args.symbol_map:
        symbol_map = json.loads(Path(args.symbol_map).read_text(encoding="utf-8"))

    if args.linked_elf:
        if len(targets) != 1:
            raise SystemExit("--linked-elf requires exactly one --target (F072 or F303)")
        target = targets[0]
        elf_path = Path(args.linked_elf).resolve()
        if not elf_path.is_file():
            raise SystemExit(f"--linked-elf file not found: {elf_path}")
        elf_sha = hashlib.sha256(elf_path.read_bytes()).hexdigest()
        req_syms = sorted(
            {
                symbol_map.get(sym, sym)
                for s in subjects
                if target in SUBJECTS[s]["fixtures"]
                for sym in SUBJECTS[s]["symbols"]
            }
        )
        float_info = {
            "runtime": "hardware FPv4-SP (AAPCS-VFP hard-float); 64-bit __aeabi_l2f from Rust compiler-builtins, not libgcc"
        }
        if target == "F072":
            libgcc_path, _objs, libgcc_sym_sizes = bld.extract_libgcc_f072(
                arm_bin, out_dir / "build" / "libgcc-f072"
            )
            linked_float = bld.verify_libgcc_symbols(
                elf_path, arm_bin, libgcc_sym_sizes, require_float_syms=False
            )
            float_info = {
                "archive": libgcc_path,
                "linked_symbols": linked_float,
            }
        vfp_syms = [
            symbol_map.get(s, s)
            for s in ("emu_sincosf", "emu_gamma_f072", "emu_gamma_f303")
        ]
        try:
            abi_dis = bld.inspect_disassembly_abi(
                elf_path, target, arm_bin, req_syms, vfp_syms=vfp_syms
            )
        except RuntimeError as exc:
            raise SystemExit(f"linked-elf check failed: {exc}") from None
        shared_emu = TargetEmu(
            elf_path, target, measure_metrics=args.metrics, symbol_map=symbol_map, is_linked_elf=True
        )
        for group, t in needed_builds:
            builds[(group, t)] = {
                "rust_rev": "linked-image",
                "target": t,
                "triple": bld.TARGETS[t],
                "profile": "linked-image (external ELF)",
                "rustc_vv": "external ELF",
                "elf": elf_path,
                "elf_sha256": elf_sha,
                "float_runtime": float_info,
                "abi_disassembly": abi_dis,
            }
            emus[(group, t)] = shared_emu
    else:
        for group, target in needed_builds:
            rev = group_revs[group]
            req_float = target == "F072" and group == "math-dsp"
            info = bld.build_shim(
                repo=repo,
                rust_rev=rev,
                target=target,
                features=group,
                shim_src_dir=shim_src,
                build_dir=out_dir / "build",
                arm_bin=arm_bin,
                require_float_syms=req_float,
            )
            syms = sorted(
                {
                    sym
                    for s in subjects
                    if SUBJECTS[s]["group"] == group and target in SUBJECTS[s]["fixtures"]
                    for sym in SUBJECTS[s]["symbols"]
                }
            )
            info["abi_disassembly"] = bld.inspect_disassembly_abi(
                info["elf"], target, arm_bin, syms
            )
            builds[(group, target)] = info
            emus[(group, target)] = TargetEmu(
                info["elf"], target, measure_metrics=args.metrics
            )

    # 3. Run subjects, write candidates, and judge with unchanged verify.py.
    verdicts = []
    candidate_paths = {}
    any_fail = False
    for subj in subjects:
        spec = SUBJECTS[subj]
        group = spec["group"]
        for target in targets:
            if target not in spec["fixtures"]:
                continue
            rel = spec["fixtures"][target]
            fx_path = fx_bundle["fixtures_dir"] / rel
            _header, columns, raw_rows = fixture_mod.parse(str(fx_path))
            emu = emus[(group, target)]
            computed = spec["driver"](
                emu,
                columns,
                raw_rows,
                fixture_mod.split_row,
                target=target,
                fixtures_dir=fx_bundle["fixtures_dir"],
                math_emu=emus.get(("math-dsp", target)),
            )
            cand_lines = replace_outputs(
                columns, raw_rows, fixture_mod.split_row, spec["outputs"], computed
            )
            cand_path = out_dir / "candidates" / target / rel
            write_candidate(fx_path, cand_path, cand_lines)
            validate_candidate_strict(fx_path, cand_path, fixture_mod)
            cand_sha = hashlib.sha256(cand_path.read_bytes()).hexdigest()

            rc, jout = _run_verify(
                fx_bundle["verify_py"],
                ["--fixture", str(fx_path), "--candidate", str(cand_path)],
            )
            candidate_paths[(subj, target)] = (fx_path, cand_path, jout)
            status = "PASS" if rc == 0 else "FAIL"
            if rc != 0:
                any_fail = True
            print(f"[{status}] {subj} ({target}, {len(raw_rows)} rows): {jout}")
            verdicts.append(
                {
                    "subject": subj,
                    "target": target,
                    "triple": bld.TARGETS[target],
                    "rust_rev": builds[(group, target)]["rust_rev"],
                    "fixture": rel,
                    "rows": len(raw_rows),
                    "candidate": str(cand_path),
                    "candidate_sha256": cand_sha,
                    "status": status,
                    "exit_code": rc,
                    "judge_output": jout,
                }
            )

    # Snapshot per-call stack/instruction metrics and verified callee counts before controls.
    metrics_snapshot = {
        (g, t): emus[(g, t)].metrics_summary() for (g, t) in builds
    }
    callees_snapshot = {
        (g, t): emus[(g, t)].verified_callees_summary() for (g, t) in builds
    }
    if args.metrics:
        print(
            "[metrics] per-call dynamic stack descent (sp_entry - min_sp; NOT alone the "
            "VERIFICATION.md §6 static+dynamic gate) and executed instructions (incl. emu_* wrapper, not cycles):"
        )
        seen_emus = set()
        for (g, t) in sorted(builds):
            if id(emus[(g, t)]) in seen_emus:
                continue
            seen_emus.add(id(emus[(g, t)]))
            exc_frame = 32 if t == "F072" else 104
            for fn, m in sorted(metrics_snapshot[(g, t)].items()):
                print(
                    f"  {t} {fn:28s} calls={m['calls']:5d} "
                    f"stack={m['min_stack_bytes']}..{m['max_stack_bytes']}B "
                    f"(write_max={m['max_stack_write_bytes']}B, +{exc_frame}B IRQ) "
                    f"insns={m['min_insns']}..{m['max_insns']} (mean {m['mean_insns']})"
                )

    # 4. Run negative controls (enabled by default unless --no-controls).
    control_results = []
    if not args.no_controls:
        ctrl_dir = out_dir / "controls"
        ctrl_dir.mkdir(parents=True, exist_ok=True)
        control_results.append(
            ctrls.control_modified_fixture_refused(
                fx_bundle["verify_py"], fx_bundle["fixtures_dir"], ctrl_dir
            )
        )
        for (subj, target), (fx_path, cand_path, base_out) in sorted(candidate_paths.items()):
            if subj in ("storage.checksum", "math.sincos", "dsp.gamma"):
                control_results.append(
                    ctrls.control_flip_one_output_bit(
                        fx_bundle["verify_py"],
                        fixture_mod,
                        fx_path,
                        cand_path,
                        ctrl_dir,
                        f"{subj}-{target}",
                        baseline_output=base_out,
                    )
                )
            if subj in ("math.sincos", "dsp.gamma", "storage.layout"):
                control_results.append(
                    ctrls.control_swapped_output_columns(
                        fx_bundle["verify_py"],
                        fixture_mod,
                        fx_path,
                        cand_path,
                        ctrl_dir,
                        f"{subj}-{target}",
                        baseline_output=base_out,
                    )
                )
        if ("math.sincos", "F303") in candidate_paths:
            fx_path, _, base_out = candidate_paths[("math.sincos", "F303")]
            for ov in ("f303_float_arg_in_r0", "f303_read_result_from_r0"):
                control_results.append(
                    ctrls.control_wrong_abi_f303(
                        fx_bundle["verify_py"],
                        fixture_mod,
                        fx_path,
                        emus[("math-dsp", "F303")],
                        ctrl_dir,
                        ov,
                        baseline_output=base_out,
                    )
                )
        if ("dsp.accumulate", "F072") in candidate_paths:
            fx_path, _, _ = candidate_paths[("dsp.accumulate", "F072")]
            control_results.append(
                ctrls.control_f303_accumulator_on_f072(
                    fx_bundle["verify_py"],
                    fixture_mod,
                    fx_path,
                    emus[("math-dsp", "F072")],
                    ctrl_dir,
                )
            )
        for target in ("F072", "F303"):
            if ("storage.checksum", target) in candidate_paths:
                control_results.append(
                    ctrls.control_unwritten_output_rejected(
                        emus[("storage", target)],
                        "emu_checksum_step",
                        [("u32", 0), ("ptr", 4), ("u32", 0)],
                        f"storage.checksum-{target}",
                    )
                )
        if not args.linked_elf:
            for target in ("F072", "F303"):
                if ("storage.checksum", target) in candidate_paths:
                    control_results.append(
                        ctrls.control_callee_entry_count_rejected(
                            emus[("storage", target)],
                            "emu_checksum_step",
                            [("u32", 0), ("ptr", 4), ("u32", 0)],
                            "u32",
                            {"8vna_core7storage13checksum_step": 2},
                            f"storage.checksum-{target}",
                        )
                    )
                if ("math.sincos", target) in candidate_paths:
                    control_results.append(
                        ctrls.control_callee_entry_count_rejected(
                            emus[("math-dsp", target)],
                            "emu_sincosf",
                            [("f32", 0)],
                            "f32x2",
                            {"8vna_core4math4trig7sincosf": 2},
                            f"math.sincos-{target}",
                        )
                    )
            for (subj, target) in sorted(ctrls.ELF_CODE_MUTATIONS):
                if (subj, target) in candidate_paths:
                    fx_path, _, base_out = candidate_paths[(subj, target)]
                    grp = SUBJECTS[subj]["group"]
                    control_results.append(
                        ctrls.control_elf_code_patch(
                            fx_bundle["verify_py"],
                            fixture_mod,
                            fx_path,
                            fx_bundle["fixtures_dir"],
                            builds[(grp, target)]["elf"],
                            arm_bin,
                            subj,
                            target,
                            ctrl_dir,
                            baseline_output=base_out,
                        )
                    )
        for cr in control_results:
            tag = "OK-FAIL" if cr["ok"] else "UNEXPECTED-PASS"
            print(f"[control {tag}] {cr['name']}: {cr['judge_output']}")
            if not cr["ok"]:
                any_fail = True

    # 5. Write structured result record.
    exec_mode = "linked-image" if args.linked_elf else "source-shim"
    mode_note = (
        "Execution of C-ABI emu_* exports inside a pre-linked target ELF (--linked-elf; "
        "Rust-ABI symbols do not match on F072; do not cite until a real integrated image runs). "
        if args.linked_elf
        else "Build of production Rust source with a marshalling shim (source-shim), "
        "not the linked firmware image's bytes. MATRIX citations go only into build-or-emulation columns. "
    ) + (
        "CPU emulation under Unicorn only: no claim about hardware timing, interrupts, or silicon behavior. "
        "Dynamic stack descent (sp_entry - min_sp) is not alone the VERIFICATION.md §6 stack gate; "
        "instruction counts include the emu_* wrapper and are executed instructions, not cycles."
    )
    record = {
        "schema": "nanovna-target-emu/1",
        "execution_mode": exec_mode,
        "note": mode_note,
        "command": os.environ.get("TARGET_EMU_CMD", " ".join(sys.argv)),
        "fixtures": {
            "rev": fx_bundle["rev"],
            "manifest_sha256": fx_bundle["manifest_sha256"],
            "self_check_output": sc_out,
        },
        "tools": tools,
        "harness_sha256": _harness_hashes(HERE.parent),
        "builds": {
            f"{g}:{t}": {
                "rust_rev": info["rust_rev"],
                "target": info["target"],
                "triple": info["triple"],
                "profile": info["profile"],
                "rustc_vv": info["rustc_vv"],
                "elf": str(info["elf"]),
                "elf_sha256": info["elf_sha256"],
                "float_runtime": info["float_runtime"],
                "abi_disassembly": info["abi_disassembly"],
                "metrics": metrics_snapshot[(g, t)],
                "verified_callees": callees_snapshot[(g, t)],
            }
            for (g, t), info in sorted(builds.items())
        },
        "verdicts": verdicts,
        "controls": control_results,
    }
    record_path = out_dir / "result.json"
    record_path.write_text(json.dumps(record, indent=2, sort_keys=True) + "\n", encoding="utf-8")
    print(f"result record: {record_path}")
    return (1 if any_fail else 0), record


def main(argv=None):
    args = parse_args(argv or sys.argv[1:])
    repo = Path(os.environ["TARGET_EMU_REPO"]).resolve()
    arm_bin = Path(os.environ["TARGET_EMU_ARM_BIN"]).resolve()
    out_dir = Path(args.out or os.environ["TARGET_EMU_DEFAULT_OUT"]).resolve()
    if args.check_repro:
        args.clean = True
        rc1, rec1 = _execute_once(args, repo, arm_bin, out_dir / "repro-1")
        rc2, rec2 = _execute_once(args, repo, arm_bin, out_dir / "repro-2")
        c1 = [(v["subject"], v["target"], v["candidate_sha256"], v["status"], v["judge_output"]) for v in rec1["verdicts"]]
        c2 = [(v["subject"], v["target"], v["candidate_sha256"], v["status"], v["judge_output"]) for v in rec2["verdicts"]]
        e1 = sorted((k, b["elf_sha256"]) for k, b in rec1["builds"].items())
        e2 = sorted((k, b["elf_sha256"]) for k, b in rec2["builds"].items())
        if c1 != c2 or e1 != e2:
            print("[repro FAIL] two clean runs produced different ELFs, candidates, or verdicts!", file=sys.stderr)
            return 1
        print(
            f"[repro PASS] two clean runs produced identical ELFs ({len(e1)}), candidates, "
            f"and verdicts ({len(c1)} subject-target pairs)"
        )
        return 1 if (rc1 != 0 or rc2 != 0) else 0
    rc, _rec = _execute_once(args, repo, arm_bin, out_dir)
    return rc


if __name__ == "__main__":
    raise SystemExit(main())
