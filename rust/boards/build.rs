use std::env;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

fn run(command: &mut Command) {
    assert!(
        command
            .status()
            .expect("could not run build tool")
            .success(),
        "{command:?} failed"
    );
}

fn main() {
    let manifest = PathBuf::from(env::var_os("CARGO_MANIFEST_DIR").unwrap());
    let repo = manifest.ancestors().nth(3).unwrap();
    let name = env::var("CARGO_PKG_NAME").unwrap();
    let h4 = name == "nanovna-h4";
    println!("cargo::rustc-check-cfg=cfg(board_h4)");
    if h4 {
        println!("cargo::rustc-cfg=board_h4");
    }
    let board = if h4 { "F303" } else { "F072" };
    let dir = format!("NANOVNA_STM32_{board}");
    let out = PathBuf::from(env::var_os("OUT_DIR").unwrap());
    let rust = repo.join("rust");
    let backend = rust.join("backend");
    let helper = rust.join("checks/c-baseline");
    for file in [&helper, &helper.with_extension("pin"), &backend] {
        println!("cargo::rerun-if-changed={}", file.display());
    }
    let snapshot = Command::new(helper).output().expect("run c-baseline");
    assert!(
        snapshot.status.success(),
        "{}",
        String::from_utf8_lossy(&snapshot.stderr)
    );
    let baseline = Path::new(std::str::from_utf8(&snapshot.stdout).unwrap().trim());
    // The helper names the verified source directory with its immutable commit ID.
    // A pin change must rebuild both ChibiOS and the objects made from its headers.
    let pinned_out = out.join(baseline.file_name().unwrap());
    fs::create_dir_all(&pinned_out).unwrap();
    let archive = baseline.join("ChibiOS.7z");
    let chibios = pinned_out.join("ChibiOS");
    for variable in [
        "ARM_GCC_BIN",
        "VNA_C_SIZE",
        "VNA_ARITHMETIC",
        "NANOVNA_C_BASELINE_CACHE",
    ] {
        println!("cargo::rerun-if-env-changed={variable}");
    }
    for path in [
        "ChibiOS.7z",
        "Makefile",
        "hardware.h",
        "hardware.c",
        "usbcfg.c",
        "usbcfg.h",
        "nanovna.h",
        "chconf.h",
        "halconf.h",
        "spi.h",
        "FatFs",
        &dir,
    ] {
        println!("cargo::rerun-if-changed={}", baseline.join(path).display());
    }
    // Verify the shipped archive before expanding it. OUT_DIR is private to this
    // board and build profile, including for concurrent Cargo invocations.
    let digest = Command::new("sha256sum").arg(&archive).output().unwrap();
    assert!(digest.status.success());
    assert!(
        digest
            .stdout
            .starts_with(b"11eb00d15bc69f29e3f17f1053dc4bb5801ab031656f3e614a07e3d2d0dc21cb ")
    );
    if !chibios.join("os/rt/rt.mk").is_file() {
        run(Command::new("uvx")
            .args(["py7zr@1.1.4", "x"])
            .arg(&archive)
            .arg(&pinned_out));
    }
    let gcc = env::var_os("ARM_GCC_BIN")
        .map(PathBuf::from)
        .unwrap_or_else(|| {
            PathBuf::from(env::var_os("HOME").unwrap())
                .join(".cache/toolchains/gcc-arm-none-eabi-8-2018-q4-major/bin")
        });
    let path = env::join_paths(
        std::iter::once(gcc.clone()).chain(env::split_paths(&env::var_os("PATH").unwrap())),
    )
    .unwrap();
    let cbuild = pinned_out.join(if env::var("VNA_C_SIZE").as_deref() == Ok("1") {
        "retained-size"
    } else {
        "retained"
    });
    run(Command::new("make")
        .current_dir(baseline)
        .env("PATH", path)
        .args(["-s", "-f"])
        .arg(backend.join("Makefile"))
        .args([
            "retained-objects",
            &format!("RUST_BACKEND={}", backend.display()),
            &format!(
                "RETAINED_SIZE={}",
                env::var("VNA_C_SIZE").unwrap_or_default()
            ),
            &format!("TARGET={board}"),
            &format!("BUILDDIR={}", cbuild.display()),
            &format!("CHIBIOS={}", chibios.display()),
        ]));
    let original = baseline.join(&dir).join(if h4 {
        "STM32F303xC.ld"
    } else {
        "STM32F072xB.ld"
    });
    let mut linker = fs::read_to_string(original).unwrap();
    let ram = if h4 { "40k" } else { "16k" };
    let full_ram = format!("org = 0x20000000, len = {ram}");
    assert!(linker.contains(&full_ram));
    linker = linker.replace(
        &full_ram,
        if h4 {
            "org = 0x20000000, len = 0x9ffc"
        } else {
            "org = 0x20000000, len = 0x3ff0"
        },
    );
    if h4 {
        assert!(linker.contains("0x0801C800"));
        linker = linker.replace("0x0801C800", "0x08023800");
    }
    // LLD otherwise emits the reserved stacks as loadable RAM, yielding a
    // binary extending from flash all the way to SRAM when objcopy runs.
    let chibi_ld = chibios.join("os/common/startup/ARMCMx/compilers/GCC/ld");
    let stack_rules = fs::read_to_string(chibi_ld.join("rules_stacks.ld")).unwrap();
    assert!(stack_rules.contains(".mstack :") && stack_rules.contains(".pstack :"));
    let stack_rules = stack_rules
        .replace(".mstack :", ".mstack (NOLOAD) :")
        .replace(".pstack :", ".pstack (NOLOAD) :");
    let rules = fs::read_to_string(chibi_ld.join("rules.ld"))
        .unwrap()
        .replace("INCLUDE rules_stacks.ld", &stack_rules);
    linker = linker.replace("INCLUDE rules.ld", &rules);
    linker.push_str(include_str!("../backend/invariants.ld"));
    fs::write(out.join("board.ld"), linker).unwrap();
    let arg = |flag: &str| println!("cargo::rustc-link-arg-bin={name}={flag}");
    arg("--entry=Reset_Handler");
    match env::var("VNA_ARITHMETIC").as_deref() {
        Ok("builtins") => arg("--defsym=__vna_builtin_arithmetic=1"),
        Err(_) | Ok("libgcc") => (),
        _ => panic!("VNA_ARITHMETIC must be libgcc or builtins"),
    }
    if env::var_os("CARGO_FEATURE_SIZE_PROBE").is_some() {
        arg("--undefined=vna_e1_boundary");
    }
    arg("-u");
    arg("_vectors");
    arg("-u");
    arg("spi_buffer");
    arg("--defsym=__process_stack_size__=0x700");
    arg("--defsym=__main_stack_size__=0x280");
    arg(&format!(
        "-L{}",
        chibios
            .join("os/common/startup/ARMCMx/compilers/GCC/ld")
            .display()
    ));
    arg(&format!("-T{}", out.join("board.ld").display()));
    arg(&format!("-Map={}", out.join("firmware.map").display()));
    // Keep the original FatFs surface and the baseline software arithmetic
    // in the fixed-cost fixture even before the UI/SD application calls them.
    for function in [
        "f_mount",
        "f_open",
        "f_read",
        "f_write",
        "f_sync",
        "f_lseek",
        "f_close",
        "f_opendir",
        "f_readdir",
        "f_findnext",
        "f_closedir",
        "f_unlink",
    ] {
        arg(&format!("--undefined={function}"));
    }
    if !h4 {
        for sym in [
            "fadd", "fsub", "fmul", "fdiv", "fcmpeq", "fcmpge", "fcmpgt", "fcmple", "fcmplt",
            "fcmpun", "d2f", "f2d", "f2iz", "f2uiz", "i2f", "ui2f", "idivmod", "uidivmod",
            "uldivmod", "lmul", "lasr",
        ] {
            arg(&format!("--undefined=__aeabi_{sym}"));
        }
    }
    arg(cbuild.join("libretained.a").to_str().unwrap());
    let cc = gcc.join("arm-none-eabi-gcc");
    let flags: &[&str] = if h4 {
        &[
            "-mthumb",
            "-mcpu=cortex-m4",
            "-mfpu=fpv4-sp-d16",
            "-mfloat-abi=hard",
        ]
    } else {
        &["-mthumb", "-mcpu=cortex-m0"]
    };
    for lib in ["libgcc.a", "libc_nano.a"] {
        let p = Command::new(&cc)
            .args(flags)
            .arg(format!("-print-file-name={lib}"))
            .output()
            .unwrap();
        assert!(p.status.success());
        let p = String::from_utf8(p.stdout).unwrap();
        assert!(Path::new(p.trim()).is_file(), "missing {lib}");
        arg(p.trim());
    }
}
