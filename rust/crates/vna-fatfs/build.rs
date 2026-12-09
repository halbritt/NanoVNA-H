use std::env;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

const FATFS_SYMS: &[&str] = &[
    "f_open",
    "f_close",
    "f_read",
    "f_write",
    "f_lseek",
    "f_truncate",
    "f_sync",
    "f_opendir",
    "f_closedir",
    "f_readdir",
    "f_findfirst",
    "f_findnext",
    "f_mkdir",
    "f_unlink",
    "f_rename",
    "f_stat",
    "f_chmod",
    "f_utime",
    "f_chdir",
    "f_chdrive",
    "f_getcwd",
    "f_getfree",
    "f_getlabel",
    "f_setlabel",
    "f_forward",
    "f_expand",
    "f_mount",
    "f_mkfs",
    "f_fdisk",
    "f_setcp",
    "f_putc",
    "f_puts",
    "f_printf",
    "f_gets",
    "ff_oem2uni",
    "ff_uni2oem",
    "ff_wtoupper",
    "disk_initialize",
    "disk_status",
    "disk_read",
    "disk_write",
    "disk_ioctl",
    "get_fattime",
];

fn run(cmd: &mut Command) {
    let status = cmd
        .status()
        .unwrap_or_else(|e| panic!("failed to run {:?}: {e}", cmd.get_program()));
    assert!(status.success(), "command {:?} failed with {status}", cmd);
}

fn find_arm_tool(name: &str) -> PathBuf {
    if let Some(dir) = env::var_os("ARM_GCC_BIN") {
        let p = PathBuf::from(dir).join(name);
        if p.exists() {
            return p;
        }
    }
    if let Some(home) = env::var_os("HOME") {
        let p = PathBuf::from(home)
            .join(".cache/toolchains/gcc-arm-none-eabi-8-2018-q4-major/bin")
            .join(name);
        if p.exists() {
            return p;
        }
    }
    PathBuf::from(name)
}

fn check_enum_sizes(
    cc: &Path,
    flags: &[&str],
    fatfs_dir: &Path,
    out_dir: &Path,
    tag: &str,
    expected_bytes: usize,
) {
    let check_c = out_dir.join(format!("enum_size_check_{tag}.c"));
    let check_o = out_dir.join(format!("enum_size_check_{tag}.o"));
    fs::write(
        &check_c,
        "#include \"ff.h\"\n#include \"diskio.h\"\n\
         _Static_assert(sizeof(FRESULT) == FATFS_EXPECTED_ENUM_SIZE, \"FRESULT sizeof mismatch\");\n\
         _Static_assert(sizeof(DRESULT) == FATFS_EXPECTED_ENUM_SIZE, \"DRESULT sizeof mismatch\");\n\
         typedef int vna_fatfs_enum_check;\n",
    )
    .expect("write enum check C source");
    let def = format!("-DFATFS_EXPECTED_ENUM_SIZE={expected_bytes}");
    run(Command::new(cc)
        .args(flags)
        .arg(&def)
        .arg("-I")
        .arg(fatfs_dir)
        .arg("-c")
        .arg(&check_c)
        .arg("-o")
        .arg(&check_o));
}

fn build_arm(fatfs_dir: &Path, out_dir: &Path, is_f303: bool, enum_bytes: usize) {
    let gcc = find_arm_tool("arm-none-eabi-gcc");
    let ar = find_arm_tool("arm-none-eabi-ar");

    let ver_out = Command::new(&gcc)
        .arg("-dumpfullversion")
        .output()
        .unwrap_or_else(|e| panic!("failed to invoke {}: {e}", gcc.display()));
    assert!(
        ver_out.status.success(),
        "arm-none-eabi-gcc -dumpfullversion failed"
    );
    let gcc_ver = String::from_utf8_lossy(&ver_out.stdout).trim().to_string();
    assert!(
        gcc_ver == "8.2.1",
        "unexpected arm-none-eabi-gcc version {gcc_ver:?}; expected 8.2.1 (8-2018-q4-major) matching firmware"
    );

    let mut base_flags: Vec<&str> = if is_f303 {
        vec![
            "-mcpu=cortex-m4",
            "-mthumb",
            "-mfloat-abi=hard",
            "-mfpu=fpv4-sp-d16",
            "-DNANOVNA_F303",
        ]
    } else {
        vec!["-mcpu=cortex-m0", "-mthumb"]
    };
    base_flags.extend([
        "-Os",
        "-fno-inline-small-functions",
        "-fomit-frame-pointer",
        "-falign-functions=16",
        "-fno-reorder-blocks",
        "-std=c11",
        "-ffunction-sections",
        "-fdata-sections",
        "-fstack-usage",
    ]);

    let tag = if is_f303 { "arm_f303" } else { "arm_f072" };
    check_enum_sizes(&gcc, &base_flags, fatfs_dir, out_dir, tag, enum_bytes);

    let ff_obj = out_dir.join("ff.o");
    run(Command::new(&gcc)
        .args(&base_flags)
        .arg("-I")
        .arg(fatfs_dir)
        .arg("-c")
        .arg(fatfs_dir.join("ff.c"))
        .arg("-o")
        .arg(&ff_obj));

    let mut objs = vec![ff_obj];
    if is_f303 {
        let uni_obj = out_dir.join("ffunicode.o");
        run(Command::new(&gcc)
            .args(&base_flags)
            .arg("-I")
            .arg(fatfs_dir)
            .arg("-c")
            .arg(fatfs_dir.join("ffunicode.c"))
            .arg("-o")
            .arg(&uni_obj));
        objs.push(uni_obj);
    }

    let archive = out_dir.join("libfatfs.a");
    let _ = fs::remove_file(&archive);
    run(Command::new(&ar).arg("cr").arg(&archive).args(&objs));
    println!("cargo:rustc-link-search=native={}", out_dir.display());
    println!("cargo:rustc-link-lib=static=fatfs");
}

fn build_host_variant(
    fatfs_dir: &Path,
    out_dir: &Path,
    prefix: &str,
    is_f303: bool,
    enum_bytes: usize,
) {
    let cc = env::var_os("CC").unwrap_or_else(|| "cc".into());
    let ar = env::var_os("AR").unwrap_or_else(|| "ar".into());
    let objcopy = env::var_os("OBJCOPY").unwrap_or_else(|| "objcopy".into());

    let map_path = out_dir.join(format!("syms_{prefix}.map"));
    let mut map_text = String::new();
    for sym in FATFS_SYMS {
        use std::fmt::Write;
        let _ = writeln!(map_text, "{sym} {prefix}_{sym}");
    }
    fs::write(&map_path, map_text).expect("write symbol map");

    let mut flags = vec![
        "-std=c11",
        "-O2",
        "-ffunction-sections",
        "-fdata-sections",
        "-fPIC",
    ];
    if is_f303 {
        flags.push("-DNANOVNA_F303");
    }
    check_enum_sizes(
        Path::new(&cc),
        &flags,
        fatfs_dir,
        out_dir,
        prefix,
        enum_bytes,
    );

    let raw_ff = out_dir.join(format!("ff_{prefix}_raw.o"));
    let ff_obj = out_dir.join(format!("ff_{prefix}.o"));
    run(Command::new(&cc)
        .args(&flags)
        .arg("-I")
        .arg(fatfs_dir)
        .arg("-c")
        .arg(fatfs_dir.join("ff.c"))
        .arg("-o")
        .arg(&raw_ff));
    run(Command::new(&objcopy)
        .arg("--redefine-syms")
        .arg(&map_path)
        .arg(&raw_ff)
        .arg(&ff_obj));

    let mut objs = vec![ff_obj];
    if is_f303 {
        let raw_uni = out_dir.join(format!("ffuni_{prefix}_raw.o"));
        let uni_obj = out_dir.join(format!("ffuni_{prefix}.o"));
        run(Command::new(&cc)
            .args(&flags)
            .arg("-I")
            .arg(fatfs_dir)
            .arg("-c")
            .arg(fatfs_dir.join("ffunicode.c"))
            .arg("-o")
            .arg(&raw_uni));
        run(Command::new(&objcopy)
            .arg("--redefine-syms")
            .arg(&map_path)
            .arg(&raw_uni)
            .arg(&uni_obj));
        objs.push(uni_obj);
    }

    let archive = out_dir.join(format!("libfatfs_{prefix}.a"));
    let _ = fs::remove_file(&archive);
    run(Command::new(&ar).arg("cr").arg(&archive).args(&objs));
    println!("cargo:rustc-link-lib=static=fatfs_{prefix}");
}

fn main() {
    println!("cargo:rustc-check-cfg=cfg(fatfs_target, values(\"f072\", \"f303\", \"host\"))");
    println!("cargo:rustc-check-cfg=cfg(fatfs_short_enums)");
    println!("cargo:rerun-if-env-changed=ARM_GCC_BIN");

    let manifest_dir = PathBuf::from(env::var_os("CARGO_MANIFEST_DIR").unwrap());
    let helper = manifest_dir.join("../../checks/c-baseline");
    let helper_pin = manifest_dir.join("../../checks/c-baseline.pin");
    println!("cargo:rerun-if-changed={}", helper.display());
    println!("cargo:rerun-if-changed={}", helper_pin.display());
    let out = Command::new(&helper)
        .output()
        .unwrap_or_else(|e| panic!("failed to run {}: {e}", helper.display()));
    assert!(
        out.status.success(),
        "checks/c-baseline failed: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    let baseline = PathBuf::from(String::from_utf8(out.stdout).unwrap().trim());
    let fatfs_dir = baseline.join("FatFs");
    for file in [
        "ff.c",
        "ffunicode.c",
        "ff.h",
        "ffconf_072.h",
        "ffconf_303.h",
        "diskio.h",
    ] {
        println!("cargo:rerun-if-changed={}", fatfs_dir.join(file).display());
    }

    let out_dir = PathBuf::from(env::var_os("OUT_DIR").unwrap());
    let target = env::var("TARGET").unwrap();
    let short_enums = target.starts_with("thumbv6m") || target.starts_with("thumbv7em");
    let enum_bytes = if short_enums { 1 } else { 4 };
    if short_enums {
        println!("cargo:rustc-cfg=fatfs_short_enums");
    }

    if target.starts_with("thumbv6m") {
        println!("cargo:rustc-cfg=fatfs_target=\"f072\"");
        build_arm(&fatfs_dir, &out_dir, false, enum_bytes);
    } else if target.starts_with("thumbv7em") {
        println!("cargo:rustc-cfg=fatfs_target=\"f303\"");
        build_arm(&fatfs_dir, &out_dir, true, enum_bytes);
    } else {
        println!("cargo:rustc-cfg=fatfs_target=\"host\"");
        println!("cargo:rustc-link-search=native={}", out_dir.display());
        build_host_variant(&fatfs_dir, &out_dir, "f072", false, enum_bytes);
        build_host_variant(&fatfs_dir, &out_dir, "f303", true, enum_bytes);
    }
}
