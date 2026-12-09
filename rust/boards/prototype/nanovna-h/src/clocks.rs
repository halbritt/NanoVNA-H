//! RCC settings from this board's mcuconf.h and the baseline stm32_clock_init.
use stm32_metapac::{FLASH, RCC, flash, rcc::vals};

pub fn configure() {
    RCC.cr().modify(|r| r.set_hsion(true));
    while !RCC.cr().read().hsirdy() {}
    RCC.cfgr().modify(|r| r.set_sw(vals::Sw::HSI));
    while RCC.cfgr().read().sws() != vals::Sw::HSI {}
    RCC.cr().modify(|r| r.set_pllon(false));
    while RCC.cr().read().pllrdy() {}
    RCC.cr2().modify(|r| r.set_hsi48on(true));
    while !RCC.cr2().read().hsi48rdy() {}
    // HSI/2 * 12, undivided APB, PLL/2 on MCO, USB from HSI48.
    RCC.cfgr().write(|r| {
        r.set_pllsrc(vals::Pllsrc::HSI_DIV2);
        r.set_pllmul(vals::Pllmul::MUL12);
        r.set_mcosel(vals::Mcosel::PLL);
    });
    RCC.cfgr2().write(|_| {});
    RCC.cfgr3().write(|r| r.0 = 1 << 4); // I2C1 from SYSCLK
    RCC.cr().modify(|r| r.set_pllon(true));
    while !RCC.cr().read().pllrdy() {}
    FLASH.acr().write(|r| {
        r.set_prftbe(true);
        r.set_latency(flash::vals::Latency::WS1);
    });
    RCC.cfgr().modify(|r| r.set_sw(vals::Sw::PLL1_P));
    while RCC.cfgr().read().sws() != vals::Sw::PLL1_P {}
    RCC.apb2enr().modify(|r| r.set_syscfgen(true));
}
