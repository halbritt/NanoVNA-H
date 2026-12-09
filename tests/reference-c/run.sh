#!/usr/bin/env bash
# T02 C reference oracle: build the C baseline into the host and ARM oracles
# and generate the fixtures in rust/fixtures.
#
#   run.sh regen     build, generate, replace rust/fixtures
#   run.sh check     two clean builds and generations; both must be
#                    byte-identical to each other and to rust/fixtures;
#                    then the negative controls
#   run.sh controls  build once and run the negative controls only
#   run.sh build     build once (for debugging)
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
CHIBIOS_7Z_SHA256=11eb00d15bc69f29e3f17f1053dc4bb5801ab031656f3e614a07e3d2d0dc21cb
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
# matches ARM's unsigned plain char (oracle_core.c fails to compile without either).
host_cflags=(-std=c11 -O2 -fno-inline-small-functions -ffast-math -fsingle-precision-constant
             -ffp-contract=off -funsigned-char
             -fno-reorder-blocks -fwrapv -fno-strict-aliasing -fPIC -shared -Wl,-z,defs
             -Wall -Werror -Wno-unused-function -Wno-unused-variable -Wno-unused-but-set-variable)

die() { echo "run.sh: $*" >&2; exit 1; }

case "$build_root" in /tmp/*) die "build directory must not be under /tmp: $build_root" ;; esac

# The C firmware sources come from the pinned copy that rust/checks/c-baseline
# prints, never from the working tree or from a private archive.
c_baseline_helper=$repo/rust/checks/c-baseline
pin_commit=$(awk '$1 == "commit" { print $2 }' "$repo/rust/checks/c-baseline.pin")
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

# Materialize the C baseline tree with ChibiOS extracted: a writable copy of
# the pinned copy, because make writes beside the sources.  ChibiOS is an
# empty submodule directory there; its sources come from the pinned copy's
# ChibiOS.7z until the helper offers them.
materialize() {
  local src=$1 base
  base=$("$c_baseline_helper") || die "rust/checks/c-baseline failed"
  [ -f "$base/vna_math.c" ] || die "rust/checks/c-baseline printed $base, which holds no vna_math.c"
  mkdir -p "$src"
  cp -R "$base/." "$src/"
  chmod -R u+w "$src"
  echo "$CHIBIOS_7Z_SHA256  $src/ChibiOS.7z" | sha256sum --check --quiet - \
    || die "ChibiOS.7z does not match its pinned hash"
  rmdir "$src/ChibiOS" 2>/dev/null || true
  py "$here/py/extract7z.py" "$src/ChibiOS.7z" "$src"
}

build_arm() {   # build_arm <src> <F072|F303> <outdir>
  local src=$1 target=$2 out=$3 name
  [ "$target" = F072 ] && name=H || name=H4
  PATH="$arm_bin:$PATH" make -C "$src" -j"$jobs" TARGET="$target" VERSION="$C_VERSION" \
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
  materialize "$b/src"
  for t in F072 F303; do
    build_arm "$b/src" "$t" "$b/arm-$t"
    build_host "$b/src" "$t" "$b/host-$t"
  done
  {
    echo "c_baseline=$C_BASELINE"
    echo "c_version=$C_VERSION"
    echo "source_date_epoch=$SOURCE_DATE_EPOCH"
    echo "chibios_7z_sha256=$CHIBIOS_7Z_SHA256"
    echo "arm_gcc=$ARM_GCC_VERSION"
    echo "host_cc=$("$host_cc" --version | head -n 1)"
    echo "host_cflags=${host_cflags[*]}"
    echo "python=$("$venv/bin/python" -V 2>&1)"
    echo "requirements_sha256=$(sha256sum "$here/requirements.txt" | cut -d' ' -f1)"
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

generate() {    # generate <build dir> <out dir>
  local b=$1 out=$2
  rm -rf "$out"
  py "$here/py/gen.py" --build "$b" --out "$out" --repo "$repo" \
    --generator-tree "$(generator_tree)" --command "tests/reference-c/run.sh regen"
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
    generate "$build_root/regen" "$build_root/regen/fixtures"
    rm -rf "$repo/rust/fixtures"
    mkdir -p "$repo/rust"
    cp -r "$build_root/regen/fixtures" "$repo/rust/fixtures"
    py "$here/py/verify.py" --fixtures "$repo/rust/fixtures" --self-check
    echo "regenerated $repo/rust/fixtures"
    ;;
  check)
    check_tools; setup_venv
    for run in 1 2; do
      build "$build_root/check-$run"
      generate "$build_root/check-$run" "$build_root/check-$run/fixtures"
    done
    diff -r "$build_root/check-1/fixtures" "$build_root/check-2/fixtures" > /dev/null \
      || die "two generations differ (diff -r $build_root/check-1/fixtures $build_root/check-2/fixtures)"
    diff -r "$build_root/check-1/fixtures" "$repo/rust/fixtures" > /dev/null \
      || die "rust/fixtures is stale or edited: run tests/reference-c/run.sh regen (diff -r $build_root/check-1/fixtures $repo/rust/fixtures)"
    py "$here/py/verify.py" --fixtures "$repo/rust/fixtures" --self-check
    py "$here/py/controls.py" --build "$build_root/check-1" --fixtures "$repo/rust/fixtures"
    echo "check: two clean generations are byte-identical and equal rust/fixtures; controls passed"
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
