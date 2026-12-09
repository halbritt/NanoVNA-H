fn main() {
    let dir = std::env::var("CARGO_MANIFEST_DIR").unwrap();
    println!("cargo::rustc-link-arg=-T{dir}/probe.ld");
    println!("cargo::rerun-if-changed=probe.ld");

    // The harness calls the probe's exports by symbol; keep them all.
    println!("cargo::rustc-link-arg-bin=math-dsp-probe=--no-gc-sections");

    // The size binary is linked like firmware: only what its exports reach.
    for symbol in [
        "sz_sqrtf",
        "sz_cbrtf",
        "sz_logf",
        "sz_log10f_x_10",
        "sz_expf",
        "sz_atan2f_deg",
        "sz_sincosf",
        "sz_fft",
        "sz_process",
        "sz_gamma",
        "sz_generate_table",
        "sz_reset",
        "sz_window",
    ] {
        println!("cargo::rustc-link-arg-bin=size=--undefined={symbol}");
    }
    println!("cargo::rerun-if-env-changed=SIZE_MAP");
    if let Ok(map) = std::env::var("SIZE_MAP") {
        println!("cargo::rustc-link-arg-bin=size=-Map={map}");
    }

    // Objects to link ahead of compiler-builtins' weak definitions, e.g. the
    // libgcc float routines the firmware keeps (see ../run).
    println!("cargo::rerun-if-env-changed=PROBE_EXTRA_OBJECTS");
    for object in std::env::var("PROBE_EXTRA_OBJECTS")
        .unwrap_or_default()
        .split_whitespace()
    {
        println!("cargo::rustc-link-arg={object}");
    }
}
