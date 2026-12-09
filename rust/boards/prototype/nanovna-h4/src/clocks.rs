//! RCC settings from this board's mcuconf.h and the baseline stm32_clock_init.
use stm32_metapac::{FLASH, RCC, flash, rcc::vals};

pub fn configure() {
    RCC.cr().modify(|r| r.set_hsion(true));
    while !RCC.cr().read().hsirdy() {}
    RCC.cfgr().modify(|r| r.set_sw(vals::Sw::HSI));
    while RCC.cfgr().read().sws() != vals::Sw::HSI {}
    RCC.cr().modify(|r| r.set_pllon(false));
    while RCC.cr().read().pllrdy() {}
    RCC.cr().modify(|r| r.set_hseon(true));
    while !RCC.cr().read().hserdy() {}
    // 8 MHz HSE * 9, APB1 /2, APB2 /1, USB PLL/1.5, PLL/2 on MCO.
    RCC.cfgr().write(|r| {
        r.set_pllsrc(vals::Pllsrc::HSE_DIV_PREDIV);
        r.set_pllmul(vals::Pllmul::MUL9);
        r.set_ppre1(vals::Ppre::DIV2);
        r.set_mcosel(vals::Mcosel::PLL_DIV_2);
    });
    // ADC12 from PLL/2, ADC34 from PLL/1, and PREDIV /1.
    RCC.cfgr2().write(|r| r.0 = (16 << 9) | (17 << 4));
    RCC.cfgr3().write(|r| r.0 = (1 << 5) | (1 << 4)); // I2C2/I2C1 from SYSCLK
    RCC.cr().modify(|r| r.set_pllon(true));
    while !RCC.cr().read().pllrdy() {}
    FLASH.acr().write(|r| {
        r.set_prftbe(true);
        r.set_latency(flash::vals::Latency::WS2);
    });
    RCC.cfgr().modify(|r| r.set_sw(vals::Sw::PLL1_P));
    while RCC.cfgr().read().sws() != vals::Sw::PLL1_P {}
}
