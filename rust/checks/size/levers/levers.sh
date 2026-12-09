#!/usr/bin/env bash
# T13a lever measurements for rust/checks/size/RESULTS.md. Scratch only: this
# changes no workspace file, profile or rust/rust-toolchain.toml.
#
#   levers.sh setup            git archive and clones of the measured commits
#   levers.sh boot LABEL...    build agent-3611's boot image (T01) per lever and size it
#   levers.sh e2 VARIANT...    T04's E2 cycle model and exact check per variant
#   levers.sh table PROBE...   size.py table for every build configuration
#   levers.sh project          size.py project for every lever and combination
#   levers.sh probeflash       T04's probe in the E2 variants that no table covers
#
# Boot labels:  stable-z stable-s stable-builtins nightly nightly-nofp
#               nightly-nofp-builtins nightly-nofp-s
# E2 variants:  base crate-o2 nightly-plain nightly-fn-speed nightly-a
#               nightly-a-fn-speed nightly-ab nightly-ab-fn-speed
#
# S is the scratch root (default ~/.cache/build/nanovna-rust-port/t13a), C_ELF
# the C baseline built with --emit-relocs (README.md, Validation). Everything
# runs offline; the only download is the rustup toolchain in
# rust/toolchain/nightly-size.toml.
set -uo pipefail
HERE=$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)
RUST=$(cd "$HERE/../../.." && pwd)
REPO=${REPO:-$(git -C "$RUST" rev-parse --show-toplevel)}
S=${S:-$HOME/.cache/build/nanovna-rust-port/t13a}
C=${C_ELF:-$S/c-cb6427c-relocs/f072/H.elf}
SIZE=(python3 "$RUST/checks/size/size.py")
N=nightly-2026-12-07
T01=ad90eec  # agent-3611's boot image: rust/run build-h
T04=e24b4b9  # T04 math and DSP with the E2 model: tests/math_dsp_oracle/run e2
NFLAGS=$'-Zunstable-options\x1f-Cpanic=immediate-abort\x1f-Zlocation-detail=none'
STD=(-Zbuild-std=core,compiler_builtins -Zbuild-std-features=optimize_for_size,compiler-builtins-mem)
STD_ENV=(CARGO_UNSTABLE_BUILD_STD=core,compiler_builtins
         CARGO_UNSTABLE_BUILD_STD_FEATURES=optimize_for_size,compiler-builtins-mem
         "CARGO_ENCODED_RUSTFLAGS=$NFLAGS")
export UV_OFFLINE=1 CARGO_NET_OFFLINE=true
mkdir -p "$S/work"

setup() {
  if [[ ! -e $S/src/t01/.complete ]]; then
    mkdir -p "$S/src/t01"
    git -C "$REPO" archive "$T01" | tar -x -C "$S/src/t01" && touch "$S/src/t01/.complete"
  fi
  local v
  for v in "" -o2 -fn; do
    [[ -d $S/clone-t04$v ]] && continue
    git clone --quiet --shared --no-checkout "$REPO" "$S/clone-t04$v"
    git -C "$S/clone-t04$v" checkout --quiet --detach "$T04"
  done
  git -C "$S/clone-t04-o2" diff --quiet && git -C "$S/clone-t04-o2" apply "$HERE/t04-crate-o2.patch"
  git -C "$S/clone-t04-fn" diff --quiet && git -C "$S/clone-t04-fn" apply "$HERE/t04-optimize-speed.patch"
  mkdir -p "$S/nofp-bin" && ln -sfn "$HERE/cargo-nofp" "$S/nofp-bin/cargo"
  echo "setup: $S/src/t01 ($T01), $S/clone-t04{,-o2,-fn} ($T04), $S/nofp-bin/cargo"
}

boot() {
  local label
  for label in "$@"; do (
    cd "$S/src/t01/rust" || exit 1
    export CARGO_PROFILE_RELEASE_DEBUG=line-tables-only CARGO_TARGET_DIR=$S/target/boot-$label
    local base=(build --locked --offline --release --package nanovna-h) cmd
    case $label in
      stable-z) cmd=(cargo "${base[@]}" --target thumbv6m-none-eabi) ;;
      stable-s) export CARGO_PROFILE_RELEASE_OPT_LEVEL=s; cmd=(cargo "${base[@]}" --target thumbv6m-none-eabi) ;;
      stable-builtins) export VNA_ARITHMETIC=builtins; cmd=(cargo "${base[@]}" --target thumbv6m-none-eabi) ;;
      nightly)
        # CARGO_ENCODED_RUSTFLAGS replaces the target rustflags of rust/.cargo/config.toml: keep its one flag.
        export CARGO_ENCODED_RUSTFLAGS=$'-Clinker-flavor=ld.lld\x1f'"$NFLAGS"
        cmd=(cargo "+$N" "${base[@]}" --target thumbv6m-none-eabi "${STD[@]}") ;;
      nightly-nofp|nightly-nofp-builtins|nightly-nofp-s)
        export CARGO_ENCODED_RUSTFLAGS=$'-Clinker-flavor=ld.lld\x1f'"$NFLAGS"
        export CARGO_TARGET_THUMBV6M_NONE_EABI_NOFP_LINKER=$S/src/t01/rust/backend/retained-lld
        [[ $label == *builtins ]] && export VNA_ARITHMETIC=builtins
        [[ $label == *-s ]] && export CARGO_PROFILE_RELEASE_OPT_LEVEL=s
        cmd=(cargo "+$N" "${base[@]}" --target "$RUST/toolchain/thumbv6m-none-eabi-nofp.json" "${STD[@]}"
             -Zjson-target-spec) ;;
      *) echo "boot: unknown label $label" >&2; exit 2 ;;
    esac
    "${cmd[@]}" > "$S/boot-$label.log" 2>&1 || { echo "$label: build failed, see $S/boot-$label.log" >&2; exit 1; }
    local elf
    elf=$(ls "$CARGO_TARGET_DIR"/thumbv6m-none-eabi*/release/nanovna-h)
    "${SIZE[@]}" rust "$elf" --map auto --json "$S/work/boot-$label.json" > "$S/work/boot-$label.txt" 2>&1
    echo "$label: $(head -1 "$S/work/boot-$label.txt")"
  ); done
}

e2() {
  local v clone env dir
  for v in "$@"; do
    clone=clone-t04 env=()
    case $v in
      base) ;;
      crate-o2) clone=clone-t04-o2 ;;
      nightly-plain) env=(RUSTUP_TOOLCHAIN=$N) ;;
      nightly-fn-speed) clone=clone-t04-fn env=(RUSTUP_TOOLCHAIN=$N) ;;
      nightly-a) env=(RUSTUP_TOOLCHAIN=$N "${STD_ENV[@]}") ;;
      nightly-a-fn-speed) clone=clone-t04-fn env=(RUSTUP_TOOLCHAIN=$N "${STD_ENV[@]}") ;;
      nightly-ab) env=("PATH=$S/nofp-bin:$PATH" RUSTUP_TOOLCHAIN=$N "${STD_ENV[@]}") ;;
      nightly-ab-fn-speed) clone=clone-t04-fn env=("PATH=$S/nofp-bin:$PATH" RUSTUP_TOOLCHAIN=$N "${STD_ENV[@]}") ;;
      *) echo "e2: unknown variant $v" >&2; continue ;;
    esac
    dir=$S/$clone/rust/crates/vna-core/tests/math_dsp_oracle
    (cd "$dir" && env "ORACLE_DIR=$S/oracle-t04-$v" "${env[@]}" ./run e2) > "$S/t04-e2-$v.log" 2>&1
    echo "e2 exit $?" >> "$S/t04-e2-$v.log"
    (cd "$dir" && env "ORACLE_DIR=$S/oracle-t04-$v" "${env[@]}" ./run check) > "$S/t04-check-$v.log" 2>&1
    echo "check exit $?" >> "$S/t04-check-$v.log"
    echo "== $v"
    grep -E 'Rust/C, worst block|time, bound|stack below|e2 exit' "$S/t04-e2-$v.log"
    tail -2 "$S/t04-check-$v.log"
  done
}

# label | size.py table arguments
CONFIGS=(
  "stable|--config stable"
  "stable-libgcc|--config stable --runtime libgcc"
  "stable-s|--config stable --opt-level s"
  "stable-s-libgcc|--config stable --opt-level s --runtime libgcc"
  "nightly-libgcc|--config nightly --runtime libgcc"
  "nightly|--config nightly"
  "nightly-nofp|--config nightly-nofp"
  "nightly-nofp-libgcc|--config nightly-nofp --runtime libgcc"
  "nightly-nofp-s|--config nightly-nofp --opt-level s"
  "nightly-nofp-s-libgcc|--config nightly-nofp --opt-level s --runtime libgcc"
)

table() {
  local probes=() p entry label tag
  for p in "$@"; do probes+=(--probe "$p"); done
  tag=$(IFS=_; echo "${*:-all}")
  for entry in "${CONFIGS[@]}"; do
    label=${entry%%|*}
    # shellcheck disable=SC2086  # the arguments column is split on purpose
    "${SIZE[@]}" table ${entry#*|} --label "$label" "${probes[@]}" --c-elf "$C" --detail \
      --json "$S/work/table-$label-$tag.json" > "$S/work/table-$label-$tag.txt" 2>&1
    echo "$label exit $?: $S/work/table-$label-$tag.txt"
  done
}

# lever | table label | boot label (reference boot image: stable-z)
# Each boot image is paired with tables of the same arithmetic runtime (the helper gap is by name).
PROJECTIONS=(
  "stable|stable-libgcc|stable-z"
  "a|nightly-libgcc|nightly"
  "a+b|nightly-nofp-libgcc|nightly-nofp"
  "c|stable|stable-builtins"
  "d|stable-s-libgcc|stable-s"
  "a+b+c|nightly-nofp|nightly-nofp-builtins"
  "a+b+d|nightly-nofp-s-libgcc|nightly-nofp-s"
)

project() {
  local tag=${1:-all} entry lever rest label bootlabel tables
  for entry in "${PROJECTIONS[@]}"; do
    IFS='|' read -r lever label bootlabel <<< "$entry"
    # shellcheck disable=SC2206
    tables=($S/work/table-$label-$tag.json)
    echo "== $lever (table $label, boot image $bootlabel)"
    "${SIZE[@]}" project "${tables[@]}" --c-elf "$C" --boot "$S/work/boot-$bootlabel.json" \
      --boot-ref "$S/work/boot-stable-z.json" --json "$S/work/project-$lever.json"
  done
}

cmd=${1:-}
shift || true
probeflash() {
  # Module totals for the E2 table's probe-flash column: vna-core at opt-level 2, and the
  # #[optimize(speed)] tree (setup's clone-t04-fn) under levers a and a+b.
  local spec label rest
  for spec in "stable-o2|--config stable --crate-opt vna-core=2" \
              "nightly-fn|--config nightly --tree-dir t04=$S/clone-t04-fn" \
              "nightly-nofp-fn|--config nightly-nofp --tree-dir t04=$S/clone-t04-fn"; do
    label=${spec%%|*} rest=${spec#*|}
    # shellcheck disable=SC2086  # the arguments column is split on purpose
    "${SIZE[@]}" table $rest --label "$label" --probe t04 --c-elf "$C" \
      --json "$S/work/t04-flash-$label.json" > "$S/work/t04-flash-$label.txt" 2>&1
    echo "$label exit $?: $(sed -n 3p "$S/work/t04-flash-$label.txt")"
  done
}

case $cmd in
  setup|boot|e2|table|project|probeflash) "$cmd" "$@" ;;
  *) sed -n '2,20p' "$0"; exit 2 ;;
esac
