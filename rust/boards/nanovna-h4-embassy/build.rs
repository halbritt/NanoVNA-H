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
    // The board script is only for the ARM firmware bin.  Host builds
    // (the P1 probe test) compile an empty host `main` shim and must
    // not see the F303 linker script.
    let target = env::var("TARGET").unwrap_or_default();
    if target.starts_with("thumbv7em") && manifest.join("src/main.rs").is_file() {
        println!("cargo::rustc-link-arg-bin=nanovna-h4-embassy=-Tlink_f303.x");
        // Weak DefaultHandler aliases for __INTERRUPTS, and the entry
        // point cortex-m-rt's link.x would set.  Passed here rather
        // than in link_f303.x so P6 raw-lld probes stay self-contained.
        println!("cargo::rustc-link-arg-bin=nanovna-h4-embassy=-Tdevice.x");
        println!("cargo::rustc-link-arg-bin=nanovna-h4-embassy=--entry=Reset");
        // Keep the layout-bearing statics live in the P3 slice even
        // before their drivers exist, as the retained build does for
        // spi_buffer (rust/boards/build.rs:194-195).
        println!("cargo::rustc-link-arg-bin=nanovna-h4-embassy=-uspi_buffer");
        println!("cargo::rustc-link-arg-bin=nanovna-h4-embassy=-uaudio_dma");
        // M7 provenance: emit the release link map beside the build
        // script outputs so checks/embassy-provenance.py can prove
        // zero retained/ChibiOS objects in the Embassy link.
        println!(
            "cargo::rustc-link-arg-bin=nanovna-h4-embassy=--Map={}",
            out.join("firmware.map").display()
        );
    }
}
