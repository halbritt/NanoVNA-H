//! Draft build script: put link_f303.x and invariants.ld on the linker
//! search path the cortex-m-rt way (copies in OUT_DIR, `-L` + `-T`).
//! Nothing here runs in the retained workspace; this package is not a
//! workspace member yet (see Cargo.toml and README.md).
use std::env;
use std::fs;
use std::path::PathBuf;

fn main() {
    let manifest = PathBuf::from(env::var_os("CARGO_MANIFEST_DIR").unwrap());
    let out = PathBuf::from(env::var_os("OUT_DIR").unwrap());
    for file in ["link_f303.x", "invariants.ld"] {
        fs::copy(manifest.join(file), out.join(file)).unwrap();
        println!("cargo::rerun-if-changed={}", manifest.join(file).display());
    }
    // Only the final firmware binary takes the board script. The binary
    // target does not exist until L4 adds src/main.rs; emitting
    // link-arg-bin for a missing bin is a hard Cargo error, so gate the
    // wiring on that file appearing. This check is the switch L4 flips.
    println!("cargo::rustc-link-search={}", out.display());
    println!(
        "cargo::rerun-if-changed={}",
        manifest.join("src/main.rs").display()
    );
    if manifest.join("src/main.rs").is_file() {
        println!("cargo::rustc-link-arg-bin=nanovna-h4-embassy=-Tlink_f303.x");
        // Keep the layout-bearing statics live in the P3 slice even
        // before their drivers exist, as the retained build does for
        // spi_buffer (rust/boards/build.rs:194-195).
        println!("cargo::rustc-link-arg-bin=nanovna-h4-embassy=-uspi_buffer");
        println!("cargo::rustc-link-arg-bin=nanovna-h4-embassy=-uaudio_dma");
    }
}
