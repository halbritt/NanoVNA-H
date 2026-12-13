//! TLV320AIC3204 stereo audio codec driver over `vna_hal::I2c`.

use vna_hal::{Address7, I2c, I2cError, Monotonic, Ticks};

/// Unshifted 7-bit I2C address of the TLV320AIC3204.
pub const ADDRESS: Address7 = Address7::new(0x18).expect("valid 7-bit address");

/// ADC input routing selection.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
#[repr(u8)]
pub enum Channel {
    /// Reflection channel (CH0 / S11): routes IN3R/IN3L to RIGHT_P/RIGHT_N.
    Reflection = 0,
    /// Transmission channel (CH1 / S21): routes IN1R/IN1L to RIGHT_P/RIGHT_N.
    Transmission = 1,
}

impl Channel {
    /// Map raw C channel selector (`0` => Reflection, non-zero => Transmission).
    pub const fn from_raw(channel: u8) -> Self {
        if channel == 0 {
            Self::Reflection
        } else {
            Self::Transmission
        }
    }
}

const REG_27_DATA_16: u8 = 0 << 4;
const REG_27_INTERFACE_DSP: u8 = 1 << 6;
const REG_27_WCLK_OUT: u8 = 1 << 2;
const REG_27_BCLK_OUT: u8 = 1 << 3;
/// Keep the exact C interface word (DSP mode, 16-bit, WCLK/BCLK out).
const REG_27: u8 = REG_27_DATA_16 | REG_27_INTERFACE_DSP | REG_27_WCLK_OUT | REG_27_BCLK_OUT;

const fn reg_30(n: u8) -> u8 {
    0x80 + n
}

const REG_34_IN2L_TO_LEFT_P_10K: u8 = 1 << 4;
const REG_36_IN2R_TO_LEFT_N_10K: u8 = 1 << 4;
const REG_37_IN1R_TO_RIGHT_P_10K: u8 = 1 << 6;
const REG_37_IN3R_TO_RIGHT_P_10K: u8 = 1 << 2;
const REG_39_IN1L_TO_RIGHT_N_10K: u8 = 1 << 4;
const REG_39_IN3L_TO_RIGHT_N_10K: u8 = 1 << 2;

/// Combined Page 0/1 init (`conf_data` + `conf_data_unmute`) for 8 MHz MCLK and 192 kHz fs.
/// Each `(reg, val)` pair is sent as an individual 2-byte I2C transaction matching C.
// Select Page 0 and issue a software reset.
const RESET_PAIRS: &[u8] = &[0x00, 0x00, 0x01, 0x01];

/// H4 warm-init power-down prefix for `init_h4` only (deliberate
/// difference; `init` and the C `tlv320aic3204_init`,
/// tlv320aic3204.c:358-366, go straight to the software reset). A
/// warm MCU reset leaves the codec powered on Page 1 with its PLL
/// locked to the old MCLK; the Si5351 reprogram then glitches that
/// clock, and a bare software reset against a running, possibly
/// mis-locked PLL does not reliably restart the clock tree. So
/// `init_h4` first stops the consumers, then the PLL, using only
/// Page 0 registers `INIT_PAIRS` already writes, in their
/// power-down forms (the power bit is bit 7 of each divider value
/// in the C `conf_data`, tlv320aic3204.c:131-305):
/// - `0x51`: ADC left/right power down (`0xc2` powers both up,
///   tlv320aic3204.c:311; `0x02` keeps the soft-stepping bits);
/// - `0x0b`/`0x0c`: NDAC/MDAC dividers down (`0x82`/`0x84` up);
/// - `0x12`/`0x13`: NADC/MADC dividers down (`0x82`/`0x84` up);
/// - `0x05`: PLL power down, the exact C power-down value
///   (tlv320aic3204.c:155, `0x91` powers it up at :141).
/// The existing reset and `INIT_PAIRS` then rebuild the clock tree
/// from stopped dividers on a stable MCLK. On a cold codec every
/// write is a no-op in effect (all paths start powered down).
#[rustfmt::skip]
const POWER_DOWN_PAIRS_H4: &[u8] = &[
    0x00, 0x00, // Page 0 (a warm codec is left on Page 1 by INIT_PAIRS)
    0x51, 0x02, // ADC channels power down
    0x0b, 0x02, // NDAC divider power down (value 2 kept)
    0x0c, 0x04, // MDAC divider power down (value 4 kept)
    0x12, 0x02, // NADC divider power down (value 2 kept)
    0x13, 0x04, // MADC divider power down (value 4 kept)
    0x05, 0x00, // PLL power down
];

#[rustfmt::skip]
const INIT_PAIRS: &[u8] = &[
    // PLL clock: MCLK = 8.000 MHz * 12.2880 = 98.304 MHz
    0x04, 0x43,
    0x05, 0x91,
    0x06, 12,
    0x07, (2880 >> 8) as u8,
    0x08, (2880 & 0xFF) as u8,
    // ADC/DAC clock config for 192 kHz
    0x0b, 0x82,
    0x0c, 0x84,
    0x0d, 0x00,
    0x0e, 0x40,
    0x3c, 17,
    0x12, 0x82,
    0x13, 0x84,
    0x14, 0x40,
    0x3d, 7,
    0x1b, REG_27,
    0x1e, reg_30(8),
    // Data routing (Page 1)
    0x00, 0x01,
    0x01, 0x08,
    0x02, 0x01,
    0x0a, 0x33,
    0x3d, 0x00,
    0x47, 0x32,
    0x7b, 0x01,
    0x34, REG_34_IN2L_TO_LEFT_P_10K,
    0x36, REG_36_IN2R_TO_LEFT_N_10K,
    // conf_data_unmute
    0x00, 0x00,
    0x51, 0xc2,
    0x52, 0x00,
    0x00, 0x01,
];

const CH3_SELECT: [u8; 5] = [
    0x37,
    REG_37_IN3R_TO_RIGHT_P_10K,
    0x00,
    REG_39_IN3L_TO_RIGHT_N_10K,
    0b1100_0000,
];

const CH1_SELECT: [u8; 5] = [
    0x37,
    REG_37_IN1R_TO_RIGHT_P_10K,
    0x00,
    REG_39_IN1L_TO_RIGHT_N_10K,
    0b0000_1100,
];

/// Stateless handle for TLV320AIC3204 register operations over an `I2c` bus.
pub struct Tlv320Aic3204;

impl Tlv320Aic3204 {
    /// Initialize the codec for 8 MHz MCLK and 192 kHz sample rate and unmute ADC channels.
    pub fn init<B: I2c>(i2c: &mut B) -> Result<(), I2cError> {
        write_pairs(i2c, RESET_PAIRS);
        write_pairs(i2c, INIT_PAIRS);
        finish_i2c(i2c)
    }

    /// Initialize after the H4 synthesizer has provided the codec clock.
    pub fn init_h4<B: I2c, M: Monotonic>(i2c: &mut B, clock: &M) -> Result<(), I2cError> {
        write_pairs(i2c, POWER_DOWN_PAIRS_H4);
        finish_i2c(i2c)?;
        write_pairs(i2c, RESET_PAIRS);
        finish_i2c(i2c)?;
        clock.delay(Ticks(Ticks::from_ms(1).0 + 1));
        write_pairs(i2c, INIT_PAIRS);
        finish_i2c(i2c)
    }

    /// Select the reflection (`IN3`) or transmission (`IN1`) input pair.
    /// Always issues the 5-byte auto-increment write (C disables the channel cache).
    pub fn select<B: I2c>(i2c: &mut B, channel: Channel) -> Result<(), I2cError> {
        let bytes = match channel {
            Channel::Reflection => &CH3_SELECT,
            Channel::Transmission => &CH1_SELECT,
        };
        i2c.write(ADDRESS, bytes);
        finish_i2c(i2c)
    }

    /// Unmute and set the left and right MICPGA gain registers (`0x3b` and `0x3c`).
    pub fn set_gain<B: I2c>(i2c: &mut B, lgain: u8, rgain: u8) -> Result<(), I2cError> {
        i2c.write(ADDRESS, &[0x3b, lgain, rgain]);
        finish_i2c(i2c)
    }

    /// Write a single register on `page`, then return to Page 1.
    pub fn write_reg<B: I2c>(i2c: &mut B, page: u8, reg: u8, data: u8) -> Result<(), I2cError> {
        let pairs = [0x00, page, reg, data, 0x00, 0x01];
        write_pairs(i2c, &pairs);
        finish_i2c(i2c)
    }
}

fn write_pairs<B: I2c>(i2c: &mut B, pairs: &[u8]) {
    for pair in pairs.as_chunks::<2>().0 {
        i2c.write(ADDRESS, pair);
    }
}

fn finish_i2c<B: I2c>(i2c: &mut B) -> Result<(), I2cError> {
    match i2c.take_error() {
        Some(err) => Err(err),
        None => Ok(()),
    }
}
