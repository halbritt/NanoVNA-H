//! Build script for nanovna-host-sim: compiles the shared plain-C bus models
//! (tests/sim-models/ + optional SIM_MODELS_DIR fallback before agent-3626
//! lands the five T12a models in tests/sim-models/) with strict IEEE flags.
use std::env;
use std::path::{Path, PathBuf};
use std::process::Command;

fn resolve_model(sim_models: &Path, extra: Option<&Path>, file: &str) -> PathBuf {
    // `si5351_decode.*` is owned by T11 in `SIM_MODELS_CANONICAL_DIR`; all other
    // shared C models come from `SIM_MODELS_DIR` first (pinned revision or explicit
    // `--use-tree`) so a stale file in the working tree never shadows the pin.
    if file.starts_with("si5351_decode.") {
        let primary = sim_models.join(file);
        if primary.is_file() {
            return primary;
        }
    }
    if let Some(dir) = extra {
        let pinned = dir.join(file);
        if pinned.is_file() {
            return pinned;
        }
    }
    let fallback = sim_models.join(file);
    if fallback.is_file() {
        return fallback;
    }
    panic!(
        "missing shared C model {file}: checked SIM_MODELS_DIR ({:?}) and {}",
        extra,
        fallback.display()
    );
}

fn main() {
    let manifest_dir = PathBuf::from(env::var("CARGO_MANIFEST_DIR").unwrap());
    let sim_models = env::var("SIM_MODELS_CANONICAL_DIR")
        .map(PathBuf::from)
        .unwrap_or_else(|_| manifest_dir.join("../sim-models"));
    let extra_dir = env::var("SIM_MODELS_DIR").ok().map(PathBuf::from);
    let out_dir = PathBuf::from(env::var("OUT_DIR").unwrap());

    println!("cargo:rerun-if-env-changed=SIM_MODELS_DIR");
    println!("cargo:rerun-if-env-changed=SIM_MODELS_CANONICAL_DIR");
    println!("cargo:rerun-if-env-changed=CC");
    println!("cargo:rustc-check-cfg=cfg(vna_app_audio_le_bytes)");
    println!("cargo:rustc-check-cfg=cfg(vna_app_boot_hooks)");

    if env::var_os("CARGO_FEATURE_INSTRUMENT").is_some() {
        let candidates = [
            manifest_dir.join("../crates/vna-app/src/lib.rs"),
            manifest_dir.join("../../rust/crates/vna-app/src/lib.rs"),
        ];
        if let Some(lib_rs) = candidates.into_iter().find(|p| p.is_file()) {
            println!("cargo:rerun-if-changed={}", lib_rs.display());
            let src = std::fs::read_to_string(&lib_rs)
                .unwrap_or_else(|e| panic!("read {}: {e}", lib_rs.display()));
            if src.contains("&mut [[u8; 2]; 192]") {
                println!("cargo:rustc-cfg=vna_app_audio_le_bytes");
            }
            if src.contains("fn start_console(") && src.contains("fn start(&mut self)") {
                println!("cargo:rustc-cfg=vna_app_boot_hooks");
            }
        }
    }

    let sources = [
        ("si5351_decode.c", "si5351_decode.h"),
        ("lcd_ili9341.c", "lcd_ili9341.h"),
        ("i2c_bus.c", "i2c_bus.h"),
        ("tone_dut.c", "tone_dut.h"),
        ("flash.c", "flash.h"),
        ("cdc_pipe.c", "cdc_pipe.h"),
    ];

    let cc = env::var("CC").unwrap_or_else(|_| "cc".to_string());
    let mut objs = Vec::with_capacity(sources.len() + 1);
    let mut include_dirs = Vec::new();

    for (src_name, hdr_name) in sources {
        let src = resolve_model(&sim_models, extra_dir.as_deref(), src_name);
        let hdr = resolve_model(&sim_models, extra_dir.as_deref(), hdr_name);
        println!("cargo:rerun-if-changed={}", src.display());
        println!("cargo:rerun-if-changed={}", hdr.display());
        let parent = hdr.parent().unwrap().to_path_buf();
        if !include_dirs.contains(&parent) {
            include_dirs.push(parent);
        }
        let obj = out_dir.join(src_name.replace(".c", ".o"));
        let status = Command::new(&cc)
            .args([
                "-std=c11",
                "-O2",
                "-fno-fast-math",
                "-ffp-contract=off",
                "-Wall",
                "-Wextra",
                "-c",
            ])
            .arg("-I")
            .arg(src.parent().unwrap())
            .arg(&src)
            .arg("-o")
            .arg(&obj)
            .status()
            .expect("failed to spawn C compiler");
        assert!(status.success(), "C compile failed for {}", src.display());
        objs.push(obj);
    }

    let shim_src = manifest_dir.join("csrc/models_shim.c");
    println!("cargo:rerun-if-changed={}", shim_src.display());
    let shim_obj = out_dir.join("models_shim.o");
    let mut shim_cmd = Command::new(&cc);
    shim_cmd.args([
        "-std=c11",
        "-O2",
        "-fno-fast-math",
        "-ffp-contract=off",
        "-Wall",
        "-Wextra",
        "-c",
    ]);
    for inc in &include_dirs {
        shim_cmd.arg("-I").arg(inc);
    }
    let status = shim_cmd
        .arg(&shim_src)
        .arg("-o")
        .arg(&shim_obj)
        .status()
        .expect("failed to spawn C compiler for shim");
    assert!(status.success(), "C compile failed for models_shim.c");
    objs.push(shim_obj);

    let archive = out_dir.join("libsim_models.a");
    let _ = std::fs::remove_file(&archive);
    let status = Command::new("ar")
        .arg("rcs")
        .arg(&archive)
        .args(&objs)
        .status()
        .expect("failed to spawn ar");
    assert!(status.success(), "ar failed building libsim_models.a");

    println!("cargo:rustc-link-search=native={}", out_dir.display());
    println!("cargo:rustc-link-lib=static=sim_models");
    println!("cargo:rustc-link-lib=m");
}
