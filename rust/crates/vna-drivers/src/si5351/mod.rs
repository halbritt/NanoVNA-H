//! Si5351A/MS5351M/SJWCH5351 clock synthesizer driver over `vna_hal::I2c`.

use vna_hal::{Address7, I2c, I2cError, Monotonic, Ticks};

/// Unshifted 7-bit I2C address of the Si5351A.
pub const ADDRESS: Address7 = Address7::new(0x60).expect("valid 7-bit address");

/// Default crystal frequency (26 MHz).
pub const XTAL_FREQ_DEFAULT: u32 = 26_000_000;
/// Maximum allowed TCXO deviation around `XTAL_FREQ_DEFAULT`.
pub const XTAL_TOLERANCE_HZ: u32 = 2_000_000;
/// Audio codec MCLK reference generated on CLK2 (8 MHz).
pub const AUDIO_CLOCK_REF: u32 = 8_000_000;
/// Default IF offset (12 kHz).
pub const DEFAULT_IF_OFFSET: i32 = 12_000;
/// Default harmonic threshold in `__ZEETK__` builds (300,000,110 Hz).
pub const HARMONIC_THRESHOLD_DEFAULT: u32 = 300_000_110;
/// Minimum allowed harmonic threshold (260 MHz).
pub const HARMONIC_THRESHOLD_MIN: u32 = 260_000_000;
/// Maximum allowed harmonic threshold (300,000,110 Hz).
pub const HARMONIC_THRESHOLD_MAX: u32 = 300_000_110;
/// Minimum synthesizer frequency in `__ZEETK__` builds (600 Hz).
pub const FREQUENCY_MIN: u32 = 600;
/// Maximum synthesizer frequency (2 GHz).
pub const FREQUENCY_MAX: u32 = 2_000_000_000;

const PLL_N_2: u32 = 32;
const MAX_DENOMINATOR: u32 = (1 << 20) - 1;
const DELAY_RESET_PLL_AFTER: Ticks = Ticks::from_us(4_000);

const REG_3_OUTPUT_ENABLE_CONTROL: u8 = 3;
const REG_16_CLK0_CONTROL: u8 = 16;
const REG_PLL_A: u8 = 26;
const REG_PLL_B: u8 = 34;
const REG_42_MULTISYNTH0: u8 = 42;
const REG_177_PLL_RESET: u8 = 177;
const REG_183_CRYSTAL_LOAD: u8 = 183;

const CLK0_EN: u8 = 1 << 0;
const CLK1_EN: u8 = 1 << 1;
const CLK2_EN: u8 = 1 << 2;
const ALL_CLK_EN: u8 = CLK0_EN | CLK1_EN | CLK2_EN;

const CLK_POWERDOWN: u8 = 1 << 7;
const CLK_INTEGER_MODE: u8 = 1 << 6;
const CLK_PLL_SELECT_A: u8 = 0 << 5;
const CLK_PLL_SELECT_B: u8 = 1 << 5;
const CLK_INPUT_MULTISYNTH_N: u8 = 3 << 2;

const DIVBY4: u8 = 3 << 2;
const PLL_RESET_A: u8 = 1 << 5;
const PLL_RESET_B: u8 = 1 << 7;
const CRYSTAL_LOAD_6PF: u8 = 1 << 6;

/// Hardware target variant for synthesizer settle delays.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Target {
    /// NanoVNA-H (STM32F072).
    H,
    /// NanoVNA-H4 (STM32F303).
    H4,
}

/// Settle delay class returned by [`Si5351::set_frequency`].
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum DelayClass {
    /// Frequency was 0 or no power/frequency update was needed.
    None,
    /// Frequency already cached; only channel switch delay applies.
    ChannelChange,
    /// Fixed-PLL band (bands 1-2).
    Band12,
    /// Fixed-multisynth band (bands 3+).
    Band34,
    /// Band changed (includes PLL reset).
    BandChange,
}

impl DelayClass {
    /// Delay duration in microseconds for the given board target.
    pub const fn delay_us(self, target: Target) -> u32 {
        match self {
            Self::None => 0,
            Self::ChannelChange => 200,
            Self::Band12 => 100,
            Self::Band34 => 200,
            Self::BandChange => match target {
                Target::H => 5_000,
                Target::H4 => 3_000,
            },
        }
    }

    /// Settle duration in HAL [`Ticks`] (10 us resolution matching C `US2ST`).
    pub const fn ticks(self, target: Target) -> Ticks {
        Ticks::from_us(self.delay_us(target))
    }

    /// ChibiOS `US2ST(us)` ticks at `CH_CFG_ST_FREQUENCY = 100_000` Hz.
    pub const fn systime_ticks(self, target: Target) -> u32 {
        self.ticks(target).0
    }
}

/// Sweep-start settle delay in microseconds (`DELAY_SWEEP_START`).
pub const fn sweep_start_delay_us(target: Target) -> u32 {
    match target {
        Target::H => 500,
        Target::H4 => 2_000,
    }
}

/// Sweep-start settle delay in HAL [`Ticks`] (`DELAY_SWEEP_START`).
pub const fn sweep_start_delay(target: Target) -> Ticks {
    Ticks::from_us(sweep_start_delay_us(target))
}

/// ChibiOS `US2ST(usec)` conversion at `CH_CFG_ST_FREQUENCY = 100_000` Hz.
pub const fn us_to_systime_ticks(usec: u32) -> u32 {
    Ticks::from_us(usec).0
}

/// Clamp a harmonic threshold to `[HARMONIC_THRESHOLD_MIN, HARMONIC_THRESHOLD_MAX]`.
pub const fn clamp_harmonic_threshold(freq: u32) -> u32 {
    if freq < HARMONIC_THRESHOLD_MIN {
        HARMONIC_THRESHOLD_MIN
    } else if freq > HARMONIC_THRESHOLD_MAX {
        HARMONIC_THRESHOLD_MAX
    } else {
        freq
    }
}

/// Output drive strength setting (`SI5351_CLK_DRIVE_STRENGTH_*`).
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
#[repr(u8)]
pub enum DriveStrength {
    Ma2 = 0,
    Ma4 = 1,
    Ma6 = 2,
    Ma8 = 3,
    /// Per-band automatic drive strength (`0xFF`).
    Auto = 0xFF,
}

impl DriveStrength {
    /// Convert a raw drive-strength byte (`0..=3`, or `> 3` => `Auto`, matching `set_power`).
    pub const fn from_raw(value: u8) -> Self {
        match value {
            0 => Self::Ma2,
            1 => Self::Ma4,
            2 => Self::Ma6,
            3 => Self::Ma8,
            _ => Self::Auto,
        }
    }
}

/// Synthesizer band strategy table selector (`config._band_mode`).
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
#[repr(u8)]
pub enum BandMode {
    /// `band_strategy_H4_SI5351` (mode 0, used by both H and H4 in baseline C).
    Si5351 = 0,
    /// `band_strategy_36H_MS5351` (mode 1).
    Ms5351 = 1,
    /// `band_strategy_37H_SJWCH5351` (mode 2, default when `__ZEETK__` is enabled).
    Zeetk = 2,
}

impl BandMode {
    /// Map raw `config._band_mode` (`>= 3` falls back to `Si5351`, matching `si5351_set_band_mode`).
    pub const fn from_raw(mode: u16) -> Self {
        match mode {
            1 => Self::Ms5351,
            2 => Self::Zeetk,
            _ => Self::Si5351,
        }
    }
}

const MODE_SENTINEL: u8 = 0;
const MODE_FIXED_PLL: u8 = 1;
const MODE_FIXED_MULT: u8 = 2;

/// Compact 8-byte representation of C's 12-byte `band_strategy_t`.
/// `mode` (bits 7:6) + `div/pll_n` (bits 5:0); `mul`/`omul` packed in one byte;
/// `pow`/`opow` packed in one byte; `l_gain` in one byte (`80` implies `r_gain = 90`).
#[derive(Clone, Copy)]
#[repr(C)]
struct BandEntry {
    freq: u32,
    mode_div: u8,
    mul_omul: u8,
    pow_opow: u8,
    l_gain: u8,
}

impl BandEntry {
    const fn mode(self) -> u8 {
        self.mode_div >> 6
    }

    const fn div_or_pll_n(self) -> u8 {
        self.mode_div & 0x3F
    }

    const fn mul(self) -> u8 {
        self.mul_omul & 0x0F
    }

    const fn omul(self) -> u8 {
        self.mul_omul >> 4
    }

    const fn pow(self) -> u8 {
        self.pow_opow & 0x0F
    }

    const fn opow(self) -> u8 {
        self.pow_opow >> 4
    }

    const fn r_gain(self) -> u8 {
        if self.l_gain == 80 { 90 } else { self.l_gain }
    }
}

const BAND_SENTINEL: BandEntry = BandEntry {
    freq: 0,
    mode_div: MODE_SENTINEL << 6,
    mul_omul: 0,
    pow_opow: 0xFF,
    l_gain: 0xFF,
};

const fn band(
    freq: u32,
    mode: u8,
    div_or_pll_n: u8,
    muls: (u8, u8),
    pows: (u8, u8),
    l_gain: u8,
) -> BandEntry {
    BandEntry {
        freq,
        mode_div: (mode << 6) | (div_or_pll_n & 0x3F),
        mul_omul: (muls.0 & 0x0F) | ((muls.1 & 0x0F) << 4),
        pow_opow: (pows.0 & 0x0F) | ((pows.1 & 0x0F) << 4),
        l_gain,
    }
}

const MA2: u8 = DriveStrength::Ma2 as u8;
const MA4: u8 = DriveStrength::Ma4 as u8;
const MA6: u8 = DriveStrength::Ma6 as u8;
const MA8: u8 = DriveStrength::Ma8 as u8;

/// All three baseline band strategy tables stored contiguously (`H4_SI5351`, `36H_MS5351`, `37H_SJWCH5351`).
const BAND_TABLES: [BandEntry; 37] = [
    // Mode 0: band_strategy_H4_SI5351 (0..16)
    BAND_SENTINEL,
    band(26_000, MODE_FIXED_PLL, 8, (1, 1), (MA2, MA2), 0),
    band(100_000_000, MODE_FIXED_PLL, 32, (1, 1), (MA2, MA2), 0),
    band(130_000_000, MODE_FIXED_MULT, 8, (1, 1), (MA4, MA4), 0),
    band(180_000_000, MODE_FIXED_MULT, 6, (1, 1), (MA4, MA4), 0),
    band(1, MODE_FIXED_MULT, 4, (1, 1), (MA4, MA4), 0),
    band(460_000_000, MODE_FIXED_MULT, 6, (3, 5), (MA4, MA4), 40),
    band(600_000_000, MODE_FIXED_MULT, 4, (3, 5), (MA4, MA4), 40),
    band(3, MODE_FIXED_MULT, 4, (3, 5), (MA8, MA4), 50),
    band(1_200_000_000, MODE_FIXED_MULT, 4, (5, 7), (MA8, MA6), 70),
    band(5, MODE_FIXED_MULT, 4, (5, 7), (MA8, MA6), 70),
    band(1_800_000_000, MODE_FIXED_MULT, 4, (7, 9), (MA8, MA8), 70),
    band(7, MODE_FIXED_MULT, 4, (7, 9), (MA8, MA8), 70),
    band(2_400_000_000, MODE_FIXED_MULT, 4, (9, 11), (MA8, MA8), 85),
    band(9, MODE_FIXED_MULT, 4, (9, 11), (MA8, MA8), 95),
    band(11, MODE_FIXED_MULT, 4, (11, 12), (MA8, MA8), 95),
    // Mode 1: band_strategy_36H_MS5351 (16..27)
    BAND_SENTINEL,
    band(24_000, MODE_FIXED_PLL, 16, (1, 1), (MA2, MA2), 0),
    band(120_000_000, MODE_FIXED_PLL, 32, (1, 1), (MA2, MA2), 0),
    band(1, MODE_FIXED_MULT, 4, (1, 1), (MA4, MA4), 0),
    band(400_000_000, MODE_FIXED_MULT, 8, (3, 5), (MA8, MA6), 20),
    band(588_000_000, MODE_FIXED_MULT, 6, (3, 5), (MA8, MA6), 20),
    band(3, MODE_FIXED_MULT, 4, (3, 5), (MA8, MA6), 30),
    band(5, MODE_FIXED_MULT, 4, (5, 7), (MA8, MA6), 60),
    band(7, MODE_FIXED_MULT, 4, (7, 9), (MA8, MA8), 75),
    band(9, MODE_FIXED_MULT, 4, (9, 11), (MA8, MA8), 80),
    band(11, MODE_FIXED_MULT, 4, (11, 13), (MA8, MA8), 95),
    // Mode 2: band_strategy_37H_SJWCH5351 (27..37)
    BAND_SENTINEL,
    band(32_000, MODE_FIXED_PLL, 6, (1, 1), (MA6, MA4), 0),
    band(130_000_000, MODE_FIXED_PLL, 40, (1, 1), (MA6, MA4), 0),
    band(1, MODE_FIXED_MULT, 4, (1, 1), (MA6, MA4), 0),
    band(588_000_000, MODE_FIXED_MULT, 6, (3, 5), (MA6, MA6), 5),
    band(3, MODE_FIXED_MULT, 4, (3, 5), (MA6, MA6), 5),
    band(5, MODE_FIXED_MULT, 4, (5, 7), (MA6, MA6), 5),
    band(7, MODE_FIXED_MULT, 4, (7, 9), (MA8, MA8), 40),
    band(9, MODE_FIXED_MULT, 4, (9, 11), (MA8, MA8), 50),
    band(11, MODE_FIXED_MULT, 4, (11, 13), (MA8, MA8), 55),
];

const BAND_TABLE_0: &[BandEntry] = BAND_TABLES.split_at(16).0;
const BAND_TABLE_1: &[BandEntry] = BAND_TABLES.split_at(16).1.split_at(11).0;
const BAND_TABLE_2: &[BandEntry] = BAND_TABLES.split_at(27).1;

/// Unpacked view of one Si5351 band strategy entry for verification against C `band_strategy_t`.
#[doc(hidden)]
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct BandSpec {
    pub freq: u32,
    pub mode: u8,
    pub div_or_pll_n: u8,
    pub mul: u8,
    pub omul: u8,
    pub pow: u8,
    pub opow: u8,
    pub l_gain: u8,
    pub r_gain: u8,
}

const fn band_table(mode: BandMode) -> &'static [BandEntry] {
    match mode {
        BandMode::Si5351 => BAND_TABLE_0,
        BandMode::Ms5351 => BAND_TABLE_1,
        BandMode::Zeetk => BAND_TABLE_2,
    }
}

/// Length-prefixed `si5351_configs` table (14 bytes, zero fat pointers).
const INIT_SEQ: &[u8] = &[
    2,
    REG_3_OUTPUT_ENABLE_CONTROL,
    0xFF,
    4,
    REG_16_CLK0_CONTROL,
    CLK_POWERDOWN,
    CLK_POWERDOWN,
    CLK_POWERDOWN,
    2,
    REG_183_CRYSTAL_LOAD,
    CRYSTAL_LOAD_6PF,
    2,
    REG_3_OUTPUT_ENABLE_CONTROL,
    !ALL_CLK_EN,
];

const DISABLE_SEQ: &[u8] = &[
    2,
    REG_3_OUTPUT_ENABLE_CONTROL,
    ALL_CLK_EN,
    4,
    REG_16_CLK0_CONTROL,
    CLK_POWERDOWN,
    CLK_POWERDOWN,
    CLK_POWERDOWN,
];

/// Stateful Si5351 synthesizer driver with C-identical register caching.
#[repr(C)]
pub struct Si5351 {
    current_freq: u32,
    xtal_freq: u32,
    harmonic_threshold: u32,
    if_offset: i32,
    // Keep `current_band` + `clk_cache` 4-byte aligned so `reset_cache` stores a single word.
    current_band: u8,
    clk_cache: [u8; 3],
    current_power: u8,
    band_mode: BandMode,
}

impl Default for Si5351 {
    fn default() -> Self {
        Self::new(
            BandMode::Zeetk,
            XTAL_FREQ_DEFAULT,
            HARMONIC_THRESHOLD_DEFAULT,
            DEFAULT_IF_OFFSET,
        )
    }
}

impl Si5351 {
    /// Create a driver instance with explicit configuration values.
    pub const fn new(
        band_mode: BandMode,
        xtal_freq: u32,
        harmonic_threshold: u32,
        if_offset: i32,
    ) -> Self {
        Self {
            current_band: 0,
            current_power: 0,
            current_freq: 0,
            clk_cache: [0; 3],
            band_mode,
            xtal_freq,
            harmonic_threshold,
            if_offset,
        }
    }

    /// Clear cached band, frequency, and CLK0..2 control register state.
    pub fn reset_cache(&mut self) {
        self.current_band = 0;
        self.current_freq = 0;
        self.clk_cache = [0; 3];
    }

    /// Current cached output frequency in Hz (`0` when reset or disabled).
    pub const fn frequency(&self) -> u32 {
        self.current_freq
    }

    /// Current configured crystal frequency in Hz.
    pub const fn xtal_freq(&self) -> u32 {
        self.xtal_freq
    }

    /// Current configured IF offset in Hz.
    pub const fn if_offset(&self) -> i32 {
        self.if_offset
    }

    /// Current configured harmonic threshold in Hz.
    pub const fn harmonic_threshold(&self) -> u32 {
        self.harmonic_threshold
    }

    /// Current band mode table.
    pub const fn band_mode(&self) -> BandMode {
        self.band_mode
    }

    /// Select the active band strategy table and reset the cache.
    pub fn set_band_mode(&mut self, mode: BandMode) {
        self.band_mode = mode;
        self.reset_cache();
    }

    /// Update the TCXO crystal frequency (resetting to 26 MHz if outside +/- 2 MHz) and reset cache.
    pub fn set_tcxo(&mut self, xtal: u32) {
        self.xtal_freq = if !(XTAL_FREQ_DEFAULT - XTAL_TOLERANCE_HZ
            ..=XTAL_FREQ_DEFAULT + XTAL_TOLERANCE_HZ)
            .contains(&xtal)
        {
            XTAL_FREQ_DEFAULT
        } else {
            xtal
        };
        self.reset_cache();
    }

    /// Update the IF offset and reset the cache (caller updates DSP table separately).
    pub fn set_frequency_offset(&mut self, offset: i32) {
        self.reset_cache();
        self.if_offset = offset;
    }

    /// Update the harmonic threshold frequency in Hz.
    pub fn set_harmonic_threshold(&mut self, threshold: u32) {
        self.harmonic_threshold = threshold;
    }

    /// Resolve the band table index for `freq` (`si5351_get_harmonic_lvl`).
    pub const fn harmonic_level(&self, freq: u32) -> u8 {
        let mut rest = band_table(self.band_mode);
        let mut i = 0u8;
        while let Some((entry, tail)) = rest.split_first() {
            if tail.is_empty() {
                return i;
            }
            let mut f = entry.freq as u64;
            if f < 20 {
                f *= self.harmonic_threshold as u64;
            }
            if (freq as u64) <= f {
                return i;
            }
            rest = tail;
            i += 1;
        }
        0
    }

    fn finish_i2c<B: I2c>(&mut self, i2c: &mut B) -> Result<(), I2cError> {
        if let Some(err) = i2c.take_error() {
            self.reset_cache();
            return Err(err);
        }
        Ok(())
    }

    /// Number of entries in the band strategy table for `mode`.
    #[doc(hidden)]
    pub const fn band_table_len(mode: BandMode) -> usize {
        band_table(mode).len()
    }

    /// Inspect the unpacked band strategy entry `(mode, index)` for C table parity tests.
    #[doc(hidden)]
    pub fn band_spec_at(mode: BandMode, index: usize) -> Option<BandSpec> {
        let e = band_table(mode).get(index)?;
        Some(BandSpec {
            freq: e.freq,
            mode: e.mode(),
            div_or_pll_n: e.div_or_pll_n(),
            mul: e.mul(),
            omul: e.omul(),
            pow: e.pow(),
            opow: e.opow(),
            l_gain: e.l_gain,
            r_gain: e.r_gain(),
        })
    }

    /// Initialize the Si5351, set `band_mode`, and tune CLK0/1 to `XTAL_FREQ_DEFAULT` at 2 mA.
    pub fn init<B: I2c, M: Monotonic>(
        &mut self,
        i2c: &mut B,
        clock: &M,
        band_mode: BandMode,
    ) -> Result<DelayClass, I2cError> {
        write_len_prefixed(i2c, INIT_SEQ);
        self.finish_i2c(i2c)?;
        self.set_band_mode(band_mode);
        self.set_frequency(i2c, clock, XTAL_FREQ_DEFAULT, DriveStrength::Ma2)
    }

    /// Bring up the codec clock without addressing the codec before its reset.
    pub fn init_h4<B: I2c, M: Monotonic>(
        &mut self,
        i2c: &mut B,
        clock: &M,
    ) -> Result<(), I2cError> {
        self.reset_cache();
        write_len_prefixed(i2c, INIT_SEQ);
        self.finish_i2c(i2c)?;
        self.program_frequency(i2c, clock, XTAL_FREQ_DEFAULT, DriveStrength::Ma2, false)?;
        // The first measurement or generator request must apply the band gain.
        self.current_band = 0;
        Ok(())
    }

    /// Disable CLK0..2 outputs and power them down, resetting the cache.
    pub fn disable_output<B: I2c>(&mut self, i2c: &mut B) -> Result<(), I2cError> {
        write_len_prefixed(i2c, DISABLE_SEQ);
        self.reset_cache();
        self.finish_i2c(i2c)
    }

    /// Enable CLK0..2 outputs and reset the cache.
    pub fn enable_output<B: I2c>(&mut self, i2c: &mut B) -> Result<(), I2cError> {
        i2c.write(ADDRESS, &[REG_3_OUTPUT_ENABLE_CONTROL, !ALL_CLK_EN]);
        self.reset_cache();
        self.finish_i2c(i2c)
    }

    /// Update drive strength on the current frequency if it changed (`si5351_set_power`).
    pub fn set_power<B: I2c, M: Monotonic>(
        &mut self,
        i2c: &mut B,
        clock: &M,
        drive_strength: DriveStrength,
    ) -> Result<DelayClass, I2cError> {
        if drive_strength as u8 == self.current_power {
            return Ok(DelayClass::None);
        }
        self.set_frequency(i2c, clock, self.current_freq, drive_strength)
    }

    /// Tune CLK0 (`freq + if_offset`), CLK1 (`freq`), and CLK2 (`8 MHz`), plus codec gain on band change.
    pub fn set_frequency<B: I2c, M: Monotonic>(
        &mut self,
        i2c: &mut B,
        clock: &M,
        freq: u32,
        drive_strength: DriveStrength,
    ) -> Result<DelayClass, I2cError> {
        self.program_frequency(i2c, clock, freq, drive_strength, true)
    }

    fn program_frequency<B: I2c, M: Monotonic>(
        &mut self,
        i2c: &mut B,
        clock: &M,
        freq: u32,
        drive_strength: DriveStrength,
        apply_gain: bool,
    ) -> Result<DelayClass, I2cError> {
        if freq == 0 {
            return Ok(DelayClass::None);
        }

        let mut ds_raw = drive_strength as u8;
        let table = band_table(self.band_mode);
        let f1 = table.get(1).map_or(0, |e| e.freq);
        let mut rdiv = 0u32;
        let band = if freq < f1 {
            rdiv = 7;
            ds_raw = DriveStrength::Ma2 as u8;
            1u8
        } else if freq <= 1_000_000 {
            rdiv = 4;
            2u8
        } else {
            self.harmonic_level(freq)
        };

        if self.current_power != ds_raw {
            self.reset_cache();
            self.current_power = ds_raw;
        }
        if freq == self.current_freq && self.current_band != 0 {
            return Ok(DelayClass::ChannelChange);
        }

        let ofreq = freq.wrapping_add(self.if_offset as u32);
        let Some(&cur) = table.get(self.current_band as usize) else {
            return Ok(DelayClass::ChannelChange);
        };
        let Some(&next) = table.get(band as usize) else {
            return Ok(DelayClass::ChannelChange);
        };
        let band_changed = self.current_band != band;

        if apply_gain
            && band_changed
            && (cur.l_gain != next.l_gain || cur.r_gain() != next.r_gain())
        {
            i2c.write(
                crate::tlv320aic3204::ADDRESS,
                &[0x3B, next.l_gain, next.r_gain()],
            );
        }

        let (ds, ods) = if ds_raw > DriveStrength::Ma8 as u8 {
            (next.pow(), next.opow())
        } else {
            (ds_raw, ds_raw)
        };

        let delay = match next.mode() {
            MODE_FIXED_PLL => {
                let pll_n = next.div_or_pll_n() as u32;
                let base_pll = (self.xtal_freq as u64) * (pll_n as u64);
                if band_changed {
                    setup_pll(i2c, REG_PLL_A, pll_n << 7, 0, 1);
                    setup_pll(i2c, REG_PLL_B, PLL_N_2 << 7, 0, 1);
                    self.setup_fixed_pll_ms(
                        i2c,
                        ms_cfg(2, 0, (DriveStrength::Ma2 as u8) | CLK_PLL_SELECT_B),
                        AUDIO_CLOCK_REF,
                        (self.xtal_freq.wrapping_mul(PLL_N_2)) as u64,
                    );
                }
                self.setup_fixed_pll_ms(
                    i2c,
                    ms_cfg(0, rdiv, ods | CLK_PLL_SELECT_A),
                    ofreq,
                    (next.omul() as u64) * base_pll,
                );
                self.setup_fixed_pll_ms(
                    i2c,
                    ms_cfg(1, rdiv, ds | CLK_PLL_SELECT_A),
                    freq,
                    (next.mul() as u64) * base_pll,
                );
                DelayClass::Band12
            }
            MODE_FIXED_MULT => {
                let fdiv = next.div_or_pll_n() as u32;
                let f_fdiv = (freq as u64) * (fdiv as u64);
                setup_pll_freq(
                    i2c,
                    REG_PLL_A,
                    (ofreq as u64) * (fdiv as u64),
                    next.omul() as u32,
                    self.xtal_freq,
                );
                setup_pll_freq(i2c, REG_PLL_B, f_fdiv, next.mul() as u32, self.xtal_freq);
                let ms_changed =
                    cur.mode() != MODE_FIXED_MULT || cur.div_or_pll_n() != next.div_or_pll_n();
                if ms_changed || cur.opow() != next.opow() {
                    self.setup_multisynth(
                        i2c,
                        ms_cfg(0, rdiv, ods | CLK_PLL_SELECT_A),
                        fdiv << 7,
                        0,
                        1,
                    );
                }
                if ms_changed || cur.pow() != next.pow() {
                    self.setup_multisynth(
                        i2c,
                        ms_cfg(1, rdiv, ds | CLK_PLL_SELECT_B),
                        fdiv << 7,
                        0,
                        1,
                    );
                }
                self.setup_fixed_pll_ms(
                    i2c,
                    ms_cfg(2, rdiv, (DriveStrength::Ma2 as u8) | CLK_PLL_SELECT_B),
                    AUDIO_CLOCK_REF.wrapping_mul(next.mul() as u32),
                    f_fdiv,
                );
                DelayClass::Band34
            }
            _ => return Ok(DelayClass::ChannelChange),
        };

        let delay = if band_changed {
            self.finish_i2c(i2c)?;
            clock.delay(DELAY_RESET_PLL_AFTER);
            i2c.write(
                ADDRESS,
                &[REG_177_PLL_RESET, PLL_RESET_A | PLL_RESET_B | 0x0C],
            );
            self.finish_i2c(i2c)?;
            self.current_band = band;
            DelayClass::BandChange
        } else {
            self.finish_i2c(i2c)?;
            delay
        };
        self.current_freq = freq;
        Ok(delay)
    }

    fn setup_multisynth<B: I2c>(&mut self, i2c: &mut B, cfg: u32, div: u32, num: u32, denom: u32) {
        let channel = (cfg & 0xFF) as u8;
        let rdiv = (cfg >> 8) & 0x0F;
        let mut chctrl = (cfg >> 16) as u8;
        let p1 = div.wrapping_sub(4 * 128);
        let mut rdiv_bits = (rdiv << 4) as u8;
        if p1 == 0 {
            rdiv_bits |= DIVBY4;
        }
        write_synth(
            i2c,
            REG_42_MULTISYNTH0 + channel * 8,
            p1,
            num,
            denom,
            rdiv_bits,
        );
        chctrl |= CLK_INPUT_MULTISYNTH_N;
        if num == 0 {
            chctrl |= CLK_INTEGER_MODE;
        }
        if let Some(slot) = self.clk_cache.get_mut(channel as usize)
            && *slot != chctrl
        {
            i2c.write(ADDRESS, &[REG_16_CLK0_CONTROL + channel, chctrl]);
            *slot = chctrl;
        }
    }

    fn setup_fixed_pll_ms<B: I2c>(&mut self, i2c: &mut B, cfg: u32, freq: u32, pllfreq: u64) {
        let rdiv = (cfg >> 8) & 0x0F;
        let scale = 1u32 << ((7 - rdiv) & 7);
        let (div, num, denom) = calc_ratio(pllfreq.wrapping_mul(scale as u64), freq);
        self.setup_multisynth(i2c, cfg, div, num, denom);
    }
}

const fn ms_cfg(channel: u8, rdiv: u32, chctrl: u8) -> u32 {
    (channel as u32) | ((rdiv & 0x0F) << 8) | ((chctrl as u32) << 16)
}

fn write_len_prefixed<B: I2c>(i2c: &mut B, mut seq: &[u8]) {
    while let Some((&len, tail)) = seq.split_first() {
        let Some((pkt, next)) = tail.split_at_checked(len as usize) else {
            break;
        };
        i2c.write(ADDRESS, pkt);
        seq = next;
    }
}

fn write_synth<B: I2c>(i2c: &mut B, base: u8, p1: u32, num: u32, denom: u32, rdiv_bits: u8) {
    let p2 = num;
    let p3 = if num != 0 { denom } else { 1 };
    let regs = [
        base,
        ((p3 & 0x0FF00) >> 8) as u8,
        (p3 & 0x000FF) as u8,
        (((p1 & 0x30000) >> 16) as u8) | rdiv_bits,
        ((p1 & 0x0FF00) >> 8) as u8,
        (p1 & 0x000FF) as u8,
        (((p3 & 0xF0000) >> 12) | ((p2 & 0xF0000) >> 16)) as u8,
        ((p2 & 0x0FF00) >> 8) as u8,
        (p2 & 0x000FF) as u8,
    ];
    i2c.write(ADDRESS, &regs);
}

fn setup_pll<B: I2c>(i2c: &mut B, pll_reg: u8, mult: u32, num: u32, denom: u32) {
    write_synth(i2c, pll_reg, mult.wrapping_sub(512), num, denom, 0);
}

fn setup_pll_freq<B: I2c>(i2c: &mut B, pll_reg: u8, pllfreq: u64, div: u32, xtal_freq: u32) {
    let xtal = xtal_freq.wrapping_mul(div);
    let (multi, num, denom) = calc_ratio(pllfreq << 7, xtal);
    setup_pll(i2c, pll_reg, multi, num, denom);
}

fn calc_ratio(scaled: u64, denom_in: u32) -> (u32, u32, u32) {
    let d = denom_in as u64;
    if d == 0 {
        return (0, 0, 1);
    }
    let int_part = (scaled / d) as u32;
    let mut num = (scaled % d) as u32;
    let mut denom = denom_in;
    if denom > MAX_DENOMINATOR {
        let (mut p0, mut q0, mut p1, mut q1) = (0u32, 1u32, 1u32, 0u32);
        while denom != 0 {
            let a = num / denom;
            let b = num % denom;
            let q2 = q0.wrapping_add(a.wrapping_mul(q1));
            if q2 > MAX_DENOMINATOR {
                break;
            }
            let p2 = p0.wrapping_add(a.wrapping_mul(p1));
            p0 = p1;
            q0 = q1;
            p1 = p2;
            q1 = q2;
            num = denom;
            denom = b;
        }
        return (int_part, p1, q1);
    }
    (int_part, num, denom)
}
