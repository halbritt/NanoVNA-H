//! DAC backlight port (plan M4, section 3.2 DAC/GPIO/EXTI row):
//! `DAC1_CH2` on PA5 by PAC register writes.
//!
//! The retained driver enables only channel 2 (`dac_init` in
//! `NANOVNA_STM32_F303/dac_v1.c:23-26`, `DAC->CR |= DAC_CR_EN2`)
//! and writes the holding register directly
//! (`dac_setvalue_ch2`, DHR12R2 at DAC +0x14). `vna-hal::Dac`
//! requires the low twelve bits, so the mask is applied here.
//! This was an `embassy_stm32::dac::DacChannel` in the first M4
//! link; the PAC transliteration below is the same register
//! sequence (APB1 DAC clock, PA5 analog, CR EN2, DHR12R2) for
//! 240 B less linked flash (138,368 -> 138,128) than the Embassy DAC
//! (measured in the M4 shrink lane, board README P3 table).
//!
//! Ownership: `main` never hands DAC1 or PA5 to any other driver
//! (the transport slice uses USB/USART pins only), so the first
//! write claims both once for the life of the port. That keeps
//! this port constructible where the stub was, inside
//! `vna_app::boot` wiring, without threading `Peripherals`
//! through the L5-owned transport setup.
use vna_hal as hal;
use hal::GpioPin as _;

fn rd(address: usize) -> u32 {
    unsafe { core::ptr::read_volatile(address as *const u32) }
}
fn wr(address: usize, value: u32) {
    unsafe { core::ptr::write_volatile(address as *mut u32, value) }
}

// DAC1 0x4000_7400 (CR +0x00, DHR12R2 +0x14), RCC APB1ENR
// 0x4002_101C DAC1EN bit 29 (RM0316).
const DAC_CR: usize = 0x4000_7400;
const DAC_DHR12R2: usize = 0x4000_7414;
const RCC_APB1ENR: usize = 0x4002_101C;
const CR_EN2: u32 = 1 << 16;

#[derive(Clone, Copy)]
pub enum DacChannel {
    Two,
}

pub struct DacPort {
    ready: bool,
}

impl DacPort {
    pub fn new() -> Self {
        Self { ready: false }
    }

    fn init(&mut self) {
        if self.ready {
            return;
        }
        self.ready = true;
        wr(RCC_APB1ENR, rd(RCC_APB1ENR) | (1 << 29)); // DAC1EN
        // PA5 is DAC1_OUT2: analog mode disconnects the output
        // buffer from the pad (retained static pin mode).
        crate::gpio::Pin(5).configure(hal::PinMode::Analog);
        wr(DAC_CR, rd(DAC_CR) | CR_EN2);
    }
}

impl Default for DacPort {
    fn default() -> Self {
        Self::new()
    }
}

impl hal::Dac for DacPort {
    type Channel = DacChannel;
    #[inline(never)] // harness-callable, like retained vna_dac
    fn write(&mut self, _channel: DacChannel, code: u16) {
        self.init();
        wr(DAC_DHR12R2, (code & 0xFFF) as u32);
    }
}
