//! Little-endian images described by the C ABI, independent of Rust layout.

use crate::cal::{Calibration, Grid, TERM_COUNT};

use super::{CONFIG_MAGIC, H_POINTS, H4_POINTS, MIN_SWEEP_POINTS, PROPERTIES_MAGIC};

const PALETTE_COLORS: usize = 32;
pub const TRACE_COUNT: usize = 4;
pub const MARKER_COUNT: usize = 8;
const TRACE_SIZE: usize = 12;
const MARKER_SIZE: usize = 8;
const SAMPLE_SIZE: usize = 8;

// nanovna.h: trace_t, marker_t, config_t and properties_t.
// Include ABI padding in the map. It is part of the checksum.
macro_rules! layout {
    ($end:expr; $($name:ident: $offset:expr => $size:expr),+ $(,)?) => {
        $(const $name: usize = $offset;)+
        const _: () = {
            let mut cursor = 0;
            $(
                assert!($name == cursor);
                cursor += $size;
            )+
            assert!(cursor == $end);
        };
    };
}

layout! { TRACE_SIZE;
    TR_ENABLED: 0 => 1,
    TR_KIND: 1 => 1,
    TR_CHANNEL: 2 => 1,
    TR_SMITH: 3 => 1,
    TR_SCALE: 4 => 4,
    TR_REFPOS: 8 => 4,
}

layout! { MARKER_SIZE;
    MK_ENABLED: 0 => 1,
    MK_RESERVED: 1 => 1,
    MK_INDEX: 2 => 2,
    MK_FREQUENCY: 4 => 4,
}

layout! { CONFIG_SIZE;
    CFG_MAGIC: 0 => 4,
    CFG_HARMONIC: 4 => 4,
    CFG_IF: 8 => 4,
    CFG_TOUCH: 12 => 4 * 2,
    CFG_MODE: 20 => 2,
    CFG_DAC: 22 => 2,
    CFG_VBAT: 24 => 2,
    CFG_BANDWIDTH: 26 => 2,
    CFG_LEVER: 28 => 1,
    CFG_BRIGHTNESS: 29 => 1,
    CFG_PALETTE: 30 => PALETTE_COLORS * 2,
    CFG_PADDING: 94 => 2,
    CFG_SERIAL: 96 => 4,
    CFG_XTAL: 100 => 4,
    CFG_MEASURE_R: 104 => 4,
    CFG_BAND: 108 => 1,
    CFG_RESERVED: 109 => 3,
    CFG_CHECKSUM: 112 => 4,
}

pub const CONFIG_SIZE: usize = 116;

layout! { PROP_HEADER;
    PROP_MAGIC: 0 => 4,
    PROP_SWEEP_START: 4 => 4,
    PROP_SWEEP_STOP: 8 => 4,
    PROP_CAL_START: 12 => 4,
    PROP_CAL_STOP: 16 => 4,
    PROP_VAR_FREQ: 20 => 4,
    PROP_MODE: 24 => 2,
    PROP_SWEEP_POINTS: 26 => 2,
    PROP_CUR_TRACE: 28 => 1,
    PROP_ACTIVE_MARKER: 29 => 1,
    PROP_PREV_MARKER: 30 => 1,
    PROP_POWER: 31 => 1,
    PROP_CAL_POWER: 32 => 1,
    PROP_MEASURE: 33 => 1,
    PROP_CAL_POINTS: 34 => 2,
    PROP_CAL_STATUS: 36 => 2,
    PROP_CAL_PADDING: 38 => 2,
    PROP_TRACES: 40 => TRACE_COUNT * TRACE_SIZE,
    PROP_MARKERS: 88 => MARKER_COUNT * MARKER_SIZE,
    PROP_RESERVED: 152 => 1,
    PROP_VELOCITY: 153 => 1,
    PROP_DELAY_PADDING: 154 => 2,
    PROP_DELAY: 156 => 2 * 4,
    PROP_VAR_DELAY: 164 => 4,
    PROP_S21_OFFSET: 168 => 4,
    PROP_PORT_Z: 172 => 4,
    PROP_LOAD_R: 176 => 4,
    PROP_RESERVED_WORDS: 180 => 7 * 4,
}

const PROP_HEADER: usize = 208;

const _: () = {
    assert!(Properties::<H_POINTS>::CHECKSUM_OFFSET == 4248);
    assert!(Properties::<H4_POINTS>::CHECKSUM_OFFSET == 16248);
    assert!(Properties::<H_POINTS>::SIZE == 4252);
    assert!(Properties::<H4_POINTS>::SIZE == 16252);
};

#[derive(Clone, Copy, Debug, Default)]
pub struct Config {
    pub harmonic_threshold: u32,
    pub if_frequency: i32,
    pub touch_calibration: [i16; 4],
    pub mode: u16,
    pub dac: u16,
    pub battery_offset: u16,
    pub bandwidth: u16,
    pub lever_mode: u8,
    pub brightness: u8,
    pub palette: [u16; PALETTE_COLORS],
    pub palette_padding: [u8; 2],
    pub serial_speed: u32,
    pub crystal_frequency: u32,
    pub measurement_resistance: f32,
    pub band_mode: u8,
    pub reserved: [u8; 3],
}

#[derive(Clone, Copy, Debug, Default)]
pub struct Trace {
    pub enabled: u8,
    pub kind: u8,
    pub channel: u8,
    pub smith_format: u8,
    pub scale: f32,
    pub reference_position: f32,
}

#[derive(Clone, Copy, Debug, Default)]
pub struct Marker {
    pub enabled: u8,
    pub reserved: u8,
    pub index: u16,
    pub frequency: u32,
}

#[derive(Default)]
pub struct Properties<const POINTS: usize> {
    pub sweep: Grid,
    pub calibration: Calibration<POINTS>,
    pub frequency_step: u32,
    pub mode: u16,
    pub current_trace: i8,
    pub active_marker: i8,
    pub previous_marker: i8,
    pub power: u8,
    pub calibration_power: u8,
    pub measurement: u8,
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
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ImageError {
    Size,
    Magic,
    Checksum,
    SweepPoints,
}

impl Config {
    pub fn encode(&self, output: &mut [u8]) -> Result<(), ImageError> {
        if output.len() != CONFIG_SIZE {
            return Err(ImageError::Size);
        }
        let payload = config_header(self);
        output[..CFG_CHECKSUM].copy_from_slice(&payload);
        put(output, CFG_CHECKSUM, checksum_bytes(&payload));
        Ok(())
    }

    /// Decode the stored fields without applying the config recall clamp.
    pub fn decode(image: &[u8]) -> Result<Self, ImageError> {
        validate(image, CONFIG_SIZE, CONFIG_MAGIC)?;
        Ok(Self {
            harmonic_threshold: get(image, CFG_HARMONIC),
            if_frequency: get(image, CFG_IF),
            touch_calibration: get(image, CFG_TOUCH),
            mode: get(image, CFG_MODE),
            dac: get(image, CFG_DAC),
            battery_offset: get(image, CFG_VBAT),
            bandwidth: get(image, CFG_BANDWIDTH),
            lever_mode: get(image, CFG_LEVER),
            brightness: get(image, CFG_BRIGHTNESS),
            palette: get(image, CFG_PALETTE),
            palette_padding: get(image, CFG_PADDING),
            serial_speed: get(image, CFG_SERIAL),
            crystal_frequency: get(image, CFG_XTAL),
            measurement_resistance: get(image, CFG_MEASURE_R),
            band_mode: get(image, CFG_BAND),
            reserved: get(image, CFG_RESERVED),
        })
    }
}

pub(super) fn config_header(config: &Config) -> [u8; CFG_CHECKSUM] {
    let mut output = [0; CFG_CHECKSUM];
    put(&mut output, CFG_MAGIC, CONFIG_MAGIC);
    put(&mut output, CFG_HARMONIC, config.harmonic_threshold);
    put(&mut output, CFG_IF, config.if_frequency);
    put(&mut output, CFG_TOUCH, config.touch_calibration);
    put(&mut output, CFG_MODE, config.mode);
    put(&mut output, CFG_DAC, config.dac);
    put(&mut output, CFG_VBAT, config.battery_offset);
    put(&mut output, CFG_BANDWIDTH, config.bandwidth);
    put(&mut output, CFG_LEVER, config.lever_mode);
    put(&mut output, CFG_BRIGHTNESS, config.brightness);
    put(&mut output, CFG_PALETTE, config.palette);
    put(&mut output, CFG_PADDING, config.palette_padding);
    put(&mut output, CFG_SERIAL, config.serial_speed);
    put(&mut output, CFG_XTAL, config.crystal_frequency);
    put(&mut output, CFG_MEASURE_R, config.measurement_resistance);
    put(&mut output, CFG_BAND, config.band_mode);
    put(&mut output, CFG_RESERVED, config.reserved);
    output
}

impl<const POINTS: usize> Properties<POINTS> {
    pub const CHECKSUM_OFFSET: usize = PROP_HEADER + POINTS * TERM_COUNT * SAMPLE_SIZE;
    pub const SIZE: usize = Self::CHECKSUM_OFFSET + 4;

    pub fn encode(&self, output: &mut [u8]) -> Result<(), ImageError> {
        if output.len() != Self::SIZE {
            return Err(ImageError::Size);
        }
        output[..PROP_HEADER].copy_from_slice(&properties_header(self));
        for (bytes, word) in output[PROP_HEADER..Self::CHECKSUM_OFFSET]
            .chunks_exact_mut(4)
            .zip(self.calibration_words())
        {
            bytes.copy_from_slice(&word.to_le_bytes());
        }
        let checksum = checksum_bytes(&output[..Self::CHECKSUM_OFFSET]);
        put(output, Self::CHECKSUM_OFFSET, checksum);
        Ok(())
    }

    /// Decode a checksummed record exactly as stored. Flash recall also
    /// checks sweep points and normalizes the calibration apply bit.
    pub fn decode_into(&mut self, image: &[u8]) -> Result<(), ImageError> {
        validate(image, Self::SIZE, PROPERTIES_MAGIC)?;
        self.decode_fields(image);
        Ok(())
    }

    pub(super) fn recall_image(&mut self, image: &[u8]) -> Result<(), ImageError> {
        validate(image, Self::SIZE, PROPERTIES_MAGIC)?;
        let points: u16 = get(image, PROP_SWEEP_POINTS);
        if points < MIN_SWEEP_POINTS || usize::from(points) > POINTS {
            return Err(ImageError::SweepPoints);
        }
        self.decode_fields(image);
        Ok(())
    }

    fn decode_fields(&mut self, image: &[u8]) {
        self.sweep = Grid {
            start: get(image, PROP_SWEEP_START),
            stop: get(image, PROP_SWEEP_STOP),
            points: get(image, PROP_SWEEP_POINTS),
        };
        self.calibration.grid = Grid {
            start: get(image, PROP_CAL_START),
            stop: get(image, PROP_CAL_STOP),
            points: get(image, PROP_CAL_POINTS),
        };
        self.calibration.status = get(image, PROP_CAL_STATUS);
        self.frequency_step = get(image, PROP_VAR_FREQ);
        self.mode = get(image, PROP_MODE);
        self.current_trace = get(image, PROP_CUR_TRACE);
        self.active_marker = get(image, PROP_ACTIVE_MARKER);
        self.previous_marker = get(image, PROP_PREV_MARKER);
        self.power = get(image, PROP_POWER);
        self.calibration_power = get(image, PROP_CAL_POWER);
        self.measurement = get(image, PROP_MEASURE);
        self.calibration_padding = get(image, PROP_CAL_PADDING);
        self.traces = get(image, PROP_TRACES);
        self.markers = get(image, PROP_MARKERS);
        self.reserved = get(image, PROP_RESERVED);
        self.velocity_factor = get(image, PROP_VELOCITY);
        self.delay_padding = get(image, PROP_DELAY_PADDING);
        self.electrical_delay = get(image, PROP_DELAY);
        self.delay_step = get(image, PROP_VAR_DELAY);
        self.transmission_offset = get(image, PROP_S21_OFFSET);
        self.port_impedance = get(image, PROP_PORT_Z);
        self.calibration_load = get(image, PROP_LOAD_R);
        self.reserved_words = get(image, PROP_RESERVED_WORDS);

        let samples = self.calibration.data.iter_mut().flatten();
        let bytes = image[PROP_HEADER..Self::CHECKSUM_OFFSET].chunks_exact(SAMPLE_SIZE);
        for (sample, bytes) in samples.zip(bytes) {
            *sample = get(bytes, 0);
        }
    }

    pub(super) fn calibration_words(&self) -> impl Iterator<Item = u32> + Clone + '_ {
        self.calibration
            .data
            .iter()
            .flatten()
            .flatten()
            .map(|value| value.to_bits())
    }
}

pub(super) fn properties_header<const POINTS: usize>(
    props: &Properties<POINTS>,
) -> [u8; PROP_HEADER] {
    let mut output = [0; PROP_HEADER];
    put(&mut output, PROP_MAGIC, PROPERTIES_MAGIC);
    put(&mut output, PROP_SWEEP_START, props.sweep.start);
    put(&mut output, PROP_SWEEP_STOP, props.sweep.stop);
    put(&mut output, PROP_SWEEP_POINTS, props.sweep.points);
    put(&mut output, PROP_CAL_START, props.calibration.grid.start);
    put(&mut output, PROP_CAL_STOP, props.calibration.grid.stop);
    put(&mut output, PROP_CAL_POINTS, props.calibration.grid.points);
    put(&mut output, PROP_CAL_STATUS, props.calibration.status);
    put(&mut output, PROP_VAR_FREQ, props.frequency_step);
    put(&mut output, PROP_MODE, props.mode);
    put(&mut output, PROP_CUR_TRACE, props.current_trace);
    put(&mut output, PROP_ACTIVE_MARKER, props.active_marker);
    put(&mut output, PROP_PREV_MARKER, props.previous_marker);
    put(&mut output, PROP_POWER, props.power);
    put(&mut output, PROP_CAL_POWER, props.calibration_power);
    put(&mut output, PROP_MEASURE, props.measurement);
    put(&mut output, PROP_CAL_PADDING, props.calibration_padding);
    put(&mut output, PROP_TRACES, props.traces);
    put(&mut output, PROP_MARKERS, props.markers);
    put(&mut output, PROP_RESERVED, props.reserved);
    put(&mut output, PROP_VELOCITY, props.velocity_factor);
    put(&mut output, PROP_DELAY_PADDING, props.delay_padding);
    put(&mut output, PROP_DELAY, props.electrical_delay);
    put(&mut output, PROP_VAR_DELAY, props.delay_step);
    put(&mut output, PROP_S21_OFFSET, props.transmission_offset);
    put(&mut output, PROP_PORT_Z, props.port_impedance);
    put(&mut output, PROP_LOAD_R, props.calibration_load);
    put(&mut output, PROP_RESERVED_WORDS, props.reserved_words);
    output
}

fn validate(image: &[u8], size: usize, magic: u32) -> Result<(), ImageError> {
    if image.len() != size {
        return Err(ImageError::Size);
    }
    if get::<u32>(image, 0) != magic {
        return Err(ImageError::Magic);
    }
    let checksum_offset = size - 4;
    if checksum_bytes(&image[..checksum_offset]) != get(image, checksum_offset) {
        return Err(ImageError::Checksum);
    }
    Ok(())
}

pub(super) fn advance_checksum(value: u32, word: u32) -> u32 {
    value.rotate_left(1).wrapping_add(word)
}

// Internal image headers and checksum offsets are all whole words. Decoding
// explicitly into aligned word values also works on arbitrary byte slices.
pub(super) fn wire_words(bytes: &[u8]) -> impl Iterator<Item = u32> + Clone + '_ {
    let (words, tail) = bytes.as_chunks::<4>();
    assert!(tail.is_empty());
    words.iter().copied().map(u32::from_le_bytes)
}

pub(super) fn checksum_bytes(bytes: &[u8]) -> u32 {
    wire_words(bytes).fold(0, advance_checksum)
}

trait Wire: Copy {
    const SIZE: usize;

    fn read(bytes: &[u8]) -> Self;
    fn write(self, bytes: &mut [u8]);
}

fn get<T: Wire>(bytes: &[u8], offset: usize) -> T {
    T::read(&bytes[offset..offset + T::SIZE])
}

fn put<T: Wire>(bytes: &mut [u8], offset: usize, value: T) {
    value.write(&mut bytes[offset..offset + T::SIZE]);
}

macro_rules! primitives {
    ($($ty:ty),+) => {
        $(impl Wire for $ty {
            const SIZE: usize = core::mem::size_of::<Self>();

            fn read(bytes: &[u8]) -> Self {
                Self::from_le_bytes(bytes.try_into().unwrap())
            }

            fn write(self, bytes: &mut [u8]) {
                bytes.copy_from_slice(&self.to_le_bytes());
            }
        })+
    };
}

primitives!(u8, i8, u16, i16, u32, i32, f32);

impl<T: Wire, const N: usize> Wire for [T; N] {
    const SIZE: usize = T::SIZE * N;

    fn read(bytes: &[u8]) -> Self {
        core::array::from_fn(|index| get(bytes, index * T::SIZE))
    }

    fn write(self, bytes: &mut [u8]) {
        for (value, chunk) in self.into_iter().zip(bytes.chunks_exact_mut(T::SIZE)) {
            value.write(chunk);
        }
    }
}

impl Wire for Trace {
    const SIZE: usize = TRACE_SIZE;

    fn read(bytes: &[u8]) -> Self {
        Self {
            enabled: get(bytes, TR_ENABLED),
            kind: get(bytes, TR_KIND),
            channel: get(bytes, TR_CHANNEL),
            smith_format: get(bytes, TR_SMITH),
            scale: get(bytes, TR_SCALE),
            reference_position: get(bytes, TR_REFPOS),
        }
    }

    fn write(self, bytes: &mut [u8]) {
        put(bytes, TR_ENABLED, self.enabled);
        put(bytes, TR_KIND, self.kind);
        put(bytes, TR_CHANNEL, self.channel);
        put(bytes, TR_SMITH, self.smith_format);
        put(bytes, TR_SCALE, self.scale);
        put(bytes, TR_REFPOS, self.reference_position);
    }
}

impl Wire for Marker {
    const SIZE: usize = MARKER_SIZE;

    fn read(bytes: &[u8]) -> Self {
        Self {
            enabled: get(bytes, MK_ENABLED),
            reserved: get(bytes, MK_RESERVED),
            index: get(bytes, MK_INDEX),
            frequency: get(bytes, MK_FREQUENCY),
        }
    }

    fn write(self, bytes: &mut [u8]) {
        put(bytes, MK_ENABLED, self.enabled);
        put(bytes, MK_RESERVED, self.reserved);
        put(bytes, MK_INDEX, self.index);
        put(bytes, MK_FREQUENCY, self.frequency);
    }
}
