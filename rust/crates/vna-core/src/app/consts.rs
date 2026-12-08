//! Bit assignments and limits of the C application state.
//! Locators name the C baseline (`cb6427c`). Both default builds use these values.

/// `sweep_mode`, nanovna.h:414–421.
pub mod sweep_mode {
    pub const ENABLE: u8 = 0x01;
    pub const ONCE: u8 = 0x02;
    pub const SCAN_GRID: u8 = 0x04;
    pub const BINARY: u8 = 0x08;
    pub const REMOTE_MODAL: u8 = 0x10;
    pub const UI_BUSY: u8 = 0x20;
    pub const REMOTE: u8 = 0x40;
    pub const UI_MODE: u8 = 0x80;
}

/// Plot redraw requests, nanovna.h:1139–1152.
pub mod redraw {
    pub const PLOT: u16 = 1 << 0;
    pub const AREA: u16 = 1 << 1;
    pub const CELLS: u16 = 1 << 2;
    pub const FREQUENCY: u16 = 1 << 3;
    pub const CAL_STATUS: u16 = 1 << 4;
    pub const MARKER: u16 = 1 << 5;
    pub const REFERENCE: u16 = 1 << 6;
    pub const GRID_VALUE: u16 = 1 << 7;
    pub const BATTERY: u16 = 1 << 8;
    pub const CLRSCR: u16 = 1 << 9;
    pub const BACKUP: u16 = 1 << 10;
    pub const ALL: u16 = CLRSCR | AREA | CAL_STATUS | BATTERY | FREQUENCY;
}

/// `operation_requested`, nanovna.h:1470–1473.
pub mod op {
    pub const NONE: u8 = 0x00;
    pub const LEVER: u8 = 0x01;
    pub const TOUCH: u8 = 0x02;
    pub const CONSOLE: u8 = 0x04;
}

/// `props_mode` (`properties_t._mode`), nanovna.h:937–956.
pub mod props_mode {
    pub const DOMAIN_MODE: u16 = 1 << 0;
    pub const DOMAIN_FREQ: u16 = 0;
    pub const DOMAIN_TIME: u16 = 1 << 0;
    pub const TD_FUNC: u16 = 0b11 << 1;
    pub const TD_FUNC_BANDPASS: u16 = 0b00 << 1;
    pub const TD_FUNC_LOWPASS_IMPULSE: u16 = 0b01 << 1;
    pub const TD_FUNC_LOWPASS_STEP: u16 = 0b10 << 1;
    pub const TD_WINDOW: u16 = 0b11 << 3;
    pub const TD_WINDOW_NORMAL: u16 = 0b00 << 3;
    pub const TD_WINDOW_MINIMUM: u16 = 0b01 << 3;
    pub const TD_WINDOW_MAXIMUM: u16 = 0b10 << 3;
    pub const TD_CENTER_SPAN: u16 = 1 << 6;
    pub const TD_MARKER_TRACK: u16 = 1 << 7;
    pub const TD_MARKER_DELTA: u16 = 1 << 8;
}

/// Bit numbers in `config._vna_mode`, nanovna.h:963–988 with every option of the default builds.
pub mod vna_mode {
    pub const AUTO_NAME: u16 = 0;
    pub const SMOOTH: u16 = 1;
    pub const CONNECTION: u16 = 2;
    pub const SEARCH: u16 = 3;
    pub const SHOW_GRID: u16 = 4;
    pub const DOT_GRID: u16 = 5;
    pub const BACKUP: u16 = 6;
    pub const FLIP_DISPLAY: u16 = 7;
    pub const SEPARATOR: u16 = 8;
    pub const TIFF: u16 = 9;
    pub const USB_UID: u16 = 10;
}

/// Sweep channel and correction mask, nanovna.h:1485–1486 and main.c:1227–1232.
pub mod sweep_mask {
    pub const CH0_MEASURE: u16 = 1 << 0;
    pub const CH1_MEASURE: u16 = 1 << 1;
    pub const APPLY_EDELAY_S11: u16 = 1 << 2;
    pub const APPLY_EDELAY_S21: u16 = 1 << 3;
    pub const APPLY_S21_OFFSET: u16 = 1 << 4;
    pub const APPLY_CALIBRATION: u16 = 1 << 5;
    pub const USE_INTERPOLATION: u16 = 1 << 6;
    pub const USE_RENORMALIZATION: u16 = 1 << 7;
}

/// `capture_flags`, main.c:148–152. The low two bits are the channel bits of `sweep_mask`.
pub mod capture {
    pub const CH0: u8 = 1 << 0;
    pub const CH1: u8 = 1 << 1;
    pub const PENDING_DISPLAY: u8 = 1 << 2;
    pub const FROZEN: u8 = 1 << 3;
}

/// `enum stimulus_type`, nanovna.h:345. The console word list (main.c:1842) is in a
/// different order: its index 3 (`span`) is `Cw` here and its index 4 (`cw`) is `Span`.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
#[repr(u8)]
pub enum Stimulus {
    Start = 0,
    Stop = 1,
    Center = 2,
    Cw = 3,
    Span = 4,
    Step = 5,
    Var = 6,
}

impl Stimulus {
    /// The C `type` argument. Values above `ST_VAR` have no setter case in C.
    pub const fn from_index(index: u16) -> Option<Self> {
        Some(match index {
            0 => Self::Start,
            1 => Self::Stop,
            2 => Self::Center,
            3 => Self::Cw,
            4 => Self::Span,
            5 => Self::Step,
            6 => Self::Var,
            _ => return None,
        })
    }
}

/// nanovna.h:180 with `__ZEETK__`.
pub const FREQUENCY_MIN: u32 = 600;
/// nanovna.h:186.
pub const FREQUENCY_MAX: u32 = 2_000_000_000;
/// nanovna.h:190 with `__ZEETK__`.
pub const FREQUENCY_THRESHOLD: u32 = 300_000_110;
/// nanovna.h:268: `FREQUENCY_IF_K * 1000` at the 192 kHz processing rate.
pub const FREQUENCY_OFFSET: i32 = 12_000;
/// nanovna.h:203.
pub const XTALFREQ: u32 = 26_000_000;
/// nanovna.h:283–295: 101 on both boards.
pub const POINTS_COUNT_DEFAULT: u16 = 101;
/// nanovna.h:168.
pub const SWEEP_POINTS_MIN: u16 = crate::storage::MIN_SWEEP_POINTS;
/// nanovna.h:933–934.
/// `MAX_TRACE_TYPE`, nanovna.h:869.
pub const TRACE_TYPE_COUNT: u8 = 30;
pub const MARKER_INVALID: i8 = -1;
pub const TRACE_INVALID: i8 = -1;
/// si5351.h:45–46.
pub const DRIVE_STRENGTH_8MA: u8 = 3;
pub const DRIVE_STRENGTH_AUTO: u8 = 0xff;
/// `AUDIO_ADC_FREQ / AUDIO_SAMPLES_COUNT`, nanovna.h:134,155,267.
pub const MEASURES_PER_SECOND: u32 = 192_000 / 48;
/// Bandwidth settings at 4000 measures per second, nanovna.h:488–494: the
/// number of measures averaged per point, less one.
pub const BANDWIDTH_4000: u16 = 0;
pub const BANDWIDTH_2000: u16 = 1;
pub const BANDWIDTH_1000: u16 = 3;
pub const BANDWIDTH_333: u16 = 11;
pub const BANDWIDTH_100: u16 = 39;
pub const BANDWIDTH_30: u16 = 131;
/// `enum {LM_MARKER, ...}`, nanovna.h:931.
pub const LM_MARKER: u8 = 0;
pub const LM_SEARCH: u8 = 1;
pub const LM_FREQ_0: u8 = 2;
pub const LM_FREQ_1: u8 = 3;
pub const LM_EDELAY: u8 = 4;
