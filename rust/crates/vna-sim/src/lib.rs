//! Deterministic host instrument simulator.

#![forbid(unsafe_code)]

use core::task::{Poll, Waker};
use vna_core::runtime::{Scheduler, Timebase};

/// Advance the virtual clock, then poll the same two tasks in the board's order.
/// The caller supplies each pass explicitly, so a wake never needs to unpark a host thread.
pub fn step(tasks: &mut Scheduler<'_>, clock: &Timebase, elapsed_us: u64) -> Poll<()> {
    clock.advance(elapsed_us);
    tasks.step(Waker::noop())
}

#[cfg(test)]
mod tests {
    use super::*;
    use core::cell::Cell;
    use core::pin::pin;
    use vna_core::runtime::IrqSignal;
    use vna_hal::Monotonic;
    use vna_hal::workspace::HWorkspace;

    #[test]
    fn file_workspace_survives_irq_and_a_modal_wait() {
        let mut workspace = HWorkspace::new();
        let clock = Timebase::new();
        let irq = IrqSignal::new();
        let observed = Cell::new(None);
        {
            let mut first = pin!(async {
                let mut lease = workspace.storage();
                let (scratch, objects) = lease.parts();
                objects[0] = 0xa5;
                scratch[0] = irq.wait().await;
                clock.delay_us(100).await;
                observed.set(Some((clock.now_us(), scratch[0], objects[0])));
            });
            let mut second = pin!(async {
                irq.signal(7);
            });
            let mut tasks = Scheduler::new(first.as_mut(), second.as_mut());
            assert!(step(&mut tasks, &clock, 0).is_pending());
            assert!(step(&mut tasks, &clock, 0).is_pending());
            assert!(step(&mut tasks, &clock, 90).is_pending());
            assert_eq!(observed.get(), None);
            assert!(step(&mut tasks, &clock, 10).is_ready());
            assert!(step(&mut tasks, &clock, 10).is_ready());
        }
        assert_eq!(observed.get(), Some((100, 7, 0xa5)));
        assert_eq!(workspace.display()[2048], 0xa5);
    }
}
