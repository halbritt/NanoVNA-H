//! Single-writer SPSC byte rings between the foreground thread and
//! the TIM7 `InterruptExecutor` tasks (plan M2 and section 3.1).
//!
//! Plan basis, by file and line in `docs/rust-port/EMBASSY-PORT-PLAN.md`:
//! - line 145: TIM7 tasks run the USB CDC and USART1 pumps over
//!   "static 64 B RX / 128 B TX rings", touch "only their drivers and
//!   ring ends" and never `AppState`, `Console` or `Wire`.
//! - line 149 (the section 3.1 PRIMASK budget): "Prefer single-writer
//!   `AtomicU32` load/store SPSC byte rings between foreground and
//!   `TIM7`, and cap any masked copy at `<= 128 B`", because the
//!   `cortex-m` single-core critical section masks audio too.
//! - line 224 (M2 scope): the same 64 B RX / 128 B TX sizes and the
//!   same `<= 128 B` masked-copy cap.
//!
//! How this file meets the budget: no operation here takes a
//! critical section at all. Each index is an `AtomicU32` with exactly
//! one writer (the producer owns `head`, the consumer owns `tail`),
//! and the bytes are `AtomicU8`, so push and pop are plain
//! load/store pairs with acquire and release ordering on the index
//! that publishes the bytes. The one masked operation in the
//! transport layer is the reset flush in `usb.rs` and `usart.rs`,
//! which stores two index words and copies zero bytes under
//! PRIMASK, so it is under the 128 B cap by construction. Slice
//! copies outside any mask are still chunked to at most
//! [`MAX_COPY_CHUNK`] bytes per contended-index re-read, which is
//! also the largest copy any caller may wrap in a mask.

use core::sync::atomic::{AtomicU8, AtomicU32, Ordering};

/// Largest single copy chunk (plan line 149 cap is `<= 128 B`).
pub const MAX_COPY_CHUNK: usize = 128;

/// A power-of-two SPSC byte ring with monotonic `AtomicU32` indices.
///
/// The usable capacity is the full `N` bytes: monotonic counters
/// distinguish full (`head - tail == N`) from empty (difference 0)
/// without wasting a slot. `N` must be a nonzero power of two; the
/// transport sizes are 64 and 128 (plan lines 145 and 224).
pub struct Ring<const N: usize> {
    bytes: [AtomicU8; N],
    /// Next write position. Written only by the producer end.
    head: AtomicU32,
    /// Next read position. Written only by the consumer end, except
    /// by [`Ring::flush`], whose caller quiesces the other end.
    tail: AtomicU32,
}

impl<const N: usize> Ring<N> {
    pub const fn new() -> Self {
        const { assert!(N.is_power_of_two(), "ring size must be a power of two") };
        Self {
            bytes: [const { AtomicU8::new(0) }; N],
            head: AtomicU32::new(0),
            tail: AtomicU32::new(0),
        }
    }

    fn mask(index: u32) -> usize {
        (index & (N as u32 - 1)) as usize
    }

    /// Bytes available to read.
    pub fn len(&self) -> usize {
        let head = self.head.load(Ordering::Acquire);
        let tail = self.tail.load(Ordering::Relaxed);
        head.wrapping_sub(tail) as usize
    }

    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }

    /// Free slots the producer may write without overwriting.
    pub fn space(&self) -> usize {
        N - self.len()
    }

    /// Producer end: copy as much of `src` as fits and return the
    /// count. Bytes are stored before the release store to `head`,
    /// so a consumer that acquires the new `head` sees the bytes.
    pub fn push_slice(&self, src: &[u8]) -> usize {
        push_into(&self.bytes, &self.head, &self.tail, src)
    }

    /// Consumer end: copy out as much as is available and return the
    /// count. The release store to `tail` publishes the freed slots.
    pub fn pop_slice(&self, dst: &mut [u8]) -> usize {
        pop_from(&self.bytes, &self.head, &self.tail, dst)
    }

    /// Producer end: store one byte if a slot is free.
    pub fn push_byte(&self, byte: u8) -> bool {
        let head = self.head.load(Ordering::Relaxed);
        let tail = self.tail.load(Ordering::Acquire);
        if head.wrapping_sub(tail) as usize >= N {
            return false;
        }
        self.bytes[Self::mask(head)].store(byte, Ordering::Relaxed);
        self.head.store(head.wrapping_add(1), Ordering::Release);
        true
    }

    /// Consumer end: take one byte if one is queued.
    pub fn pop_byte(&self) -> Option<u8> {
        let tail = self.tail.load(Ordering::Relaxed);
        let head = self.head.load(Ordering::Acquire);
        if head == tail {
            return None;
        }
        let byte = self.bytes[Self::mask(tail)].load(Ordering::Relaxed);
        self.tail.store(tail.wrapping_add(1), Ordering::Release);
        Some(byte)
    }

    /// Discard every queued byte by moving `tail` to `head`.
    ///
    /// This writes the consumer index, so the caller must quiesce
    /// the consumer end for the duration. The transport resets call
    /// it inside a PRIMASK section that blocks the TIM7 executor
    /// (priority P4, plan line 147) and copies zero bytes there, so
    /// the masked work stays far below the 128 B cap of line 149.
    pub fn flush(&self) {
        let head = self.head.load(Ordering::Acquire);
        self.tail.store(head, Ordering::Release);
    }

    /// Harness and test view of the raw indices, by symbol-stable
    /// accessor rather than struct layout.
    pub fn indices(&self) -> (u32, u32) {
        (
            self.head.load(Ordering::Acquire),
            self.tail.load(Ordering::Acquire),
        )
    }
}

/// The slice ends shared by every ring size, so the 64 B and
/// 128 B instantiations do not duplicate the copy loops in the
/// link. `bytes.len()` is the capacity and, by the `Ring::new`
/// const assert, a nonzero power of two, so the mask is exact.
#[inline(never)]
fn push_into(bytes: &[AtomicU8], head: &AtomicU32, tail: &AtomicU32, src: &[u8]) -> usize {
    let capacity = bytes.len();
    let head_pos = head.load(Ordering::Relaxed);
    let tail_pos = tail.load(Ordering::Acquire);
    let free = capacity - head_pos.wrapping_sub(tail_pos) as usize;
    let count = src.len().min(free).min(MAX_COPY_CHUNK);
    for (i, byte) in src[..count].iter().enumerate() {
        bytes[(head_pos.wrapping_add(i as u32) as usize) & (capacity - 1)]
            .store(*byte, Ordering::Relaxed);
    }
    head.store(head_pos.wrapping_add(count as u32), Ordering::Release);
    count
}

#[inline(never)]
fn pop_from(bytes: &[AtomicU8], head: &AtomicU32, tail: &AtomicU32, dst: &mut [u8]) -> usize {
    let capacity = bytes.len();
    let tail_pos = tail.load(Ordering::Relaxed);
    let head_pos = head.load(Ordering::Acquire);
    let avail = head_pos.wrapping_sub(tail_pos) as usize;
    let count = dst.len().min(avail).min(MAX_COPY_CHUNK);
    for (i, slot) in dst[..count].iter_mut().enumerate() {
        *slot = bytes[(tail_pos.wrapping_add(i as u32) as usize) & (capacity - 1)]
            .load(Ordering::Relaxed);
    }
    tail.store(tail_pos.wrapping_add(count as u32), Ordering::Release);
    count
}

/// USB foreground receive ring, TIM7 producer (64 B, plan line 224).
pub type RxRing = Ring<64>;
/// USB foreground transmit ring, TIM7 consumer (128 B, plan line 224).
pub type TxRing = Ring<128>;
/// USART1 ring, either direction (64 B, plan line 162 table row and
/// `docs/rust-port/EMBASSY-HARNESS.md` transport table).
pub type UartRing = Ring<64>;
