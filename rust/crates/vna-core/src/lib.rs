//! Portable instrument logic.

#![no_std]
// Only storage::raw may allow unsafe_code.
#![deny(unsafe_code)]

pub mod app;

pub mod cal;

pub mod dsp;

pub mod math;

pub mod measure;

pub mod storage;

pub mod sweep;

pub mod runtime;

pub mod fmt;

pub mod ui;
