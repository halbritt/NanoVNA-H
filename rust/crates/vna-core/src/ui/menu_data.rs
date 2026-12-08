//! The menu tree of ui.c:2292-2897 as packed data, for both boards.
//!
//! Written from the C tables at the baseline (`cb6427c`), which the author test
//! `tests/t08c_menu.rs` reads back from the compiled C and compares item by item.
//! One item is one word: see [`Item`](super::menu::Item) for the fields. An item marked
//! `h4` exists only in the H4 image (seven save slots, 401 points, brightness).

use super::menu::{ADV, CALL, NEXT, NONE, SUB, item, item_h4};

/// The first item of each C menu table.
pub mod menu {
    pub const BACK: u16 = 0;
    pub const SDCARD_BROWSE: u16 = 2;
    pub const SDCARD: u16 = 7;
    pub const CALOP: u16 = 15;
    pub const SAVE: u16 = 23;
    pub const RECALL: u16 = 32;
    pub const POWER: u16 = 41;
    pub const CAL: u16 = 47;
    pub const TRACE: u16 = 55;
    pub const FORMAT4: u16 = 61;
    pub const FORMATS21: u16 = 69;
    pub const FORMAT3: u16 = 79;
    pub const FORMAT2: u16 = 87;
    pub const FORMATS11: u16 = 97;
    pub const SCALE: u16 = 107;
    pub const TRANSFORM: u16 = 117;
    pub const BANDWIDTH: u16 = 124;
    pub const SMOOTH_COUNT: u16 = 131;
    pub const DISPLAY: u16 = 139;
    pub const SWEEP_POINTS: u16 = 148;
    pub const STIMULUS: u16 = 155;
    pub const MARKER_SEL: u16 = 164;
    pub const MARKER_OPS: u16 = 175;
    pub const MARKER_S21SMITH: u16 = 181;
    pub const MARKER_S11SMITH: u16 = 189;
    pub const MEASURE_LC: u16 = 199;
    pub const MEASURE_CABLE: u16 = 202;
    pub const MEASURE_RESONANCE: u16 = 207;
    pub const MEASURE_S21: u16 = 210;
    pub const MEASURE_FILTER: u16 = 216;
    pub const MEASURE: u16 = 219;
    pub const MARKER: u16 = 228;
    pub const DFU: u16 = 235;
    pub const SERIAL_SPEED: u16 = 237;
    pub const CONNECTION: u16 = 248;
    pub const CLEAR: u16 = 251;
    pub const OFFSET: u16 = 253;
    pub const DEVICE1: u16 = 262;
    pub const RTC: u16 = 269;
    pub const DEVICE: u16 = 274;
    pub const CONFIG: u16 = 283;
    pub const TOP: u16 = 292;
}

/// The menu callbacks of ui.c, in source order. `*_ACB` take the button (`MT_ADV_CALLBACK`).
pub mod cb {
    pub const BACK_CB: u16 = 0;
    pub const SDCARD_BROWSE_CB: u16 = 1;
    pub const SDCARD_CB: u16 = 2;
    pub const VNA_MODE_ACB: u16 = 3;
    pub const CALOP_ACB: u16 = 4;
    pub const CALDONE_CB: u16 = 5;
    pub const SAVE_ACB: u16 = 6;
    pub const RECALL_ACB: u16 = 7;
    pub const POWER_ACB: u16 = 8;
    pub const POWER_SEL_ACB: u16 = 9;
    pub const CAL_RANGE_ACB: u16 = 10;
    pub const CAL_RESET_CB: u16 = 11;
    pub const CAL_APPLY_ACB: u16 = 12;
    pub const CAL_ENH_ACB: u16 = 13;
    pub const TRACE_ACB: u16 = 14;
    pub const STORED_TRACE_ACB: u16 = 15;
    pub const FORMAT_ACB: u16 = 16;
    pub const AUTO_SCALE_CB: u16 = 17;
    pub const SCALE_KEYBOARD_ACB: u16 = 18;
    pub const KEYBOARD_ACB: u16 = 19;
    pub const TRANSFORM_ACB: u16 = 20;
    pub const TRANSFORM_FILTER_ACB: u16 = 21;
    pub const TRANSFORM_WINDOW_ACB: u16 = 22;
    pub const BANDWIDTH_ACB: u16 = 23;
    pub const SMOOTH_ACB: u16 = 24;
    pub const TRACES_ACB: u16 = 25;
    pub const CHANNEL_ACB: u16 = 26;
    pub const BANDWIDTH_SEL_ACB: u16 = 27;
    pub const POINTS_ACB: u16 = 28;
    pub const POINTS_SEL_ACB: u16 = 29;
    pub const MARKER_SEL_ACB: u16 = 30;
    pub const MARKER_DISABLE_ALL_CB: u16 = 31;
    pub const MARKER_DELTA_ACB: u16 = 32;
    pub const MARKER_OP_CB: u16 = 33;
    pub const MARKER_SMITH_ACB: u16 = 34;
    pub const MEASURE_ACB: u16 = 35;
    pub const MARKER_SEARCH_DIR_CB: u16 = 36;
    pub const MARKER_TRACKING_ACB: u16 = 37;
    pub const DFU_CB: u16 = 38;
    pub const SERIAL_SPEED_ACB: u16 = 39;
    pub const SERIAL_SPEED_SEL_ACB: u16 = 40;
    pub const CONFIG_CB: u16 = 41;
    pub const OFFSET_ACB: u16 = 42;
    pub const BAND_SEL_ACB: u16 = 43;
    pub const RTC_OUT_ACB: u16 = 44;
    pub const OFFSET_SEL_ACB: u16 = 45;
    pub const BRIGHTNESS_ACB: u16 = 46;
    pub const MEASURE_CB: u16 = 47;
    pub const PAUSE_ACB: u16 = 48;
    pub const COUNT: u16 = 49;
}

pub const ITEM_COUNT: usize = 302;

#[rustfmt::skip]
pub static ITEMS: [u32; ITEM_COUNT] = [
    // menu_back (0)
    item(CALL, 0, 0x5cd, cb::BACK_CB), // "\x1a BACK"
    item(NEXT, 0, NONE, NONE),
    // menu_sdcard_browse (2)
    item(CALL, 2, 0x265, cb::SDCARD_BROWSE_CB), // "LOAD\nSCREENSHOT"
    item(CALL, 0, 0x50f, cb::SDCARD_BROWSE_CB), // "LOAD S1P"
    item(CALL, 1, 0x518, cb::SDCARD_BROWSE_CB), // "LOAD S2P"
    item(CALL, 4, 0x506, cb::SDCARD_BROWSE_CB), // "LOAD CAL"
    item(NEXT, 0, NONE, menu::BACK),
    // menu_sdcard (7)
    item(SUB, 0, 0x64a, menu::SDCARD_BROWSE), // "LOAD"
    item(CALL, 0, 0x52a, cb::SDCARD_CB), // "SAVE S1P"
    item(CALL, 1, 0x533, cb::SDCARD_CB), // "SAVE S2P"
    item(CALL, 2, 0x26a, cb::SDCARD_CB), // "SCREENSHOT"
    item(CALL, 4, 0x1ef, cb::SDCARD_CB), // "SAVE\nCALIBRATION"
    item(ADV, 0, 0x463, cb::VNA_MODE_ACB), // "AUTO NAME"
    item(ADV, 9, 0x0f1, cb::VNA_MODE_ACB), // "IMAGE FORMAT\n \x02\x19%s"
    item(NEXT, 0, NONE, menu::BACK),
    // menu_calop (15)
    item(ADV, 1, 0x64f, cb::CALOP_ACB), // "OPEN"
    item(ADV, 2, 0x62f, cb::CALOP_ACB), // "SHORT"
    item(ADV, 0, 0x64a, cb::CALOP_ACB), // "LOAD"
    item(ADV, 4, 0x61d, cb::CALOP_ACB), // "ISOLN"
    item(ADV, 3, 0x65e, cb::CALOP_ACB), // "THRU"
    item(CALL, 0, 0x640, cb::CALDONE_CB), // "DONE"
    item(CALL, 1, 0x3a5, cb::CALDONE_CB), // "DONE IN RAM"
    item(NEXT, 0, NONE, menu::BACK),
    // menu_save (23)
    item(ADV, 0, 0x4fd, cb::SAVE_ACB), // "Empty %d"
    item(ADV, 1, 0x4fd, cb::SAVE_ACB), // "Empty %d"
    item(ADV, 2, 0x4fd, cb::SAVE_ACB), // "Empty %d"
    item(ADV, 3, 0x4fd, cb::SAVE_ACB), // "Empty %d"
    item(ADV, 4, 0x4fd, cb::SAVE_ACB), // "Empty %d"
    item_h4(ADV, 5, 0x4fd, cb::SAVE_ACB), // "Empty %d"
    item_h4(ADV, 6, 0x4fd, cb::SAVE_ACB), // "Empty %d"
    item(CALL, 4, 0x200, cb::SDCARD_CB), // "SAVE TO\n SD CARD"
    item(NEXT, 0, NONE, menu::BACK),
    // menu_recall (32)
    item(ADV, 0, 0x4fd, cb::RECALL_ACB), // "Empty %d"
    item(ADV, 1, 0x4fd, cb::RECALL_ACB), // "Empty %d"
    item(ADV, 2, 0x4fd, cb::RECALL_ACB), // "Empty %d"
    item(ADV, 3, 0x4fd, cb::RECALL_ACB), // "Empty %d"
    item(ADV, 4, 0x4fd, cb::RECALL_ACB), // "Empty %d"
    item_h4(ADV, 5, 0x4fd, cb::RECALL_ACB), // "Empty %d"
    item_h4(ADV, 6, 0x4fd, cb::RECALL_ACB), // "Empty %d"
    item(CALL, 4, 0x104, cb::SDCARD_BROWSE_CB), // "LOAD FROM\n SD CARD"
    item(NEXT, 0, NONE, menu::BACK),
    // menu_power (41)
    item(ADV, 255, 0x1c8, cb::POWER_ACB), // "AUTO"
    item(ADV, 0, 0x60b, cb::POWER_ACB), // "%u mA"
    item(ADV, 1, 0x60b, cb::POWER_ACB), // "%u mA"
    item(ADV, 2, 0x60b, cb::POWER_ACB), // "%u mA"
    item(ADV, 3, 0x60b, cb::POWER_ACB), // "%u mA"
    item(NEXT, 0, NONE, menu::BACK),
    // menu_cal (47)
    item(SUB, 0, 0x46d, menu::CALOP), // "CALIBRATE"
    item(ADV, 0, 0x3b1, cb::POWER_SEL_ACB), // "POWER  AUTO"
    item(SUB, 0, 0x659, menu::SAVE), // "SAVE"
    item(ADV, 0, 0x629, cb::CAL_RANGE_ACB), // "RANGE"
    item(CALL, 0, 0x063, cb::CAL_RESET_CB), // "RESET"
    item(ADV, 0, 0x611, cb::CAL_APPLY_ACB), // "APPLY"
    item(ADV, 0, 0x163, cb::CAL_ENH_ACB), // "ENHANCED\nRESPONSE"
    item(NEXT, 0, NONE, menu::BACK),
    // menu_trace (55)
    item(ADV, 0, 0x57b, cb::TRACE_ACB), // "TRACE %d"
    item(ADV, 1, 0x57b, cb::TRACE_ACB), // "TRACE %d"
    item(ADV, 2, 0x57b, cb::TRACE_ACB), // "TRACE %d"
    item(ADV, 3, 0x57b, cb::TRACE_ACB), // "TRACE %d"
    item(ADV, 0, 0x4e2, cb::STORED_TRACE_ACB), // "%s TRACE"
    item(NEXT, 0, NONE, menu::BACK),
    // menu_format4 (61)
    item(ADV, 151, 0x54e, cb::FORMAT_ACB), // "SERIES R"
    item(ADV, 152, 0x557, cb::FORMAT_ACB), // "SERIES X"
    item(ADV, 153, 0x438, cb::FORMAT_ACB), // "SERIES |Z|"
    item(ADV, 154, 0x5ad, cb::FORMAT_ACB), // "SHUNT R"
    item(ADV, 155, 0x5b5, cb::FORMAT_ACB), // "SHUNT X"
    item(ADV, 156, 0x4a9, cb::FORMAT_ACB), // "SHUNT |Z|"
    item(ADV, 157, 0x521, cb::FORMAT_ACB), // "Q FACTOR"
    item(NEXT, 0, NONE, menu::BACK),
    // menu_formatS21 (69)
    item(ADV, 128, 0x5f7, cb::FORMAT_ACB), // "LOGMAG"
    item(ADV, 129, 0x5c7, cb::FORMAT_ACB), // "PHASE"
    item(ADV, 130, 0x45d, cb::FORMAT_ACB), // "DELAY"
    item(ADV, 131, 0x635, cb::FORMAT_ACB), // "SMITH"
    item(ADV, 132, 0x623, cb::FORMAT_ACB), // "POLAR"
    item(ADV, 133, 0x5f0, cb::FORMAT_ACB), // "LINEAR"
    item(ADV, 135, 0x654, cb::FORMAT_ACB), // "REAL"
    item(ADV, 136, 0x645, cb::FORMAT_ACB), // "IMAG"
    item(SUB, 0, 0x5d4, menu::FORMAT4), // "\x1b MORE"
    item(NEXT, 0, NONE, menu::BACK),
    // menu_format3 (79)
    item(ADV, 12, 0x5c5, cb::FORMAT_ACB), // "Z PHASE"
    item(ADV, 18, 0x53c, cb::FORMAT_ACB), // "SERIES C"
    item(ADV, 19, 0x545, cb::FORMAT_ACB), // "SERIES L"
    item(ADV, 16, 0x417, cb::FORMAT_ACB), // "PARALLEL R"
    item(ADV, 17, 0x422, cb::FORMAT_ACB), // "PARALLEL X"
    item(ADV, 20, 0x401, cb::FORMAT_ACB), // "PARALLEL C"
    item(ADV, 21, 0x40c, cb::FORMAT_ACB), // "PARALLEL L"
    item(NEXT, 0, NONE, menu::BACK),
    // menu_format2 (87)
    item(ADV, 4, 0x623, cb::FORMAT_ACB), // "POLAR"
    item(ADV, 5, 0x5f0, cb::FORMAT_ACB), // "LINEAR"
    item(ADV, 7, 0x654, cb::FORMAT_ACB), // "REAL"
    item(ADV, 8, 0x645, cb::FORMAT_ACB), // "IMAG"
    item(ADV, 22, 0x521, cb::FORMAT_ACB), // "Q FACTOR"
    item(ADV, 13, 0x38d, cb::FORMAT_ACB), // "CONDUCTANCE"
    item(ADV, 14, 0x3c9, cb::FORMAT_ACB), // "SUSCEPTANCE"
    item(ADV, 15, 0x66b, cb::FORMAT_ACB), // "|Y|"
    item(SUB, 0, 0x5d4, menu::FORMAT3), // "\x1b MORE"
    item(NEXT, 0, NONE, menu::BACK),
    // menu_formatS11 (97)
    item(ADV, 0, 0x5f7, cb::FORMAT_ACB), // "LOGMAG"
    item(ADV, 1, 0x5c7, cb::FORMAT_ACB), // "PHASE"
    item(ADV, 2, 0x45d, cb::FORMAT_ACB), // "DELAY"
    item(ADV, 3, 0x635, cb::FORMAT_ACB), // "SMITH"
    item(ADV, 6, 0x663, cb::FORMAT_ACB), // "SWR"
    item(ADV, 9, 0x42d, cb::FORMAT_ACB), // "RESISTANCE"
    item(ADV, 10, 0x495, cb::FORMAT_ACB), // "REACTANCE"
    item(ADV, 11, 0x43f, cb::FORMAT_ACB), // "|Z|"
    item(SUB, 0, 0x5d4, menu::FORMAT2), // "\x1b MORE"
    item(NEXT, 0, NONE, menu::BACK),
    // menu_scale (107)
    item(CALL, 0, 0x3d5, cb::AUTO_SCALE_CB), // "AUTO SCALE"
    item(ADV, 8, 0x5e5, cb::SCALE_KEYBOARD_ACB), // "TOP"
    item(ADV, 10, 0x5e9, cb::SCALE_KEYBOARD_ACB), // "BOTTOM"
    item(ADV, 12, 0x49f, cb::SCALE_KEYBOARD_ACB), // "SCALE/DIV"
    item(ADV, 14, 0x117, cb::SCALE_KEYBOARD_ACB), // "REFERENCE\nPOSITION"
    item(ADV, 15, 0x45b, cb::KEYBOARD_ACB), // "E-DELAY"
    item(ADV, 17, 0x000, cb::KEYBOARD_ACB), // "S21 OFFSET\n \x02\x19%b.3FdB"
    item(ADV, 4, 0x233, cb::VNA_MODE_ACB), // "SHOW GRID\nVALUES"
    item(ADV, 5, 0x4f4, cb::VNA_MODE_ACB), // "DOT GRID"
    item(NEXT, 0, NONE, menu::BACK),
    // menu_transform (117)
    item(ADV, 0, 0x373, cb::TRANSFORM_ACB), // "TRANSFORM\n%s"
    item(ADV, 2, 0x1cd, cb::TRANSFORM_FILTER_ACB), // "LOW PASS\nIMPULSE"
    item(ADV, 4, 0x2fb, cb::TRANSFORM_FILTER_ACB), // "LOW PASS\nSTEP"
    item(ADV, 0, 0x4eb, cb::TRANSFORM_FILTER_ACB), // "BANDPASS"
    item(ADV, 0, 0x380, cb::TRANSFORM_WINDOW_ACB), // "WINDOW\n \x02\x19%s"
    item(ADV, 18, 0x091, cb::KEYBOARD_ACB), // "VELOCITY F.\n \x02\x19%d%%"
    item(NEXT, 0, NONE, menu::BACK),
    // menu_bandwidth (124)
    item(ADV, 0, 0x605, cb::BANDWIDTH_ACB), // "%u Hz"
    item(ADV, 1, 0x605, cb::BANDWIDTH_ACB), // "%u Hz"
    item(ADV, 3, 0x605, cb::BANDWIDTH_ACB), // "%u Hz"
    item(ADV, 11, 0x605, cb::BANDWIDTH_ACB), // "%u Hz"
    item(ADV, 39, 0x605, cb::BANDWIDTH_ACB), // "%u Hz"
    item(ADV, 131, 0x605, cb::BANDWIDTH_ACB), // "%u Hz"
    item(NEXT, 0, NONE, menu::BACK),
    // menu_smooth_count (131)
    item(ADV, 1, 0x244, cb::VNA_MODE_ACB), // "SMOOTH\n \x02\x19%s avg"
    item(ADV, 0, 0x443, cb::SMOOTH_ACB), // "SMOOTH\nOFF"
    item(ADV, 1, 0x667, cb::SMOOTH_ACB), // "x%d"
    item(ADV, 2, 0x667, cb::SMOOTH_ACB), // "x%d"
    item(ADV, 4, 0x667, cb::SMOOTH_ACB), // "x%d"
    item(ADV, 5, 0x667, cb::SMOOTH_ACB), // "x%d"
    item(ADV, 6, 0x667, cb::SMOOTH_ACB), // "x%d"
    item(NEXT, 0, NONE, menu::BACK),
    // menu_display (139)
    item(ADV, 0, 0x4e5, cb::TRACES_ACB), // "TRACE"
    item(SUB, 0, 0x0b8, menu::FORMATS11), // "FORMAT\n S11 (REFL)"
    item(SUB, 0, 0x0cb, menu::FORMATS21), // "FORMAT\n S21 (THRU)"
    item(ADV, 0, 0x2d1, cb::CHANNEL_ACB), // "CHANNEL\n \x02\x19%s"
    item(SUB, 0, 0x3da, menu::SCALE), // "SCALE"
    item(SUB, 0, 0x4bd, menu::TRANSFORM), // "TRANSFORM"
    item(ADV, 0, 0x016, cb::BANDWIDTH_SEL_ACB), // "IF BANDWIDTH\n \x02\x19%uHz"
    item(SUB, 0, 0x399, menu::SMOOTH_COUNT), // "DATA SMOOTH"
    item(NEXT, 0, NONE, menu::BACK),
    // menu_sweep_points (148)
    item(ADV, 7, 0x222, cb::KEYBOARD_ACB), // "SET POINTS\n \x02\x19%d"
    item(ADV, 0, 0x4d0, cb::POINTS_ACB), // "%d point"
    item(ADV, 1, 0x4d0, cb::POINTS_ACB), // "%d point"
    item_h4(ADV, 2, 0x4d0, cb::POINTS_ACB), // "%d point"
    item_h4(ADV, 3, 0x4d0, cb::POINTS_ACB), // "%d point"
    item_h4(ADV, 4, 0x4d0, cb::POINTS_ACB), // "%d point"
    item(NEXT, 0, NONE, menu::BACK),
    // menu_stimulus (155)
    item(ADV, 0, 0x58f, cb::KEYBOARD_ACB), // "START"
    item(ADV, 1, 0x5e4, cb::KEYBOARD_ACB), // "STOP"
    item(ADV, 2, 0x4c9, cb::KEYBOARD_ACB), // "CENTER"
    item(ADV, 3, 0x5dd, cb::KEYBOARD_ACB), // "SPAN"
    item(ADV, 4, 0x59d, cb::KEYBOARD_ACB), // "CW FREQ"
    item(ADV, 5, 0x0de, cb::KEYBOARD_ACB), // "FREQ STEP\n \x02\x19%bFHz"
    item(ADV, 6, 0x1bc, cb::KEYBOARD_ACB), // "JOG STEP\n \x02\x19AUTO"
    item(ADV, 0, 0x150, cb::POINTS_SEL_ACB), // "SWEEP POINTS\n \x02\x19%u"
    item(NEXT, 0, NONE, menu::BACK),
    // menu_marker_sel (164)
    item(ADV, 0, 0x48b, cb::MARKER_SEL_ACB), // "MARKER %d"
    item(ADV, 1, 0x48b, cb::MARKER_SEL_ACB), // "MARKER %d"
    item(ADV, 2, 0x48b, cb::MARKER_SEL_ACB), // "MARKER %d"
    item(ADV, 3, 0x48b, cb::MARKER_SEL_ACB), // "MARKER %d"
    item(ADV, 4, 0x48b, cb::MARKER_SEL_ACB), // "MARKER %d"
    item(ADV, 5, 0x48b, cb::MARKER_SEL_ACB), // "MARKER %d"
    item(ADV, 6, 0x48b, cb::MARKER_SEL_ACB), // "MARKER %d"
    item(ADV, 7, 0x48b, cb::MARKER_SEL_ACB), // "MARKER %d"
    item(CALL, 0, 0x595, cb::MARKER_DISABLE_ALL_CB), // "ALL OFF"
    item(ADV, 0, 0x617, cb::MARKER_DELTA_ACB), // "DELTA"
    item(NEXT, 0, NONE, menu::BACK),
    // menu_marker_ops (175)
    item(CALL, 0, 0x58d, cb::MARKER_OP_CB), // "\x1b START"
    item(CALL, 1, 0x5e2, cb::MARKER_OP_CB), // "\x1b STOP"
    item(CALL, 2, 0x4c7, cb::MARKER_OP_CB), // "\x1b CENTER"
    item(CALL, 4, 0x5db, cb::MARKER_OP_CB), // "\x1b SPAN"
    item(CALL, 6, 0x459, cb::MARKER_OP_CB), // "\x1b E-DELAY"
    item(NEXT, 0, NONE, menu::BACK),
    // menu_marker_s21smith (181)
    item(ADV, 0, 0x101, cb::MARKER_SMITH_ACB), // "%s"
    item(ADV, 1, 0x101, cb::MARKER_SMITH_ACB), // "%s"
    item(ADV, 2, 0x101, cb::MARKER_SMITH_ACB), // "%s"
    item(ADV, 9, 0x101, cb::MARKER_SMITH_ACB), // "%s"
    item(ADV, 10, 0x101, cb::MARKER_SMITH_ACB), // "%s"
    item(ADV, 11, 0x101, cb::MARKER_SMITH_ACB), // "%s"
    item(ADV, 12, 0x101, cb::MARKER_SMITH_ACB), // "%s"
    item(NEXT, 0, NONE, menu::BACK),
    // menu_marker_s11smith (189)
    item(ADV, 0, 0x101, cb::MARKER_SMITH_ACB), // "%s"
    item(ADV, 1, 0x101, cb::MARKER_SMITH_ACB), // "%s"
    item(ADV, 2, 0x101, cb::MARKER_SMITH_ACB), // "%s"
    item(ADV, 3, 0x101, cb::MARKER_SMITH_ACB), // "%s"
    item(ADV, 4, 0x101, cb::MARKER_SMITH_ACB), // "%s"
    item(ADV, 5, 0x101, cb::MARKER_SMITH_ACB), // "%s"
    item(ADV, 6, 0x101, cb::MARKER_SMITH_ACB), // "%s"
    item(ADV, 7, 0x101, cb::MARKER_SMITH_ACB), // "%s"
    item(ADV, 8, 0x101, cb::MARKER_SMITH_ACB), // "%s"
    item(NEXT, 0, NONE, menu::BACK),
    // menu_measure_lc (199)
    item(ADV, 0, 0x44a, cb::MEASURE_ACB), // "OFF"
    item(ADV, 1, 0x481, cb::MEASURE_ACB), // "L/C MATCH"
    item(NEXT, 0, NONE, menu::BACK),
    // menu_measure_cable (202)
    item(ADV, 0, 0x44a, cb::MEASURE_ACB), // "OFF"
    item(ADV, 6, 0x325, cb::MEASURE_ACB), // "CABLE\n (S11)"
    item(ADV, 18, 0x091, cb::KEYBOARD_ACB), // "VELOCITY F.\n \x02\x19%d%%"
    item(ADV, 19, 0x332, cb::KEYBOARD_ACB), // "CABLE LENGTH"
    item(NEXT, 0, NONE, menu::BACK),
    // menu_measure_resonance (207)
    item(ADV, 0, 0x44a, cb::MEASURE_ACB), // "OFF"
    item(ADV, 7, 0x1de, cb::MEASURE_ACB), // "RESONANCE\n (S11)"
    item(NEXT, 0, NONE, menu::BACK),
    // menu_measure_s21 (210)
    item(ADV, 0, 0x44a, cb::MEASURE_ACB), // "OFF"
    item(ADV, 2, 0x285, cb::MEASURE_ACB), // "SHUNT LC\n (S21)"
    item(ADV, 3, 0x211, cb::MEASURE_ACB), // "SERIES LC\n (S21)"
    item(ADV, 4, 0x187, cb::MEASURE_ACB), // "SERIES\nXTAL (S21)"
    item(ADV, 23, 0x295, cb::KEYBOARD_ACB), // " Rl = \x02\x19%b.4F\x1e"
    item(NEXT, 0, NONE, menu::BACK),
    // menu_measure_filter (216)
    item(ADV, 0, 0x44a, cb::MEASURE_ACB), // "OFF"
    item(ADV, 5, 0x2ed, cb::MEASURE_ACB), // "FILTER\n (S21)"
    item(NEXT, 0, NONE, menu::BACK),
    // menu_measure (219)
    item(ADV, 0, 0x44a, cb::MEASURE_ACB), // "OFF"
    item(ADV, 1, 0x481, cb::MEASURE_ACB), // "L/C MATCH"
    item(ADV, 6, 0x325, cb::MEASURE_ACB), // "CABLE\n (S11)"
    item(ADV, 7, 0x1de, cb::MEASURE_ACB), // "RESONANCE\n (S11)"
    item(ADV, 2, 0x285, cb::MEASURE_ACB), // "SHUNT LC\n (S21)"
    item(ADV, 3, 0x211, cb::MEASURE_ACB), // "SERIES LC\n (S21)"
    item(ADV, 4, 0x187, cb::MEASURE_ACB), // "SERIES\nXTAL (S21)"
    item(ADV, 5, 0x2ed, cb::MEASURE_ACB), // "FILTER\n (S21)"
    item(NEXT, 0, NONE, menu::BACK),
    // menu_marker (228)
    item(SUB, 0, 0x317, menu::MARKER_SEL), // "SELECT\nMARKER"
    item(ADV, 3, 0x359, cb::VNA_MODE_ACB), // "SEARCH\n \x02\x19%s"
    item(CALL, 255, 0x309, cb::MARKER_SEARCH_DIR_CB), // "SEARCH\n \x1aLEFT"
    item(CALL, 1, 0x2b3, cb::MARKER_SEARCH_DIR_CB), // "SEARCH\n \x1bRIGHT"
    item(SUB, 0, 0x3f6, menu::MARKER_OPS), // "OPERATIONS"
    item(ADV, 0, 0x584, cb::MARKER_TRACKING_ACB), // "TRACKING"
    item(NEXT, 0, NONE, menu::BACK),
    // menu_dfu (235)
    item(CALL, 0, 0x069, cb::DFU_CB), // "RESET AND\nENTER DFU"
    item(NEXT, 0, NONE, menu::BACK),
    // menu_serial_speed (237)
    item(ADV, 0, 0x14d, cb::SERIAL_SPEED_ACB), // "%u"
    item(ADV, 1, 0x14d, cb::SERIAL_SPEED_ACB), // "%u"
    item(ADV, 2, 0x14d, cb::SERIAL_SPEED_ACB), // "%u"
    item(ADV, 3, 0x14d, cb::SERIAL_SPEED_ACB), // "%u"
    item(ADV, 4, 0x14d, cb::SERIAL_SPEED_ACB), // "%u"
    item(ADV, 5, 0x14d, cb::SERIAL_SPEED_ACB), // "%u"
    item(ADV, 6, 0x14d, cb::SERIAL_SPEED_ACB), // "%u"
    item(ADV, 7, 0x14d, cb::SERIAL_SPEED_ACB), // "%u"
    item(ADV, 8, 0x14d, cb::SERIAL_SPEED_ACB), // "%u"
    item(ADV, 9, 0x14d, cb::SERIAL_SPEED_ACB), // "%u"
    item(NEXT, 0, NONE, menu::BACK),
    // menu_connection (248)
    item(ADV, 2, 0x1ab, cb::VNA_MODE_ACB), // "CONNECTION\n \x02\x19%s"
    item(ADV, 0, 0x13d, cb::SERIAL_SPEED_SEL_ACB), // "SERIAL SPEED\n \x02\x19%u"
    item(NEXT, 0, NONE, menu::BACK),
    // menu_clear (251)
    item(CALL, 4, 0x055, cb::CONFIG_CB), // "CLEAR ALL\nAND RESET"
    item(NEXT, 0, NONE, menu::BACK),
    // menu_offset (253)
    item(ADV, 0, 0x182, cb::OFFSET_ACB), // "%dHz"
    item(ADV, 1, 0x182, cb::OFFSET_ACB), // "%dHz"
    item(ADV, 2, 0x182, cb::OFFSET_ACB), // "%dHz"
    item(ADV, 3, 0x182, cb::OFFSET_ACB), // "%dHz"
    item(ADV, 4, 0x182, cb::OFFSET_ACB), // "%dHz"
    item(ADV, 5, 0x182, cb::OFFSET_ACB), // "%dHz"
    item(ADV, 6, 0x182, cb::OFFSET_ACB), // "%dHz"
    item(ADV, 7, 0x182, cb::OFFSET_ACB), // "%dHz"
    item(NEXT, 0, NONE, menu::BACK),
    // menu_device1 (262)
    item(ADV, 0, 0x3eb, cb::BAND_SEL_ACB), // "MODE\n \x02\x19%s"
    item(ADV, 8, 0x275, cb::VNA_MODE_ACB), // "SEPARATOR\n \x02\x19%s"
    item(ADV, 10, 0x2c2, cb::VNA_MODE_ACB), // "USB DEVICE\nUID"
    item(CALL, 5, 0x2df, cb::SDCARD_CB), // "DUMP\nFIRMWARE"
    item(CALL, 6, 0x02b, cb::SDCARD_BROWSE_CB), // "LOAD COMMAND\n SCRIPT"
    item(SUB, 0, 0x33f, menu::CLEAR), // "CLEAR CONFIG"
    item(NEXT, 0, NONE, menu::BACK),
    // menu_rtc (269)
    item(ADV, 24, 0x560, cb::KEYBOARD_ACB), // "SET DATE"
    item(ADV, 25, 0x569, cb::KEYBOARD_ACB), // "SET TIME"
    item(ADV, 26, 0x040, cb::KEYBOARD_ACB), // "RTC CAL\n \x02\x19%+b.3fppm"
    item(ADV, 0, 0x12a, cb::RTC_OUT_ACB), // "RTC 512Hz\n Led2 %s"
    item(NEXT, 0, NONE, menu::BACK),
    // menu_device (274)
    item(ADV, 21, 0x199, cb::KEYBOARD_ACB), // "THRESHOLD\n \x02\x19%.6q"
    item(ADV, 20, 0x366, cb::KEYBOARD_ACB), // "TCXO\n \x02\x19%.6q"
    item(ADV, 22, 0x07d, cb::KEYBOARD_ACB), // "VBAT OFFSET\n \x02\x19%umV"
    item(ADV, 0, 0x175, cb::OFFSET_SEL_ACB), // "IF OFFSET\n \x02\x19%dHz"
    item(ADV, 6, 0x2a4, cb::VNA_MODE_ACB), // "REMEMBER\nSTATE"
    item(ADV, 7, 0x34c, cb::VNA_MODE_ACB), // "FLIP\nDISPLAY"
    item(SUB, 0, 0x63b, menu::DFU), // "\x1bDFU"
    item(SUB, 0, 0x5d4, menu::DEVICE1), // "\x1b MORE"
    item(NEXT, 0, NONE, menu::BACK),
    // menu_config (283)
    item(CALL, 0, 0x4b3, cb::CONFIG_CB), // "TOUCH CAL"
    item(CALL, 1, 0x44e, cb::CONFIG_CB), // "TOUCH TEST"
    item(SUB, 0, 0x255, menu::DEVICE), // "EXPERT\nSETTINGS"
    item(CALL, 3, 0x3bd, cb::CONFIG_CB), // "SAVE CONFIG"
    item(SUB, 0, 0x3e0, menu::CONNECTION), // "CONNECTION"
    item(CALL, 2, 0x5bd, cb::CONFIG_CB), // "VERSION"
    item_h4(ADV, 0, 0x0a5, cb::BRIGHTNESS_ACB), // "BRIGHTNESS\n \x02\x19%d%%"
    item(SUB, 0, 0x477, menu::RTC), // "DATE/TIME"
    item(NEXT, 0, NONE, menu::BACK),
    // menu_top (292)
    item(SUB, 0, 0x351, menu::DISPLAY), // "DISPLAY"
    item(SUB, 0, 0x31e, menu::MARKER), // "MARKER"
    item(SUB, 0, 0x572, menu::STIMULUS), // "STIMULUS"
    item(SUB, 0, 0x46d, menu::CAL), // "CALIBRATE"
    item(SUB, 0, 0x5fe, menu::RECALL), // "RECALL"
    item(CALL, 0, 0x5a5, cb::MEASURE_CB), // "MEASURE"
    item(SUB, 0, 0x10f, menu::SDCARD), // "SD CARD"
    item(SUB, 0, 0x345, menu::CONFIG), // "CONFIG"
    item(ADV, 0, 0x4d9, cb::PAUSE_ACB), // "%s\nSWEEP"
    item(NEXT, 0, NONE, NONE),
];

/// The labels, each ended by a zero byte. An item holds the offset of its label.
#[rustfmt::skip]
pub static LABELS: [u8; 1647] = *b"\
S21 OFFSET\n \x02\x19%b.3FdB\0IF BANDWIDTH\n \x02\x19%uHz\0LOAD COMMAND\n SCRIPT\0\
RTC CAL\n \x02\x19%+b.3fppm\0CLEAR ALL\nAND RESET\0RESET AND\nENTER DFU\0\
VBAT OFFSET\n \x02\x19%umV\0VELOCITY F.\n \x02\x19%d%%\0BRIGHTNESS\n \x02\x19%d%%\0\
FORMAT\n S11 (REFL)\0FORMAT\n S21 (THRU)\0FREQ STEP\n \x02\x19%bFHz\0\
IMAGE FORMAT\n \x02\x19%s\0LOAD FROM\n SD CARD\0REFERENCE\nPOSITION\0RTC 512Hz\n Led2 %s\0\
SERIAL SPEED\n \x02\x19%u\0SWEEP POINTS\n \x02\x19%u\0ENHANCED\nRESPONSE\0\
IF OFFSET\n \x02\x19%dHz\0SERIES\nXTAL (S21)\0THRESHOLD\n \x02\x19%.6q\0\
CONNECTION\n \x02\x19%s\0JOG STEP\n \x02\x19AUTO\0LOW PASS\nIMPULSE\0RESONANCE\n (S11)\0\
SAVE\nCALIBRATION\0SAVE TO\n SD CARD\0SERIES LC\n (S21)\0SET POINTS\n \x02\x19%d\0\
SHOW GRID\nVALUES\0SMOOTH\n \x02\x19%s avg\0EXPERT\nSETTINGS\0LOAD\nSCREENSHOT\0\
SEPARATOR\n \x02\x19%s\0SHUNT LC\n (S21)\0 Rl = \x02\x19%b.4F\x1e\0REMEMBER\nSTATE\0\
SEARCH\n \x1bRIGHT\0USB DEVICE\nUID\0CHANNEL\n \x02\x19%s\0DUMP\nFIRMWARE\0FILTER\n (S21)\0\
LOW PASS\nSTEP\0SEARCH\n \x1aLEFT\0SELECT\nMARKER\0CABLE\n (S11)\0CABLE LENGTH\0\
CLEAR CONFIG\0FLIP\nDISPLAY\0SEARCH\n \x02\x19%s\0TCXO\n \x02\x19%.6q\0TRANSFORM\n%s\0\
WINDOW\n \x02\x19%s\0CONDUCTANCE\0DATA SMOOTH\0DONE IN RAM\0POWER  AUTO\0SAVE CONFIG\0\
SUSCEPTANCE\0AUTO SCALE\0CONNECTION\0MODE\n \x02\x19%s\0OPERATIONS\0PARALLEL C\0PARALLEL L\0\
PARALLEL R\0PARALLEL X\0RESISTANCE\0SERIES |Z|\0SMOOTH\nOFF\0TOUCH TEST\0\x1b E-DELAY\0\
AUTO NAME\0CALIBRATE\0DATE/TIME\0L/C MATCH\0MARKER %d\0REACTANCE\0SCALE/DIV\0SHUNT |Z|\0\
TOUCH CAL\0TRANSFORM\0\x1b CENTER\0%d point\0%s\nSWEEP\0%s TRACE\0BANDPASS\0DOT GRID\0\
Empty %d\0LOAD CAL\0LOAD S1P\0LOAD S2P\0Q FACTOR\0SAVE S1P\0SAVE S2P\0SERIES C\0SERIES L\0\
SERIES R\0SERIES X\0SET DATE\0SET TIME\0STIMULUS\0TRACE %d\0TRACKING\0\x1b START\0ALL OFF\0\
CW FREQ\0MEASURE\0SHUNT R\0SHUNT X\0VERSION\0Z PHASE\0\x1a BACK\0\x1b MORE\0\x1b SPAN\0\
\x1b STOP\0BOTTOM\0LINEAR\0LOGMAG\0RECALL\0%u Hz\0%u mA\0APPLY\0DELTA\0ISOLN\0POLAR\0RANGE\0\
SHORT\0SMITH\0\x1bDFU\0DONE\0IMAG\0LOAD\0OPEN\0REAL\0SAVE\0THRU\0SWR\0x%d\0|Y|\0";
