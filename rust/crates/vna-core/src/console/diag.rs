//! Diagnostic-image seam for the `latdbg` console command
//! (M8 items 5-6). This module exists only under the `diagnostic`
//! cargo feature; the production console table and help text do
//! not contain `latdbg` at all.
//!
//! This crate denies `unsafe_code`, so every raw-memory act
//! (cycle counter, stack scan, CCM tail test, dump reads) stays
//! in the board crate. The board registers one static
//! [`LatOps`] table of safe function pointers, using the pure
//! helpers below so the scan/test semantics live in one tested
//! place. With nothing registered -- host tests, the retained
//! board, any other consumer -- `ops` returns `None` and the
//! handler reports the diagnostic as unavailable.

use core::cell::Cell;

use critical_section::Mutex;

/// Stack paint word left by the board `__pre_init`
/// (`rust/checks/m8_bench.py` `PAINT`).
pub const STACK_PAINT: u32 = 0x5555_5555;

/// `ccm_tail` value: no spare tail, or the board cannot test it.
pub const CCM_TAIL_NA: u32 = 0;
/// `ccm_tail` value: pattern test passed (tail restored to 0).
pub const CCM_TAIL_OK: u32 = 1;
/// `ccm_tail` value: pattern readback mismatched.
pub const CCM_TAIL_FAIL: u32 = 2;

/// One board-supplied diagnostic snapshot. Cycle counts are raw
/// DWT `CYCCNT` units at `core_hz`; the handler converts to
/// microseconds. Region fields are byte addresses supplied by
/// the board from its linker symbols; this crate never guesses
/// an address. `stack_used`, `paint_exhausted` and `ccm_tail`
/// are computed by the board at snapshot time with
/// [`paint_prefix_words`] / [`spare_tail_test`].
#[derive(Clone, Copy, Default)]
pub struct LatSnapshot {
    /// Audio callbacks that carried a half-buffer flag.
    pub halves: u32,
    /// Callbacks the board marked lost (its existing loss rule).
    pub lost: u32,
    /// Max audio DMA handler entry-to-exit span, cycles.
    pub isr_max_cy: u32,
    /// Max delta between successive handler entries, cycles.
    pub gap_max_cy: u32,
    /// Max board-owned masked setup span, cycles (board docs).
    pub mask_max_cy: u32,
    /// Nonzero when `mask_max_cy` is a real measurement.
    pub mask_valid: u32,
    /// Cycle counter value at snapshot time.
    pub cyccnt_now: u32,
    /// Core clock the cycle counter runs at.
    pub core_hz: u32,
    /// `.stack` region: `__stack_base__`.
    pub stack_base: u32,
    /// `.stack` region end: `__stack_end__`.
    pub stack_end: u32,
    /// High-water stack use in bytes (paint scan at snapshot).
    pub stack_used: u32,
    /// Nonzero when no paint word survives (overflow possible).
    pub paint_exhausted: u32,
    /// CCM start: `__ccmram_start__`.
    pub ccm_base: u32,
    /// End of the GRAPH allocation in CCM: `__ccmram_graph_end__`.
    pub ccm_graph_end: u32,
    /// Top of CCM (one past the last CCM byte).
    pub ccm_top: u32,
    /// Spare CCM tail pattern test: `CCM_TAIL_*`.
    pub ccm_tail: u32,
}

/// The board operations behind `latdbg`. All function pointers
/// are safe signatures; the board implementations own the raw
/// accesses.
pub struct LatOps {
    /// Fill and return one snapshot.
    pub snapshot: fn() -> LatSnapshot,
    /// Zero the counters (gap reference rebased; the board does
    /// not restart its cycle counter).
    pub reset: fn(),
    /// Copy `buf.len()` bytes from byte address `addr` into
    /// `buf` (volatile reads; used by `latdbg dump` only for
    /// the regions named in the snapshot).
    pub read: fn(u32, &mut [u8]),
}

static OPS: Mutex<Cell<Option<&'static LatOps>>> = Mutex::new(Cell::new(None));

/// Publish the board operations table. Called once by a
/// diagnostic board image before its counters can be reported.
pub fn register(ops: &'static LatOps) {
    critical_section::with(|cs| OPS.borrow(cs).set(Some(ops)));
}

/// The registered board operations, if any.
pub fn ops() -> Option<&'static LatOps> {
    critical_section::with(|cs| OPS.borrow(cs).get())
}

/// Convert a cycle count to whole microseconds at `core_hz`.
/// A zero clock (unregistered or malformed snapshot) reads 0.
pub fn cycles_to_us(cycles: u32, core_hz: u32) -> u32 {
    if core_hz == 0 {
        return 0;
    }
    (u64::from(cycles) * 1_000_000 / u64::from(core_hz)) as u32
}

/// Count painted words at the low end of a downward-growing
/// stack region: the first non-paint word is the deepest byte
/// the stack reached. Identical semantics to
/// `rust/checks/m8_bench.py` `stack_high_water` (`used_bytes`
/// is `total_words * 4 - unused_words * 4`; `paint_exhausted`
/// is `unused_words == 0`). `read` supplies word `i` from the
/// region base so the board can read volatile.
pub fn paint_prefix_words(total_words: usize, read: impl Fn(usize) -> u32) -> usize {
    let mut unused = 0;
    while unused < total_words && read(unused) == STACK_PAINT {
        unused += 1;
    }
    unused
}

/// Write/read/restore pattern test over spare words that no
/// other code owns (the CCM tail above GRAPH). Two patterns,
/// each read back in full; the words are always restored to
/// zero, pass or fail.
pub fn spare_tail_test(tail: &mut [u32]) -> bool {
    let mut ok = true;
    for pattern in [0xA5A5_5A5Au32, 0x1234_5678] {
        for (i, word) in tail.iter_mut().enumerate() {
            *word = pattern ^ (i as u32).wrapping_mul(0x0101_0101);
        }
        for (i, word) in tail.iter().enumerate() {
            if *word != pattern ^ (i as u32).wrapping_mul(0x0101_0101) {
                ok = false;
            }
        }
    }
    tail.fill(0);
    ok
}

/// Encode bytes as lowercase hex into `out` (two chars per
/// byte, no separators). Returns chars written, or 0 when
/// `out` is too small.
pub fn encode_hex(bytes: &[u8], out: &mut [u8]) -> usize {
    const HEX: &[u8; 16] = b"0123456789abcdef";
    if out.len() < bytes.len() * 2 {
        return 0;
    }
    for (i, byte) in bytes.iter().enumerate() {
        out[i * 2] = HEX[usize::from(byte >> 4)];
        out[i * 2 + 1] = HEX[usize::from(byte & 0xF)];
    }
    bytes.len() * 2
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cycles_to_microseconds_at_72mhz() {
        // 18,000 cycles is the nominal 250 us half period.
        assert_eq!(cycles_to_us(18_000, 72_000_000), 250);
        assert_eq!(cycles_to_us(72, 72_000_000), 1);
        assert_eq!(cycles_to_us(71, 72_000_000), 0);
        assert_eq!(cycles_to_us(14_400, 72_000_000), 200);
        assert_eq!(cycles_to_us(1_000, 0), 0);
    }

    #[test]
    fn paint_prefix_matches_m8_bench_semantics() {
        // m8_bench self-test shapes: one used word, all used,
        // and untouched.
        let one_used = [STACK_PAINT, 7, STACK_PAINT];
        assert_eq!(paint_prefix_words(3, |i| one_used[i]), 1);
        let exhausted = [1, STACK_PAINT];
        assert_eq!(paint_prefix_words(2, |i| exhausted[i]), 0);
        let untouched = [STACK_PAINT, STACK_PAINT];
        assert_eq!(paint_prefix_words(2, |i| untouched[i]), 2);
        assert_eq!(paint_prefix_words(0, |_| STACK_PAINT), 0);
    }

    #[test]
    fn spare_tail_test_passes_and_restores_zero() {
        let mut tail = [0u32; 32];
        assert!(spare_tail_test(&mut tail));
        assert!(tail.iter().all(|&w| w == 0));
        let mut empty: [u32; 0] = [];
        assert!(spare_tail_test(&mut empty));
    }

    #[test]
    fn hex_encoding_is_lowercase_pairs() {
        let mut out = [0u8; 8];
        assert_eq!(encode_hex(&[0xDE, 0xAD, 0x00, 0xFF], &mut out), 8);
        assert_eq!(&out, b"dead00ff");
        let mut small = [0u8; 3];
        assert_eq!(encode_hex(&[1, 2], &mut small), 0);
    }

    #[test]
    fn no_board_registered_is_unavailable() {
        assert!(ops().is_none());
    }
}
