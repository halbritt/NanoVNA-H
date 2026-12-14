//! Clocks, TIM2 application clock and NVIC priorities (plan M1, sections
//! 3.1 and 3.2 startup/clocks/time rows).
//!
//! Retained references, transliterated not re-derived:
//! - 8 MHz HSE x9 = 72 MHz, USB /1.5, APB1/APB2 36/72 MHz and
//!   `I2C1SW=SYSCLK`: `NANOVNA_STM32_F303/mcuconf.h` clock tree as
//!   summarised in plan section 1.2; `PRFTBE` from
//!   `NANOVNA_STM32_F303/board.c` `boardInit` (`FLASH->ACR =
//!   FLASH_ACR_PRFTBE | FLASH_ACR_LATENCY_0`). embassy-stm32 0.6.0
//!   `src/rcc/f013.rs` sets the wait states and picks USB `DIV1_5`
//!   itself at a 72 MHz PLL, but never sets `PRFTBE`, so
//!   [`after_init`] sets it and `I2C1SW` explicitly.
//! - RTC source resolution: `NANOVNA_STM32_F303/rtc_v2.c:80-121`
//!   (`rtc_start_source`, `resetBCDR`, `auto_backup_domain_init`) with
//!   `STM32_LSEDRV = (3 << 3)` from `NANOVNA_STM32_F303/mcuconf.h:84`.
//! - TIM2 at 100 kHz: the ChibiOS system timer the retained board
//!   reads through `vna_ticks` (`rust/backend/board_glue.c:33`);
//!   `wait_for_interrupt` replaces its virtual-timer version
//!   (`board_glue.c:419-440`) per plan section 3.2 time row.
use vna_hal as hal;

fn rd(address: usize) -> u32 {
    // Fixed STM32F303 peripheral registers, always mapped, word-aligned.
    unsafe { core::ptr::read_volatile(address as *const u32) }
}
fn wr(address: usize, value: u32) {
    unsafe { core::ptr::write_volatile(address as *mut u32, value) }
}

// RCC 0x4002_1000, PWR 0x4000_7000, FLASH 0x4002_2000 (RM0316 map).
const RCC_APB1ENR: usize = 0x4002_101C;
const RCC_BDCR: usize = 0x4002_1020;
const RCC_CSR: usize = 0x4002_1024;
const RCC_CFGR3: usize = 0x4002_1030;
const PWR_CR: usize = 0x4000_7000;
const FLASH_ACR: usize = 0x4002_2000;

const BDCR_LSEON: u32 = 1 << 0;
const BDCR_LSERDY: u32 = 1 << 1;
const BDCR_LSEBYP: u32 = 1 << 2;
const BDCR_RTCSEL_LSE: u32 = 0b01 << 8;
const BDCR_RTCSEL_LSI: u32 = 0b10 << 8;
const BDCR_RTCSEL_MASK: u32 = 0b11 << 8;
const BDCR_RTCEN: u32 = 1 << 15;
const BDCR_BDRST: u32 = 1 << 16;
/// `STM32_LSEDRV` (mcuconf.h:84): drive value 3 in BDCR bits 4:3.
const LSEDRV_RETAINED: u32 = 3 << 3;
const CSR_LSION: u32 = 1 << 0;
const CSR_LSIRDY: u32 = 1 << 1;

/// Transliteration of `rtc_start_source` (rtc_v2.c:83-96), run on the
/// reset HSI clock before `embassy_stm32::init`. The retained 200 ms
/// sleep becomes a bounded poll: at 8 MHz HSI the loop body is a few
/// cycles, so 300,000 polls always exceed the retained 200 ms attempt
/// and always terminate. On timeout LSI is started exactly as the
/// retained code does (its LSIRDY wait is unbounded there too).
fn start_rtc_source() {
    if rd(RCC_BDCR) & (BDCR_LSEON | BDCR_LSERDY) == (BDCR_LSEON | BDCR_LSERDY) {
        return; // LSE already running (rtc_v2.c:85; bypass is never set here).
    }
    wr(RCC_BDCR, rd(RCC_BDCR) | LSEDRV_RETAINED | BDCR_LSEON);
    for _ in 0..300_000 {
        if rd(RCC_BDCR) & BDCR_LSERDY != 0 {
            return;
        }
    }
    wr(RCC_CSR, rd(RCC_CSR) | CSR_LSION);
    while rd(RCC_CSR) & CSR_LSIRDY == 0 {}
}

fn ls_config(rtc_lse: bool, lse_on: bool, lse_drv_bits: u32) -> embassy_stm32::rcc::LsConfig {
    use embassy_stm32::rcc::{LsConfig, LseConfig, LseDrive, LseMode, RtcClockSource};
    use embassy_stm32::time::Hertz;
    let drive = match lse_drv_bits {
        0 => LseDrive::Low,
        1 => LseDrive::MediumLow,
        2 => LseDrive::MediumHigh,
        _ => LseDrive::High,
    };
    LsConfig {
        rtc: if rtc_lse {
            RtcClockSource::LSE
        } else {
            RtcClockSource::LSI
        },
        lsi: !rtc_lse,
        lse: lse_on.then_some(LseConfig {
            frequency: Hertz(32_768),
            mode: LseMode::Oscillator(drive),
        }),
    }
}

/// Resolve the RTC clock BEFORE `embassy_stm32::init` (plan M1). The
/// HAL's `LsConfig::init` (embassy-stm32 0.6.0 `src/rcc/bd.rs`) pulses
/// `BDRST` whenever BDCR does not already match the requested config
/// and then waits for LSERDY without a bound, so this function leaves
/// BDCR in its final state and returns the matching `LsConfig`; the
/// HAL then takes its early "BDCR ok" return and touches nothing.
///
/// Warm boot (RTCEN set, RTCSEL is LSE or LSI, that source ready):
/// preserve the running source and every retained BDCR bit; no LSE
/// re-attempt and no `BDRST`, so the calendar and `BKP0R..4R` survive.
/// Fresh domain: the retained sequence (rtc_v2.c:104-121) — bounded
/// LSE attempt, LSI on timeout, one `BDRST` only because the fresh
/// domain's RTCSEL/RTCEN do not yet match, source restarted after it.
pub fn resolve_rtc_clock() -> embassy_stm32::rcc::LsConfig {
    // PWR clock + backup-domain access (rtc_v2.c:109 `PWR->CR |= DBP`;
    // the retained HAL had already enabled the PWR clock itself).
    wr(RCC_APB1ENR, rd(RCC_APB1ENR) | (1 << 28));
    wr(PWR_CR, rd(PWR_CR) | (1 << 8));

    let bdcr = rd(RCC_BDCR);
    let sel = bdcr & BDCR_RTCSEL_MASK;
    let warm = bdcr & BDCR_RTCEN != 0
        && ((sel == BDCR_RTCSEL_LSE && bdcr & BDCR_LSERDY != 0)
            || (sel == BDCR_RTCSEL_LSI && rd(RCC_CSR) & CSR_LSIRDY != 0));
    if warm {
        return ls_config(
            sel == BDCR_RTCSEL_LSE,
            bdcr & BDCR_LSEON != 0 && bdcr & BDCR_LSEBYP == 0,
            (bdcr >> 3) & 3,
        );
    }

    start_rtc_source();
    let want = if rd(RCC_BDCR) & BDCR_LSERDY != 0 {
        BDCR_RTCSEL_LSE
    } else {
        BDCR_RTCSEL_LSI
    } | BDCR_RTCEN;
    if rd(RCC_BDCR) & (BDCR_RTCSEL_MASK | BDCR_RTCEN) != want {
        // resetBCDR (rtc_v2.c:98-102): fresh domain only (see above).
        wr(RCC_BDCR, BDCR_BDRST);
        wr(RCC_BDCR, 0);
        start_rtc_source();
        wr(RCC_BDCR, rd(RCC_BDCR) | want);
    }
    // Both fresh outcomes end with LSEON set at the retained drive
    // (rtc_start_source ran last), matching this config.
    ls_config(want & BDCR_RTCSEL_MASK == BDCR_RTCSEL_LSE, true, 3)
}

/// NVIC registers (Cortex-M4 PPB) and F303 interrupt numbers
/// (stm32-metapac 21 `stm32f303cc` interrupt enum).
const NVIC_ISER: usize = 0xE000_E100;
const NVIC_ICER: usize = 0xE000_E180;
const NVIC_ICPR: usize = 0xE000_E280;
const NVIC_IPR: usize = 0xE000_E400;
const IRQ_EXTI1: u8 = 7;
const IRQ_EXTI2_TSC: u8 = 8;
const IRQ_EXTI3: u8 = 9;
const IRQ_DMA1_CH2: u8 = 12;
const IRQ_DMA1_CH3: u8 = 13;
const IRQ_DMA1_CH4: u8 = 14;
const IRQ_ADC1_2: u8 = 18;
const IRQ_USB_LP: u8 = 20;
const IRQ_TIM2: u8 = 28;
const IRQ_TIM4: u8 = 30;
const IRQ_USART1: u8 = 37;
const IRQ_TIM7: u8 = 55;

fn set_priority(irq: u8, byte: u8) {
    // IPR is byte-addressable on Cortex-M4; on this 4-bit NVIC the
    // priority occupies the high nibble (plan section 3.1).
    unsafe { core::ptr::write_volatile((NVIC_IPR + irq as usize) as *mut u8, byte) }
}
fn irq_word(irq: u8) -> (usize, u32) {
    ((irq / 32) as usize * 4, 1 << (irq % 32))
}

/// TIM4 carries the stock Embassy time driver, whose IRQ the HAL
/// enables during `embassy_stm32::init`; its P2 byte must therefore be
/// in place before that call (plan M1). Called under the startup mask.
pub fn preset_tim4_priority() {
    set_priority(IRQ_TIM4, 0x20);
}

/// The section 3.1 priority table, applied under the startup mask
/// after HAL init. `embassy_stm32::dma::init` enables every DMA1
/// channel vector even for polled users, so CH2/CH3 (the polled SPI1
/// pair, L7) are masked and their pendings cleared here, before any
/// interrupt can run; CH4 keeps the `bdma_interrupt_priority` P3 byte
/// for the L6 audio handler. TIM2 is enabled here because this module
/// owns its handler; every other vector is enabled by its own lane.
fn apply_priorities() {
    for (irq, byte) in [
        (IRQ_TIM2, 0x20),
        (IRQ_TIM4, 0x20),
        (IRQ_USART1, 0x20),
        (IRQ_ADC1_2, 0x20),
        (IRQ_DMA1_CH4, 0x30),
        (IRQ_USB_LP, 0x30),
        (IRQ_TIM7, 0x40),
        (IRQ_EXTI1, 0x60),
        (IRQ_EXTI2_TSC, 0x60),
        (IRQ_EXTI3, 0x60),
    ] {
        set_priority(irq, byte);
    }
    for irq in [IRQ_DMA1_CH2, IRQ_DMA1_CH3] {
        let (off, bit) = irq_word(irq);
        wr(NVIC_ICER + off, bit);
        wr(NVIC_ICPR + off, bit);
    }
    let (off, bit) = irq_word(IRQ_TIM2);
    wr(NVIC_ICPR + off, bit);
    wr(NVIC_ISER + off, bit);
}

/// TIM2 registers (0x4000_0000). CCR2 is at +0x38; the +0x34 offset in
/// `docs/rust-port/EMBASSY-HARNESS.md` is CCR1 and is not used here.
const TIM2_CR1: usize = 0x4000_0000;
const TIM2_DIER: usize = 0x4000_000C;
const TIM2_SR: usize = 0x4000_0010;
const TIM2_CNT: usize = 0x4000_0024;
const TIM2_PSC: usize = 0x4000_0028;
const TIM2_EGR: usize = 0x4000_0014;
const TIM2_ARR: usize = 0x4000_002C;
const TIM2_CCR2: usize = 0x4000_0038;
const TIM_CC2: u32 = 1 << 2; // CC2IE in DIER, CC2IF in SR.

/// Board clock over the free-running TIM2 counter. `now()` is the raw
/// 32-bit `TIM2->CNT` at 100 kHz (10 us/tick, the `vna_hal::Ticks`
/// unit), exactly what the retained `vna_ticks` returned from the
/// ChibiOS TIM2 system timer.
pub struct BoardClock;

impl BoardClock {
    /// Start TIM2: timer clock is APB1 x2 = 72 MHz (APB1 prescaler /2),
    /// so PSC 719 gives 100 kHz; ARR runs the full 32 bits.
    fn start() {
        wr(RCC_APB1ENR, rd(RCC_APB1ENR) | 1); // TIM2EN
        wr(TIM2_PSC, 719);
        wr(TIM2_ARR, 0xFFFF_FFFF);
        // Latch PSC into the active prescaler (the `EGR = UG` in
        // ChibiOS hal_st_lld.c:285, and TIM3 above at adc.rs). PSC
        // is shadowed and otherwise loads only at the first CNT
        // overflow: with ARR at 2^32-1 that is ~60 s of CNT running
        // at the undivided 72 MHz, so every TIM2 deadline and
        // delay fires 720x early in that window (the warm-boot I2C
        // wedge: the 20 ms phase deadline was really 28 us).
        wr(TIM2_EGR, 1); // UG
        wr(TIM2_DIER, 0);
        wr(TIM2_SR, 0);
        wr(TIM2_CR1, rd(TIM2_CR1) | 1); // CEN
    }
}

impl hal::Monotonic for BoardClock {
    fn now(&self) -> hal::Ticks {
        hal::Ticks(rd(TIM2_CNT))
    }
    fn delay(&self, duration: hal::Ticks) {
        // TIM2-deadline WFI loop with interrupts enabled, so the TIM7
        // executor keeps draining USB/USART (plan section 3.1). Any
        // interrupt wakes the WFI; the deadline is re-tested each pass.
        let deadline = self.now().wrapping_add(duration);
        while !self.now().reached(deadline) {
            cortex_m::asm::wfi();
        }
    }
}

/// The board crate's single TIM2 handler (plan section 3.2 time row):
/// it only clears CC2IF and disarms CC2IE. No other TIM2 source is
/// ever enabled.
#[allow(unused_imports)]
use stm32_metapac::interrupt;

#[cortex_m_rt::interrupt]
fn TIM2() {
    wr(TIM2_SR, rd(TIM2_SR) & !TIM_CC2);
    wr(TIM2_DIER, rd(TIM2_DIER) & !TIM_CC2);
}

/// Sleep until the next interrupt or at most 1 ms: arm CCR2 = CNT+100
/// (100 ticks at 100 kHz), clear CC2IF and set CC2IE, all inside one
/// PRIMASK section, then DSB + WFI. A pending enabled IRQ wakes WFI
/// while PRIMASK defers its handler until the unmask, matching the
/// retained `vna_wait_for_interrupt` F303 path (board_glue.c:425-436).
/// The caller re-tests its condition after every return.
pub fn wait_for_interrupt() {
    cortex_m::interrupt::disable();
    // Diagnostic image only: stamp the masked setup span (the
    // WFI sleep is excluded on purpose; see diag.rs docs).
    #[cfg(feature = "diagnostic")]
    let diag_mask_start = crate::diag::cyccnt();
    wr(TIM2_SR, rd(TIM2_SR) & !TIM_CC2);
    wr(TIM2_CCR2, rd(TIM2_CNT).wrapping_add(100));
    wr(TIM2_DIER, rd(TIM2_DIER) | TIM_CC2);
    cortex_m::asm::dsb();
    #[cfg(feature = "diagnostic")]
    crate::diag::note_mask_since(diag_mask_start);
    cortex_m::asm::wfi();
    // Only called from Thread mode with interrupts enabled (the
    // SystemControl contract), so unmasking restores the entry state.
    unsafe { cortex_m::interrupt::enable() }
    cortex_m::asm::isb();
}

/// The Embassy HAL config for this board: 8 MHz HSE x9 = 72 MHz SYSCLK
/// (USB prescaler /1.5 is selected by the HAL itself at 72 MHz,
/// `f013.rs` `Usbpre::DIV1_5`), APB1 /2 = 36 MHz, APB2 /1 = 72 MHz,
/// the pre-resolved RTC `LsConfig`, and `bdma_interrupt_priority` P3
/// set before HAL init (plan section 3.1; on stm32f303cc metapac maps
/// DMA1/DMA2 to `bdma`, so this is the field that exists).
pub fn embassy_config(ls: embassy_stm32::rcc::LsConfig) -> embassy_stm32::Config {
    use embassy_stm32::rcc::{
        AHBPrescaler, APBPrescaler, Hse, HseMode, Pll, PllMul, PllPreDiv, PllSource, Sysclk,
    };
    use embassy_stm32::time::Hertz;
    let mut config = embassy_stm32::Config::default();
    config.rcc.hse = Some(Hse {
        freq: Hertz(8_000_000),
        mode: HseMode::Oscillator,
    });
    config.rcc.pll = Some(Pll {
        src: PllSource::HSE,
        prediv: PllPreDiv::DIV1,
        mul: PllMul::MUL9,
    });
    config.rcc.sys = Sysclk::PLL1_P;
    config.rcc.ahb_pre = AHBPrescaler::DIV1;
    config.rcc.apb1_pre = APBPrescaler::DIV2;
    config.rcc.apb2_pre = APBPrescaler::DIV1;
    config.rcc.ls = ls;
    config.bdma_interrupt_priority = embassy_stm32::interrupt::Priority::P3;
    config
}

/// Board fix-ups the HAL does not do, run under the startup mask right
/// after `embassy_stm32::init`: flash prefetch (`board.c` PRFTBE; the
/// HAL set only the wait states), `I2C1SW=SYSCLK` (plan section 3.2
/// clocks row), TIM2 start, and the section 3.1 priorities with the
/// DMA CH2/CH3 masking sequence.
pub fn after_init() {
    wr(FLASH_ACR, rd(FLASH_ACR) | (1 << 4)); // PRFTBE
    wr(RCC_CFGR3, rd(RCC_CFGR3) | (1 << 4)); // I2C1SW = SYSCLK
    BoardClock::start();
    apply_priorities();
    crate::rtc::init_calendar();
}

/// Named stop point for the Unicorn boot harness: reached once, in
/// `main`, after the platform above is fully set up and before any
/// later lane (USB, ADC) starts. `inline(never)` plus the fence keep
/// the symbol in the release link for the harness to stop on.
#[unsafe(no_mangle)]
#[inline(never)]
pub extern "C" fn vna_embassy_platform_ready() {
    core::sync::atomic::compiler_fence(core::sync::atomic::Ordering::SeqCst);
}
