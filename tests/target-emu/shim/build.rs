fn main() {
    let dir = std::env::var("CARGO_MANIFEST_DIR").unwrap();
    println!("cargo::rustc-link-arg=-T{dir}/shim.ld");
    println!("cargo::rerun-if-changed=shim.ld");
    println!("cargo::rustc-link-arg=--undefined=emu_entry");

    if std::env::var_os("CARGO_FEATURE_STORAGE").is_some() {
        for sym in [
            "emu_checksum_step",
            "emu_storage_sizes",
            "emu_layout_entry",
            "emu_constant",
            "emu_device_check_slot",
            "emu_device_check_config",
            "emu_device_read_slot0_field",
            "emu_device_read_config_field",
        ] {
            println!("cargo::rustc-link-arg=--undefined={sym}");
        }
    }

    if std::env::var_os("CARGO_FEATURE_MATH_DSP").is_some() {
        for sym in [
            "emu_sincosf",
            "emu_dsp_table",
            "emu_dsp_audio_adc_freq",
            "emu_f072_acc_reset",
            "emu_f072_acc_process",
            "emu_f072_acc_read",
            "emu_f303_acc_reset",
            "emu_f303_acc_process",
            "emu_f303_acc_read",
            "emu_f303_acc_read_f32",
            "emu_gamma_f072",
            "emu_gamma_f303",
        ] {
            println!("cargo::rustc-link-arg=--undefined={sym}");
        }
    }

    // On thumbv6m, link the firmware's libgcc soft-float object files ahead of
    // compiler-builtins' weak definitions (ledger e1-arithmetic-rule).
    println!("cargo::rerun-if-env-changed=EMU_EXTRA_OBJECTS");
    for obj in std::env::var("EMU_EXTRA_OBJECTS")
        .unwrap_or_default()
        .split_whitespace()
    {
        println!("cargo::rustc-link-arg={obj}");
    }
}
