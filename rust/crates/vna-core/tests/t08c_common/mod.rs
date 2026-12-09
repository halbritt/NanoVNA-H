//! What the T08c tests share: the pinned C baseline that
//! `rust/checks/c-baseline` prints, the build of the host oracle
//! `src/ui/oracle.c` from it, and the C names of the menus.
#![allow(dead_code)]

use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::OnceLock;

use vna_core::ui::menu_data::menu;

pub const MENUS: &[(&str, u16)] = &[
    ("menu_back", menu::BACK),
    ("menu_sdcard_browse", menu::SDCARD_BROWSE),
    ("menu_sdcard", menu::SDCARD),
    ("menu_calop", menu::CALOP),
    ("menu_save", menu::SAVE),
    ("menu_recall", menu::RECALL),
    ("menu_power", menu::POWER),
    ("menu_cal", menu::CAL),
    ("menu_trace", menu::TRACE),
    ("menu_format4", menu::FORMAT4),
    ("menu_formatS21", menu::FORMATS21),
    ("menu_format3", menu::FORMAT3),
    ("menu_format2", menu::FORMAT2),
    ("menu_formatS11", menu::FORMATS11),
    ("menu_scale", menu::SCALE),
    ("menu_transform", menu::TRANSFORM),
    ("menu_bandwidth", menu::BANDWIDTH),
    ("menu_smooth_count", menu::SMOOTH_COUNT),
    ("menu_display", menu::DISPLAY),
    ("menu_sweep_points", menu::SWEEP_POINTS),
    ("menu_stimulus", menu::STIMULUS),
    ("menu_marker_sel", menu::MARKER_SEL),
    ("menu_marker_ops", menu::MARKER_OPS),
    ("menu_marker_s21smith", menu::MARKER_S21SMITH),
    ("menu_marker_s11smith", menu::MARKER_S11SMITH),
    ("menu_measure_lc", menu::MEASURE_LC),
    ("menu_measure_cable", menu::MEASURE_CABLE),
    ("menu_measure_resonance", menu::MEASURE_RESONANCE),
    ("menu_measure_s21", menu::MEASURE_S21),
    ("menu_measure_filter", menu::MEASURE_FILTER),
    ("menu_measure", menu::MEASURE),
    ("menu_marker", menu::MARKER),
    ("menu_dfu", menu::DFU),
    ("menu_serial_speed", menu::SERIAL_SPEED),
    ("menu_connection", menu::CONNECTION),
    ("menu_clear", menu::CLEAR),
    ("menu_offset", menu::OFFSET),
    ("menu_device1", menu::DEVICE1),
    ("menu_rtc", menu::RTC),
    ("menu_device", menu::DEVICE),
    ("menu_config", menu::CONFIG),
    ("menu_top", menu::TOP),
];

/// The directory of the pinned C baseline. `rust/checks/c-baseline` owns the
/// copy and verifies it on every call. The firmware C of the working tree is
/// never read.
pub fn c_baseline() -> &'static Path {
    static BASELINE: OnceLock<PathBuf> = OnceLock::new();
    BASELINE.get_or_init(|| {
        let helper = concat!(env!("CARGO_MANIFEST_DIR"), "/../../checks/c-baseline");
        let printed = Command::new(helper).output().unwrap();
        assert!(
            printed.status.success(),
            "{helper} failed: {}",
            String::from_utf8_lossy(&printed.stderr)
        );
        PathBuf::from(String::from_utf8(printed.stdout).unwrap().trim_end())
    })
}

/// Compile the oracle for one board ("F072" is the H, "F303" the H4) and
/// return the executable. The caller removes it.
///
/// The firmware is built with unsigned plain char and one-byte enumerations
/// (the ARM defaults) and with single-precision constants (its Makefile), so
/// the host build takes the three flags. It does not take -ffast-math: what
/// that permits differs from compiler to compiler. The hardware that no test
/// reaches stays unresolved.
pub fn build_oracle(target: &str, tag: &str) -> PathBuf {
    let baseline = c_baseline();
    let crate_dir = Path::new(env!("CARGO_MANIFEST_DIR"));
    let executable = std::env::current_exe()
        .unwrap()
        .parent()
        .unwrap()
        .join(format!("t08c-{tag}-oracle-{target}-{}", std::process::id()));
    let mut compiler = Command::new(std::env::var_os("CC").unwrap_or_else(|| "cc".into()));
    compiler
        .current_dir(baseline)
        .args([
            "-std=c11",
            "-O1",
            "-w",
            "-funsigned-char",
            "-fshort-enums",
            "-fsingle-precision-constant",
            "-ffp-contract=off",
        ])
        .arg(format!("-I{}", baseline.join("tests/host/stubs").display()))
        .arg(format!("-I{}", baseline.display()))
        .arg(format!(
            "-I{}",
            baseline.join("NANOVNA_STM32_F072").display()
        ))
        .arg(format!("-DT08C_BOARD_NAME={}", board_name(target)))
        .arg(crate_dir.join("src/ui/oracle.c"))
        .args(["-lm", "-Wl,--unresolved-symbols=ignore-all", "-o"])
        .arg(&executable);
    if target == "F303" {
        compiler.arg("-DNANOVNA_F303");
    }
    let compiled = compiler.output().unwrap();
    assert!(
        compiled.status.success(),
        "C oracle did not compile: {}",
        String::from_utf8_lossy(&compiled.stderr)
    );
    executable
}

/// `BOARD_NAME` of a board, as a C string literal, from its board.h of the
/// pinned baseline. The host stubs that the oracle is built with name one
/// board only.
pub fn board_name(target: &str) -> String {
    let baseline = c_baseline();
    let mut file = baseline.join("NANOVNA_STM32_F072/board.h");
    if target == "F303" {
        file = baseline.join("NANOVNA_STM32_F303/board.h");
    }
    let header = std::fs::read_to_string(file).unwrap();
    let name = header
        .lines()
        .find_map(|line| line.strip_prefix("#define BOARD_NAME"))
        .expect("board.h names the board")
        .trim();
    assert!(name.starts_with('"') && name.ends_with('"'), "{name}");
    name.to_owned()
}

/// The bytes of a hexadecimal field; `=` and `-` are the empty text.
pub fn unhex(hex: &str) -> Vec<u8> {
    if hex == "=" || hex == "-" {
        return Vec::new();
    }
    (0..hex.len())
        .step_by(2)
        .map(|i| u8::from_str_radix(&hex[i..i + 2], 16).unwrap())
        .collect()
}

/// The C name of the menu whose first item is `index`.
pub fn menu_name(index: u16) -> &'static str {
    MENUS
        .iter()
        .find(|(_, first)| *first == index)
        .map_or("?", |(name, _)| name)
}
