#!/usr/bin/env python3
"""Deterministic fixture verifier and differential judge for H4 4837afc RF/DMA recovery."""
import argparse
import hashlib
import json
import sys
from pathlib import Path

EXPECTED_SCHEMA = "nanovna-h4-recovery-oracle/1"
EXPECTED_COMMIT = "4837afc9748ef1850fb997988d2f70001d916ee9"
EXPECTED_TARGET = "NANOVNA_F303"


def sha256_file(path: Path) -> str:
    return hashlib.sha256(path.read_bytes()).hexdigest()


def load_json(path: Path) -> dict:
    data = json.loads(path.read_text(encoding="utf-8"))
    if data.get("schema") != EXPECTED_SCHEMA:
        raise ValueError(f"{path}: unexpected schema {data.get('schema')!r}")
    if data.get("c_commit") != EXPECTED_COMMIT:
        raise ValueError(f"{path}: unexpected c_commit {data.get('c_commit')!r}")
    if data.get("target") != EXPECTED_TARGET:
        raise ValueError(f"{path}: unexpected target {data.get('target')!r}")
    if not isinstance(data.get("cases"), list) or not data["cases"]:
        raise ValueError(f"{path}: empty or invalid cases list")
    return data


def compare_docs(fixture: dict, candidate: dict) -> list[str]:
    errors: list[str] = []
    if fixture.get("suite") != candidate.get("suite"):
        errors.append(f"suite mismatch: expected {fixture.get('suite')!r}, got {candidate.get('suite')!r}")
    if fixture.get("constants") != candidate.get("constants"):
        f_const = fixture.get("constants", {})
        c_const = candidate.get("constants", {})
        for k in sorted(set(f_const) | set(c_const)):
            if f_const.get(k) != c_const.get(k):
                errors.append(f"constant {k}: expected {f_const.get(k)!r}, got {c_const.get(k)!r}")

    f_cases = {c["id"]: c for c in fixture["cases"]}
    c_cases = {c["id"]: c for c in candidate["cases"]}
    if len(f_cases) != len(fixture["cases"]) or len(c_cases) != len(candidate["cases"]):
        errors.append("duplicate case id detected")
    for cid in sorted(set(f_cases) - set(c_cases)):
        errors.append(f"missing case: {cid}")
    for cid in sorted(set(c_cases) - set(f_cases)):
        errors.append(f"unexpected extra case: {cid}")
    for cid in sorted(set(f_cases) & set(c_cases)):
        fc, cc = f_cases[cid], c_cases[cid]
        for k in sorted(set(fc) | set(cc)):
            if fc.get(k) != cc.get(k):
                errors.append(f"case {cid}.{k}: expected {fc.get(k)!r}, got {cc.get(k)!r}")
    return errors


def verify_manifest(manifest_path: Path) -> list[str]:
    errors: list[str] = []
    root = manifest_path.parent.parent
    manifest = json.loads(manifest_path.read_text(encoding="utf-8"))
    if manifest.get("c_commit") != EXPECTED_COMMIT:
        errors.append(f"manifest c_commit mismatch: {manifest.get('c_commit')!r}")
    for rel, expected_hash in sorted(manifest.get("files", {}).items()):
        p = root / rel
        if not p.is_file():
            errors.append(f"manifest missing file: {rel}")
            continue
        actual = sha256_file(p)
        if actual != expected_hash:
            errors.append(f"manifest sha256 mismatch for {rel}: expected {expected_hash}, got {actual}")
    return errors


def main() -> int:
    ap = argparse.ArgumentParser()
    ap.add_argument("--fixture", type=Path)
    ap.add_argument("--candidate", type=Path)
    ap.add_argument("--manifest", type=Path)
    args = ap.parse_args()

    errors: list[str] = []
    if args.manifest:
        errors.extend(verify_manifest(args.manifest))
    if args.fixture and args.candidate:
        errors.extend(compare_docs(load_json(args.fixture), load_json(args.candidate)))
    elif args.fixture or args.candidate:
        ap.error("--fixture and --candidate must be provided together")
    elif not args.manifest:
        ap.error("provide --manifest or --fixture/--candidate")

    if errors:
        for e in errors:
            print(f"FAIL: {e}", file=sys.stderr)
        return 1
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
