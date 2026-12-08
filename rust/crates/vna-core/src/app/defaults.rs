//! Power-on values of the configuration and properties (main.c:976–1071).

use super::consts::*;
use crate::cal::{Calibration, Grid};
use crate::storage::{Config, Marker, Properties, Trace};

/// `DEFAULT_TOUCH_CONFIG` of the 2.8 inch panels (NanoVNA-H), nanovna.h:1171.
pub const H_TOUCH_CALIBRATION: [i16; 4] = [530, 795, 3460, 3350];
/// `DEFAULT_TOUCH_CONFIG` of the 4.0 inch panel (NanoVNA-H4), nanovna.h:1184.
pub const H4_TOUCH_CALIBRATION: [i16; 4] = [380, 665, 3600, 3450];

/// 16-bit colour in the byte order of the display bus, nanovna.h:1213.
const fn rgb565(r: u16, g: u16, b: u16) -> u16 {
    ((g & 0x1c) << 11) | ((b & 0xf8) << 5) | (r & 0xf8) | ((g & 0xe0) >> 5)
}

/// `LCD_DEFAULT_PALETTE`, nanovna.h:1259–1287. Entries 27 to 31 are zero.
const PALETTE: [u16; 32] = {
    let colors: [(u16, u16, u16); 27] = [
        (0, 0, 0),       // LCD_BG_COLOR
        (255, 255, 255), // LCD_FG_COLOR
        (128, 128, 128), // LCD_GRID_COLOR
        (230, 230, 230), // LCD_MENU_COLOR
        (0, 0, 0),       // LCD_MENU_TEXT_COLOR
        (210, 210, 210), // LCD_MENU_ACTIVE_COLOR
        (255, 255, 0),   // LCD_TRACE_1_COLOR
        (0, 255, 255),   // LCD_TRACE_2_COLOR
        (0, 255, 0),     // LCD_TRACE_3_COLOR
        (255, 0, 255),   // LCD_TRACE_4_COLOR
        (255, 0, 0),     // LCD_TRACE_5_COLOR
        (0, 0, 255),     // LCD_TRACE_6_COLOR
        (31, 227, 0),    // LCD_NORMAL_BAT_COLOR
        (255, 0, 0),     // LCD_LOW_BAT_COLOR
        (128, 255, 128), // LCD_SPEC_INPUT_COLOR
        (255, 255, 255), // LCD_RISE_EDGE_COLOR
        (128, 128, 128), // LCD_FALLEN_EDGE_COLOR
        (0, 0, 255),     // LCD_SWEEP_LINE_COLOR
        (196, 196, 196), // LCD_BW_TEXT_COLOR
        (0, 0, 0),       // LCD_INPUT_TEXT_COLOR
        (255, 255, 255), // LCD_INPUT_BG_COLOR
        (255, 255, 255), // LCD_MEASURE_COLOR
        (96, 96, 96),    // LCD_GRID_VALUE_COLOR
        (31, 227, 0),    // LCD_INTERP_CAL_COLOR
        (255, 0, 0),     // LCD_DISABLE_CAL_COLOR
        (0, 0, 192),     // LCD_LINK_COLOR
        (0, 0, 0),       // LCD_TXT_SHADOW_COLOR
    ];
    let mut palette = [0; 32];
    let mut index = 0;
    while index < colors.len() {
        let (r, g, b) = colors[index];
        palette[index] = rgb565(r, g, b);
        index += 1;
    }
    palette
};

/// The initializer of the C `config` object, main.c:976–999.
pub const fn default_config(touch_calibration: [i16; 4]) -> Config {
    Config {
        harmonic_threshold: FREQUENCY_THRESHOLD,
        if_frequency: FREQUENCY_OFFSET,
        touch_calibration,
        mode: 0x10,
        dac: 1922,
        battery_offset: 450,
        bandwidth: BANDWIDTH_1000,
        lever_mode: LM_MARKER,
        brightness: 70,
        palette: PALETTE,
        palette_padding: [0; 2],
        serial_speed: 38_400,
        crystal_frequency: XTALFREQ,
        measurement_resistance: 50.0,
        band_mode: 2,
        reserved: [0; 3],
    }
}

/// All-zero configuration, the state of the C object before `.data` is copied.
/// The `config` initializer of the NanoVNA-H image: one read-only record that
/// [`super::AppState::init`] copies, as the C startup code copies `.data`.
pub static H_DEFAULT_CONFIG: Config = default_config(H_TOUCH_CALIBRATION);
/// The `config` initializer of the NanoVNA-H4 image.
pub static H4_DEFAULT_CONFIG: Config = default_config(H4_TOUCH_CALIBRATION);

pub(super) const ZERO_CONFIG: Config = Config {
    harmonic_threshold: 0,
    if_frequency: 0,
    touch_calibration: [0; 4],
    mode: 0,
    dac: 0,
    battery_offset: 0,
    bandwidth: 0,
    lever_mode: 0,
    brightness: 0,
    palette: [0; 32],
    palette_padding: [0; 2],
    serial_speed: 0,
    crystal_frequency: 0,
    measurement_resistance: 0.0,
    band_mode: 0,
    reserved: [0; 3],
};

const ZERO_TRACE: Trace = Trace {
    enabled: 0,
    kind: 0,
    channel: 0,
    smith_format: 0,
    scale: 0.0,
    reference_position: 0.0,
};

const ZERO_MARKER: Marker = Marker {
    enabled: 0,
    reserved: 0,
    index: 0,
    frequency: 0,
};

const ZERO_GRID: Grid = Grid {
    start: 0,
    stop: 0,
    points: 0,
};

/// `current_props` in `.bss`, main.c:1001.
pub(super) const fn zero_properties<const POINTS: usize>() -> Properties<POINTS> {
    Properties {
        sweep: ZERO_GRID,
        calibration: Calibration {
            grid: ZERO_GRID,
            status: 0,
            data: [[[0.0; 2]; POINTS]; 5],
        },
        frequency_step: 0,
        mode: 0,
        current_trace: 0,
        active_marker: 0,
        previous_marker: 0,
        power: 0,
        calibration_power: 0,
        measurement: 0,
        calibration_padding: [0; 2],
        traces: [ZERO_TRACE; 4],
        markers: [ZERO_MARKER; 8],
        reserved: 0,
        velocity_factor: 0,
        delay_padding: [0; 2],
        electrical_delay: [0.0; 2],
        delay_step: 0.0,
        transmission_offset: 0.0,
        port_impedance: 0.0,
        calibration_load: 0.0,
        reserved_words: [0; 7],
    }
}

const TRC_LOGMAG: u8 = 0;
const TRC_PHASE: u8 = 1;
const TRC_SMITH: u8 = 3;
const MS_REIM: u8 = 2;
const MS_RX: u8 = 3;
const NGRIDY: f32 = 8.0;

const fn trace(kind: u8, channel: u8, smith_format: u8, scale: f32, refpos: f32) -> Trace {
    Trace {
        enabled: 1,
        kind,
        channel,
        smith_format,
        scale,
        reference_position: refpos,
    }
}

/// `def_trace`, main.c:1004–1009.
const DEFAULT_TRACES: [Trace; 4] = [
    trace(TRC_LOGMAG, 0, MS_RX, 10.0, NGRIDY - 1.0),
    trace(TRC_LOGMAG, 1, MS_REIM, 10.0, NGRIDY - 1.0),
    trace(TRC_SMITH, 0, MS_RX, 1.0, 0.0),
    trace(TRC_PHASE, 1, MS_REIM, 90.0, NGRIDY / 2.0),
];

/// `def_markers`, main.c:1011–1034: marker n at (20 + 10 n) % of the default points.
const DEFAULT_MARKERS: [Marker; 8] = {
    let mut markers = [ZERO_MARKER; 8];
    let mut index = 0;
    while index < markers.len() {
        markers[index].index = (20 + 10 * index as u16) * POINTS_COUNT_DEFAULT / 100 - 1;
        index += 1;
    }
    markers[0].enabled = 1;
    markers
};

/// `load_default_properties`, main.c:1037–1071. Like C, this leaves the calibration
/// arrays, the padding and the reserved words unchanged.
pub(super) fn load_default_properties<const POINTS: usize>(props: &mut Properties<POINTS>) {
    let range = Grid {
        start: 50_000,
        stop: 900_000_000,
        points: POINTS_COUNT_DEFAULT,
    };
    props.sweep = range;
    props.frequency_step = 0;
    props.calibration.grid = range;
    props.calibration.status = 0;
    props.traces = DEFAULT_TRACES;
    props.markers = DEFAULT_MARKERS;
    props.electrical_delay = [0.0; 2];
    props.delay_step = 0.0;
    props.transmission_offset = 0.0;
    props.port_impedance = 50.0;
    props.calibration_load = 50.0;
    props.velocity_factor = 70;
    props.current_trace = 0;
    props.active_marker = 0;
    props.previous_marker = MARKER_INVALID;
    props.mode = 0;
    props.reserved = 0;
    props.power = DRIVE_STRENGTH_AUTO;
    props.calibration_power = DRIVE_STRENGTH_AUTO;
    props.measurement = 0;
}
