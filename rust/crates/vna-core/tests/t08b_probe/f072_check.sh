#!/usr/bin/env bash
# Compare the port's frames and trace values with the F072 image under Unicorn:
# see f072_frames.py and f072_values.py. The image is the baseline C build.
#   f072_check.sh [H.elf]
set -euo pipefail

here=$(cd "$(dirname "$0")" && pwd)
rust=$(cd "$here/../../../.." && pwd)
baseline=$("$rust/checks/c-baseline")
elf=${1:-$HOME/.cache/build/nanovna-rust-port/t03-cb6427c/f072/H.elf}
out=${T08B_CHECK_DIR:-$HOME/.cache/build/nanovna-rust-port/t08b-f072}
export CARGO_TARGET_DIR=${CARGO_TARGET_DIR:-$HOME/.cache/build/nanovna-rust-port/rp-t08b}
mkdir -p "$out"

# Runs one of the ignored tests that writes the port's side of a comparison.
dump() {
    if ! (cd "$rust" && T08B_FRAMES="$out/frames" T08B_VALUES="$out/values" cargo test --quiet \
        --locked -p vna-core --test t08b_frames -- --ignored --nocapture --exact "$1") \
        >"$out/dump.log" 2>&1; then
        cat "$out/dump.log" >&2
        return 1
    fi
    grep -q '^test result: ok. 1 passed' "$out/dump.log"
    grep -E 'states had|results loaded|against the image' "$out/dump.log" || true
}
unicorn() {
    uv run --offline --quiet --with unicorn python3 "$@"
}

# The math of the frame comparison: the host library the port also calls.
cc -std=c11 -O2 -ffp-contract=off -funsigned-char -fshort-enums -fwrapv -fsingle-precision-constant \
    -fPIC -shared -fvisibility=hidden -Wl,-Bsymbolic -ffunction-sections -fdata-sections \
    -Wl,--gc-sections -Wno-int-to-pointer-cast -I"$baseline/tests/host/stubs" -I"$baseline" \
    -I"$baseline/NANOVNA_STM32_F072" "$rust/crates/vna-core/src/plot/oracle.c" -o "$out/oracle.so" -lm

echo "image: $(sha256sum "$elf" | cut -c1-16) $elf"
dump dump_values
unicorn "$here/f072_values.py" "$elf" "$out/values"
dump dump_frames
unicorn "$here/f072_frames.py" formats "$elf" "$out/frames"
T08B_FORMATS="$out/frames.formats" dump dump_frames
grep -q 'formatter results loaded' "$out/dump.log"
grep -q 'landed formatter against the image' "$out/dump.log"
unicorn "$here/f072_frames.py" compare "$elf" "$out/frames" "$out/oracle.so"
# Negative control: one changed pixel must be found.
if T08B_CORRUPT=1 T08B_STATES=2 unicorn "$here/f072_frames.py" compare "$elf" "$out/frames" \
    "$out/oracle.so" >"$out/negative.txt"; then
    echo "negative control not detected" >&2
    exit 1
fi
grep -q '^2 states, .*; 1 states differ' "$out/negative.txt"
echo "negative control detected: $(grep -m1 -o '1 pixels, first.*]' "$out/negative.txt")"
