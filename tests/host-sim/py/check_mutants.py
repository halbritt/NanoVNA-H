#!/usr/bin/env python3
"""AST reporting-site and regex mutation audit for tests/host-sim/py/compare.py.

Disables every `errors.append(...)` reporting site outside `run_self_check` and
`main` one at a time, plus `FIXED_FLOAT_RE` leading-plus/zero guards and the
`--scenario` CLI requirement, and verifies `compare.py --self-check` kills every
required rule site.

Standard library only; invoke via `tests/host-sim/run mutants` or `python3 -I -B`.
"""

import argparse
import ast
import contextlib
import copy
import io
import subprocess
import sys
from pathlib import Path

SKIP_FUNCS = {"build_self_check_cases", "run_self_check_cases", "run_self_check", "main"}

# Required reporting-site substrings that MUST be killed by --self-check.
REQUIRED_SITES = (
    "SHA256SUMS mismatch",
    "unhashed file(s) absent from SHA256SUMS",
    "file set differs",
    "missing manifest.json",
    "malformed manifest.json:",
    "manifest.json exit_status:",
    "manifest.json scenario sha256 mismatch",
    "events.log contains FAIL:",
    "events.log contains directive FAIL:",
    "events.log missing summary flash counts",
    "events.log flash counts differ:",
    "framebuffer set differs:",
    "size differs (C=",
    "differing pixel(s)",
    "missing scenario file:",
    "non-text reply differs",
    "non-float reply differs",
    "trailing CRLF",
    "trailing space C=",
    "row count C=",
    "col count C=",
    "frequency differs C=",
    "decimal digits C=",
    "(data) row {r_i}: |Rust-C|=",
    "(scan) row {r_i} cols",
    "|mag-{exp['s']}|=",
    "|s11-{exp['s11']}|=",
    "|s21-{exp['s21']}|=",
    "console greeting differs:",
    "console command count differs:",
    "echo differs C=",
    "trailing prompt differs",
    "(info): non-Build-Time lines differ",
    "reply differs (C ",
    "capture bytes differ",
    "unevaluated scenario expectation: line {exp.get('line')} ({exp.get('kind')}) bound to cmd #",
    "i2c.trace event count differs:",
    "i2c.trace event #{idx} differs:",
    "lcd.trace has zero RAMWR",
    "lcd.trace has zero MADCTL",
    "lcd.trace has unexpected MADCTL",
    "flash.bin required when flash_erases/flash_programs > 0",
    "flash.bin differs",
    "flash.trace differs",
)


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
        return int(ns["run_self_check_cases"](pos_cases, neg_cases, None, run_cap_control=False))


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
    survived: list[tuple[int, str, str]] = []
    required_survived: list[tuple[int, str, str]] = []

    for lineno, fname, stmt in sites:
        mut_tree = _replace_site(tree, lineno)
        code_obj = compile(mut_tree, f"{cmp_path}:mut:{lineno}", "exec")
        rc = _run_mut_cases(code_obj, pos_cases, neg_cases)
        snippet = " ".join(src_lines[lineno - 1 : getattr(stmt, "end_lineno", lineno)]).strip()
        if rc != 0:
            killed += 1
        else:
            survived.append((lineno, fname, snippet))
            if any(req in snippet for req in REQUIRED_SITES):
                required_survived.append((lineno, fname, snippet))

    # Extra regex & logic mutants (R33b D, F; R33d LOW 3):
    extra_checks = [
        ("FIXED_FLOAT_RE allows leading +", r"^-?", r"^[+-]?"),
        ("FIXED_FLOAT_RE allows leading 00", r"(?:0|[1-9]\d*)", r"\d+"),
        ("numeric oracle loop first row only", "for r_i, (cr, rr) in enumerate(zip(crows, rrows)):", "for r_i, (cr, rr) in enumerate(list(zip(crows, rrows))[:1]):"),
        ("data DUT loop first row only", "for r_i, rr in enumerate(rrows):\n                if len(rr) != 2:", "for r_i, rr in enumerate(rrows[:1]):\n                if len(rr) != 2:"),
        ("scan DUT loop first row only", "for r_i, rr in enumerate(rrows):\n                if \"s11\" in exp:", "for r_i, rr in enumerate(rrows[:1]):\n                if \"s11\" in exp:"),
        ("flash.bin demanded for erases only", 'or (counts or {}).get("flash_programs", 0) > 0', "or False"),
        ("flash.bin demanded from C counts only", "for counts in (c_counts, r_counts)", "for counts in (c_counts,)"),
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
            required_survived.append((0, "LOGIC_MUTANT", label))

    # Verify CLI refuses missing --scenario (R33b D).
    cli_proc = subprocess.run(
        [sys.executable, "-I", "-B", str(cmp_path), "--c-dir", str(args.c_dir), "--rust-dir", str(args.c_dir)],
        text=True,
        capture_output=True,
    )
    cli_ok = cli_proc.returncode == 2 and "--scenario" in cli_proc.stderr
    if not cli_ok:
        required_survived.append((0, "CLI", "--scenario not required"))

    print(
        f"check_mutants.py: reporting sites killed {killed}/{len(sites)} "
        f"(defensive/secondary survivors: {len(survived)}); "
        f"regex/logic mutants killed {extra_killed}/{len(extra_checks)}; "
        f"CLI --scenario required: {'OK' if cli_ok else 'FAIL'}"
    )
    for ln, fn, snip in required_survived:
        print(f"  REQUIRED SURVIVOR line {ln} ({fn}): {snip}", file=sys.stderr)
    return 1 if required_survived else 0


if __name__ == "__main__":
    raise SystemExit(main(sys.argv[1:]))
