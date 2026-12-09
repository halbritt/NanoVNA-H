//! The gate between the audio interrupt and the sweep (main.c:1187–1225).
//!
//! C keeps `wait_count`, `dsp_wait_reset`, `ready_time` and the DSP accumulators
//! in file-scope variables that the I2S interrupt and the sweep both use. Here
//! the interrupt owns the accumulators and lends them to [`Acquisition::block`]
//! for each completed half buffer. The DSP runs with interrupts enabled, as in
//! C. When the last block of an acquisition is in, the sums are copied to the
//! shared [`Acquisition`], where the sweep reads them with
//! [`Acquisition::gamma`]. Times are system ticks (`chVTGetSystemTimeX`, 10 us).

use core::cell::Cell;
use core::sync::atomic::Ordering::{Acquire, Relaxed, Release};
use core::sync::atomic::{AtomicBool, AtomicU16, AtomicU32, compiler_fence};

use critical_section::Mutex;
use vna_hal::AudioBlock;

use crate::cal::Sample;

/// What the gate needs from the DSP (dsp.c). T04's `dsp::Accumulate`, bound to
/// its reference table, implements this.
pub trait Accumulator: Copy {
    /// `reset_dsp_accumerator`.
    fn reset(&mut self);
    /// `dsp_process` for one half buffer.
    fn process(&mut self, block: &AudioBlock);
    /// `calculate_gamma`: measurement over reference.
    fn gamma(&self) -> Sample;
}

/// The counters are single words that each side reads and writes whole, as the
/// C variables are. The sweep writes them only to start an acquisition; the
/// interrupt counts `wait` down and does nothing while it is zero.
///
/// `wait` is what publishes the rest. The sweep stores it after the ready time
/// and the reset count; the interrupt stores zero after the sums. C gets this
/// order from `volatile` (main.c:1190). Here a compiler fence at each store
/// and load of `wait` keeps the order in the generated code; both sides run on
/// one core, so no processor barrier is needed and none is emitted.
pub struct Acquisition<A> {
    /// `ready_time`: a block that ends before it is not used.
    ready: AtomicU32,
    /// `wait_count`: blocks still to take. Zero when idle.
    wait: AtomicU16,
    /// `dsp_wait_reset`: the block taken at this count clears the accumulators.
    reset_at: AtomicU16,
    /// A real audio callback received while no acquisition was in flight.
    idle_callback: AtomicBool,
    /// The sums of the last complete acquisition.
    result: Mutex<Cell<A>>,
}

impl<A: Accumulator> Acquisition<A> {
    pub const fn new(empty: A) -> Self {
        Self {
            ready: AtomicU32::new(0),
            wait: AtomicU16::new(0),
            reset_at: AtomicU16::new(0),
            idle_callback: AtomicBool::new(false),
            result: Mutex::new(Cell::new(empty)),
        }
    }

    /// `i2s_lld_serve_rx_interrupt`, main.c:1194, for one completed half buffer
    /// at time `now`, with the accumulators of the interrupt. The first block
    /// at or after the ready time still holds samples from before the frequency
    /// or channel change: it clears the accumulators. Each later block is
    /// accumulated. C does not look at lost blocks, so the driver's sequence
    /// number and discontinuity flag have no use here.
    ///
    /// Returns true when the block was counted. The `dump` command copies those
    /// blocks (`duplicate_buffer_to_dump`, main.c:1206).
    pub fn block(&self, accumulator: &mut A, now: u32, block: &AudioBlock) -> bool {
        let wait = self.wait.load(Relaxed);
        compiler_fence(Acquire);
        if wait == 0 || (now.wrapping_sub(self.ready.load(Relaxed)) as i32) < 0 {
            return false;
        }
        if wait >= self.reset_at.load(Relaxed) {
            accumulator.reset();
        } else {
            accumulator.process(block);
        }
        if wait == 1 {
            critical_section::with(|cs| self.result.borrow(cs).set(*accumulator));
        }
        compiler_fence(Release);
        self.wait.store(wait - 1, Relaxed);
        true
    }

    /// `DSP_START`, main.c:1217: take `bandwidth + 2` blocks from `delay` ticks
    /// after `now`. The first is discarded, so `bandwidth + 1` are accumulated.
    pub fn start(&self, now: u32, delay: u32, bandwidth: u16) {
        let count = bandwidth.wrapping_add(2);
        self.start_blocks(now, delay, count, count);
    }

    /// Take `blocks` blocks from `delay` ticks after `now`; the block taken at
    /// the count `reset_at` or above clears the accumulators. `cmd_dump`
    /// (main.c:1396–1398) starts with `reset_at` of `bandwidth + 2` and its own
    /// block count. C writes `wait_count` twice there. Here the count is
    /// published once, after the values that the interrupt reads with it.
    pub fn start_blocks(&self, now: u32, delay: u32, reset_at: u16, blocks: u16) {
        self.ready.store(now.wrapping_add(delay), Relaxed);
        self.reset_at.store(reset_at, Relaxed);
        compiler_fence(Release);
        self.wait.store(blocks, Relaxed);
    }

    /// `wait_count`: `DSP_WAIT` (main.c:1223) waits until it is zero.
    pub fn pending(&self) -> u16 {
        let wait = self.wait.load(Relaxed);
        compiler_fence(Acquire);
        wait
    }

    /// Called by H4 for a valid DMA callback while the gate is idle.
    pub fn note_idle_callback(&self) {
        self.idle_callback.store(true, Relaxed);
    }

    pub fn take_idle_callback(&self) -> bool {
        critical_section::with(|_| {
            let seen = self.idle_callback.load(Relaxed);
            self.idle_callback.store(false, Relaxed);
            seen
        })
    }

    /// Cancel only if still pending after excluding the IRQ. A block arriving
    /// after cancellation can request a new retry and cannot finish this one.
    pub fn cancel_pending(&self) -> bool {
        critical_section::with(|_| {
            if self.pending() == 0 {
                return false;
            }
            self.idle_callback.store(false, Relaxed);
            self.wait.store(0, Relaxed);
            true
        })
    }

    /// `calculate_gamma` on the sums of the last acquisition. C reads the
    /// accumulators, which do not change while nothing is pending.
    pub fn gamma(&self) -> Sample {
        critical_section::with(|cs| self.result.borrow(cs).get()).gamma()
    }
}
