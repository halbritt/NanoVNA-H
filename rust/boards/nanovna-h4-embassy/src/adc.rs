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
fn init_driver(adc: usize) {
    wr(adc + CR, 0);
    wr(adc + CR, CR_ADVREGEN_0);
    wr(adc + CR, rd(adc + CR) | CR_ADCAL);
    while rd(adc + CR) & CR_ADCAL != 0 {}
    wr(adc + CR, rd(adc + CR) | CR_ADEN);
    while rd(adc + ISR) & ISR_ADRDY == 0 {}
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
            while rd(adc + ISR) & ISR_EOC == 0 && rd(adc + CR) & CR_ADSTART != 0 {}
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

/// `adc_stop_analog_watchdog` (adc_v3.c:222-230).
fn stop_watchdog() {
    if rd(ADC2 + CR) & CR_ADSTART != 0 {
        wr(ADC2 + CR, rd(ADC2 + CR) | CR_ADSTP);
        while rd(ADC2 + CR) & CR_ADSTP != 0 {}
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
    pub fn new() -> Self {
        wr(RCC_AHBENR, rd(RCC_AHBENR) | (1 << 28)); // ADC12EN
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
