//! Hard execution and memory caps for the host instrument simulator (T11).
//!
//! Enforces deterministic termination and bounded trace memory so no runaway
//! loop or trace buffer can ever exhaust the 6 GiB host scope.

#[cfg(not(panic = "unwind"))]
compile_error!(
    "nanovna-host-sim requires panic=\"unwind\" so SimAbort and vna_sim::SimExit unwind cleanly into the runner"
);

use std::fmt;

/// Default maximum `Instrument::step` iterations in one scenario run.
pub const MAX_LOOP_STEPS: u64 = 200_000;
/// Default maximum interrupt dispatches in one scenario directive.
/// 600 s at 250 us audio DMA (4,000 Hz) = 2,400,000 audio IRQs; 3,000,000 gives
/// headroom for legal 600 s runs while bounding runaway interrupt loops.
pub const MAX_INTERRUPTS_PER_DIRECTIVE: u64 = 3_000_000;
/// Default timeout for `run until console-wait` (60 s in 10 us ticks).
pub const DEFAULT_WAIT_LIMIT_TICKS: u64 = 6_000_000;
/// Hard upper bound on any `run for` / `run until` limit (600 s in 10 us ticks).
pub const MAX_WAIT_LIMIT_TICKS: u64 = 60_000_000;
/// Maximum total bytes buffered in `cdc_pipe` (RX and TX each, matching C max_bytes).
pub const MAX_CONSOLE_BYTES: usize = 16 * 1024 * 1024;
/// Maximum bytes per bus trace (`i2c.trace`, `lcd.trace`, `events.log`).
pub const MAX_TRACE_BYTES: usize = 32 * 1024 * 1024;
/// Board-bounded `wait_for_interrupt()` maximum advance (1 ms = 100 ticks).
pub const WFI_BOUND_US: u64 = 1_000;
/// Audio DMA half-buffer period: 48 frames at 192 kHz = 250 us (25 ticks).
pub const AUDIO_BLOCK_US: u64 = 250;
/// Outer wall-clock cap for one scenario run (ms); catches loops that poll
/// `Monotonic::now()` without advancing virtual time (R33b M2 note).
pub const DEFAULT_WALL_TIMEOUT_MS: u64 = 60_000;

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
    ConsoleBytes { bytes: usize, attempted: usize, cap: usize },
    TraceBytes { kind: &'static str, bytes: usize, cap: usize },
    WallClock { elapsed_ms: u64, cap_ms: u64 },
    ModelError { model: &'static str, detail: String },
}

/// Typed panic payload unwinding out of `no_std` instrument calls immediately
/// when any simulator cap or model error triggers (mirrors `vna_sim::SimExit`).
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct SimAbort(pub LimitExceeded);

/// Terminate the active simulation immediately with a typed `SimAbort`.
pub fn abort_sim(err: LimitExceeded) -> ! {
    std::panic::panic_any(SimAbort(err))
}

/// Run a simulation closure and catch any `SimAbort`, re-throwing unrelated panics.
pub fn catch_sim_abort<F, R>(f: F) -> Result<R, LimitExceeded>
where
    F: FnOnce() -> R,
{
    match std::panic::catch_unwind(std::panic::AssertUnwindSafe(f)) {
        Ok(val) => Ok(val),
        Err(payload) => match payload.downcast::<SimAbort>() {
            Ok(abort) => Err(abort.0),
            Err(other) => std::panic::resume_unwind(other),
        },
    }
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
            Self::ConsoleBytes { bytes, attempted, cap } => {
                write!(
                    f,
                    "console buffer limit exceeded: {bytes} + {attempted} bytes exceeds cap {cap} bytes"
                )
            }
            Self::TraceBytes { kind, bytes, cap } => {
                write!(f, "{kind} trace limit exceeded: {bytes} bytes reached cap {cap} bytes")
            }
            Self::WallClock { elapsed_ms, cap_ms } => {
                write!(f, "wall-clock limit exceeded: {elapsed_ms} ms > {cap_ms} ms")
            }
            Self::ModelError { model, detail } => {
                write!(f, "{model} model error: {detail}")
            }
        }
    }
}

impl std::error::Error for LimitExceeded {}
