//! Author check of the packed menu tree against the C tables of ui.c, read back
//! from the C compiled for the host (`src/ui/oracle.c`). Expected values come
//! from the C program: every item of every table as written, and the buttons
//! that `menu_next_item` gives for each table, for both boards.
//!
//! The C sources are the pinned baseline (`git archive` under the cache
//! directory). The firmware C of the working tree is not read.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::OnceLock;

use vna_core::ui::menu::{self as engine, Item};
use vna_core::ui::menu_data::{ITEMS, cb, menu};
use vna_core::ui::{self, Board};

const BASELINE: &str = "cb6427c9c20002ebe26efd55808e50daee837bce";

const MENUS: &[(&str, u16)] = &[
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

const CALLBACKS: &[(&str, u16)] = &[
    ("menu_back_cb", cb::BACK_CB),
    ("menu_sdcard_browse_cb", cb::SDCARD_BROWSE_CB),
    ("menu_sdcard_cb", cb::SDCARD_CB),
    ("menu_vna_mode_acb", cb::VNA_MODE_ACB),
    ("menu_calop_acb", cb::CALOP_ACB),
    ("menu_caldone_cb", cb::CALDONE_CB),
    ("menu_save_acb", cb::SAVE_ACB),
    ("menu_recall_acb", cb::RECALL_ACB),
    ("menu_power_acb", cb::POWER_ACB),
    ("menu_power_sel_acb", cb::POWER_SEL_ACB),
    ("menu_cal_range_acb", cb::CAL_RANGE_ACB),
    ("menu_cal_reset_cb", cb::CAL_RESET_CB),
    ("menu_cal_apply_acb", cb::CAL_APPLY_ACB),
    ("menu_cal_enh_acb", cb::CAL_ENH_ACB),
    ("menu_trace_acb", cb::TRACE_ACB),
    ("menu_stored_trace_acb", cb::STORED_TRACE_ACB),
    ("menu_format_acb", cb::FORMAT_ACB),
    ("menu_auto_scale_cb", cb::AUTO_SCALE_CB),
    ("menu_scale_keyboard_acb", cb::SCALE_KEYBOARD_ACB),
    ("menu_keyboard_acb", cb::KEYBOARD_ACB),
    ("menu_transform_acb", cb::TRANSFORM_ACB),
    ("menu_transform_filter_acb", cb::TRANSFORM_FILTER_ACB),
    ("menu_transform_window_acb", cb::TRANSFORM_WINDOW_ACB),
    ("menu_bandwidth_acb", cb::BANDWIDTH_ACB),
    ("menu_smooth_acb", cb::SMOOTH_ACB),
    ("menu_traces_acb", cb::TRACES_ACB),
    ("menu_channel_acb", cb::CHANNEL_ACB),
    ("menu_bandwidth_sel_acb", cb::BANDWIDTH_SEL_ACB),
    ("menu_points_acb", cb::POINTS_ACB),
    ("menu_points_sel_acb", cb::POINTS_SEL_ACB),
    ("menu_marker_sel_acb", cb::MARKER_SEL_ACB),
    ("menu_marker_disable_all_cb", cb::MARKER_DISABLE_ALL_CB),
    ("menu_marker_delta_acb", cb::MARKER_DELTA_ACB),
    ("menu_marker_op_cb", cb::MARKER_OP_CB),
    ("menu_marker_smith_acb", cb::MARKER_SMITH_ACB),
    ("menu_measure_acb", cb::MEASURE_ACB),
    ("menu_marker_search_dir_cb", cb::MARKER_SEARCH_DIR_CB),
    ("menu_marker_tracking_acb", cb::MARKER_TRACKING_ACB),
    ("menu_dfu_cb", cb::DFU_CB),
    ("menu_serial_speed_acb", cb::SERIAL_SPEED_ACB),
    ("menu_serial_speed_sel_acb", cb::SERIAL_SPEED_SEL_ACB),
    ("menu_config_cb", cb::CONFIG_CB),
    ("menu_offset_acb", cb::OFFSET_ACB),
    ("menu_band_sel_acb", cb::BAND_SEL_ACB),
    ("menu_rtc_out_acb", cb::RTC_OUT_ACB),
    ("menu_offset_sel_acb", cb::OFFSET_SEL_ACB),
    ("menu_brightness_acb", cb::BRIGHTNESS_ACB),
    ("menu_measure_cb", cb::MEASURE_CB),
    ("menu_pause_acb", cb::PAUSE_ACB),
];

/// The pinned C sources: `git archive` of the baseline under the cache
/// directory, in the place the campaign's shared copy uses. It is made once
/// and shared by the tests of this process and of later runs.
fn baseline_sources() -> &'static Path {
    static SOURCES: OnceLock<PathBuf> = OnceLock::new();
    SOURCES.get_or_init(|| {
        let cache = std::env::var_os("XDG_CACHE_HOME")
            .map(PathBuf::from)
            .unwrap_or_else(|| PathBuf::from(std::env::var_os("HOME").unwrap()).join(".cache"));
        let root = cache.join("build/nanovna-rust-port/c-baseline");
        let sources = root.join(BASELINE);
        if sources.join("ui.c").is_file() {
            return sources;
        }
        let staging = root.join(format!("{BASELINE}.{}", std::process::id()));
        std::fs::create_dir_all(&staging).unwrap();
        // `git archive` takes the tree of the directory it runs in.
        let repo = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../..");
        let script = format!(
            "git archive {BASELINE} | tar -xf - -C '{}'",
            staging.display()
        );
        let status = Command::new("sh")
            .arg("-c")
            .arg(&script)
            .current_dir(repo)
            .status()
            .unwrap();
        assert!(
            status.success() && staging.join("ui.c").is_file(),
            "git archive of the C baseline failed"
        );
        // Another process may have won the race; either copy is the same tree.
        if std::fs::rename(&staging, &sources).is_err() {
            std::fs::remove_dir_all(&staging).unwrap();
        }
        sources
    })
}

#[derive(Clone, Debug, PartialEq)]
struct Entry {
    kind: u32,
    data: u8,
    /// `None` for the C null pointer.
    label: Option<Vec<u8>>,
    /// The C name of the submenu or callback, `-` for the null pointer.
    reference: String,
}

struct Oracle {
    /// Each table as written, in source order.
    tables: Vec<(String, Vec<Entry>)>,
    /// The buttons of each table.
    walks: HashMap<String, Vec<Entry>>,
    board: Vec<u16>,
}

fn run_oracle(target: &str) -> Oracle {
    let sources = baseline_sources();
    let crate_dir = Path::new(env!("CARGO_MANIFEST_DIR"));
    let executable = std::env::current_exe()
        .unwrap()
        .parent()
        .unwrap()
        .join(format!("t08c-menu-oracle-{target}-{}", std::process::id()));
    let mut compiler = Command::new(std::env::var_os("CC").unwrap_or_else(|| "cc".into()));
    compiler
        .current_dir(sources)
        // The firmware is built with unsigned plain char (ARM). The program
        // only reads tables, so the hardware functions stay unresolved.
        .args([
            "-std=c11",
            "-O1",
            "-w",
            "-funsigned-char",
            "-Itests/host/stubs",
            "-I.",
        ])
        .arg("-INANOVNA_STM32_F072")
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
    let output = Command::new(&executable).output().unwrap();
    std::fs::remove_file(&executable).unwrap();
    assert!(output.status.success(), "C oracle failed");

    let mut oracle = Oracle {
        tables: Vec::new(),
        walks: HashMap::new(),
        board: Vec::new(),
    };
    for line in String::from_utf8(output.stdout).unwrap().lines() {
        let fields: Vec<&str> = line.split('\t').collect();
        if fields[0] == "board" {
            oracle.board = fields[1..].iter().map(|f| f.parse().unwrap()).collect();
            continue;
        }
        let label = match fields[5] {
            "-" => None,
            "=" => Some(Vec::new()),
            hex => Some(
                (0..hex.len())
                    .step_by(2)
                    .map(|i| u8::from_str_radix(&hex[i..i + 2], 16).unwrap())
                    .collect(),
            ),
        };
        let entry = Entry {
            kind: fields[3].parse().unwrap(),
            data: fields[4].parse().unwrap(),
            label,
            reference: fields[6].to_owned(),
        };
        let name = fields[1].to_owned();
        match fields[0] {
            "item" => match oracle.tables.last_mut() {
                Some((last, entries)) if *last == name => entries.push(entry),
                _ => oracle.tables.push((name, vec![entry])),
            },
            "walk" => oracle.walks.entry(name).or_default().push(entry),
            other => panic!("unknown record {other}"),
        }
    }
    oracle
}

/// The C name of what a Rust item refers to.
fn reference_name(item: Item) -> String {
    let Some(reference) = item.reference() else {
        return "-".to_owned();
    };
    let names = if item.kind() == engine::CALL || item.kind() == engine::ADV {
        CALLBACKS
    } else {
        MENUS
    };
    names
        .iter()
        .find(|(_, value)| *value == reference)
        .map_or_else(
            || format!("unknown {reference}"),
            |(name, _)| (*name).to_owned(),
        )
}

fn entry(item: Item) -> Entry {
    Entry {
        kind: item.kind(),
        data: item.data(),
        label: item.label().map(<[u8]>::to_vec),
        reference: reference_name(item),
    }
}

/// Compare the packed `table` with the C tables as written. On H the items
/// marked "H4 only" are left out, as the H image does not have them.
fn table_differences(table: &[u32], board: Board, oracle: &Oracle) -> Vec<String> {
    let mut differences = Vec::new();
    assert_eq!(oracle.tables.len(), MENUS.len());
    for ((name, expected), (rust_name, start)) in oracle.tables.iter().zip(MENUS) {
        assert_eq!(name, rust_name, "the menus are in C source order");
        let mut index = *start as usize;
        for (position, want) in expected.iter().enumerate() {
            let mut item = Item::from_raw(table[index]);
            while item.h4_only() && !board.h4 {
                index += 1;
                item = Item::from_raw(table[index]);
            }
            let got = entry(item);
            if got != *want {
                differences.push(format!("{name}[{position}]: Rust {got:?}, C {want:?}"));
            }
            index += 1;
        }
    }
    differences
}

fn check(target: &str, board: Board) {
    let oracle = run_oracle(target);

    // The layout constants that the engine uses.
    let expected_board = [
        board.lcd_width,
        board.lcd_height,
        board.area_width,
        board.area_height,
        board.menu_button_width,
        engine::BUTTON_MIN,
        engine::BUTTON_MAX,
        engine::BUTTON_Y_OFFSET as u16,
        engine::STACK_DEPTH as u16,
    ];
    assert_eq!(oracle.board, expected_board, "{target}: layout constants");

    // Every item as written.
    let differences = table_differences(&ITEMS, board, &oracle);
    assert!(differences.is_empty(), "{target}: {differences:#?}");
    let c_items: usize = oracle.tables.iter().map(|(_, entries)| entries.len()).sum();
    let rust_items = ITEMS
        .iter()
        .filter(|&&raw| board.h4 || !Item::from_raw(raw).h4_only())
        .count();
    assert_eq!(rust_items, c_items, "{target}: no item beside the C tables");

    // The buttons of each menu through the engine.
    for (name, start) in MENUS {
        let mut buttons = Vec::new();
        let mut index = Some(*start);
        while let Some(at) = index {
            buttons.push(entry(engine::item_at(at)));
            index = engine::next_item(board.h4, at);
        }
        assert_eq!(buttons, oracle.walks[*name], "{target}: buttons of {name}");
    }

    // Negative control: two items of the top menu in the wrong order are found.
    let mut reordered = ITEMS;
    reordered.swap(menu::TOP as usize, menu::TOP as usize + 1);
    let differences = table_differences(&reordered, board, &oracle);
    assert_eq!(differences.len(), 2, "{target}: {differences:#?}");
    assert!(
        differences[0].starts_with("menu_top[0]"),
        "{}",
        differences[0]
    );
}

#[test]
fn menu_tree_matches_c_on_h() {
    check("F072", ui::H);
}

#[test]
fn menu_tree_matches_c_on_h4() {
    check("F303", ui::H4);
}

#[test]
fn every_callback_number_is_named_once() {
    let mut numbers: Vec<u16> = CALLBACKS.iter().map(|(_, number)| *number).collect();
    numbers.sort_unstable();
    assert_eq!(numbers, (0..cb::COUNT).collect::<Vec<_>>());
}
