//! Native little-endian C records. Names and offsets follow INVENTORY.md.

use crate::cal::{Grid, Sample, TERM_COUNT};

use super::{CONFIG_MAGIC, H_POINTS, H4_POINTS, PROPERTIES_MAGIC, raw};

pub const CONFIG_SIZE: usize = 116;
pub const TRACE_COUNT: usize = 4;
pub const MARKER_COUNT: usize = 8;

#[derive(Clone, Copy, Debug)]
#[repr(C)]
pub struct Config {
    pub magic: u32,
    pub harmonic_threshold: u32,
    pub if_frequency: i32,
    pub touch_calibration: [i16; 4],
    pub mode: u16,
    pub dac: u16,
    pub battery_offset: u16,
    pub bandwidth: u16,
    pub lever_mode: u8,
    pub brightness: u8,
    pub palette: [u16; 32],
    pub palette_padding: [u8; 2],
    pub serial_speed: u32,
    pub crystal_frequency: u32,
    pub measurement_resistance: f32,
    pub band_mode: u8,
    pub reserved: [u8; 3],
    pub checksum: u32,
}

#[derive(Clone, Copy, Debug, Default)]
#[repr(C)]
pub struct Trace {
    pub enabled: u8,
    pub kind: u8,
    pub channel: u8,
    pub smith_format: u8,
    pub scale: f32,
    pub reference_position: f32,
}

#[derive(Clone, Copy, Debug, Default)]
#[repr(C)]
pub struct Marker {
    pub enabled: u8,
    pub reserved: u8,
    pub index: u16,
    pub frequency: u32,
}

#[repr(C)]
pub struct Properties<const POINTS: usize> {
    pub magic: u32,
    pub sweep_start: u32,
    pub sweep_stop: u32,
    pub calibration_start: u32,
    pub calibration_stop: u32,
    pub frequency_step: u32,
    pub mode: u16,
    pub sweep_points: u16,
    pub current_trace: i8,
    pub active_marker: i8,
    pub previous_marker: i8,
    pub power: u8,
    pub calibration_power: u8,
    pub measurement: u8,
    pub calibration_points: u16,
    pub calibration_status: u16,
    pub calibration_padding: [u8; 2],
    pub traces: [Trace; TRACE_COUNT],
    pub markers: [Marker; MARKER_COUNT],
    pub reserved: u8,
    pub velocity_factor: u8,
    pub delay_padding: [u8; 2],
    pub electrical_delay: [f32; 2],
    pub delay_step: f32,
    pub transmission_offset: f32,
    pub port_impedance: f32,
    pub calibration_load: f32,
    pub reserved_words: [u32; 7],
    pub calibration_data: [[Sample; POINTS]; TERM_COUNT],
    pub checksum: u32,
}

// These assertions also establish the no-implicit-padding invariant of raw.rs.
const fn field_size<T, F>(_: fn(&T) -> &F) -> usize {
    core::mem::size_of::<F>()
}

macro_rules! c_layout {
    ($ty:ty, $size:expr, $align:expr; $($field:ident: $offset:expr),+ $(,)?) => {
        const _: () = {
            assert!(core::mem::size_of::<$ty>() == $size);
            assert!(core::mem::align_of::<$ty>() == $align);
            $(assert!(core::mem::offset_of!($ty, $field) == $offset);)+
            assert!(0 $(+ field_size(|record: &$ty| &record.$field))+ == $size);
        };
    };
}

c_layout!(Trace, 12, 4;
    enabled: 0, kind: 1, channel: 2, smith_format: 3, scale: 4, reference_position: 8,
);
c_layout!(Marker, 8, 4;
    enabled: 0, reserved: 1, index: 2, frequency: 4,
);
c_layout!(Config, CONFIG_SIZE, 4;
    magic: 0, harmonic_threshold: 4, if_frequency: 8, touch_calibration: 12,
    mode: 20, dac: 22, battery_offset: 24, bandwidth: 26,
    lever_mode: 28, brightness: 29, palette: 30, palette_padding: 94,
    serial_speed: 96, crystal_frequency: 100, measurement_resistance: 104,
    band_mode: 108, reserved: 109, checksum: 112,
);

macro_rules! properties_layout {
    ($points:expr, $size:expr, $checksum:expr) => {
        c_layout!(Properties<$points>, $size, 4;
            magic: 0, sweep_start: 4, sweep_stop: 8, calibration_start: 12,
            calibration_stop: 16, frequency_step: 20, mode: 24, sweep_points: 26,
            current_trace: 28, active_marker: 29, previous_marker: 30, power: 31,
            calibration_power: 32, measurement: 33, calibration_points: 34,
            calibration_status: 36, calibration_padding: 38, traces: 40, markers: 88,
            reserved: 152, velocity_factor: 153, delay_padding: 154, electrical_delay: 156,
            delay_step: 164, transmission_offset: 168, port_impedance: 172, calibration_load: 176,
            reserved_words: 180, calibration_data: 208, checksum: $checksum,
        );
    };
}
properties_layout!(H_POINTS, 4252, 4248);
properties_layout!(H4_POINTS, 16252, 16248);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ImageError {
    Size,
    Magic,
    Checksum,
    SweepPoints,
    CalibrationPoints,
}

impl Config {
    pub const fn zeroed() -> Self {
        Self {
            magic: 0,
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
            checksum: 0,
        }
    }

    /// Stamp the native record and lend its complete byte image.
    pub fn encode(&mut self) -> &[u8] {
        raw::bytes(raw::seal(self, CONFIG_MAGIC))
    }

    /// Decode the stored fields before the flash recall clamp.
    pub fn decode(&mut self, image: &[u8]) -> Result<(), ImageError> {
        raw::decode(image, self, CONFIG_MAGIC, 0)
    }
}

impl Default for Config {
    fn default() -> Self {
        Self::zeroed()
    }
}

impl<const POINTS: usize> Default for Properties<POINTS> {
    fn default() -> Self {
        const { Self::zeroed() }
    }
}

impl<const POINTS: usize> Properties<POINTS> {
    pub const CHECKSUM_OFFSET: usize = core::mem::offset_of!(Self, checksum);
    pub const SIZE: usize = core::mem::size_of::<Self>();

    pub const fn zeroed() -> Self {
        Self {
            magic: 0,
            sweep_start: 0,
            sweep_stop: 0,
            calibration_start: 0,
            calibration_stop: 0,
            frequency_step: 0,
            mode: 0,
            sweep_points: 0,
            current_trace: 0,
            active_marker: 0,
            previous_marker: 0,
            power: 0,
            calibration_power: 0,
            measurement: 0,
            calibration_points: 0,
            calibration_status: 0,
            calibration_padding: [0; 2],
            traces: [Trace {
                enabled: 0,
                kind: 0,
                channel: 0,
                smith_format: 0,
                scale: 0.0,
                reference_position: 0.0,
            }; TRACE_COUNT],
            markers: [Marker {
                enabled: 0,
                reserved: 0,
                index: 0,
                frequency: 0,
            }; MARKER_COUNT],
            reserved: 0,
            velocity_factor: 0,
            delay_padding: [0; 2],
            electrical_delay: [0.0; 2],
            delay_step: 0.0,
            transmission_offset: 0.0,
            port_impedance: 0.0,
            calibration_load: 0.0,
            reserved_words: [0; 7],
            calibration_data: [[[0.0; 2]; POINTS]; TERM_COUNT],
            checksum: 0,
        }
    }

    pub const fn sweep(&self) -> Grid {
        Grid {
            start: self.sweep_start,
            stop: self.sweep_stop,
            points: self.sweep_points,
        }
    }

    pub fn set_sweep(&mut self, grid: Grid) {
        self.sweep_start = grid.start;
        self.sweep_stop = grid.stop;
        self.sweep_points = grid.points;
    }

    pub const fn calibration_grid(&self) -> Grid {
        Grid {
            start: self.calibration_start,
            stop: self.calibration_stop,
            points: self.calibration_points,
        }
    }

    pub fn set_calibration_grid(&mut self, grid: Grid) {
        self.calibration_start = grid.start;
        self.calibration_stop = grid.stop;
        self.calibration_points = grid.points;
    }

    /// Stamp the native record and lend its complete byte image.
    pub fn encode(&mut self) -> &[u8] {
        raw::bytes(raw::seal(self, PROPERTIES_MAGIC))
    }

    /// Writable C-layout image for the two-pass SD calibration reader.
    pub fn file_image_mut(&mut self) -> &mut [u8] {
        raw::record_bytes(self)
    }

    /// Decode a checksummed record exactly as stored. Flash recall also
    /// checks sweep and calibration points and normalizes the calibration apply bit.
    pub fn decode_into(&mut self, image: &[u8]) -> Result<(), ImageError> {
        raw::decode(image, self, PROPERTIES_MAGIC, 0)
    }
}
