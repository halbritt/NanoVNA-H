//! Portable instrument logic.

#![no_std]
// Only storage::raw may allow unsafe_code.
#![deny(unsafe_code)]

pub mod app;

pub mod cal;

pub mod dsp;

pub mod gfx;

pub mod math;

pub mod storage;

pub mod sweep;

pub mod runtime;

pub mod fmt;
