#!/usr/bin/env bash
# T02 C reference oracle: build the C baseline into the host and ARM oracles
# and generate the fixtures in rust/fixtures.
#
#   run.sh regen           build, generate, replace rust/fixtures
#   run.sh check           two clean builds and generations; both must be
#                          byte-identical to each other and match rust/fixtures
#                          plus recorded full-set FFT digests; then controls
#   run.sh fft-full [DIR]  build once and write the full 838-row FFT vectors
#                          (291 F072 + 547 F303) to DIR, checking MANIFEST digests
#   run.sh controls        build once and run the negative controls only
#   run.sh build           build once (for debugging)
#
# Environment (all optional):
#   REFC_BUILD_DIR  build root  (default ~/.cache/build/nanovna-rust-port/reference-c/<worktree>)
#   REFC_VENV       Python venv (default ~/.cache/nanovna-rust-port/reference-c/venv-<requirements hash>)
#   ARM_GCC_BIN     GNU Arm Embedded 8-2018-q4-major bin directory
#   REFC_JOBS       make -j value (default 3: the campaign host rule allows 3 parallel jobs per session)
set -euo pipefail

# --- pinned inputs ---------------------------------------------------------
# The baseline commit is the one rust/checks/c-baseline.pin names; the facts
# below were recorded for this commit, and run.sh stops if the pin names another.
C_BASELINE=cb6427c9c20002ebe26efd55808e50daee837bce
C_VERSION=1.2.50-37-gcb6427c            # VERSION string of the baseline images
SOURCE_DATE_EPOCH=1796754994            # committer time of C_BASELINE (images embed __DATE__/__TIME__)
IMAGE_SHA256_F072=87858bc2ef8eb3e6d0f6618e4d4baaa6a2cf094024c75bd107204ce4a09c52ca   # H.bin  (docs/rust-port/BASELINE.md)
IMAGE_SHA256_F303=27f04d97de38d83ed37bd26868fda08506741401e0ba5407b1a5f63777c3d1af   # H4.bin (docs/rust-port/BASELINE.md)
ARM_GCC_VERSION='arm-none-eabi-gcc (GNU Tools for Arm Embedded Processors 8-2018-q4-major) 8.2.1 20181213 (release) [gcc-8-branch revision 267074]'
export SOURCE_DATE_EPOCH

here=$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)
repo=$(git -C "$here" rev-parse --show-toplevel)
build_root=${REFC_BUILD_DIR:-$HOME/.cache/build/nanovna-rust-port/reference-c/$(basename "$repo")}
arm_bin=${ARM_GCC_BIN:-$HOME/.cache/toolchains/gcc-arm-none-eabi-8-2018-q4-major/bin}
req_hash=$(sha256sum "$here/requirements.txt" | cut -c1-12)
venv=${REFC_VENV:-$HOME/.cache/nanovna-rust-port/reference-c/venv-$req_hash}
jobs=${REFC_JOBS:-3}
host_cc=cc
# -ffp-contract=off comes after -ffast-math, which would set it to fast; -funsigned-char
# matches ARM's unsigned plain char, and -fshort-enums the images' enum size
# (Tag_ABI_enum_size: small).  oracle_core.c fails to compile without any of them.
host_cflags=(-std=c11 -O2 -fno-inline-small-functions -ffast-math -fsingle-precision-constant
             -ffp-contract=off -funsigned-char -fshort-enums
             -fno-reorder-blocks -fwrapv -fno-strict-aliasing -fPIC -shared -Wl,-z,defs
             -Wall -Werror -Wno-unused-function -Wno-unused-variable -Wno-unused-but-set-variable)

die() { echo "run.sh: $*" >&2; exit 1; }

case "$build_root" in /tmp/*) die "build directory must not be under /tmp: $build_root" ;; esac

# The C firmware sources and ChibiOS come from the pinned, read-only copies
# that rust/checks/c-baseline prints, never from the working tree or from a
# private archive.
c_baseline_helper=$repo/rust/checks/c-baseline
pin_commit=$(awk '$1 == "commit" { print $2 }' "$repo/rust/checks/c-baseline.pin")
chibios_listing=$(awk '$1 == "chibios" { print $2 }' "$repo/rust/checks/c-baseline.pin")
[ "$pin_commit" = "$C_BASELINE" ] \
  || die "rust/checks/c-baseline.pin names ${pin_commit:-no commit}, but the facts in run.sh (VERSION string, SOURCE_DATE_EPOCH, image hashes) are for $C_BASELINE: re-baseline tests/reference-c"

check_tools() {
  [ -x "$arm_bin/arm-none-eabi-gcc" ] || die "missing $arm_bin/arm-none-eabi-gcc (set ARM_GCC_BIN)"
  local v
  v=$("$arm_bin/arm-none-eabi-gcc" --version | head -n 1)
  [ "$v" = "$ARM_GCC_VERSION" ] || die "unexpected ARM GCC: $v"
  [ "$(uname -m)" = x86_64 ] || die "the host oracle is validated on x86-64 only"
}

setup_venv() {
  if [ ! -x "$venv/bin/python" ] || [ ! -f "$venv/.refc-installed" ]; then
    rm -rf "$venv"
    mkdir -p "$(dirname "$venv")"
    python3 -m venv "$venv"
    "$venv/bin/python" -I -m pip install --quiet --disable-pip-version-check \
      --require-hashes --no-deps -r "$here/requirements.txt"
    touch "$venv/.refc-installed"
  fi
}

py() { "$venv/bin/python" -I -B "$@"; }

# Link the build directory to the pinned copies: <dir>/src to the C baseline
# tree and <dir>/chibios to its ChibiOS sources.  Nothing is copied or
# unpacked here; the firmware makefile writes only under BUILDDIR, and the
# host build writes only under its output directory.
materialize() {
  local b=$1 base chibios
  base=$("$c_baseline_helper") || die "rust/checks/c-baseline failed"
  chibios=$("$c_baseline_helper" chibios) || die "rust/checks/c-baseline chibios failed"
  [ -f "$base/vna_math.c" ] || die "rust/checks/c-baseline printed $base, which holds no vna_math.c"
  [ -d "$chibios/os" ] || die "rust/checks/c-baseline chibios printed $chibios, which holds no os/"
  ln -s "$base" "$b/src"
  ln -s "$chibios" "$b/chibios"
}

build_arm() {   # build_arm <src> <chibios> <F072|F303> <outdir>
  local src=$1 chibios=$2 target=$3 out=$4 name
  [ "$target" = F072 ] && name=H || name=H4
  PATH="$arm_bin:$PATH" make -C "$src" -j"$jobs" TARGET="$target" VERSION="$C_VERSION" CHIBIOS="$chibios" \
    BUILDDIR="$out" USE_VERBOSE_COMPILE=yes > "$out.log" 2>&1 || { tail -n 30 "$out.log"; die "ARM build $target failed"; }
  local want
  [ "$target" = F072 ] && want=$IMAGE_SHA256_F072 || want=$IMAGE_SHA256_F303
  echo "$want  $out/$name.bin" | sha256sum --check --quiet - \
    || die "$target image $out/$name.bin differs from the baseline image hash"
  # Struct layout as compiled by the production ARM compiler: arm/layout.c
  # compiled with the exact command line the build used for main.c.
  PATH="$arm_bin:$PATH" py "$here/py/armcc_like.py" "$out.log" main.c "$src" \
    "$here/arm/layout.c" "$out/layout.o" "-I$here/host"
}

build_arm_fft() { # build_arm_fft <src> <arm_log> <arm_outdir> <outdir>
  local src=$1 log=$2 arm_dir=$3 out=$4
  rm -rf "$out"
  mkdir -p "$out"
  py - "$src/vna_math.c" "$out/vna_math.c" <<'PY'
import sys
with open(sys.argv[1], encoding="utf-8") as fh:
    text = fh.read()
old = "{0x0, 0x8, 0x4, 0xC, 0x2, 0xA, 0x6, 0xE, 0x1, 0x9, 0x3, 0xB, 0x5, 0xD, 0x7, 0xF}"
new = "{0x0, 0x8, 0x4, 0xC, 0x2, 0xA, 0x6, 0xE, 0x1, 0x9, 0x5, 0xD, 0x3, 0xB, 0x7, 0xF}"
if text.count(old) != 1:
    sys.exit("build_arm_fft: expected rev_nibble defect table once in vna_math.c")
with open(sys.argv[2], "w", encoding="utf-8", newline="\n") as fh:
    fh.write(text.replace(old, new, 1))
PY
  PATH="$arm_bin:$PATH" py "$here/py/armcc_like.py" "$log" vna_math.c "$src" \
    "$out/vna_math.c" "$out/vna_math.o" "-I$src"
  PATH="$arm_bin:$PATH" py "$here/py/armcc_like.py" --link "$log" "$src" \
    "$arm_dir/obj/vna_math.o" "$out/vna_math.o" "$out/H-fft.elf" "$out/H-fft.map"
  "$arm_bin/arm-none-eabi-objcopy" -O binary "$out/H-fft.elf" "$out/H-fft.bin"
}

build_host() {  # build_host <src> <F072|F303> <outdir>
  local src=$1 target=$2 out=$3 defs board
  if [ "$target" = F072 ]; then
    defs=(-DARM_MATH_CM0); board=NANOVNA_STM32_F072
  else
    defs=(-DARM_MATH_CM4 -DNANOVNA_F303); board=NANOVNA_STM32_F303
  fi
  mkdir -p "$out/overlay"
  # dsp.c includes "dsp.h" (the SMLAL intrinsics) relative to its own
  # directory: compile a byte-identical copy next to the host model of dsp.h.
  cp "$src/dsp.c" "$out/overlay/dsp.c"
  cmp -s "$src/dsp.c" "$out/overlay/dsp.c" || die "dsp.c copy differs"
  [ "$target" = F303 ] && cp "$here/host/shim/dsp.h" "$out/overlay/dsp.h"
  "$host_cc" "${host_cflags[@]}" "${defs[@]}" -DVERSION="\"$C_VERSION\"" -DVNA_AUTO_SELECT_RTC_SOURCE \
    -I"$out/overlay" -I"$here/host/stubs" -I"$here/host" -I"$src" -I"$src/$board" \
    -o "$out/liboracle_core.so" "$here/host/oracle_core.c" -lm 2> "$out/cc.log" \
    || { cat "$out/cc.log"; die "host build $target failed"; }
  [ ! -s "$out/cc.log" ] || { cat "$out/cc.log"; die "host build $target produced diagnostics"; }
}

build() {       # build <dir>: a clean build of everything gen.py needs
  local b=$1
  rm -rf "$b"
  mkdir -p "$b"
  materialize "$b"
  for t in F072 F303; do
    build_arm "$b/src" "$b/chibios" "$t" "$b/arm-$t"
    build_host "$b/src" "$t" "$b/host-$t"
  done
  build_arm_fft "$b/src" "$b/arm-F072.log" "$b/arm-F072" "$b/fft-F072"
  {
    echo "c_baseline=$C_BASELINE"
    echo "c_version=$C_VERSION"
    echo "source_date_epoch=$SOURCE_DATE_EPOCH"
    echo "chibios_listing_sha256=$chibios_listing"
    echo "arm_gcc=$ARM_GCC_VERSION"
    echo "host_cc=$("$host_cc" --version | head -n 1)"
    echo "host_cflags=${host_cflags[*]}"
    echo "python=$("$venv/bin/python" -V 2>&1)"
    echo "requirements_sha256=$(sha256sum "$here/requirements.txt" | cut -d' ' -f1)"
    echo "fft_vna_math_sha256=$(sha256sum "$b/fft-F072/vna_math.c" | cut -d' ' -f1)"
    echo "fft_bin_sha256=$(sha256sum "$b/fft-F072/H-fft.bin" | cut -d' ' -f1)"
  } > "$b/build-info.txt"
}

generator_tree() {
  # Content address of the generator (tests/reference-c) as git would store
  # it, computed from the working tree with a private index.
  local idx="$build_root/generator.index"
  rm -f "$idx"
  GIT_INDEX_FILE=$idx git -C "$repo" add -- tests/reference-c
  GIT_INDEX_FILE=$idx git -C "$repo" write-tree --prefix=tests/reference-c/
  rm -f "$idx"
}

generate() {    # generate <build dir> <out dir> [full fft dir]
  local b=$1 out=$2 full=${3:-}
  rm -rf "$out"
  local extra=()
  if [ -n "$full" ]; then
    rm -rf "$full"
    extra=(--fft-full-out "$full")
  fi
  py "$here/py/gen.py" --build "$b" --out "$out" --repo "$repo" \
    --generator-tree "$(generator_tree)" --command "tests/reference-c/run.sh regen" \
    "${extra[@]}"
}

check_fft_commit_budget() {
  local fix=$1
  local sz
  sz=$(( $(wc -c < "$fix/math/fft-F072.vec") + $(wc -c < "$fix/math/fft-F303.vec") ))
  [ "$sz" -le 4000000 ] || die "committed FFT vectors exceed 4000000 bytes: $sz"
}

check_fft_full_digests() {
  local full=$1
  py - "$repo/rust/fixtures/MANIFEST.json" "$full" <<'PY'
import hashlib, json, os, sys
manifest_path, full_dir = sys.argv[1], sys.argv[2]
with open(manifest_path, encoding="utf-8") as fh:
    manifest = json.load(fh)
entries = manifest.get("full_sets", {}).get("math.fft", {})
if not entries:
    sys.exit("MANIFEST.json missing full_sets['math.fft']")
for target in ("F072", "F303"):
    want = entries[target]["sha256"]
    rel = entries[target]["path"]
    path = os.path.join(full_dir, rel)
    with open(path, "rb") as fh:
        got = hashlib.sha256(fh.read()).hexdigest()
    if got != want:
        sys.exit(f"full {rel} sha256 {got} != MANIFEST {want}")
PY
}

mode=${1:-}
case "$mode" in
  build)
    check_tools; setup_venv
    build "$build_root/build"
    echo "built in $build_root/build"
    ;;
  regen)
    check_tools; setup_venv
    build "$build_root/regen"
    generate "$build_root/regen" "$build_root/regen/fixtures" "$build_root/regen/full-fft"
    check_fft_commit_budget "$build_root/regen/fixtures"
    rm -rf "$repo/rust/fixtures"
    mkdir -p "$repo/rust"
    cp -r "$build_root/regen/fixtures" "$repo/rust/fixtures"
    check_fft_full_digests "$build_root/regen/full-fft"
    py "$here/py/verify.py" --fixtures "$repo/rust/fixtures" --self-check
    echo "regenerated $repo/rust/fixtures (full FFT vectors also in $build_root/regen/full-fft)"
    ;;
  fft-full)
    out=${2:-$build_root/fft-full/out}
    case "$out" in /tmp/*) die "fft-full directory must not be under /tmp: $out" ;; esac
    check_tools; setup_venv
    build "$build_root/fft-full"
    generate "$build_root/fft-full" "$build_root/fft-full/fixtures" "$out"
    check_fft_full_digests "$out"
    sha256sum "$out/math/fft-F072.vec" "$out/math/fft-F303.vec"
    echo "fft-full: wrote full 838-row FFT vectors to $out (MANIFEST digests verified)"
    ;;
  check)
    check_tools; setup_venv
    for run in 1 2; do
      build "$build_root/check-$run"
      generate "$build_root/check-$run" "$build_root/check-$run/fixtures" "$build_root/check-$run/full-fft"
    done
    diff -r "$build_root/check-1/fixtures" "$build_root/check-2/fixtures" > /dev/null \
      || die "two generations differ (diff -r $build_root/check-1/fixtures $build_root/check-2/fixtures)"
    diff -r "$build_root/check-1/full-fft" "$build_root/check-2/full-fft" > /dev/null \
      || die "two full FFT generations differ (diff -r $build_root/check-1/full-fft $build_root/check-2/full-fft)"
    diff -r "$build_root/check-1/fixtures" "$repo/rust/fixtures" > /dev/null \
      || die "rust/fixtures is stale or edited: run tests/reference-c/run.sh regen (diff -r $build_root/check-1/fixtures $repo/rust/fixtures)"
    check_fft_commit_budget "$repo/rust/fixtures"
    check_fft_full_digests "$build_root/check-1/full-fft"
    py "$here/py/verify.py" --fixtures "$repo/rust/fixtures" --self-check
    py "$here/py/controls.py" --build "$build_root/check-1" --fixtures "$repo/rust/fixtures"
    echo "check: two clean generations (subsets + full 838-row FFT) are byte-identical and match rust/fixtures + MANIFEST digests; controls passed"
    ;;
  controls)
    check_tools; setup_venv
    build "$build_root/controls"
    py "$here/py/controls.py" --build "$build_root/controls" --fixtures "$repo/rust/fixtures"
    ;;
  *)
    sed -n '2,20p' "$0"
    exit 2
    ;;
esac
