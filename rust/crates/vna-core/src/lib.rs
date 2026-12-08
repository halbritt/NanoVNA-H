//! Portable instrument logic.

#![no_std]
#![forbid(unsafe_code)]

pub mod cal;

pub mod dsp;

pub mod math;

pub mod spi_clock;
pub mod storage;

/// Yield the instrument thread for one millisecond between paused service passes.
/// This also advances the host loop when neither audio nor input is active.
pub fn idle(clock: &impl vna_hal::Monotonic) {
    clock.delay(vna_hal::Ticks::from_ms(1));
}
