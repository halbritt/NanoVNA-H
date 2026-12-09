//! Hard execution and memory caps for the host instrument simulator (T11).
//!
//! Enforces deterministic termination and bounded trace memory so no runaway
//! loop or trace buffer can ever exhaust the 6 GiB host scope.

use std::fmt;

/// Default maximum `Instrument::step` iterations in one scenario run.
pub const MAX_LOOP_STEPS: u64 = 200_000;
/// Default maximum interrupt dispatches in one scenario directive.
pub const MAX_INTERRUPTS_PER_DIRECTIVE: u64 = 1_000_000;
/// Default timeout for `run until console-wait` (60 s in 10 us ticks).
pub const DEFAULT_WAIT_LIMIT_TICKS: u64 = 6_000_000;
/// Hard upper bound on any `run for` / `run until` limit (600 s in 10 us ticks).
pub const MAX_WAIT_LIMIT_TICKS: u64 = 60_000_000;
/// Maximum total bytes buffered in `cdc_pipe` (RX + TX combined).
pub const MAX_CONSOLE_BYTES: usize = 16 * 1024 * 1024;
/// Maximum bytes per bus trace (`i2c.trace`, `lcd.trace`, `flash.trace`, `events.log`).
pub const MAX_TRACE_BYTES: usize = 32 * 1024 * 1024;
/// Board-bounded `wait_for_interrupt()` maximum advance (1 ms = 100 ticks).
pub const WFI_BOUND_US: u64 = 1_000;
/// Audio DMA half-buffer period: 48 frames at 192 kHz = 250 us (25 ticks).
pub const AUDIO_BLOCK_US: u64 = 250;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct SimLimits {
    pub max_loop_steps: u64,
    pub max_interrupts_per_directive: u64,
    pub max_virtual_ticks: u64,
    pub max_console_bytes: usize,
    pub max_trace_bytes: usize,
}

impl Default for SimLimits {
    fn default() -> Self {
        Self {
            max_loop_steps: MAX_LOOP_STEPS,
            max_interrupts_per_directive: MAX_INTERRUPTS_PER_DIRECTIVE,
            max_virtual_ticks: MAX_WAIT_LIMIT_TICKS,
            max_console_bytes: MAX_CONSOLE_BYTES,
            max_trace_bytes: MAX_TRACE_BYTES,
        }
    }
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub enum LimitExceeded {
    LoopSteps { count: u64, cap: u64 },
    Interrupts { count: u64, cap: u64 },
    VirtualTicks { ticks: u64, cap: u64 },
    ConsoleBytes { bytes: usize, cap: usize },
    TraceBytes { kind: &'static str, bytes: usize, cap: usize },
}

impl fmt::Display for LimitExceeded {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::LoopSteps { count, cap } => {
                write!(f, "loop step limit exceeded: {count} > {cap}")
            }
            Self::Interrupts { count, cap } => {
                write!(f, "interrupt dispatch limit exceeded: {count} > {cap}")
            }
            Self::VirtualTicks { ticks, cap } => {
                write!(f, "virtual time limit exceeded: {ticks} > {cap} ticks")
            }
            Self::ConsoleBytes { bytes, cap } => {
                write!(f, "console buffer limit exceeded: {bytes} > {cap} bytes")
            }
            Self::TraceBytes { kind, bytes, cap } => {
                write!(f, "{kind} trace limit exceeded: {bytes} > {cap} bytes")
            }
        }
    }
}

impl std::error::Error for LimitExceeded {}
