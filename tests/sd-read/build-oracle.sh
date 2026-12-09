#!/usr/bin/env bash
# Build the historical WI-7 host fixture and the actual SD handler from one
# immutable later-C revision. Count calls at the fixture's FatFs boundaries.
set -euo pipefail
here=$(cd "$(dirname "$0")" && pwd)
case "$1" in
    wire) pin=7f646b9f614db0451a25fcad3620086d3244a929 ;;
    release) pin=4837afc9748ef1850fb997988d2f70001d916ee9 ;;
    *) exit 2 ;;
esac
case "$2" in
    F072) flags=() ;;
    F303) flags=(-DNANOVNA_F303) ;;
    *) exit 2 ;;
esac
out=$3
src=$out/c
mkdir -p "$src"
# Ignore a caller's worktree or index binding, as rust/checks/c-baseline does.
unset $(git rev-parse --local-env-vars)
repository=$(git -C "${NANOVNA_C_BASELINE_REPOSITORY:-$here}" rev-parse --absolute-git-dir)
git --git-dir="$repository" archive "$pin" -- '*.c' '*.h' | tar -x -C "$src"
awk '
  /^int main\(void\)/ { sub(/int main/, "int wi7_test_main") }
  /^void lcd_set_font\(/ { print "#ifndef NANOVNA_F303"; print; print "#endif"; next }
  { print }
  /^FRESULT f_read\(/ { print "  observed_reads++;" }
  /^FRESULT f_close\(/ { print "  observed_closes++;" }
' "$src/tests/host/test_wi7_save_export_import.c" > "$out/wi7.inc"
"${CC:-cc}" -std=c11 -O2 -ffunction-sections -fdata-sections -Wl,--gc-sections \
    -Wno-int-to-pointer-cast "${flags[@]}" -I"$out" -I"$src/tests/host" \
    -I"$src" -I"$src/tests/host/stubs" -I"$src/NANOVNA_STM32_$2" \
    "$here/oracle.c" -lm -o "$out/oracle"
