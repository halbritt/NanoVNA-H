//! P3 stub board implementations (W1 lane).
//!
//! Every `vna-hal` trait gets a production-shaped implementation so the
//! P3 release link keeps the real `vna-app` call paths live (plan M0 P3).
//! Bodies are return-default stubs, except the M1 platform types
//! (clock, flash, RTC, system) and the M4 panel/analog types
//! (GPIO, SPI1, ADC, DAC, EXTI) re-exported from their real modules.
//! Each remaining stub names the lane that replaces it with the real
//! driver; the README P3 arithmetic table carries the byte allowance for
//! that replacement.  Nothing here has run on hardware.
use vna_hal as hal;

/// Board clock: the real M1 TIM2 port (src/clock.rs).
pub use crate::clock::BoardClock;

/// GPIO pin: the real M4 PAC port (src/gpio.rs).
pub use crate::gpio::Pin;

/// I2C1: the real M3 custom port over `pac::I2C1` (src/i2c.rs).
pub use crate::i2c::I2c1Port as I2cPort;

/// SPI1: the real M4 polled PAC `Spi1Dma` (src/spi.rs).
pub use crate::spi::Spi1Dma as Spi;

/// Flash: the real M1 PAC port (src/flash.rs).
pub use crate::flash::FlashPort;

/// RTC: the real M1 PAC port (src/rtc.rs).
pub use crate::rtc::RtcPort;

/// ADC: the real M4 PAC ADC1/ADC2 port (src/adc.rs).
pub use crate::adc::{AdcChannel, Analog};

/// DAC: the real M4 PAC DAC port (src/dac.rs).
pub use crate::dac::{DacChannel, DacPort};

/// Inputs: the real M4 PAC EXTI timestamp ring (src/exti.rs).
pub use crate::exti::{Input, Inputs};

/// System: the real M1 port incl. DFU quiesce/jump (src/system.rs).
pub use crate::system::System;

/// CDC: the real M2 TIM7 Embassy USB pump rings (src/usb.rs).
pub use crate::usb::Usb;

/// USART1: the real M2 PAC-IRQ foreground rings (src/usart.rs).
pub use crate::usart::Serial;

/// Audio: the real M3 I2S2+DMA port, gate and dump capture
/// (src/audio.rs). The DSP accumulator and gate are the production
/// types, as in the retained board
/// (`rust/boards/nanovna-h/audio.rs:5,14,30`).
pub use crate::audio::BoardAudio;

/// The board HAL wiring for the P3 slice: real `vna-app::boot`/`step`
/// call shapes over the stubs above.
pub struct TargetHal;
impl vna_app::Hal<{ vna_core::storage::H4_POINTS }> for TargetHal {
    type Board = vna_core::plot::H4;
    type Pin = Pin;
    type Spi = Spi;
    type I2c = I2cPort;
    type Flash = FlashPort;
    type Rtc = RtcPort;
    type Adc = Analog;
    type Dac = DacPort;
    const BACKLIGHT_CHANNEL: DacChannel = DacChannel::Two;
    type System = System;
    type Inputs = Inputs;
    fn input_request(input: Input) -> u8 {
        // Retained mapping (nanovna-h/instrument.rs:54): touch gets
        // its own op, every lever/push edge requests lever service.
        match input {
            Input::Touch => vna_core::app::op::TOUCH,
            _ => vna_core::app::op::LEVER,
        }
    }
    fn buttons(_inputs: &Inputs) -> u8 {
        // Retained mapping (nanovna-h/instrument.rs:60): PA1 is
        // DOWN, PA2 PUSH, PA3 UP, read live from GPIOA IDR.
        use vna_core::ui::input::button;
        let mut bits = 0;
        for &(pin, flag) in [(1, button::DOWN), (2, button::PUSH), (3, button::UP)].iter() {
            if crate::gpio::pad_is_high(crate::gpio::GPIOA, pin) {
                bits |= flag;
            }
        }
        bits
    }
    fn start_touch_timer(_adc: &mut Analog) {
        crate::adc::start_touch_timer();
    }
    fn touch_channel(axis: vna_core::ui::TouchAxis) -> AdcChannel {
        match axis {
            vna_core::ui::TouchAxis::X => AdcChannel::TouchX,
            vna_core::ui::TouchAxis::Y => AdcChannel::TouchY,
        }
    }
    type Clock = BoardClock;
    type Audio = BoardAudio;
    /// Retained H4 timing hooks (nanovna-h/instrument.rs:91-96):
    /// init timing before codec setup, working timing after it.
    fn initial_i2c(i2c: &mut Self::I2c) {
        i2c.use_initial_timing();
    }
    fn working_i2c(i2c: &mut Self::I2c) {
        i2c.use_working_timing();
    }
}
