//! Cooperative instrument tasks on one stack. Each step polls both live tasks once.
use core::cell::RefCell;
use core::future::{Future, poll_fn};
use core::pin::Pin;
use core::task::{Context, Poll, Waker};
use critical_section::Mutex;
use embassy_sync::blocking_mutex::raw::CriticalSectionRawMutex;
use embassy_sync::waitqueue::MultiWakerRegistration;
use vna_hal::Monotonic;

/// Latest-value mailbox for one consumer. Include a sequence in loss-sensitive
/// messages; the IRQ reduces audio blocks before notifying a task.
pub type IrqSignal<T> = embassy_sync::signal::Signal<CriticalSectionRawMutex, T>;

type Task<'a> = Pin<&'a mut dyn Future<Output = ()>>;

pub struct Scheduler<'a> {
    tasks: [Option<Task<'a>>; 2],
}

impl<'a> Scheduler<'a> {
    pub fn new(sweep_ui: Task<'a>, console: Task<'a>) -> Self {
        Self {
            tasks: [Some(sweep_ui), Some(console)],
        }
    }

    /// The aggregate waker schedules another pass. Never poll a finished future again.
    pub fn step(&mut self, waker: &Waker) -> Poll<()> {
        let mut cx = Context::from_waker(waker);
        for task in &mut self.tasks {
            if let Some(future) = task
                && future.as_mut().poll(&mut cx).is_ready()
            {
                *task = None;
            }
        }
        if self.tasks.iter().all(Option::is_none) {
            Poll::Ready(())
        } else {
            Poll::Pending
        }
    }
}

pub struct Timebase {
    inner: Mutex<RefCell<ClockState>>,
}

struct ClockState {
    us: u64,
    earliest: u64,
    waiters: MultiWakerRegistration<2>,
}

impl Timebase {
    pub const fn new() -> Self {
        Self {
            inner: Mutex::new(RefCell::new(ClockState {
                us: 0,
                earliest: u64::MAX,
                waiters: MultiWakerRegistration::new(),
            })),
        }
    }

    /// The timer interrupt advances in microseconds on hardware. The simulator supplies virtual elapsed time.
    pub fn advance(&self, elapsed_us: u64) {
        let waiters = critical_section::with(|cs| {
            let mut inner = self.inner.borrow_ref_mut(cs);
            inner.us = inner.us.saturating_add(elapsed_us);
            if inner.us < inner.earliest {
                return None;
            }
            inner.earliest = u64::MAX;
            Some(core::mem::replace(
                &mut inner.waiters,
                MultiWakerRegistration::new(),
            ))
        });
        if let Some(mut waiters) = waiters {
            waiters.wake();
        }
    }
    /// Next outstanding absolute deadline for a hardware compare register.
    pub fn next_deadline_us(&self) -> u64 {
        critical_section::with(|cs| self.inner.borrow_ref(cs).earliest)
    }

    pub fn poll_until(&self, deadline_us: u64, cx: &mut Context<'_>) -> Poll<()> {
        critical_section::with(|cs| {
            let mut inner = self.inner.borrow_ref_mut(cs);
            if inner.us >= deadline_us {
                return Poll::Ready(());
            }
            inner.earliest = inner.earliest.min(deadline_us);
            inner.waiters.register(cx.waker());
            Poll::Pending
        })
    }
}

impl Default for Timebase {
    fn default() -> Self {
        Self::new()
    }
}

impl Monotonic for Timebase {
    fn now_us(&self) -> u64 {
        critical_section::with(|cs| self.inner.borrow_ref(cs).us)
    }

    async fn wait_until(&self, deadline_us: u64) {
        poll_fn(|cx| self.poll_until(deadline_us, cx)).await
    }
}

/// Board bring-up uses these two futures until sweep/UI and console take their slots.
pub async fn boot_pulses(clock: &impl Monotonic, pulse: &IrqSignal<u32>) {
    let mut sequence = 0_u32;
    loop {
        clock.delay_us(1000).await;
        sequence = sequence.wrapping_add(1);
        pulse.signal(sequence);
    }
}

pub async fn observe_pulses(pulse: &IrqSignal<u32>, mut observe: impl FnMut(u32)) {
    loop {
        observe(pulse.wait().await);
    }
}
