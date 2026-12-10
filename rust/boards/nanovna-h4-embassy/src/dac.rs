//! DAC backlight port (plan M4, section 3.2 DAC/GPIO/EXTI row):
//! `DAC1_CH2` on PA5 through `embassy_stm32::dac::DacChannel` in
//! blocking mode.
//!
//! The retained driver enables only channel 2 (`dac_init` in
//! `NANOVNA_STM32_F303/dac_v1.c:23-26`, `DAC->CR |= DAC_CR_EN2`)
//! and writes the holding register directly
//! (`dac_setvalue_ch2`, DHR12R2 at DAC +0x14). `vna-hal::Dac`
//! requires the low twelve bits, so the mask is applied here even
//! though the Embassy `Value::Bit12Right` write also truncates.
//!
//! Ownership: `main` never hands DAC1 or PA5 to any other driver
//! (the transport slice uses USB/USART pins only), so the first
//! write steals both peripherals once and keeps the channel for
//! the life of the port. That keeps this port constructible where
//! the stub was, inside `vna_app::boot` wiring, without threading
//! `Peripherals` through the L5-owned transport setup.
use vna_hal as hal;

#[derive(Clone, Copy)]
pub enum DacChannel {
    Two,
}

pub struct DacPort {
    channel: Option<embassy_stm32::dac::DacChannel<'static, embassy_stm32::mode::Blocking>>,
}

impl DacPort {
    pub fn new() -> Self {
        Self { channel: None }
    }

    fn channel(
        &mut self,
    ) -> &mut embassy_stm32::dac::DacChannel<'static, embassy_stm32::mode::Blocking> {
        self.channel.get_or_insert_with(|| {
            // Sole owner per the module note: nothing else in this
            // board crate constructs DAC1 or PA5 handles.
            let dac1 = unsafe { embassy_stm32::peripherals::DAC1::steal() };
            let pa5 = unsafe { embassy_stm32::peripherals::PA5::steal() };
            embassy_stm32::dac::DacChannel::new_blocking(dac1, pa5)
        })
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
        self.channel()
            .set(embassy_stm32::dac::Value::Bit12Right(code & 0xFFF));
    }
}
