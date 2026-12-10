//! PAC EXTI lever/push inputs (plan M4, section 3.2 DAC/GPIO/EXTI
//! row): PA1/PA2/PA3 rising edges at priority P6 into a 4-entry
//! timestamped ring. No async `ExtiInput` wakers: the synchronous
//! foreground polls the ring (plan section 3.2).
//!
//! Transliterated from `NANOVNA_STM32_F303/exti_v1.c`
//! (`ext_channel_enable`, the EXTI1/2/3 handlers at priority 6, and
//! `board_glue.c:95-97` enabling channels 1-3 on GPIOA rising edge)
//! and the retained queue in `rust/boards/retained/peripherals.rs`
//! (`post`, `Inputs::poll` with overflow reported once, ahead of
//! queued edges). The ADC touch watchdog posts into the same ring
//! through [`post`], as retained `handle_touch_interrupt` does.
use core::cell::UnsafeCell;
use critical_section::Mutex;
use vna_hal as hal;
use hal::{Edge, EdgeEvent, GpioPin as _, Monotonic as _};

fn rd(address: usize) -> u32 {
    unsafe { core::ptr::read_volatile(address as *const u32) }
}
fn wr(address: usize, value: u32) {
    unsafe { core::ptr::write_volatile(address as *mut u32, value) }
}

// EXTI 0x4001_0400, SYSCFG EXTICR1 0x4001_0008, RCC/NVIC (RM0316).
const EXTI_IMR: usize = 0x4001_0400;
const EXTI_EMR: usize = 0x4001_0404;
const EXTI_RTSR: usize = 0x4001_0408;
const EXTI_FTSR: usize = 0x4001_040C;
const EXTI_PR: usize = 0x4001_0414;
const SYSCFG_EXTICR1: usize = 0x4001_0008;
const RCC_APB2ENR: usize = 0x4002_1018;
const NVIC_ISER0: usize = 0xE000_E100;
const IRQ_EXTI1: u32 = 7;
const IRQ_EXTI2_TSC: u32 = 8;
const IRQ_EXTI3: u32 = 9;

#[derive(Clone, Copy, Eq, PartialEq)]
pub enum Input {
    Lever1,
    Push,
    Lever2,
    Touch,
}

type Event = (Input, Edge, hal::Ticks);
struct Queue {
    events: [Option<Event>; 4],
    head: usize,
    len: usize,
    lost: bool,
}
/// The queue is only touched inside critical sections (the EXTI
/// and ADC handlers post, the foreground polls), so the token is
/// the whole borrow proof and no RefCell check is needed. The
/// retained queue makes the same accesses under its Mutex.
static EDGES: Mutex<UnsafeCell<Queue>> = Mutex::new(UnsafeCell::new(Queue {
    events: [None; 4],
    head: 0,
    len: 0,
    lost: false,
}));

fn with_queue<R>(f: impl FnOnce(&mut Queue) -> R) -> R {
    critical_section::with(|cs| {
        // The critical-section token excludes every other access.
        f(unsafe { &mut *EDGES.borrow(cs).get() })
    })
}

/// Latch one rising edge at the current TIM2 tick. Called only from
/// the EXTI and ADC1_2 handlers. A full ring drops the new edge and
/// records overflow, as the retained `post` does.
pub(crate) fn post(input: Input) {
    let event = (input, Edge::Rising, crate::clock::BoardClock.now());
    with_queue(|q| {
        if q.len == q.events.len() {
            q.lost = true;
            return;
        }
        let tail = (q.head + q.len) % q.events.len();
        q.events[tail] = Some(event);
        q.len += 1;
    });
}

/// `ext_channel_enable` (exti_v1.c) for one GPIOA channel: route
/// port A (EXTICR field 0), rising edge only, interrupt unmasked,
/// event masked.
fn enable_channel(channel: u8) {
    let reg = SYSCFG_EXTICR1 + 4 * (channel >> 2) as usize;
    let shift = (channel & 3) * 4;
    wr(reg, rd(reg) & !(0xFu32 << shift));
    let mask = 1u32 << channel;
    wr(EXTI_RTSR, rd(EXTI_RTSR) | mask);
    wr(EXTI_FTSR, rd(EXTI_FTSR) & !mask);
    wr(EXTI_IMR, rd(EXTI_IMR) | mask);
    wr(EXTI_EMR, rd(EXTI_EMR) & !mask);
}

pub struct Inputs;

impl Inputs {
    /// Board setup: PA1/PA2/PA3 as pull-down inputs (board.h
    /// VAL_GPIOA_MODER/PUPDR), EXTI channels 1-3 rising on GPIOA,
    /// then the three NVIC vectors enabled. Their P6 priority
    /// bytes were set under the startup mask in clock.rs.
    pub fn new() -> Self {
        wr(RCC_APB2ENR, rd(RCC_APB2ENR) | (1 << 0)); // SYSCFGEN
        for &pin in [1u8, 2, 3].iter() {
            crate::gpio::Pin(pin).configure(hal::PinMode::InputPullDown);
            enable_channel(pin);
        }
        wr(EXTI_PR, 0b1110);
        wr(
            NVIC_ISER0,
            (1 << IRQ_EXTI1) | (1 << IRQ_EXTI2_TSC) | (1 << IRQ_EXTI3),
        );
        Self
    }
}

impl Default for Inputs {
    fn default() -> Self {
        Self::new()
    }
}

impl hal::InputEdges for Inputs {
    type Input = Input;
    fn pending(&self) -> bool {
        with_queue(|q| q.lost || q.len != 0)
    }
    fn poll(&mut self) -> Option<EdgeEvent<Input>> {
        with_queue(|q| {
            if core::mem::take(&mut q.lost) {
                return Some(EdgeEvent::Overflow);
            }
            if q.len == 0 {
                return None;
            }
            let head = q.head;
            let event = q.events[head].take();
            q.head = (head + 1) % q.events.len();
            q.len -= 1;
            event.map(|(input, edge, at)| EdgeEvent::Edge { input, edge, at })
        })
    }
}

// The retained handlers (exti_v1.c Vector5C/60/64) each clear only
// their own pending bit and post the channel; channel numbers map
// 1/2/3 to Lever1/Push/Lever2 as in retained
// `handle_button_interrupt` (rust/boards/retained.rs:171). The
// size-probe input check drives this same function with seeded
// pending bits, as the retained check calls its C callback.
pub(crate) fn serve(channel: u8) {
    let input = match channel {
        1 => Input::Lever1,
        2 => Input::Push,
        3 => Input::Lever2,
        _ => return,
    };
    let mask = 1u32 << channel;
    let pr = rd(EXTI_PR) & mask;
    wr(EXTI_PR, pr);
    if pr != 0 {
        post(input);
    }
}

#[allow(unused_imports)]
use stm32_metapac::interrupt;

#[cortex_m_rt::interrupt]
fn EXTI1() {
    serve(1);
}

#[cortex_m_rt::interrupt]
fn EXTI2_TSC() {
    serve(2);
}

#[cortex_m_rt::interrupt]
fn EXTI3() {
    serve(3);
}
