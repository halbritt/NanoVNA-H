#!/usr/bin/env bash
# Runner for the source-pinned later-C (4837afc) NanoVNA-H4 RF/DMA recovery oracle.
# Usage: run.sh [regen | check | controls]
set -euo pipefail

here=$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)
cmd=${1:-check}
CC_BIN=${CC:-cc}
CFLAGS=(-std=c11 -O2 -Wall -Wextra -Werror -Wundef -fsanitize=undefined -fno-sanitize-recover=all -DNANOVNA_F303)
BUILD_BASE=${H4_ORACLE_BUILD_DIR:-${XDG_CACHE_HOME:-$HOME/.cache}/build/nanovna-rust-port/h4-4837afc-run}

pin=$("$here/pin-source.sh")
mkdir -p "$BUILD_BASE"

run_once() {
    local out_dir=$1
    mkdir -p "$out_dir"
    "$CC_BIN" "${CFLAGS[@]}" -I"$here/stubs" -I"$pin" -I"$pin/NANOVNA_STM32_F303" \
        "$here/src/i2c_v2_oracle.c" -lm -o "$out_dir/i2c_v2_oracle"
    "$CC_BIN" "${CFLAGS[@]}" -I"$here/stubs" -I"$pin" -I"$pin/NANOVNA_STM32_F303" \
        "$here/src/rf_dma_recovery_oracle.c" -lm -o "$out_dir/rf_dma_recovery_oracle"
    "$out_dir/i2c_v2_oracle" | python3 -B -m json.tool > "$out_dir/h4-4837afc-i2c-v2.json"
    "$out_dir/rf_dma_recovery_oracle" | python3 -B -m json.tool > "$out_dir/h4-4837afc-rf-dma-recovery.json"
}

write_manifest() {
    python3 -B - "$here" "$CC_BIN" <<'PY'
import hashlib, json, subprocess, sys
from pathlib import Path

root = Path(sys.argv[1])
cc_ver = subprocess.check_output([sys.argv[2], "--version"], text=True).splitlines()[0]
pin_lines = dict(
    line.split()[:2]
    for line in (root / "c-4837afc.pin").read_text().splitlines()
    if line.strip() and not line.startswith("#")
)
tracked = [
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
]
manifest = {
    "schema": "nanovna-h4-recovery-manifest/1",
    "c_commit": pin_lines["commit"],
    "c_tree": pin_lines["tree"],
    "c_listing_sha256": pin_lines["listing"],
    "target": "NANOVNA_F303",
    "covered_commits": ["f091a82", "95247c4", "c373b72", "0a0134a", "5e425ac"],
    "compiler": cc_ver,
    "files": {rel: hashlib.sha256((root / rel).read_bytes()).hexdigest() for rel in tracked},
}
(root / "fixtures/MANIFEST.json").write_text(json.dumps(manifest, indent=2) + "\n", encoding="utf-8")
PY
}

case "$cmd" in
    regen)
        tmp=$(mktemp -d "$BUILD_BASE/regen.XXXXXXXX")
        trap 'rm -rf "$tmp"' EXIT
        run_once "$tmp"
        mkdir -p "$here/fixtures"
        cp "$tmp/h4-4837afc-i2c-v2.json" "$here/fixtures/h4-4837afc-i2c-v2.json"
        cp "$tmp/h4-4837afc-rf-dma-recovery.json" "$here/fixtures/h4-4837afc-rf-dma-recovery.json"
        write_manifest
        python3 -B "$here/py/verify.py" --manifest "$here/fixtures/MANIFEST.json"
        echo "Regenerated H4 4837afc fixtures and MANIFEST.json."
        ;;
    controls)
        python3 -B "$here/py/controls.py"
        ;;
    check)
        r1=$(mktemp -d "$BUILD_BASE/run1.XXXXXXXX")
        r2=$(mktemp -d "$BUILD_BASE/run2.XXXXXXXX")
        trap 'rm -rf "$r1" "$r2"' EXIT
        run_once "$r1"
        run_once "$r2"
        for f in h4-4837afc-i2c-v2.json h4-4837afc-rf-dma-recovery.json; do
            cmp -s "$r1/$f" "$r2/$f" || { echo "FAIL: nondeterministic $f" >&2; exit 1; }
            python3 -B "$here/py/verify.py" --fixture "$here/fixtures/$f" --candidate "$r1/$f"
            cmp -s "$here/fixtures/$f" "$r1/$f" || { echo "FAIL: fixture $f out of date" >&2; exit 1; }
        done
        python3 -B "$here/py/verify.py" --manifest "$here/fixtures/MANIFEST.json"
        python3 -B "$here/py/controls.py"
        echo "H4 4837afc RF/DMA recovery oracle check PASSED (2 clean deterministic runs + manifest + 2 pos / 15 neg controls)."
        ;;
    *)
        echo "usage: $0 [regen|check|controls]" >&2
        exit 2
        ;;
esac
