//! Author check of the packed menu tree against the C tables of ui.c, read back
//! from the C compiled for the host (`src/ui/oracle.c`). Expected values come
//! from the C program: every item of every table as written, and the buttons
//! that `menu_next_item` gives for each table, for both boards.
//!
//! The C sources are the pinned copy that `rust/checks/c-baseline` prints.
//! The firmware C of the working tree is not read.

mod t08c_common;

use std::collections::HashMap;
use std::process::Command;

use t08c_common::{MENUS, build_oracle, unhex};
use vna_core::ui::{browser, draw, input, keypad, normal, screens};

use vna_core::ui::menu::{self as engine, Item};
use vna_core::ui::menu_data::{ITEMS, cb, menu};
use vna_core::ui::{self, Board};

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
    /// The records of the keypad tables and of the fonts, by their first field.
    other: Vec<Vec<String>>,
    /// Each table as written, in source order.
    tables: Vec<(String, Vec<Entry>)>,
    /// The buttons of each table.
    walks: HashMap<String, Vec<Entry>>,
    board: Vec<u16>,
}

fn run_oracle(target: &str) -> Oracle {
    let executable = build_oracle(target, "menu");
    let output = Command::new(&executable).output().unwrap();
    std::fs::remove_file(&executable).unwrap();
    assert!(output.status.success(), "C oracle failed");

    let mut oracle = Oracle {
        other: Vec::new(),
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
        if fields[0] != "item" && fields[0] != "walk" {
            oracle
                .other
                .push(fields.iter().map(|f| f.to_string()).collect());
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

    // The keypad tables: modes, layouts, button grids and the font of the board.
    let mut modes = 0;
    let mut icons = 0;
    let (mut plot_areas, mut touch_marks, mut browser_btns) = (0, 0, 0);
    for record in &oracle.other {
        let number = |i: usize| record[i].parse::<i64>().unwrap();
        match record[0].as_str() {
            "km" => {
                let mode = keypad::MODES[number(1) as usize];
                assert_eq!(
                    (mode.layout as i64, mode.data as i64, mode.callback as i64),
                    (number(2), number(3), number(4)),
                    "{target}: keypad mode {}",
                    record[1]
                );
                // C prints the name as a pattern: "%%" is one percent sign.
                let name = String::from_utf8(unhex(&record[5]))
                    .unwrap()
                    .replace("%%", "%");
                assert_eq!(
                    keypad::name(mode),
                    name.as_bytes(),
                    "{target}: {}",
                    record[1]
                );
                modes += 1;
            }
            "kp" => {
                let layout = number(1) as u8;
                assert_eq!(keypad::size(layout) as i64, number(2), "{target}: {layout}");
                assert_eq!(layout == keypad::layout::TEXT, number(3) != 0, "{target}");
                let mut keys: Vec<u8> = (0..keypad::size(layout))
                    .flat_map(|id| keypad::button(layout, id))
                    .collect();
                assert_eq!(keys, unhex(&record[4]), "{target}: keys of layout {layout}");
                // Negative control: two keys in the wrong order are found.
                keys.swap(1, 3);
                assert_ne!(keys, unhex(&record[4]), "{target}: layout {layout}");
            }
            "keypos" => {
                let layout = if number(1) == 0 {
                    0
                } else {
                    keypad::layout::TEXT
                };
                let grid: Vec<i64> = keypad::grid(board, layout)
                    .iter()
                    .map(|&v| v as i64)
                    .collect();
                assert_eq!(
                    grid,
                    [number(2), number(3), number(4), number(5)],
                    "{target}"
                );
            }
            "icons" => {
                // `ICON_WIDTH`, `ICON_HEIGHT` and `ICON_SIZE` are 11, 11 and
                // 14 in `draw`; the menu drawing is compared by events.
                assert_eq!((number(1), number(2), number(3)), (11, 11, 14), "{target}");
                assert_eq!(draw::ICONS.to_vec(), unhex(&record[4]), "{target}: icons");
                icons += 1;
            }
            "plotarea" => {
                // `OFFSETX`, `OFFSETY`, `HEIGHT`, `FREQUENCIES_XPOS2`,
                // `FREQUENCIES_XPOS3`, `MARKER_PICKUP_DISTANCE`, `UI_MARKER_Y0`,
                // `CALIBRATION_OFFSET`, `FONT_STR_HEIGHT` and `BOARD_NAME`.
                // `OFFSETY` is zero, and the port has no constant for it.
                assert_eq!(
                    [
                        board.offset_x as i64,
                        0,
                        board.grid_height as i64,
                        board.frequencies_x2 as i64,
                        board.frequencies_x3 as i64,
                        board.marker_pickup as i64,
                        normal::MARKER_TEXT_BOTTOM as i64,
                        input::CALIBRATION_OFFSET as i64,
                        draw::FONT_STR_HEIGHT as i64,
                    ]
                    .to_vec(),
                    (1..=9).map(number).collect::<Vec<_>>(),
                    "{target}: plot area"
                );
                assert_eq!(board.name.to_vec(), unhex(&record[10]), "{target}: name");
                plot_areas += 1;
            }
            "touchmark" => {
                // `TOUCH_MARK_W`, `TOUCH_MARK_H`, `TOUCH_MARK_X`, `TOUCH_MARK_Y`
                // and the bytes of `touch_bitmap`.
                let (size, centre) = (
                    screens::TOUCH_MARK as i64,
                    screens::TOUCH_MARK_CENTRE as i64,
                );
                assert_eq!(
                    [size, size, centre, centre].to_vec(),
                    (1..=4).map(number).collect::<Vec<_>>(),
                    "{target}: touch mark"
                );
                assert_eq!(
                    screens::TOUCH_BITMAP.to_vec(),
                    unhex(&record[5]),
                    "{target}: touch mark"
                );
                touch_marks += 1;
            }
            "browser" => assert_eq!(
                browser::files_per_page(&board) as i64,
                number(1),
                "{target}: files_per_page"
            ),
            "browserbtn" => {
                let idx = number(1) as i32;
                let got: Vec<i64> = browser::button_position(&board, idx)
                    .iter()
                    .map(|&v| v as i64)
                    .collect();
                assert_eq!(
                    got,
                    (2..=6).map(number).collect::<Vec<_>>(),
                    "{target}: browser button {idx}"
                );
                browser_btns += 1;
            }
            "font" => assert_eq!(
                (
                    board.font_width as i64,
                    board.font_height as i64,
                    board.small_font as i64
                ),
                (number(1), number(2), number(3)),
                "{target}: font"
            ),
            _ => {}
        }
    }
    assert_eq!(modes, keypad::MODES.len(), "{target}: keypad modes");
    assert_eq!(icons, 1, "{target}: the icon record");
    assert_eq!(
        (plot_areas, touch_marks, browser_btns),
        (1, 1, 4 + browser::files_per_page(&board) as usize),
        "{target}: the plot area, touch mark and browser button records"
    );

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
    // matrix: UI-NAV H [query]
    // matrix: UI-TOUCH H [query]
    // matrix: UI-KEYPAD H [query]
    // matrix: UI-TRACE H [query]
    // matrix: UI-S11FMT H [query]
    // matrix: UI-S21FMT H [query]
    // matrix: UI-MARKERS H [query]
    // matrix: UI-SMITH H [query]
    // matrix: UI-STIMULUS H [query]
    // matrix: UI-BW H [query]
    // matrix: UI-TIME H [query]
    // matrix: UI-CAL H [query]
    // matrix: UI-SLOTS H [query]
    // matrix: UI-MEASURE H [query]
    // matrix: MEAS-CABLE H [query]
    // matrix: MEAS-XTAL H [query]
    // matrix: UI-CONFIG H [query]
    // matrix: UI-EXPERT H [query]
    // matrix: SD-BROWSER H [query]
    check("F072", ui::H);
}

#[test]
fn menu_tree_matches_c_on_h4() {
    // matrix: UI-NAV H4 [query]
    // matrix: UI-TOUCH H4 [query]
    // matrix: UI-KEYPAD H4 [query]
    // matrix: UI-TRACE H4 [query]
    // matrix: UI-S11FMT H4 [query]
    // matrix: UI-S21FMT H4 [query]
    // matrix: UI-MARKERS H4 [query]
    // matrix: UI-SMITH H4 [query]
    // matrix: UI-STIMULUS H4 [query]
    // matrix: UI-BW H4 [query]
    // matrix: UI-TIME H4 [query]
    // matrix: UI-CAL H4 [query]
    // matrix: UI-SLOTS H4 [query]
    // matrix: UI-MEASURE H4 [query]
    // matrix: MEAS-CABLE H4 [query]
    // matrix: MEAS-XTAL H4 [query]
    // matrix: UI-CONFIG H4 [query]
    // matrix: UI-EXPERT H4 [query]
    // matrix: UI-BRIGHT H4 [query]
    // matrix: SD-BROWSER H4 [query]
    check("F303", ui::H4);
}

#[test]
fn every_callback_number_is_named_once() {
    let mut numbers: Vec<u16> = CALLBACKS.iter().map(|(_, number)| *number).collect();
    numbers.sort_unstable();
    assert_eq!(numbers, (0..cb::COUNT).collect::<Vec<_>>());
}
