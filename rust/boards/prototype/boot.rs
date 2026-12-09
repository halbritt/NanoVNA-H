//! Common Cortex-M boot loop. Both parts have a 32-bit TIM2 on APB1.
use core::cell::Cell;
use core::future::poll_fn;
use core::pin::pin;
use core::sync::atomic::{AtomicU32, Ordering};
use core::task::{RawWaker, RawWakerVTable, Waker};
use cortex_m::{asm, peripheral::NVIC};
use critical_section::Mutex;
use stm32_metapac::{Interrupt, RCC, TIM2 as TIMER, interrupt};
use vna_core::runtime::{IrqSignal, Scheduler, Timebase, boot_pulses, observe_pulses};
use vna_hal::Monotonic;

static CLOCK: Timebase = Timebase::new();
static LAST_COUNT: Mutex<Cell<u32>> = Mutex::new(Cell::new(0));
/// Debugger-visible progress through both scheduler slots.
#[unsafe(no_mangle)]
pub static BOOT_HEARTBEAT: AtomicU32 = AtomicU32::new(0);

pub struct BoardClock;

fn sample() -> u32 {
    critical_section::with(|cs| {
        let count = TIMER.cnt().read();
        let delta = count.wrapping_sub(LAST_COUNT.borrow(cs).replace(count));
        CLOCK.advance(u64::from(delta));
        count
    })
}

/// Sample at least every 2^30 us so the wrapping 32-bit counter is unambiguous.
fn arm_compare() {
    critical_section::with(|_| {
        let count = sample();
        let delay = CLOCK
            .next_deadline_us()
            .saturating_sub(CLOCK.now_us())
            .clamp(1, 1 << 30) as u32;
        TIMER.ccr(0).write_value(count.wrapping_add(delay));
        // A short deadline may pass between sampling CNT and installing CCR1.
        if TIMER.cnt().read().wrapping_sub(count) >= delay {
            TIMER.egr().write(|r| r.set_ccg(0, true));
        }
    });
}

impl Monotonic for BoardClock {
    fn now_us(&self) -> u64 {
        sample();
        CLOCK.now_us()
    }
    async fn wait_until(&self, deadline_us: u64) {
        poll_fn(|cx| {
            sample();
            let ready = CLOCK.poll_until(deadline_us, cx);
            if ready.is_pending() {
                arm_compare();
            }
            ready
        })
        .await;
    }
}

#[interrupt]
fn TIM2() {
    TIMER.sr().write(|_| {});
    arm_compare();
}

pub fn start_time(timer_hz: u32) {
    // TIM2 runs at PCLK1 on H and 2*PCLK1 on H4.
    RCC.apb1enr().modify(|r| r.set_tim2en(true));
    let _ = RCC.apb1enr().read();
    TIMER.psc().write_value((timer_hz / 1_000_000 - 1) as u16);
    TIMER.arr().write_value(u32::MAX);
    TIMER.egr().write(|r| r.set_ug(true));
    TIMER.sr().write(|_| {});
    TIMER.dier().write(|r| r.set_ccie(0, true));
    TIMER.cr1().modify(|r| r.set_cen(true));
    arm_compare();
    // SAFETY: startup alone configures NVIC. The timer is initialized, its vector
    // exists and priority 0 remains available for the audio DMA callback.
    unsafe {
        cortex_m::Peripherals::steal()
            .NVIC
            .set_priority(Interrupt::TIM2, 0xc0);
        NVIC::unmask(Interrupt::TIM2);
    }
}

fn board_waker() -> Waker {
    fn raw() -> RawWaker {
        RawWaker::new(core::ptr::null(), &VTABLE)
    }
    static VTABLE: RawWakerVTable =
        RawWakerVTable::new(|_| raw(), |_| asm::sev(), |_| asm::sev(), |_| {});
    // SAFETY: the vtable is static, ignores the data pointer, owns no allocation,
    // and SEV is safe in thread or interrupt context. A wake before WFE is latched.
    unsafe { Waker::from_raw(raw()) }
}

pub fn run(timer_hz: u32) -> ! {
    start_time(timer_hz);
    let pulse = IrqSignal::new();
    let mut sweep = pin!(boot_pulses(&BoardClock, &pulse));
    let mut console = pin!(observe_pulses(&pulse, |n| BOOT_HEARTBEAT.store(n, Ordering::Relaxed)));
    let mut tasks = Scheduler::new(sweep.as_mut(), console.as_mut());
    let waker = board_waker();
    loop {
        let _ = tasks.step(&waker);
        asm::wfe();
    }
}

#[panic_handler]
fn panic(_: &core::panic::PanicInfo) -> ! {
    cortex_m::interrupt::disable();
    loop {
        asm::wfi();
    }
}
