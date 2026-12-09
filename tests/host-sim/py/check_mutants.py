#!/usr/bin/env python3
"""AST reporting-site and regex/logic mutation audit for tests/host-sim/py/compare.py.

Disables every `errors.append(...)` reporting site outside the self-check and
`main` one at a time, plus regex/logic guards and the `--scenario` CLI check.
Every reporting site MUST be killed by `--self-check` (zero allow-list exemptions).

Standard library only; invoke via `tests/host-sim/run check` or `run mutants`.
"""

import argparse
import ast
import contextlib
import copy
import io
import subprocess
import sys
from pathlib import Path

SKIP_FUNCS = {
    "build_self_check_cases",
    "run_self_check_cases",
    "run_self_check",
    "_run_scenario_parser_parity",
    "main",
}

# Zero blanket allow-list exemptions (R53): every reporting site in compare.py
# MUST be killed independently by --self-check.
ALLOWED_DEFENSIVE_SURVIVORS: tuple[str, ...] = ()


def _is_errors_append(stmt: ast.stmt) -> bool:
    if not isinstance(stmt, ast.Expr) or not isinstance(stmt.value, ast.Call):
        return False
    fn = stmt.value.func
    return (
        isinstance(fn, ast.Attribute)
        and fn.attr == "append"
        and isinstance(fn.value, ast.Name)
        and fn.value.id == "errors"
    )


def _collect_sites(tree: ast.Module) -> list[tuple[int, str, ast.stmt]]:
    sites: list[tuple[int, str, ast.stmt]] = []

    def walk(node: ast.AST, func_name: str | None) -> None:
        if isinstance(node, ast.FunctionDef):
            if node.name in SKIP_FUNCS:
                return
            func_name = node.name
        for child in ast.iter_child_nodes(node):
            if isinstance(child, ast.stmt) and _is_errors_append(child):
                sites.append((child.lineno, func_name or "<module>", child))
            else:
                walk(child, func_name)

    walk(tree, None)
    return sites


def _replace_site(tree: ast.Module, target_lineno: int) -> ast.Module:
    mut = copy.deepcopy(tree)

    class Strip(ast.NodeTransformer):
        def visit_Expr(self, node: ast.Expr):
            if node.lineno == target_lineno and _is_errors_append(node):
                return ast.copy_location(ast.Pass(), node)
            return node

    mut = Strip().visit(mut)
    ast.fix_missing_locations(mut)
    return mut


def _run_mut_cases(code_obj, pos_cases: list[tuple], neg_cases: list[tuple]) -> int:
    ns: dict = {"__name__": "compare_mutant"}
    exec(code_obj, ns)
    buf = io.StringIO()
    with contextlib.redirect_stdout(buf), contextlib.redirect_stderr(buf):
        return int(ns["run_self_check_cases"](pos_cases, neg_cases, None, run_cap_control=False, fail_fast=True))


def main(argv: list[str]) -> int:
    ap = argparse.ArgumentParser(description="Run AST reporting-site mutant audit on compare.py.")
    ap.add_argument("--c-dir", type=Path, required=True)
    ap.add_argument("--scenario", type=Path, required=True)
    ap.add_argument("--work-dir", type=Path, required=True)
    ap.add_argument("--host-sim-bin", type=Path)
    args = ap.parse_args(argv)

    if str(args.work_dir.resolve()).startswith(("/tmp/", "/var/tmp/")):
        print(f"check_mutants.py: refusing work dir under /tmp: {args.work_dir}", file=sys.stderr)
        return 2

    cmp_path = Path(__file__).resolve().with_name("compare.py")
    src = cmp_path.read_text("utf-8")
    src_lines = src.splitlines()
    tree = ast.parse(src, filename=str(cmp_path))
    sites = _collect_sites(tree)

    # Materialize synthetic control fixtures ONCE and evaluate every mutant against them.
    base_ns: dict = {"__name__": "compare_base"}
    exec(compile(tree, str(cmp_path), "exec"), base_ns)
    pos_cases, neg_cases = base_ns["build_self_check_cases"](args.c_dir, args.scenario, args.work_dir)

    killed = 0
    allowed_survived: list[tuple[int, str, str]] = []
    unallowed_survived: list[tuple[int, str, str]] = []

    for lineno, fname, stmt in sites:
        mut_tree = _replace_site(tree, lineno)
        code_obj = compile(mut_tree, f"{cmp_path}:mut:{lineno}", "exec")
        rc = _run_mut_cases(code_obj, pos_cases, neg_cases)
        snippet = " ".join(src_lines[lineno - 1 : getattr(stmt, "end_lineno", lineno)]).strip()
        if rc != 0:
            killed += 1
        elif any(ok in snippet for ok in ALLOWED_DEFENSIVE_SURVIVORS):
            allowed_survived.append((lineno, fname, snippet))
        else:
            unallowed_survived.append((lineno, fname, snippet))

    # Extra regex & logic mutants (R33b D, F; R33d LOW 3):
    extra_checks = [
        ("FIXED_FLOAT_RE allows leading +", r"^-?", r"^[+-]?"),
        ("FIXED_FLOAT_RE allows leading 00", r"(?:0|[1-9]\d*)", r"\d+"),
        ("numeric oracle loop first row only", "for r_i, (cr, rr) in enumerate(zip(crows, rrows)):", "for r_i, (cr, rr) in enumerate(list(zip(crows, rrows))[:1]):"),
        ("data DUT loop first row only", "for r_i, rr in enumerate(rrows):\n                if len(rr) != 2:", "for r_i, rr in enumerate(rrows[:1]):\n                if len(rr) != 2:"),
        ("scan DUT loop first row only", "for r_i, rr in enumerate(rrows):\n                if \"s11\" in exp:", "for r_i, rr in enumerate(rrows[:1]):\n                if \"s11\" in exp:"),
        ("flash.bin demanded for erases only", 'or (counts or {}).get("flash_programs", 0) > 0', "or False"),
        ("flash.bin demanded from C counts only", "for counts in (c_counts, r_counts)", "for counts in (c_counts,)"),
        ("Rust spi_timing intake check bypassed", 'if r_spi_timing != expected_spi_timing:', "if False:"),
        ("allow-build-time-diff skips expect-reply on info", 'if rrep != b["bytes"]:', 'if name != "info" and rrep != b["bytes"]:'),
        ("data non-two-column check bypassed", 'if len(cr) != 2:', "if False:"),
        (
            "scan column width check bypassed (old range)",
            'if len(cr) != expected_scan_cols:\n'
            '                errors.append(\n'
            '                    f"console cmd #{idx} (scan) row {r_i}: expected {expected_scan_cols} columns for outmask={scan_mask}, got {len(cr)}"\n'
            '                )\n'
            '                continue\n'
            '            first_float = 1 if has_freq else 0\n'
            '            for p_start in range(first_float, len(cr), 2):',
            'first_float = 1 if has_freq else 0\n'
            '            for p_start in range(first_float, len(cr) - 1, 2):',
        ),
        (
            "non-magnitude expectations silently marked evaluated on numeric commands",
            'if _evaluate_non_magnitude_exp(idx, name, rrep, r_dir, b, errors):\n                evaluated.add(b["_idx"])',
            'if name in ("data", "scan") or _evaluate_non_magnitude_exp(idx, name, rrep, r_dir, b, errors):\n                evaluated.add(b["_idx"])',
        ),
        (
            "info Build Time deletion instead of in-place normalization",
            'b"Build Time: <normalized>" if line.startswith(b"Build Time:") else line\n        for line in reply.split(b"\\r\\n")',
            'line\n        for line in reply.split(b"\\r\\n")\n        if not line.startswith(b"Build Time:")',
        ),
        # R53c A-E logic mutants:
        (
            "scenario tokenizer rejects tab whitespace (A)",
            "while i < n and raw_line[i] not in (0x20, 0x09, 0x23, 0x0A, 0x0D):",
            "while i < n and raw_line[i] not in (0x20, 0x23, 0x0A, 0x0D):",
        ),
        (
            "scenario unknown escape silently accepted (A/C)",
            'return None, f"scenario line {lineno}: unknown escape \\\\{chr(c)}"',
            "out.append(c); i += 1",
        ),
        (
            "binary scan wire-length framing bypassed (B)",
            "bin_spec = _binary_scan_wire_spec(verb, board)",
            "bin_spec = None",
        ),
        (
            "strict float finiteness check bypassed (C)",
            "if not math.isfinite(val):\n        return None, f\"non-finite number {raw!r}\", True",
            "if False:\n        return None, f\"non-finite number {raw!r}\", True",
        ),
        (
            "data_tol finiteness/sign check bypassed (C)",
            "if not math.isfinite(val) or val < 0.0:",
            "if False:",
        ),
        (
            "expect-magnitude data points= optional (C)",
            "if s_val is None or pts_val is None or tol_val is None:",
            "if s_val is None or tol_val is None:",
        ),
        (
            "text scan row count vs scan points bypassed (D)",
            "if is_scan and scan_points is not None and len(crows) != scan_points:",
            "if False:",
        ),
        (
            "scenario initial prompt requirement bypassed (D)",
            'if scn_valid and scenario_spec.get("needs_initial_prompt") and (not c_gp or not r_gp):',
            "if False:",
        ),
        (
            "events.log expect-flash pass sequence check bypassed (D)",
            "if counts is not None and passes != expected_flash_ops:",
            "if False:",
        ),
        (
            "trace non-numeric tick prefix silently stripped (E)",
            'if len(parts) != 2 or not INT_TOK_RE.match(parts[0].encode("ascii", "replace")):',
            "if False:",
        ),
        (
            "Rust flat manifest bypasses C-fixture shape check (E)",
            "if not (allow_c_candidate and _is_c_oracle_manifest(data)):",
            "if not allow_c_candidate:",
        ),
        # R53d HIGH-1 admission logic mutants:
        (
            "empty i2c.trace guard bypassed (R53d-1)",
            "if not cl or not rl:",
            "if False:",
        ),
        (
            "empty/wrong-size rgb565 guard bypassed (R53d-1)",
            "if len(cb) != want_bytes:",
            "if False:",
        ),
        (
            "ppm vs rgb565 consistency guard bypassed (R53d-1)",
            "if not c_ppm_ok or not r_ppm_ok:",
            "if False:",
        ),
        (
            "C-side lcd.trace check skipped (R53d-1)",
            'for label, lp in (("C", c_dir / "lcd.trace"), ("Rust", r_dir / "lcd.trace")):',
            'for label, lp in (("Rust", r_dir / "lcd.trace"),):',
        ),
        # R53d MEDIUM-3 intake logic mutants:
        (
            "flash receipt range/length validation bypassed (R53d-3)",
            "if passed_n != sz:",
            "if False:",
        ),
        (
            "unasserted valid data numeric-reply requirement bypassed (R53d-3)",
            "if must_be_numeric:",
            "if False:",
        ),
        (
            "unasserted data row-count check bypassed (R53d-3)",
            'if name == "data" and expected_data_points is not None and len(crows) != expected_data_points:',
            "if False:",
        ),
        (
            "unasserted capture byte-length check bypassed (R53d-3)",
            "if len(crep) != want_capture_bytes or len(rrep) != want_capture_bytes:",
            "if False:",
        ),
        # R53d MEDIUM-4 false-red & parity logic mutants:
        (
            "console quote tokenizer bypassed (R53d-4)",
            'if line[i] == 0x22:  # \'"\'',
            "if False:",
        ),
        (
            "scan uint16 point narrowing bypassed (R53d-4)",
            "pts = _parse_firmware_uint(cmd_args[3]) & 0xFFFF\n    raw_mask = _parse_firmware_uint(cmd_args[4]) & 0xFFFF",
            "pts = _parse_firmware_uint(cmd_args[3])\n    raw_mask = _parse_firmware_uint(cmd_args[4]) & 0xFFFF",
        ),
        (
            "terminal backspace echo sequence omitted (R53d-4)",
            'pending_echo.extend(b"\\x08 \\x08\\x00")',
            "pending_echo.pop()",
        ),
        (
            "high-bit console echo byte dropped (R53d-4)",
            "elif b >= 0x20:",
            "elif 0x20 <= b <= 0x7E:",
        ),
        (
            "bare interior CR rejection bypassed (R53d-4)",
            'if b"\\r" in raw_line:',
            "if False:",
        ),
        # R53d LOW logic mutants:
        (
            "boolean exit_status accepted as 0 (R53d-5)",
            "if isinstance(ex, bool) or not isinstance(ex, int) or ex != 0:",
            "if ex != 0:",
        ),
        (
            "large fixed-point Decimal diff bypassed (R53d-5)",
            "if (\n        not math.isfinite(diff)\n        or diff <= data_tol\n        or max(abs(c0), abs(c1), abs(r0), abs(r1)) >= 1e9\n    ):",
            "if False:",
        ),
        (
            "C-oracle candidate bypass allowed without --allow-c-candidate (R53d-5)",
            "if not (allow_c_candidate and _is_c_oracle_manifest(data)):",
            "if not _is_c_oracle_manifest(data):",
        ),
        # R53e / R53f imported-record intake & exact i2c_bus.c / final-flash logic mutants:
        (
            "i2c.trace exact i2c_bus.c validator bypassed (R53f-3)",
            "bad = _validate_i2c_trace_events(events)",
            "bad = None",
        ),
        (
            "i2c.trace validator checks Rust only (R53f-3)",
            'for label, events in (("C", cl), ("Rust", rl)):',
            'for label, events in (("Rust", rl),):',
        ),
        (
            "i2c.trace codec annotation equality bypassed (R53f-3)",
            'if m.group("ann") != expected_ann:',
            "if False:",
        ),
        (
            "i2c.trace codec page==1 state guard bypassed (R53f-3)",
            "elif codec_page == 1 and reg == 0x37:",
            "elif reg == 0x37:",
        ),
        (
            "i2c.trace codec route_to_input decode bypassed (R53f-3)",
            "if in3 and not in1:",
            "if False:",
        ),
        (
            "flash.bin board extent check weakened to non-empty only (R53e-2)",
            "if len(cb) != want_flash_bytes or len(rb) != want_flash_bytes:",
            "if not cb or not rb:",
        ),
        (
            "events.log expect-flash record checksum parity bypassed (R53e-2)",
            "if cc is not None and rc is not None and c_passes == r_passes and c_checksums != r_checksums:",
            "if False:",
        ),
        (
            "final flash vs receipt/image check bypassed (R53f-2)",
            "ferr = _check_final_flash_directive(img, board, fdir, rcsum)",
            "ferr = None",
        ),
        (
            "final flash recomputed P-CHECKSUM check bypassed (R53f-2)",
            "if calc != stored:",
            "if False:",
        ),
        (
            "final flash receipt checksum agreement bypassed (R53f-2)",
            "if receipt_csum != want_csum:",
            "if False:",
        ),
        (
            "final flash erased-bytes check bypassed (R53f-2)",
            'if region != b"\\xff" * size:',
            "if False:",
        ),
        (
            "final flash requires flash.bin bypassed (R53f-2)",
            "flash_required = flash_written or bool(final_flash_directives)",
            "flash_required = flash_written",
        ),
        (
            "final flash checks Rust only (R53f-2)",
            'for label, img, passes, r_csums in (\n                    ("C", cb, c_passes, c_checksums),\n                    ("Rust", rb, r_passes, r_checksums),\n                ):',
            'for label, img, passes, r_csums in (\n                    ("Rust", rb, r_passes, r_checksums),\n                ):',
        ),
        # Group 1 (COMPAT.md initial boot console-wait 4 ms sweep phasing) logic mutants:
        (
            "Group 1 boot-phasing rule removed (must turn positive control RED)",
            "group1_extra = _match_group1_boot_phasing(c_dir, r_dir, c_ticked, r_ticked)",
            "group1_extra = None",
        ),
        (
            "Group 1 boot shift check bypassed",
            "if t_r_boot - t_c_boot != GROUP1_BOOT_SHIFT_TICKS:",
            "if False:",
        ),
        (
            "Group 1 window shift check bypassed",
            "if t_r_win - t_c_win != GROUP1_BOOT_SHIFT_TICKS:",
            "if False:",
        ),
        (
            "Group 1 pre-send events.log stop bypassed",
            'if rest.split(None, 1)[0] == "send":',
            "if False:",
        ),
        (
            "Group 1 extra lower tick bound weakened (<= -> <)",
            "if any(tick <= t_c_win or tick > t_r_win for tick, _ in r_extra):",
            "if any(tick < t_c_win or tick > t_r_win for tick, _ in r_extra):",
        ),
        (
            "Group 1 extra upper tick bound bypassed",
            "if any(tick <= t_c_win or tick > t_r_win for tick, _ in r_extra):",
            "if any(tick <= t_c_win for tick, _ in r_extra):",
        ),
        (
            "Group 1 extra tick monotonicity check bypassed",
            "if any(r_extra[i][0] > r_extra[i + 1][0] for i in range(extra - 1)):",
            "if False:",
        ),
        (
            "Group 1 suffix lower tick bound bypassed",
            "if any(tick < t_r_win for tick, _ in r_ticked[k + extra :]):",
            "if False:",
        ),
        (
            "Group 1 exact prefix equality bypassed",
            "if c_events[:k] != r_events[:k]:",
            "if False:",
        ),
        (
            "Group 1 exact suffix equality bypassed",
            "if c_events[k:] != r_events[k + extra :]:",
            "if False:",
        ),
        (
            "Group 1 extra event count cap bypassed",
            "if extra < 1 or extra > GROUP1_MAX_EXTRA_EVENTS:",
            "if extra < 1:",
        ),
        (
            "Group 1 channel-select cap bypassed",
            "if chan_selects > GROUP1_MAX_EXTRA_CHANNEL_SELECTS:",
            "if False:",
        ),
        (
            "Group 1 sweep-only register allowlist bypassed",
            "if ar not in GROUP1_SWEEP_REGS:",
            "if False:",
        ),
        (
            "Group 1 pre-boot anchor tick guard bypassed",
            "if c_ticked[m][0] >= t_c_boot",
            "if True",
        ),
        (
            "Group 1 prior sweep cycle existence check bypassed",
            "if not earlier:",
            "if False:",
        ),
        (
            "Group 1 C sweep-cycle continuation match bypassed",
            "if any(c_events[m + alen : m + alen + extra] != extra_events for m in earlier):",
            "if False:",
        ),
    ]
    extra_killed = 0
    for label, pat, repl in extra_checks:
        if src.count(pat) != 1:
            print(f"check_mutants.py: expected 1 match for {label}, got {src.count(pat)}", file=sys.stderr)
            return 1
        mut_src = src.replace(pat, repl, 1)
        code_obj = compile(mut_src, f"{cmp_path}:{label}", "exec")
        rc = _run_mut_cases(code_obj, pos_cases, neg_cases)
        if rc != 0:
            extra_killed += 1
        else:
            unallowed_survived.append((0, "LOGIC_MUTANT", label))

    # Verify CLI refuses missing --scenario (R33b D) and writes JSON ok:false on invalid UTF-8 (R53f-4).
    cli_proc = subprocess.run(
        [sys.executable, "-I", "-B", str(cmp_path), "--c-dir", str(args.c_dir), "--rust-dir", str(args.c_dir)],
        text=True,
        capture_output=True,
    )
    cli_ok = cli_proc.returncode == 2 and "--scenario" in cli_proc.stderr
    if not cli_ok:
        unallowed_survived.append((0, "CLI", "--scenario not required"))

    utf8_json = args.work_dir / "cli-invalid-utf8.json"
    utf8_json.unlink(missing_ok=True)
    utf8_proc = subprocess.run(
        [
            sys.executable,
            "-I",
            "-B",
            str(cmp_path),
            "--c-dir",
            str(args.work_dir / "ctrl-r53f-i2c-bad-utf8-ref"),
            "--rust-dir",
            str(args.work_dir / "ctrl-r53f-i2c-bad-utf8-cand"),
            "--scenario",
            str(args.scenario),
            "--allow-c-candidate",
            "--json-out",
            str(utf8_json),
        ],
        text=True,
        capture_output=True,
    )
    import json as _json
    utf8_ok = False
    if utf8_proc.returncode == 1 and "Traceback" not in utf8_proc.stderr and utf8_json.is_file():
        utf8_data = _json.loads(utf8_json.read_text("utf-8"))
        utf8_ok = (utf8_data.get("ok") is False) and any("invalid UTF-8" in e for e in utf8_data.get("errors", []))
    if not utf8_ok:
        unallowed_survived.append((0, "CLI", "invalid UTF-8 trace did not produce clean JSON ok:false"))

    print(
        f"check_mutants.py: reporting sites killed {killed}/{len(sites)} "
        f"(allow-listed defensive survivors: {len(allowed_survived)}, unallowed: {len(unallowed_survived)}); "
        f"regex/logic mutants killed {extra_killed}/{len(extra_checks)}; "
        f"CLI --scenario required: {'OK' if cli_ok else 'FAIL'}; "
        f"CLI invalid-UTF8 JSON: {'OK' if utf8_ok else 'FAIL'}"
    )
    for ln, fn, snip in unallowed_survived:
        print(f"  UNALLOWED SURVIVOR line {ln} ({fn}): {snip}", file=sys.stderr)
    return 1 if unallowed_survived else 0


if __name__ == "__main__":
    raise SystemExit(main(sys.argv[1:]))
