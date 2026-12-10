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
    let rust = manifest.ancestors().nth(2).unwrap(); // c-source-guard: allow (the package is rust/boards/nanovna-h or nanovna-h4, so its second parent is rust/)
    let name = env::var("CARGO_PKG_NAME").unwrap();
    let h4 = name == "nanovna-h4";
    println!("cargo::rustc-check-cfg=cfg(board_h4)");
    println!("cargo::rustc-check-cfg=cfg(f072_headless)");
    let headless = !h4 && env::var_os("CARGO_FEATURE_HEADLESS").is_some();
    if headless {
        assert!(
            env::var_os("CARGO_FEATURE_A24_STORAGE").is_none(),
            "headless requires the original five-slot F072 layout"
        );
        println!("cargo::rustc-cfg=f072_headless");
    }
    if h4 {
        println!("cargo::rustc-cfg=board_h4");
    }
    let board = if h4 { "F303" } else { "F072" };
    let dir = format!("NANOVNA_STM32_{board}");
    let out = PathBuf::from(env::var_os("OUT_DIR").unwrap());
    let backend = rust.join("backend");
    let helper = rust.join("checks/c-baseline");
    for file in [&helper, &helper.with_extension("pin"), &backend] {
        println!("cargo::rerun-if-changed={}", file.display());
    }
    let snapshot = Command::new(&helper).output().expect("run c-baseline");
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
    let sources = Command::new(&helper)
        .arg("chibios")
        .output()
        .expect("run c-baseline chibios");
    assert!(
        sources.status.success(),
        "{}",
        String::from_utf8_lossy(&sources.stderr)
    );
    let chibios = Path::new(std::str::from_utf8(&sources.stdout).unwrap().trim());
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
    let record_origin = if h4 {
        assert!(linker.contains("0x0801C800"));
        linker = linker.replace("0x0801C800", "0x08023800");
        0x0802_3800
    } else if env::var_os("CARGO_FEATURE_A24_STORAGE").is_some() {
        const FLASH_BASE: u32 = 0x0800_0000;
        const RECORD_ORIGIN: u32 = 0x0801_a000;
        let old_code = "org = 0x08000000, len = 96k";
        let old_records = "org = 0x08018000, len = 32k";
        assert!(linker.contains(old_code) && linker.contains(old_records));
        linker = linker.replace(
            old_code,
            &format!(
                "org = {FLASH_BASE:#010x}, len = {}",
                RECORD_ORIGIN - FLASH_BASE
            ),
        );
        linker = linker.replace(
            old_records,
            &format!("org = {RECORD_ORIGIN:#010x}, len = 24k"),
        );
        // The campaign budget leaves room below the first 2 KiB erase page of A24.
        linker.push_str("\nASSERT(LOADADDR(.data) + SIZEOF(.data) <= ORIGIN(flash0) + 103782, \"H firmware exceeds the A24 flash budget\")\n");
        RECORD_ORIGIN
    } else {
        0x0801_8000
    };
    println!("cargo::rustc-env=VNA_RECORD_ORIGIN={record_origin:x}");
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
    arg(if h4 {
        "--wrap=Vector78"
    } else {
        "--wrap=Vector6C"
    });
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
    arg(if h4 {
        "--defsym=__process_stack_size__=0x900"
    } else {
        "--defsym=__process_stack_size__=0x700"
    });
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
    // The USB-only profile has no filesystem operations.
    if !headless {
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
