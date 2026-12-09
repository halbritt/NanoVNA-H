//! E7 synchronous Si5351 and TLV320AIC3204 drivers (wt/rp-e7-si5351, a9d09f3) as
//! the F072 (NanoVNA-H) firmware would link them: one export per C entry point of
//! si5351.c and tlv320aic3204.c that code outside those files calls in the F072
//! image (main.c, ui.c), and nothing else.
//!
//! Not exported, because the F072 C image does not link the C function they
//! replace: `Si5351::{disable_output, enable_output, frequency}` and
//! `Tlv320Aic3204::write_reg` (si5351_disable_output, si5351_enable_output,
//! si5351_get_frequency and tlv320aic3204_write_reg have no caller in the F072
//! build). `Tlv320Aic3204::set_gain`: in F072 only si5351_set_frequency calls
//! tlv320aic3204_set_gain (cmd_gain is not built), and the Rust `set_frequency`
//! writes the gain registers itself, so nothing in the image would call it.
//! `reset_cache` is static in C and has no caller outside si5351.c.
//!
//! The I2C bus and the delay are the board's: extern hooks that the size tool
//! stubs outside the image. The bus hook has the signature of the retained C
//! driver (`bool i2c_transfer(uint8_t, const uint8_t *, size_t)`, false on NACK).
#![no_std]

use vna_drivers::si5351::{BandMode, DriveStrength, Si5351, Target};
use vna_drivers::tlv320aic3204::{Channel, Tlv320Aic3204};
use vna_drivers::{I2c, Monotonic};
use vna_hal::{Address7, I2cError};

unsafe extern "C" {
    fn i2c_transfer(addr: u8, w: *const u8, wn: usize) -> bool;
    fn i2c_receive(addr: u8, w: *const u8, wn: usize, r: *mut u8, rn: usize) -> bool;
    fn board_now_us() -> u64;
    fn board_delay_us(microseconds: u64);
}

#[panic_handler]
fn panic(_: &core::panic::PanicInfo<'_>) -> ! {
    loop {}
}

struct Bus;

impl I2c for Bus {
    fn write(&mut self, address: Address7, bytes: &[u8]) -> Result<(), I2cError> {
        if unsafe { i2c_transfer(address.get(), bytes.as_ptr(), bytes.len()) } {
            Ok(())
        } else {
            Err(I2cError::Nack)
        }
    }

    fn write_read(&mut self, address: Address7, write: &[u8], read: &mut [u8]) -> Result<(), I2cError> {
        if unsafe { i2c_receive(address.get(), write.as_ptr(), write.len(), read.as_mut_ptr(), read.len()) } {
            Ok(())
        } else {
            Err(I2cError::Nack)
        }
    }
}

struct Clock;

impl Monotonic for Clock {
    fn now_us(&self) -> u64 {
        unsafe { board_now_us() }
    }

    fn delay_us(&self, microseconds: u64) {
        unsafe { board_delay_us(microseconds) }
    }
}

// si5351_init: band mode from config._band_mode, as C reads it.
#[unsafe(no_mangle)]
pub extern "C" fn probe_si5351_init(si: &mut Si5351, band_mode: u16) -> bool {
    si.init(&mut Bus, &Clock, BandMode::from_raw(band_mode)).is_ok()
}

// si5351_set_frequency: C returns the settle delay in ChibiOS ticks of the H target.
#[unsafe(no_mangle)]
pub extern "C" fn probe_si5351_set_frequency(si: &mut Si5351, freq: u32, drive_strength: u8) -> u32 {
    si.set_frequency(&mut Bus, &Clock, freq, DriveStrength::from_raw(drive_strength))
        .map_or(0, |delay| delay.systime_ticks(Target::H))
}

// si5351_set_power
#[unsafe(no_mangle)]
pub extern "C" fn probe_si5351_set_power(si: &mut Si5351, drive_strength: u8) -> bool {
    si.set_power(&mut Bus, &Clock, DriveStrength::from_raw(drive_strength)).is_ok()
}

// si5351_set_band_mode
#[unsafe(no_mangle)]
pub extern "C" fn probe_si5351_set_band_mode(si: &mut Si5351, band_mode: u16) {
    si.set_band_mode(BandMode::from_raw(band_mode))
}

// si5351_set_tcxo
#[unsafe(no_mangle)]
pub extern "C" fn probe_si5351_set_tcxo(si: &mut Si5351, xtal: u32) {
    si.set_tcxo(xtal)
}

// si5351_set_frequency_offset (C also calls generate_DSP_Table; the Rust caller does that)
#[unsafe(no_mangle)]
pub extern "C" fn probe_si5351_set_frequency_offset(si: &mut Si5351, offset: i32) {
    si.set_frequency_offset(offset)
}

// si5351_get_harmonic_lvl
#[unsafe(no_mangle)]
pub extern "C" fn probe_si5351_get_harmonic_lvl(si: &Si5351, freq: u32) -> u8 {
    si.harmonic_level(freq)
}

// tlv320aic3204_init
#[unsafe(no_mangle)]
pub extern "C" fn probe_tlv320aic3204_init() -> bool {
    Tlv320Aic3204::init(&mut Bus).is_ok()
}

// tlv320aic3204_select
#[unsafe(no_mangle)]
pub extern "C" fn probe_tlv320aic3204_select(channel: u8) -> bool {
    Tlv320Aic3204::select(&mut Bus, Channel::from_raw(channel)).is_ok()
}
