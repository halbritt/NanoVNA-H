#!/usr/bin/env bash
# Flash cost and static RAM of vna_core::plot on both boards: probe.rs with the
# plot against probe.rs without it, and the plot code attributed per function.
set -euo pipefail

here=$(cd "$(dirname "$0")" && pwd)
core=$(cd "$here/../.." && pwd)
probe=${T08B_PROBE_DIR:-$HOME/.cache/build/nanovna-rust-port/t08b-probe}
arm_bin=${ARM_GCC_BIN:-$HOME/.cache/toolchains/gcc-arm-none-eabi-8-2018-q4-major/bin}

mkdir -p "$probe/src"
cp "$here/probe.rs" "$probe/src/main.rs"
cp "$core/../../Cargo.lock" "$probe/Cargo.lock"
cp "$core/../../rust-toolchain.toml" "$probe/rust-toolchain.toml"
cat >"$probe/Cargo.toml" <<TOML
[package]
name = "t08b-probe"
version = "0.0.0"
edition = "2024"
publish = false

[dependencies]
vna-core = { path = "$core" }
critical-section = "1.2"

[features]
plot = []

[profile.release]
opt-level = "z"
lto = true
codegen-units = 1
panic = "abort"
# Symbols and line info for the attribution; neither changes the code.
debug = 2
strip = false

[workspace]
TOML

cd "$probe"
for target in thumbv6m-none-eabi thumbv7em-none-eabihf; do
    for features in "" plot; do
        CARGO_TARGET_DIR="$probe/target-${features:-base}" \
            RUSTFLAGS="-C link-arg=-e_start" \
            cargo build --offline --quiet --release --target "$target" --features "$features"
    done
    base="$probe/target-base/$target/release/t08b-probe"
    full="$probe/target-plot/$target/release/t08b-probe"
    echo "== $target"
    "$arm_bin/arm-none-eabi-size" "$base" "$full" |
        awk 'NR==2 {t=$1} NR==3 {printf "image growth %d B (text+rodata, with the compiler runtime)\n", $1-t}'
    python3 "$here/attribute.py" "$base" "$full" "$arm_bin"
done
