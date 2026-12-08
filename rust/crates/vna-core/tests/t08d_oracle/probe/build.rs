fn main() {
    let dir = std::env::var("CARGO_MANIFEST_DIR").unwrap();
    println!("cargo::rustc-link-arg=-T{dir}/probe.ld");
    println!("cargo::rerun-if-changed=probe.ld");

    // The size binary is linked like firmware: only what its exports reach.
    for symbol in [
        "sz_set_mode",
        "sz_set_flag",
        "sz_prepare",
        "sz_draw",
        "MEASURE",
    ] {
        println!("cargo::rustc-link-arg-bin=size=--undefined={symbol}");
    }
    println!("cargo::rerun-if-env-changed=SIZE_MAP");
    if let Ok(map) = std::env::var("SIZE_MAP") {
        println!("cargo::rustc-link-arg-bin=size=-Map={map}");
    }
    for symbol in ["p_run", "INPUT", "DATA", "OUTPUT"] {
        println!("cargo::rustc-link-arg-bin=probe=--undefined={symbol}");
    }

    // Objects to link ahead of compiler-builtins' weak definitions: the libgcc
    // float routines the firmware keeps (see ../run).
    println!("cargo::rerun-if-env-changed=PROBE_EXTRA_OBJECTS");
    for object in std::env::var("PROBE_EXTRA_OBJECTS")
        .unwrap_or_default()
        .split_whitespace()
    {
        println!("cargo::rustc-link-arg={object}");
    }
}
