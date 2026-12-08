//! Host time for the synchronous instrument loop.
#![forbid(unsafe_code)]

use core::cell::Cell;
use vna_hal::Monotonic;

/// A wait consumes virtual time in the calling thread. The retained hardware
/// clock measures 10 µs ticks. Tests can also advance to a recorded event time.
#[derive(Default)]
pub struct VirtualClock {
    us: Cell<u64>,
}

impl VirtualClock {
    pub fn advance_to(&self, timestamp_us: u64) {
        self.us.set(self.us.get().max(timestamp_us));
    }
}

impl Monotonic for VirtualClock {
    fn now_us(&self) -> u64 {
        self.us.get()
    }

    fn delay_us(&self, us: u64) {
        let elapsed = us.div_ceil(10).saturating_mul(10);
        self.us.set(self.now_us().saturating_add(elapsed));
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
        assert_eq!(clock.now_us(), 1_000);
        vna_core::idle(&clock);
        assert_eq!(clock.now_us(), 2_000);
    }

    #[test]
    fn blocking_wait_advances_time_with_file_workspace_borrowed() {
        let mut workspace = HWorkspace::new();
        let clock = VirtualClock::default();
        let mut file = workspace.storage();
        let (scratch, objects) = file.parts();
        objects[0] = 0xa5;
        clock.delay_us(0);
        assert_eq!(clock.now_us(), 0);
        clock.delay_us(99);
        assert_eq!(clock.now_us(), 100);
        clock.advance_to(80);
        assert_eq!(clock.now_us(), 100);
        scratch[0] = 7;
        clock.delay_us(10);
        assert_eq!(clock.now_us(), 110);
        let display = file.release().display();
        assert_eq!((display[0], display[2048]), (7, 0xa5));
    }
}
