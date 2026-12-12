//! PAC ADC1 (VBAT) and ADC2 (touch + analog watchdog), TIM3 TRGO
//! (plan M4, section 3.2 ADC row). `embassy-stm32 0.6.0` has no
//! `watchdog_v1` support on F3 ADC, so this is a register
//! transliteration, as the plan specifies.
//!
//! Sources: `NANOVNA_STM32_F303/adc_v3.c` (`initADCDriver`,
//! `adc_init`, `adcStartMeasure` with 16x averaging,
//! `adc_vbat_read`, `adc_start/stop_analog_watchdog`,
//! `adc_interrupt`), `hardware.h:31-39` (touch channels 3/4, the
//! 5 s `VBAT_MEASURE_INTERVAL`), `nanovna.h` `TOUCH_THRESHOLD`
//! (2000), `hardware.c:108-124` (`initTimers`/`startTimer` for
//! TIM3), and the retained glue `vna_adc_sample` / `vna_watchdog` /
//! `vna_touch_mask` (`rust/backend/board_glue.c:57,290-297`).
//!
//! Deviation from the transliteration (M8 hardware boot hang,
//! `docs/rust-port/COMPAT.md`): every hardware poll is bounded by
//! the TIM2 [`BoardClock`](crate::clock::BoardClock), as in spi.rs,
//! and calibration runs on the asynchronous PLL kernel clock the C
//! boot leaves selected (see [`Analog::new`]). A timed-out poll
//! sets a sticky bit in [`vna_adc_timeout`] and boot proceeds
//! best-effort; no ADC poll can hang the foreground again.
use core::sync::atomic::{AtomicU32, Ordering};

use vna_hal as hal;
use hal::Monotonic as _;

fn rd(address: usize) -> u32 {
    unsafe { core::ptr::read_volatile(address as *const u32) }
}
fn wr(address: usize, value: u32) {
    unsafe { core::ptr::write_volatile(address as *mut u32, value) }
}

// ADC1 0x5000_0000, ADC2 0x5000_0100, common CCR 0x5000_0308,
// TIM3 0x4000_0400, RCC/NVIC (RM0316, stm32f303xc.h).
const ADC1: usize = 0x5000_0000;
const ADC2: usize = 0x5000_0100;
const ADC12_CCR: usize = 0x5000_0308;
const ISR: usize = 0x00;
const IER: usize = 0x04;
const CR: usize = 0x08;
const CFGR: usize = 0x0C;
const SMPR1: usize = 0x14;
const SMPR2: usize = 0x18;
const TR1: usize = 0x20;
const SQR1: usize = 0x30;
const DR: usize = 0x40;
const RCC_AHBENR: usize = 0x4002_1014;
const RCC_APB1ENR: usize = 0x4002_101C;
/// RCC CFGR2 (RM0316): ADC12PRES at bits 8:4, PREDIV at 3:0.
const RCC_CFGR2: usize = 0x4002_102C;
/// `STM32_ADC12PRES_DIV2` (ChibiOS STM32F3xx hal_lld.h:255):
/// field 17 = PLL/2 asynchronous kernel clock, 36 MHz at the
/// 72 MHz PLL. Selected by NANOVNA_STM32_F303/mcuconf.h:53.
const ADC12PRES_DIV2: u32 = 17 << 4;
const ADC12PRES_MASK: u32 = 0x1F << 4;
/// ADC12 CCR CKMODE at bits 17:16; 00 = asynchronous ADCCK
/// (adc_v3.c `ADC_CCR_CKMODE_ADCCK`), 01 = AHB/1.
const CCR_CKMODE_MASK: u32 = 3 << 16;
const NVIC_ISER0: usize = 0xE000_E100;
const IRQ_ADC1_2: u32 = 18;
const TIM3: usize = 0x4000_0400;

const ISR_ADRDY: u32 = 1 << 0;
const ISR_EOC: u32 = 1 << 2;
const ISR_AWD1: u32 = 1 << 7;
const IER_AWD1IE: u32 = 1 << 7;
const CR_ADEN: u32 = 1 << 0;
const CR_ADSTART: u32 = 1 << 2;
const CR_ADSTP: u32 = 1 << 4;
const CR_ADVREGEN_0: u32 = 1 << 28;
const CR_ADCAL: u32 = 1 << 31;
// Watchdog CFGR (adc_v3.c adc_start_analog_watchdog): EXTEN rising
// (01 at bits 11:10), EXTSEL field 4 = EXT4 TIM3_TRGO (bits 9:6),
// OVRMOD, AWD1EN. RES stays 12-bit (field 0).
const CFGR_WATCHDOG: u32 = (1 << 10) | (4 << 6) | (1 << 12) | (1 << 23);
const TOUCH_X: u32 = 3; // ADC2 CH3 = PA6 path (hardware.h)
const TOUCH_Y: u32 = 4; // ADC2 CH4
const TOUCH_THRESHOLD: u32 = 2000;
/// 5 s at the 100 kHz TIM2 tick (hardware.h S2ST(5)).
const VBAT_INTERVAL: u32 = 500_000;
/// Factory VREFINT calibration (adc_v3.c:173).
const VREFINT_CAL: usize = 0x1FFF_F7BA;

// Poll bounds in TIM2 ticks (100 kHz, 10 us per tick, clock.rs).
// The hardware operations are all single-digit microseconds:
// calibration takes order 100 ADCCLK cycles (RM0316 ADC
// calibration), about 3 us even on the 36 MHz asynchronous
// kernel clock; one conversion is 601.5 + 12.5 cycles, about
// 9 us at AHB/1 72 MHz, and ADSTP completes within the running
// conversion. The bounds below keep three orders of magnitude
// of margin while capping any one fault at 10-20 ms.
const ADCAL_TIMEOUT: u32 = 2000; // 20 ms
const ADRDY_TIMEOUT: u32 = 1000; // 10 ms
const ADSTP_TIMEOUT: u32 = 1000; // 10 ms
const EOC_TIMEOUT: u32 = 1000; // 10 ms per conversion wait

/// Sticky timeout bits for [`vna_adc_timeout`].
const TIMEOUT_ADCAL: u32 = 1 << 0;
const TIMEOUT_ADRDY: u32 = 1 << 1;
const TIMEOUT_ADSTP: u32 = 1 << 2;
const TIMEOUT_EOC: u32 = 1 << 3;

/// Sticky ADC poll timeout flags, harness-visible by name like
/// the probe.rs seam atomics. Bits are the `TIMEOUT_*` values
/// above; once set a bit stays set until reset, so a console or
/// harness read after boot can tell which poll gave up even
/// though boot proceeded.
#[unsafe(no_mangle)]
pub static vna_adc_timeout: AtomicU32 = AtomicU32::new(0);

/// The sticky [`vna_adc_timeout`] bits, for Rust callers.
pub fn timeout_flags() -> u32 {
    vna_adc_timeout.load(Ordering::Relaxed)
}

fn now() -> hal::Ticks {
    crate::clock::BoardClock.now()
}

fn timed_out(start: hal::Ticks, limit: u32, flag: u32) -> bool {
    if now().elapsed_since(start).0 >= limit {
        vna_adc_timeout.fetch_or(flag, Ordering::Relaxed);
        true
    } else {
        false
    }
}

/// Bounded single-register poll: true once `mask` at `address`
/// matches `want_set`, false (with the sticky flag set) after
/// `limit` TIM2 ticks. The condition is tested before the
/// deadline, so ready hardware returns at once.
fn poll(address: usize, mask: u32, want_set: bool, limit: u32, flag: u32) -> bool {
    let start = now();
    loop {
        if (rd(address) & mask != 0) == want_set {
            return true;
        }
        if timed_out(start, limit, flag) {
            return false;
        }
    }
}

fn sqr1(channels: &[u32]) -> u32 {
    // SQR1: L = count-1 at bits 3:0, SQ1 at 10:6, SQ2 at 16:12.
    let mut v = (channels.len() as u32 - 1) & 0xF;
    if !channels.is_empty() {
        v |= channels[0] << 6;
    }
    if channels.len() > 1 {
        v |= channels[1] << 12;
    }
    v
}

/// `initADCDriver` (adc_v3.c:107-118): regulator on, calibrate,
/// enable, and set the 601.5-cycle sample times for the touch
/// (AN3/AN4) and battery (AN16/17/18) channels on both ADCs.
/// The two C polls are bounded (module deviation note): on a
/// timeout the sticky flag is set and the rest of this ADC's
/// init is skipped, so a dead ADC costs battery/touch sensing
/// (later measures also time out and read as zero) but never
/// the boot.
fn init_driver(adc: usize) {
    wr(adc + CR, 0);
    wr(adc + CR, CR_ADVREGEN_0);
    wr(adc + CR, rd(adc + CR) | CR_ADCAL);
    if !poll(adc + CR, CR_ADCAL, false, ADCAL_TIMEOUT, TIMEOUT_ADCAL) {
        return;
    }
    wr(adc + CR, rd(adc + CR) | CR_ADEN);
    if !poll(adc + ISR, ISR_ADRDY, true, ADRDY_TIMEOUT, TIMEOUT_ADRDY) {
        return;
    }
    wr(adc + SMPR1, (7 << 9) | (7 << 12)); // AN3, AN4 at 601.5 cycles
    wr(adc + SMPR2, (7 << 18) | (7 << 21) | (7 << 24)); // AN16, AN17, AN18
}

/// `adcStartMeasure` (adc_v3.c:131-152): software-triggered
/// sequence, 16 conversions averaged per channel. Like the C, this
/// rewrites IER/TR1/CFGR, so a running touch watchdog must be
/// re-armed afterwards (the `AdcWatchdog` caller does that).
fn measure(adc: usize, sequence: u32, samples: &mut [u16]) {
    wr(adc + ISR, rd(adc + ISR));
    wr(adc + IER, 0);
    wr(adc + TR1, 0);
    wr(adc + SQR1, sequence);
    wr(adc + CFGR, 0); // 12-bit (ADC_CFGR1_RES_12BIT)
    let count = ((sequence & 0xF) + 1) as usize;
    for s in samples.iter_mut().take(count) {
        *s = 0;
    }
    for _ in 0..16 {
        wr(adc + CR, rd(adc + CR) | CR_ADSTART);
        for s in samples.iter_mut().take(count) {
            // The C EOC poll, bounded (module deviation note):
            // on expiry the whole measure aborts with zero
            // samples (an absent-battery / no-touch reading for
            // the callers) instead of retrying per conversion.
            let start = now();
            while rd(adc + ISR) & ISR_EOC == 0 && rd(adc + CR) & CR_ADSTART != 0 {
                if timed_out(start, EOC_TIMEOUT, TIMEOUT_EOC) {
                    for s in samples.iter_mut().take(count) {
                        *s = 0;
                    }
                    return;
                }
            }
            *s = s.wrapping_add(rd(adc + DR) as u16);
        }
    }
    for s in samples.iter_mut().take(count) {
        *s >>= 4;
    }
}

/// `vna_touch_mask` (board_glue.c:57-62): clear ADC2 AWD1IE. The
/// AWD handler does this before posting, so one touch reports once.
fn touch_mask() {
    wr(ADC2 + IER, rd(ADC2 + IER) & !IER_AWD1IE);
}

/// `adc_stop_analog_watchdog` (adc_v3.c:222-230). The ADSTP
/// poll is bounded (module deviation note); on a timeout the
/// caller proceeds anyway, rewriting the watchdog registers
/// exactly as on the healthy path.
fn stop_watchdog() {
    if rd(ADC2 + CR) & CR_ADSTART != 0 {
        wr(ADC2 + CR, rd(ADC2 + CR) | CR_ADSTP);
        let _ = poll(ADC2 + CR, CR_ADSTP, false, ADSTP_TIMEOUT, TIMEOUT_ADSTP);
    }
}

/// TIM3 setup half of `initTimers` (hardware.c:112-114): APB1 timer
/// clock is 72 MHz, so PSC 71999 gives the 1 kHz tick, and CR2
/// MMS=010 routes the update event to TRGO for the ADC watchdog.
fn init_tim3() {
    wr(RCC_APB1ENR, rd(RCC_APB1ENR) | (1 << 1)); // TIM3EN
    wr(TIM3 + 0x28, 72_000_000 / 1000 - 1); // PSC
    wr(TIM3 + 0x04, 0x20); // CR2 MMS = 010 (update TRGO)
}

/// `vna_start_touch_timer` (board_glue.c:98-100) over `startTimer`
/// (hardware.c:119-124): period 10 ticks at 1 kHz.
pub fn start_touch_timer() {
    wr(TIM3 + 0x2C, 10 - 1); // ARR
    wr(TIM3 + 0x14, 1); // EGR UG
    wr(TIM3 + 0x24, 0); // CNT
    wr(TIM3, (1 << 2) | 1); // CR1 URS | CEN
}

#[derive(Clone, Copy)]
pub enum AdcChannel {
    TouchX,
    TouchY,
}

pub struct Analog {
    vbat_raw: i16,
    vbat_at: Option<hal::Ticks>,
}

impl Analog {
    /// `adc_init` (adc_v3.c:120-126) plus the TIM3 setup above:
    /// ADC12 clock on, both drivers calibrated, ADC1_2 vector
    /// enabled (its P2 byte was set in clock.rs), and the common
    /// CCR set to AHB/1 with the VBAT and VREFINT paths enabled
    /// (STM32_ADC_ADC12_CLOCK_MODE = ADC_CCR_CKMODE_AHB_DIV1,
    /// NANOVNA_STM32_F303/mcuconf.h:124).
    ///
    /// Calibration clock, aligned with C: `adc_init` calibrates
    /// before it writes the CCR, so in C the calibration runs on
    /// the CCR reset value CKMODE=00 (asynchronous ADCCK), fed
    /// by the PLL kernel clock ChibiOS clock init selected in
    /// `RCC->CFGR2 = STM32_ADC34PRES | STM32_ADC12PRES |
    /// STM32_PREDIV` (STM32F3xx hal_lld.c:189) with
    /// STM32_ADC12PRES = DIV2 (mcuconf.h:53, hal_lld.h:255) =
    /// 36 MHz; `rccEnableADC12(FALSE)` itself only sets
    /// ADC12EN (stm32_rcc.h:175). The Embassy RCC init instead
    /// leaves CKMODE=SYNC_DIV1 and ADC12PRES=0 (embassy-stm32
    /// 0.6.0 `src/rcc/f013.rs:157` default `Hclk(Div1)`, applied
    /// at f013.rs:404-438; the CFGR2 prescaler is written only
    /// in its `Pll` arm), so the two writes below restore the C
    /// calibration clock before `init_driver`; the existing CCR
    /// write afterwards selects AHB/1 exactly as in C. Both
    /// ADCs are still disabled here, as RM0316 requires for a
    /// CKMODE change, and the CFGR2 write preserves PREDIV and
    /// ADC34PRES.
    pub fn new() -> Self {
        wr(RCC_AHBENR, rd(RCC_AHBENR) | (1 << 28)); // ADC12EN
        wr(RCC_CFGR2, (rd(RCC_CFGR2) & !ADC12PRES_MASK) | ADC12PRES_DIV2);
        wr(ADC12_CCR, rd(ADC12_CCR) & !CCR_CKMODE_MASK); // ADCCK async
        init_driver(ADC1);
        init_driver(ADC2);
        wr(NVIC_ISER0, 1 << IRQ_ADC1_2);
        wr(ADC12_CCR, (1 << 16) | (1 << 24) | (1 << 22));
        init_tim3();
        Self {
            vbat_raw: 0,
            vbat_at: None,
        }
    }

    /// The `config._vbat_offset` field through the board `config`
    /// symbol (T13_APP + CONFIG_OFFSET, field offset 24 checked in
    /// vna-core app/mod.rs), read as the signed offset the console
    /// stores there. The retained C driver reads the same field
    /// through the same symbol (adc_v3.c:205).
    fn vbat_offset() -> i16 {
        unsafe extern "C" {
            static config: u8;
        }
        let addr = (&raw const config) as usize + 24;
        unsafe { core::ptr::read_volatile(addr as *const u16) as i16 }
    }

    /// `adc_vbat_read` (adc_v3.c:162-207), retained `Adc::vbat`
    /// shape: `None` is the C `-1` result when the raw reading is
    /// under 100 mV (battery sense divider not fitted).
    #[inline(never)] // harness-callable, like retained adc_vbat_read
    fn read_vbat(&mut self) -> Option<i16> {
        let now = crate::clock::BoardClock.now();
        let cached = self
            .vbat_at
            .is_some_and(|at| now.elapsed_since(at).0 < VBAT_INTERVAL);
        if !cached {
            self.vbat_at = Some(now);
            let mut samples = [0u16; 2];
            measure(ADC1, sqr1(&[17, 18]), &mut samples);
            let (vbat, vrefint) = (samples[0] as u32, samples[1] as u32);
            let cal = unsafe { core::ptr::read_volatile(VREFINT_CAL as *const u16) } as u32;
            // ((3300*2*vbat)>>12) * VREFINT_CAL / vrefint. A zero
            // vrefint sample has no C behaviour to preserve (the C
            // divides by it), so it reads as an absent battery.
            self.vbat_raw = if vrefint == 0 {
                0
            } else {
                (((3300 * 2 * vbat) >> 12) * cal / vrefint) as i16
            };
        }
        if self.vbat_raw < 100 {
            None
        } else {
            Some(self.vbat_raw.wrapping_add(Self::vbat_offset()))
        }
    }
}

impl Default for Analog {
    fn default() -> Self {
        Self::new()
    }
}

impl hal::Adc for Analog {
    type Channel = AdcChannel;
    fn vbat(&mut self) -> Option<i16> {
        self.read_vbat()
    }
    fn sample(&mut self, channel: AdcChannel) -> u16 {
        // vna_adc_sample -> adc_single_read on ADC2 (adc_v3.c:154).
        let ch = match channel {
            AdcChannel::TouchX => TOUCH_X,
            AdcChannel::TouchY => TOUCH_Y,
        };
        let mut sample = [0u16; 1];
        measure(ADC2, sqr1(&[ch]), &mut sample);
        sample[0]
    }
}

impl hal::AdcWatchdog for Analog {
    fn set_touch_watchdog(&mut self, enabled: bool) {
        // vna_watchdog (board_glue.c:293-297).
        stop_watchdog();
        if enabled {
            // adc_start_analog_watchdog (adc_v3.c:209-220): ADC2
            // channel TOUCH_Y, threshold window 0..2000, TIM3_TRGO
            // (EXT4) rising-edge trigger, AWD1 IRQ on.
            wr(ADC2 + ISR, rd(ADC2 + ISR));
            wr(ADC2 + IER, IER_AWD1IE);
            wr(ADC2 + TR1, TOUCH_THRESHOLD << 16);
            wr(ADC2 + SQR1, sqr1(&[TOUCH_Y]));
            wr(ADC2 + CFGR, CFGR_WATCHDOG);
            wr(ADC2 + CR, rd(ADC2 + CR) | CR_ADSTART);
        } else {
            touch_mask();
        }
    }
}

/// `adc_interrupt` (adc_v3.c:232-244): acknowledge ADC2, and on an
/// AWD1 crossing mask the watchdog and post the touch edge (the
/// retained `handle_touch_interrupt`, retained.rs:182).
#[allow(unused_imports)]
use stm32_metapac::interrupt;

#[cortex_m_rt::interrupt]
fn ADC1_2() {
    let isr = rd(ADC2 + ISR);
    wr(ADC2 + ISR, isr);
    if isr & ISR_AWD1 != 0 {
        touch_mask();
        crate::exti::post(crate::exti::Input::Touch);
    }
}
