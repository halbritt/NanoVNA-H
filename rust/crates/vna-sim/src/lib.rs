//! Deterministic time for the blocking instrument loop and its SPI device models.
#![forbid(unsafe_code)]

use core::cell::Cell;
use vna_hal::{Monotonic, Ticks};
mod spi;
pub use spi::TimedSpi;
mod system;
pub use system::{InterruptSource, SimExit, SimSystem};

/// Sub-tick wire activity accumulates between calls. The instrument observes
/// the same wrapping 100 kHz counter as the board. The host may schedule an
/// external event by its absolute microsecond timestamp.
#[derive(Default)]
pub struct VirtualClock {
    nanoseconds: Cell<u64>,
}
impl VirtualClock {
    pub fn advance_to(&self, timestamp_us: u64) {
        self.elapse_until(timestamp_us.saturating_mul(1_000));
    }
    fn elapse_until(&self, end_ns: u64) {
        self.nanoseconds.set(self.nanoseconds.get().max(end_ns));
    }
}
impl Monotonic for VirtualClock {
    fn now(&self) -> Ticks {
        Ticks((self.nanoseconds.get() / 10_000) as u32)
    }
    fn delay(&self, duration: Ticks) {
        let now = self.nanoseconds.get();
        self.nanoseconds
            .set(now.saturating_add(u64::from(duration.0) * 10_000));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use vna_hal::workspace::HWorkspace;

    #[test]
    fn paused_pass_wakes_without_external_events() {
        let clock = VirtualClock::default();
        vna_core::idle(&clock);
        assert_eq!(clock.now(), Ticks::from_ms(1));
        vna_core::idle(&clock);
        assert_eq!(clock.now(), Ticks::from_ms(2));
    }
    #[test]
    fn deadlines_and_edges_share_the_wrapping_hardware_tick() {
        let clock = VirtualClock::default();
        clock.advance_to(u64::from(u32::MAX) * 10);
        let start = clock.now();
        let deadline = start.wrapping_add(Ticks::from_us(11));
        assert!(!start.reached(deadline));
        clock.delay(Ticks(1));
        assert_eq!(clock.now(), Ticks::ZERO);
        assert!(!clock.now().reached(deadline));
        clock.delay(Ticks(1));
        assert!(clock.now().reached(deadline));
        assert_eq!(clock.now().elapsed_since(start), Ticks(2));
    }
    #[test]
    fn blocking_wait_advances_time_with_file_workspace_borrowed() {
        let mut workspace = HWorkspace::new();
        let clock = VirtualClock::default();
        let mut file = workspace.storage();
        let (scratch, objects) = file.parts();
        objects[0] = 0xa5;
        clock.delay(Ticks::ZERO);
        assert_eq!(clock.now(), Ticks::ZERO);
        clock.delay(Ticks::from_us(99));
        assert_eq!(clock.now(), Ticks(10));
        clock.advance_to(80);
        assert_eq!(clock.now(), Ticks(10));
        scratch[0] = 7;
        clock.delay(Ticks(1));
        assert_eq!(clock.now(), Ticks(11));
        let display = file.release().display();
        assert_eq!((display[0], display[2048]), (7, 0xa5));
    }
}
