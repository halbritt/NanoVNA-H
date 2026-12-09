use super::VirtualClock;
use vna_hal::{Monotonic, SystemControl, Ticks};

/// A modeled interrupt line, such as an audio DMA half, kernel timer or input.
pub trait InterruptSource {
    /// Absolute time of the next pending interrupt in virtual microseconds.
    fn next_us(&self) -> Option<u64>;
    /// Run the handler and consume or reschedule this interrupt.
    fn dispatch(&mut self, now: Ticks);
}

/// A divergent system operation terminates the host run with this payload.
#[derive(Debug, PartialEq, Eq)]
pub enum SimExit {
    Reset,
    Dfu,
}

pub struct SimSystem<'a> {
    pub clock: &'a VirtualClock,
    pub sources: &'a mut [&'a mut dyn InterruptSource],
    pub uid: [u32; 3],
}

impl SimSystem<'_> {
    fn next(&self) -> Option<(u64, usize)> {
        self.sources
            .iter()
            .enumerate()
            .filter_map(|(index, source)| Some((source.next_us()?, index)))
            .min()
    }

    fn dispatch(&mut self, at_us: u64, index: usize) {
        self.clock.advance_to(at_us);
        self.sources[index].dispatch(self.clock.now());
    }
}

impl SystemControl for SimSystem<'_> {
    fn unique_id(&self) -> [u32; 3] {
        self.uid
    }
    fn reset(&mut self) -> ! {
        std::panic::panic_any(SimExit::Reset)
    }
    fn enter_dfu(&mut self) -> ! {
        std::panic::panic_any(SimExit::Dfu)
    }
    fn idle(&mut self) {
        let end_ns = self.clock.nanoseconds.get().saturating_add(1_000_000);
        while let Some((us, index)) = self.next() {
            if us > end_ns / 1_000 {
                break;
            }
            self.dispatch(us, index);
        }
        self.clock.elapse_until(end_ns);
    }
    fn wait_for_interrupt(&mut self) {
        let deadline = self.clock.nanoseconds.get().saturating_add(1_000_000);
        if let Some((us, index)) = self.next().filter(|(us, _)| *us <= deadline / 1_000) {
            self.dispatch(us, index);
        } else {
            self.clock.elapse_until(deadline);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::RefCell;

    struct Line<'a> {
        name: &'static str,
        at: Option<u64>,
        log: &'a RefCell<Vec<(&'static str, Ticks)>>,
    }
    impl InterruptSource for Line<'_> {
        fn next_us(&self) -> Option<u64> {
            self.at
        }
        fn dispatch(&mut self, now: Ticks) {
            self.at = None;
            self.log.borrow_mut().push((self.name, now));
        }
    }

    #[test]
    fn audio_wait_dispatches_only_the_earliest_source_and_idle_stays_bounded() {
        let clock = VirtualClock::default();
        let log = RefCell::new(Vec::new());
        let line = |name, us| Line {
            name,
            at: Some(us),
            log: &log,
        };
        let mut audio = line("audio", 250);
        let mut tick = line("timer", 1_000);
        let mut input = line("input", 140);
        let mut sources: [&mut dyn InterruptSource; 3] = [&mut tick, &mut audio, &mut input];
        let mut system = SimSystem {
            clock: &clock,
            sources: &mut sources,
            uid: [0; 3],
        };
        system.wait_for_interrupt();
        assert_eq!(&*log.borrow(), &[("input", Ticks(14))]);
        system.wait_for_interrupt();
        assert_eq!(clock.now(), Ticks(25));
        system.idle();
        assert_eq!(
            &*log.borrow(),
            &[
                ("input", Ticks(14)),
                ("audio", Ticks(25)),
                ("timer", Ticks(100))
            ]
        );
        assert_eq!(clock.now(), Ticks(125));
        system.wait_for_interrupt();
        assert_eq!(clock.now(), Ticks(225));
        let mut later = line("late", 3_750);
        let mut sources: [&mut dyn InterruptSource; 1] = [&mut later];
        let mut system = SimSystem {
            clock: &clock,
            sources: &mut sources,
            uid: [0; 3],
        };
        system.wait_for_interrupt();
        assert_eq!(clock.now(), Ticks(325));
        assert_eq!(log.borrow().len(), 3);
        system.wait_for_interrupt();
        assert_eq!(log.borrow().last(), Some(&("late", Ticks(375))));
    }
}
