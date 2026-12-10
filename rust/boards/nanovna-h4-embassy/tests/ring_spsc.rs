//! Host tests for the M2 SPSC rings (`src/ring.rs`): capacity,
//! wrap, partial transfer and flush. Single-threaded here; the
//! single-writer index discipline itself is by construction
//! (one `AtomicU32` writer per index, see the module docs) and
//! is exercised between contexts only on the target.
#![cfg(not(target_arch = "arm"))]

use nanovna_h4_embassy::ring::{Ring, RxRing, TxRing};

#[test]
fn rx_ring_wraps_and_preserves_order() {
    let ring = RxRing::new();
    assert_eq!(ring.push_slice(&[1, 2, 3]), 3);
    let mut out = [0u8; 2];
    assert_eq!(ring.pop_slice(&mut out), 2);
    assert_eq!(out, [1, 2]);
    // Push across the physical wrap (indices are monotonic).
    let filler: Vec<u8> = (0u8..63).collect();
    assert_eq!(ring.push_slice(&filler), 63);
    assert_eq!(ring.len(), 64);
    assert_eq!(ring.push_slice(&[9]), 0, "full ring must not overwrite");
    let mut all = [0u8; 64];
    assert_eq!(ring.pop_slice(&mut all), 64);
    assert_eq!(all[0], 3);
    assert_eq!(&all[1..], &filler[..]);
    assert!(ring.is_empty());
}

#[test]
fn tx_ring_holds_full_128_and_partial_counts() {
    let ring = TxRing::new();
    let src: Vec<u8> = (0u8..200).collect();
    assert_eq!(ring.push_slice(&src), 128, "push caps at capacity");
    assert_eq!(ring.space(), 0);
    let mut out = [0u8; 200];
    assert_eq!(ring.pop_slice(&mut out), 128);
    assert_eq!(&out[..128], &src[..128]);
}

#[test]
fn byte_ends_fill_drain_and_mix_with_slices() {
    let ring: Ring<64> = Ring::new();
    assert_eq!(ring.pop_byte(), None);
    for byte in 0u8..64 {
        assert!(ring.push_byte(byte));
    }
    assert!(!ring.push_byte(64), "full ring must not overwrite");
    assert_eq!(ring.pop_byte(), Some(0));
    // A byte pushed after slice traffic keeps FIFO order.
    assert!(ring.push_byte(64));
    let mut out = [0u8; 64];
    assert_eq!(ring.pop_slice(&mut out), 64);
    assert_eq!(out[0], 1);
    assert_eq!(out[63], 64);
    assert_eq!(ring.pop_byte(), None);
}

#[test]
fn flush_discards_and_indices_stay_monotonic() {
    let ring: Ring<64> = Ring::new();
    assert_eq!(ring.push_slice(b"junk"), 4);
    let (head0, _tail0) = ring.indices();
    ring.flush();
    assert!(ring.is_empty());
    let mut out = [0u8; 4];
    assert_eq!(ring.pop_slice(&mut out), 0);
    assert_eq!(ring.push_slice(b"fresh"), 5);
    let (head1, tail1) = ring.indices();
    assert_eq!(tail1, head0, "flush moved tail to the old head");
    assert_eq!(head1, head0 + 5);
    assert_eq!(ring.pop_slice(&mut out), 4);
    assert_eq!(&out, b"fres");
}
