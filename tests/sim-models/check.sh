#!/usr/bin/env bash
# The shared device models' own tests (README.md).
#
#   tests/sim-models/check.sh [BUILD_DIR]
#
# Builds every test_*.c with every model under the strict host flags plus
# ASan and UBSan, and runs each in a transient user scope: MemoryMax=6G,
# MemorySwapMax=0, a 60 s wall-clock limit enforced by systemd, collected
# however it ends. Build output: BUILD_DIR, default
# ~/.cache/build/nanovna-rust-port/sim-models/<worktree>; never under /tmp.
set -euo pipefail

here=$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)
top=$(git -C "$here" rev-parse --show-toplevel)
die() { echo "check.sh: $*" >&2; exit 1; }
out=$(realpath -m -- "${1:-$HOME/.cache/build/nanovna-rust-port/sim-models/$(basename "$top")}")
for t in /tmp /var/tmp; do case "$out/" in "$(realpath -m $t)"/*) die "the build must not be under $t" ;; esac; done

FLAGS=(-std=c11 -O1 -g -ffp-contract=off -fno-strict-aliasing -fno-stack-protector -U_FORTIFY_SOURCE
       -D_FORTIFY_SOURCE=0 -Wall -Wextra -Werror -fno-omit-frame-pointer -fsanitize=address,undefined)
models=()
for c in "$here"/*.c; do case $(basename "$c") in test_*) ;; *) models+=("$c") ;; esac; done
rm -rf "$out"; mkdir -p "$out"

fail=0 n=0
for t in "$here"/test_*.c; do
  name=$(basename "$t" .c)
  if ! gcc "${FLAGS[@]}" -I"$here" -o "$out/$name" "$t" "${models[@]}" -lm 2> "$out/$name.log"; then
    cat "$out/$name.log" >&2; echo "check.sh: $name does not build" >&2; fail=1; continue
  fi
  if ! systemd-run --user --scope -q --collect -p MemoryMax=6G -p MemorySwapMax=0 -p RuntimeMaxSec=60 \
       -p TimeoutStopSec=5 -- env -i PATH=/usr/bin:/bin ASAN_OPTIONS=detect_leaks=1:abort_on_error=0 \
       UBSAN_OPTIONS=halt_on_error=1:print_stacktrace=1 setarch "$(uname -m)" -R "$out/$name"; then
    echo "check.sh: $name failed" >&2; fail=1
  fi
  n=$((n + 1))
done
[ $fail -eq 0 ] || die "FAIL"
echo "sim-models: $n test programs passed (${#models[@]} models)"
