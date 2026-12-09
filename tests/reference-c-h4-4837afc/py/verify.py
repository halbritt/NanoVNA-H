#!/usr/bin/env python3
"""Strict deterministic fixture verifier and differential judge for H4 4837afc RF/DMA recovery."""
import argparse
import hashlib
import json
import re
import sys
from pathlib import Path

EXPECTED_SCHEMA = "nanovna-h4-recovery-oracle/1"
EXPECTED_MANIFEST_SCHEMA = "nanovna-h4-recovery-manifest/1"
EXPECTED_COMMIT = "4837afc9748ef1850fb997988d2f70001d916ee9"
EXPECTED_TREE = "8e81689fb06cd855bce55076b574ec30bb1f3799"
EXPECTED_LISTING = "b31bda249d07b31781be4e0897513c0efcb4abb7ca0c19ce9d6046834610ac02"
EXPECTED_TARGET = "NANOVNA_F303"
EXPECTED_COVERED_COMMITS = ["f091a82", "95247c4", "c373b72", "0a0134a", "5e425ac"]
EXPECTED_DOC_KEYS = {"schema", "suite", "c_commit", "target", "constants", "cases"}
EXPECTED_MANIFEST_KEYS = {
    "schema", "c_commit", "c_tree", "c_listing_sha256",
    "target", "covered_commits", "compiler", "files",
}
EXPECTED_MANIFEST_FILES = {
    "c-4837afc.pin",
    "pin-source.sh",
    "run.sh",
    "stubs/ch.h",
    "stubs/chprintf.h",
    "stubs/hal.h",
    "stubs/halconf.h",
    "src/i2c_v2_oracle.c",
    "src/h4_includes.h",
    "src/h4_mocks_io.h",
    "src/h4_mocks_rf.h",
    "src/rf_dma_recovery_oracle.c",
    "py/verify.py",
    "py/controls.py",
    "fixtures/h4-4837afc-i2c-v2.json",
    "fixtures/h4-4837afc-rf-dma-recovery.json",
}
HEX64_RE = re.compile(r"^[0-9a-f]{64}$")


def sha256_file(path: Path) -> str:
    return hashlib.sha256(path.read_bytes()).hexdigest()


def _reject_duplicate_keys(pairs: list[tuple[str, object]]) -> dict:
    out: dict = {}
    for k, v in pairs:
        if k in out:
            raise ValueError(f"duplicate JSON key: {k!r}")
        out[k] = v
    return out


def _reject_nonfinite(token: str) -> None:
    raise ValueError(f"non-finite JSON constant not allowed: {token!r}")


def parse_json_strict(text: str, label: str = "<input>") -> object:
    try:
        return json.loads(
            text,
            object_pairs_hook=_reject_duplicate_keys,
            parse_constant=_reject_nonfinite,
        )
    except ValueError as exc:
        raise ValueError(f"{label}: {exc}") from exc


def load_json_strict(path: Path) -> object:
    return parse_json_strict(path.read_text(encoding="utf-8"), str(path))


def _type_name(val: object) -> str:
    return type(val).__name__


def compare_strict(expected: object, actual: object, path: str, errors: list[str]) -> None:
    if type(expected) is not type(actual):
        errors.append(
            f"{path}: type mismatch: expected {_type_name(expected)} ({expected!r}), "
            f"got {_type_name(actual)} ({actual!r})"
        )
        return
    if type(expected) is dict:
        exp_keys = set(expected.keys())
        act_keys = set(actual.keys())
        for k in sorted(exp_keys - act_keys):
            errors.append(f"{path}.{k}: missing key")
        for k in sorted(act_keys - exp_keys):
            errors.append(f"{path}.{k}: unexpected extra key")
        for k in sorted(exp_keys & act_keys):
            compare_strict(expected[k], actual[k], f"{path}.{k}", errors)
    elif type(expected) is list:
        if len(expected) != len(actual):
            errors.append(f"{path}: list length mismatch: expected {len(expected)}, got {len(actual)}")
            return
        for i, (ev, av) in enumerate(zip(expected, actual)):
            compare_strict(ev, av, f"{path}[{i}]", errors)
    else:
        if expected != actual:
            errors.append(f"{path}: expected {expected!r}, got {actual!r}")


def load_doc(path: Path) -> dict:
    data = load_json_strict(path)
    if type(data) is not dict:
        raise ValueError(f"{path}: top-level JSON value must be an object")
    keys = set(data.keys())
    if keys != EXPECTED_DOC_KEYS:
        missing = sorted(EXPECTED_DOC_KEYS - keys)
        extra = sorted(keys - EXPECTED_DOC_KEYS)
        raise ValueError(f"{path}: top-level key mismatch (missing={missing}, extra={extra})")
    if type(data["schema"]) is not str or data["schema"] != EXPECTED_SCHEMA:
        raise ValueError(f"{path}: unexpected schema {data['schema']!r}")
    if type(data["suite"]) is not str or not data["suite"]:
        raise ValueError(f"{path}: invalid suite {data['suite']!r}")
    if type(data["c_commit"]) is not str or data["c_commit"] != EXPECTED_COMMIT:
        raise ValueError(f"{path}: unexpected c_commit {data['c_commit']!r}")
    if type(data["target"]) is not str or data["target"] != EXPECTED_TARGET:
        raise ValueError(f"{path}: unexpected target {data['target']!r}")
    if type(data["constants"]) is not dict:
        raise ValueError(f"{path}: constants must be an object")
    if type(data["cases"]) is not list or not data["cases"]:
        raise ValueError(f"{path}: cases must be a non-empty list")
    seen: set[str] = set()
    for i, c in enumerate(data["cases"]):
        if type(c) is not dict:
            raise ValueError(f"{path}: cases[{i}] must be an object")
        cid = c.get("id")
        if type(cid) is not str or not cid:
            raise ValueError(f"{path}: cases[{i}].id must be a non-empty string")
        if cid in seen:
            raise ValueError(f"{path}: duplicate case id {cid!r}")
        seen.add(cid)
    return data


def compare_docs(fixture: dict, candidate: dict) -> list[str]:
    errors: list[str] = []
    if fixture["suite"] != candidate["suite"]:
        errors.append(f"suite mismatch: expected {fixture['suite']!r}, got {candidate['suite']!r}")
    compare_strict(fixture["constants"], candidate["constants"], "constants", errors)

    f_cases = {c["id"]: c for c in fixture["cases"]}
    c_cases = {c["id"]: c for c in candidate["cases"]}
    for cid in sorted(set(f_cases) - set(c_cases)):
        errors.append(f"missing case: {cid}")
    for cid in sorted(set(c_cases) - set(f_cases)):
        errors.append(f"unexpected extra case: {cid}")
    for cid in sorted(set(f_cases) & set(c_cases)):
        compare_strict(f_cases[cid], c_cases[cid], f"case {cid}", errors)
    return errors


def _read_pin(pin_path: Path) -> dict[str, str]:
    pin: dict[str, str] = {}
    for line in pin_path.read_text(encoding="utf-8").splitlines():
        s = line.strip()
        if not s or s.startswith("#"):
            continue
        parts = s.split()
        if len(parts) != 2 or parts[0] in pin:
            raise ValueError(f"{pin_path}: malformed pin line {line!r}")
        pin[parts[0]] = parts[1]
    return pin


def verify_manifest(manifest_path: Path, root: Path | None = None) -> list[str]:
    errors: list[str] = []
    base = root if root is not None else manifest_path.parent.parent
    manifest = load_json_strict(manifest_path)
    if type(manifest) is not dict:
        return [f"{manifest_path}: manifest must be a JSON object"]

    keys = set(manifest.keys())
    for k in sorted(EXPECTED_MANIFEST_KEYS - keys):
        errors.append(f"manifest missing key: {k}")
    for k in sorted(keys - EXPECTED_MANIFEST_KEYS):
        errors.append(f"manifest unexpected key: {k}")
    if errors:
        return errors

    pin_path = base / "c-4837afc.pin"
    if not pin_path.is_file():
        return [f"missing pin file: {pin_path}"]
    pin = _read_pin(pin_path)

    compare_strict(EXPECTED_MANIFEST_SCHEMA, manifest["schema"], "manifest.schema", errors)
    compare_strict(EXPECTED_COMMIT, manifest["c_commit"], "manifest.c_commit", errors)
    compare_strict(EXPECTED_TREE, manifest["c_tree"], "manifest.c_tree", errors)
    compare_strict(EXPECTED_LISTING, manifest["c_listing_sha256"], "manifest.c_listing_sha256", errors)
    compare_strict(EXPECTED_TARGET, manifest["target"], "manifest.target", errors)
    compare_strict(EXPECTED_COVERED_COMMITS, manifest["covered_commits"], "manifest.covered_commits", errors)
    if type(manifest["compiler"]) is not str or not manifest["compiler"].strip():
        errors.append(f"manifest.compiler must be a non-empty string, got {manifest['compiler']!r}")

    if pin.get("commit") != EXPECTED_COMMIT or pin.get("tree") != EXPECTED_TREE or pin.get("listing") != EXPECTED_LISTING:
        errors.append(f"pin file {pin_path} does not match expected 4837afc constants")

    files = manifest["files"]
    if type(files) is not dict:
        errors.append(f"manifest.files must be an object, got {_type_name(files)}")
        return errors

    file_keys = set(files.keys())
    for rel in sorted(EXPECTED_MANIFEST_FILES - file_keys):
        errors.append(f"manifest.files missing required entry: {rel}")
    for rel in sorted(file_keys - EXPECTED_MANIFEST_FILES):
        errors.append(f"manifest.files unexpected extra entry: {rel}")
    for rel in sorted(file_keys & EXPECTED_MANIFEST_FILES):
        expected_hash = files[rel]
        if type(expected_hash) is not str or not HEX64_RE.match(expected_hash):
            errors.append(f"manifest.files[{rel!r}]: invalid sha256 value {expected_hash!r}")
            continue
        p = base / rel
        if not p.is_file():
            errors.append(f"manifest missing file on disk: {rel}")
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
    ap.add_argument("--root", type=Path, help="Optional root directory for manifest file verification")
    args = ap.parse_args()

    errors: list[str] = []
    try:
        if args.manifest:
            errors.extend(verify_manifest(args.manifest, root=args.root))
        if args.fixture and args.candidate:
            errors.extend(compare_docs(load_doc(args.fixture), load_doc(args.candidate)))
        elif args.fixture or args.candidate:
            ap.error("--fixture and --candidate must be provided together")
        elif not args.manifest:
            ap.error("provide --manifest or --fixture/--candidate")
    except ValueError as exc:
        print(f"FAIL: {exc}", file=sys.stderr)
        return 1

    if errors:
        for e in errors:
            print(f"FAIL: {e}", file=sys.stderr)
        return 1
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
