//! Portable instrument logic.

#![no_std]
// Only storage::raw may allow unsafe_code.
#![deny(unsafe_code)]

pub mod app;

pub mod cal;

pub mod dsp;

pub mod files;

pub mod gfx;

pub mod math;

pub mod spi_clock;
pub mod measure;

pub mod plot;

pub mod storage;

pub mod sweep;
pub mod fmt;

pub mod console;
pub mod ui;

/// Yield one millisecond between paused instrument passes.
pub fn idle(clock: &impl vna_hal::Monotonic) {
    clock.delay(vna_hal::Ticks::from_ms(1));
}

#[cfg(any(feature = "headless", test))]
pub mod headless;
