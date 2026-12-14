//! Diagnostic-image support (M8 items 5-6), compiled only with
//! the board `diagnostic` feature. The production `instrument`
//! image contains none of this module, none of the counters in
//! `audio.rs`, and no `latdbg` console command.
//!
//! What each reported number is (mirrored in the board README
//! "Diagnostic image" section -- keep both in step):
//! - `halves`: `i2s_lld_serve_rx_interrupt` callbacks carrying
//!   HTIF or TCIF (counted in `audio.rs`).
//! - `lost`: callbacks where the existing code sets
//!   `AUDIO_LOST` (both half flags, an incoherent
//!   `vna_audio_copy`, or no half flag with the sink set). The
//!   diagnostic only counts the event; loss/discontinuity
//!   behavior is unchanged.
//! - `isr_max_cy`: max DWT `CYCCNT` span of the
//!   `DMA1_CHANNEL4` handler body, entry read to exit read.
//! - `gap_max_cy`: max `CYCCNT` delta between successive
//!   `DMA1_CHANNEL4` handler entries. Nominal period is
//!   18,000 cycles (250 us at 72 MHz). Excess over nominal is
//!   entry deferral from any cause (masking, higher/equal
//!   priority work, flash stall) -- it is an observed gap, not
//!   a PRIMASK measurement.
//! - `mask_max_cy`: max span of the board-owned PRIMASK setup
//!   section in `clock::wait_for_interrupt`, from just after
//!   `interrupt::disable()` to just before the `wfi`. The WFI
//!   sleep itself is excluded: a pending enabled IRQ wakes WFI
//!   and the unmask follows immediately, so the sleep is not
//!   added latency. This covers that one board-owned site
//!   only; it does not cover Embassy executor or
//!   critical-section masking, whose effect shows up in
//!   `gap_max_cy` instead.
//!
//! Conservative composed figure for the 200 us bound:
//! `isr_max + max(0, gap_max - nominal)`, with `lost == 0`
//! over the whole run as the hard requirement.

use core::sync::atomic::{AtomicU32, Ordering};

use vna_core::console::diag::{self, LatOps, LatSnapshot};

// CoreSight DWT / DEMCR (Cortex-M4 PPB).
const DEMCR: usize = 0xE000_EDFC;
const DWT_CTRL: usize = 0xE000_1000;
const DWT_CYCCNT: usize = 0xE000_1004;
const DEMCR_TRCENA: u32 = 1 << 24;
const DWT_CTRL_CYCCNTENA: u32 = 1 << 0;

/// SYSCLK for this board (clock.rs: 8 MHz HSE x9). CYCCNT runs
/// at the core clock.
pub(crate) const CORE_HZ: u32 = 72_000_000;
/// Top of the 8 KiB CCM at 0x1000_0000 (link_f303.x ram4).
const CCM_TOP: u32 = 0x1000_2000;

fn rd(address: usize) -> u32 {
    unsafe { core::ptr::read_volatile(address as *const u32) }
}
fn wr(address: usize, value: u32) {
    unsafe { core::ptr::write_volatile(address as *mut u32, value) }
}

/// Current DWT cycle count. Reads the frozen value (0 until
/// [`init`]) with one volatile load, so pre-init callers such
/// as `clock::wait_for_interrupt` measure a zero span rather
/// than faulting.
#[inline(always)]
pub(crate) fn cyccnt() -> u32 {
    rd(DWT_CYCCNT)
}

/// Max masked setup span of `clock::wait_for_interrupt`
/// (module docs). Written only from that function, read by
/// the console snapshot.
static MASK_MAX_CY: AtomicU32 = AtomicU32::new(0);

/// Record one masked setup span that began at `start`
/// (called just before the `wfi`, still masked).
#[inline(always)]
pub(crate) fn note_mask_since(start: u32) {
    MASK_MAX_CY.fetch_max(cyccnt().wrapping_sub(start), Ordering::Relaxed);
}

/// Enable CYCCNT once and publish the `latdbg` operations.
/// Called from `BoardAudio::start` (audio.rs) before the DMA
/// sources are armed, so every serviced half is counted.
pub(crate) fn init() {
    wr(DEMCR, rd(DEMCR) | DEMCR_TRCENA);
    wr(DWT_CTRL, rd(DWT_CTRL) | DWT_CTRL_CYCCNTENA);
    wr(DWT_CYCCNT, 0);
    diag::register(&OPS);
}

static OPS: LatOps = LatOps {
    snapshot,
    reset,
    read,
};

fn reset() {
    crate::audio::diag_reset();
    MASK_MAX_CY.store(0, Ordering::Relaxed);
}

fn read(addr: u32, buf: &mut [u8]) {
    for (i, byte) in buf.iter_mut().enumerate() {
        *byte = unsafe { core::ptr::read_volatile((addr as usize + i) as *const u8) };
    }
}

// Linker region symbols (link_f303.x). Addresses are taken,
// never dereferenced as objects.
unsafe extern "C" {
    static __stack_base__: u8;
    static __stack_end__: u8;
    static __ccmram_start__: u8;
    static __ccmram_graph_end__: u8;
}

fn snapshot() -> LatSnapshot {
    let stack_base = (&raw const __stack_base__) as u32;
    let stack_end = (&raw const __stack_end__) as u32;
    let ccm_graph_end = (&raw const __ccmram_graph_end__) as u32;
    let stack_len = stack_end.saturating_sub(stack_base);
    // Same scan as m8_bench.py stack_high_water, via the pure
    // helper in vna-core; words are read volatile because the
    // region contains the live stack.
    let unused_words = diag::paint_prefix_words((stack_len / 4) as usize, |i| unsafe {
        core::ptr::read_volatile((stack_base as usize + i * 4) as *const u32)
    });
    // Spare CCM tail only: [__ccmram_graph_end__, CCM_TOP).
    // GRAPH occupies [__ccmram_start__, graph raw end) and is
    // never written here; the helper restores zeros.
    let ccm_tail = if ccm_graph_end >= CCM_TOP || (CCM_TOP - ccm_graph_end) < 4 {
        diag::CCM_TAIL_NA
    } else {
        let words = ((CCM_TOP - ccm_graph_end) / 4) as usize;
        let tail =
            unsafe { core::slice::from_raw_parts_mut(ccm_graph_end as *mut u32, words) };
        if diag::spare_tail_test(tail) {
            diag::CCM_TAIL_OK
        } else {
            diag::CCM_TAIL_FAIL
        }
    };
    let (halves, lost, isr_max_cy, gap_max_cy) = crate::audio::diag_counters();
    let mask_max_cy = MASK_MAX_CY.load(Ordering::Relaxed);
    LatSnapshot {
        halves,
        lost,
        isr_max_cy,
        gap_max_cy,
        mask_max_cy,
        // The wait_for_interrupt site is instrumented in every
        // diagnostic build; 0 cycles is a real (not-yet-run)
        // reading, never n/a.
        mask_valid: 1,
        cyccnt_now: cyccnt(),
        core_hz: CORE_HZ,
        stack_base,
        stack_end,
        stack_used: stack_len - (unused_words as u32) * 4,
        paint_exhausted: u32::from(unused_words == 0 && stack_len != 0),
        ccm_base: (&raw const __ccmram_start__) as u32,
        ccm_graph_end,
        ccm_top: CCM_TOP,
        ccm_tail,
    }
}
