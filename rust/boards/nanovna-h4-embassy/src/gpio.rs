//! PAC GPIO pins (plan M4, section 3.2 DAC/GPIO/EXTI row).
//!
//! Transliterated from the retained glue `vna_gpio_mode` /
//! `vna_gpio_set` / `vna_gpio_get` (`rust/backend/board_glue.c:269-289`)
//! over `NANOVNA_STM32_F303/gpio_v2.c` `palSetPadMode`, with the static
//! pin modes from `NANOVNA_STM32_F303/board.h` (VAL_GPIOA/B_*). The
//! retained pin-id encoding is kept: ids 0..16 are GPIOA, 16..32
//! GPIOB (`board_glue.c:270`), matching `rust/boards/retained::
//! peripherals::Pins` (XP=PA6, YP=PA7, XN=PB0, YN=PB1, LCD_RST=PA15).
use vna_hal as hal;

fn rd(address: usize) -> u32 {
    unsafe { core::ptr::read_volatile(address as *const u32) }
}
fn wr(address: usize, value: u32) {
    unsafe { core::ptr::write_volatile(address as *mut u32, value) }
}

pub(crate) const GPIOA: usize = 0x4800_0000;
pub(crate) const GPIOB: usize = 0x4800_0400;
const MODER: usize = 0x00;
const OTYPER: usize = 0x04;
const OSPEEDR: usize = 0x08;
const PUPDR: usize = 0x0C;
const IDR: usize = 0x10;
const BSRR: usize = 0x18;
const AFRL: usize = 0x20;
const AFRH: usize = 0x24;
const RCC_AHBENR: usize = 0x4002_1014;
const AHBENR_IOPAEN: u32 = 1 << 17;
const AHBENR_IOPBEN: u32 = 1 << 18;

/// Enable the GPIOA/GPIOB clocks. The retained `initPal` enables the
/// whole GPIO mask once (`gpio_v2.c` `rccEnableAHB`); here each user
/// enables its own port clock before touching registers, which is
/// idempotent.
pub(crate) fn enable_clock(port: usize) {
    let bit = if port == GPIOA { AHBENR_IOPAEN } else { AHBENR_IOPBEN };
    wr(RCC_AHBENR, rd(RCC_AHBENR) | bit);
}

pub(crate) fn set_pad(port: usize, pin: u8, high: bool) {
    // BSRR set in the low half, reset in the high half (vna_gpio_set).
    wr(port + BSRR, 1u32 << (pin + if high { 0 } else { 16 }));
}

pub(crate) fn pad_is_high(port: usize, pin: u8) -> bool {
    rd(port + IDR) & (1u32 << pin) != 0
}

/// One pin's MODER/PUPDR/OTYPER fields, with the AFR-before-MODER
/// ordering for alternate mode from `palSetPadMode` (gpio_v2.c).
fn set_mode(port: usize, pin: u8, moder: u32, pupdr: u32, af: Option<u32>, speed2: u32) {
    let m2 = 3u32 << (pin * 2);
    wr(port + OTYPER, rd(port + OTYPER) & !(1u32 << pin)); // push-pull
    wr(port + OSPEEDR, (rd(port + OSPEEDR) & !m2) | (speed2 << (pin * 2)));
    wr(port + PUPDR, (rd(port + PUPDR) & !m2) | (pupdr << (pin * 2)));
    if let Some(af) = af {
        let reg = if pin < 8 { port + AFRL } else { port + AFRH };
        let shift = (pin & 7) * 4;
        wr(reg, (rd(reg) & !(0xFu32 << shift)) | (af << shift));
    }
    wr(port + MODER, (rd(port + MODER) & !m2) | (moder << (pin * 2)));
}

/// SPI1 bus pins at their `board.h` static modes: PB3/PB4/PB5
/// alternate 5, PB6 LCD_CS, PB7 LCD_CD and PB11 SD_CS outputs, all
/// 100 MHz speed (field 3) with pull-ups and ODR high so both chip
/// selects start deasserted (VAL_GPIOB_* in board.h:250-341).
pub(crate) fn init_spi_bus_pins() {
    enable_clock(GPIOB);
    for &pin in [3u8, 4, 5].iter() {
        set_pad(GPIOB, pin, true);
        set_mode(GPIOB, pin, 2, 1, Some(5), 3);
    }
    for &pin in [6u8, 7, 11].iter() {
        set_pad(GPIOB, pin, true);
        set_mode(GPIOB, pin, 1, 1, Some(0), 3);
    }
}

/// A board GPIO pin identified by the retained id encoding
/// (GPIOA pin n is `n`, GPIOB pin n is `16 + n`).
pub struct Pin(pub u8);

impl Pin {
    pub const LCD_RESET: Pin = Pin(15); // PA15 (board.h GPIOA_LCD_RESET)
    pub const TOUCH_XP: Pin = Pin(6); // PA6
    pub const TOUCH_YP: Pin = Pin(7); // PA7
    pub const TOUCH_XN: Pin = Pin(16); // PB0
    pub const TOUCH_YN: Pin = Pin(17); // PB1

    fn port_pin(&self) -> (usize, u8) {
        if self.0 >= 16 {
            (GPIOB, self.0 & 15)
        } else {
            (GPIOA, self.0 & 15)
        }
    }
}

impl hal::GpioPin for Pin {
    fn configure(&mut self, mode: hal::PinMode) {
        // The retained modes[] table (board_glue.c:272-273): analog,
        // input, input pull-up, input pull-down, output push-pull.
        // Output levels are preset through BSRR before the mode
        // switch, exactly as vna_gpio_mode does for modes 4 and 5.
        let (port, pin) = self.port_pin();
        enable_clock(port);
        let (moder, pupdr) = match mode {
            hal::PinMode::Analog => (3, 0),
            hal::PinMode::Input => (0, 0),
            hal::PinMode::InputPullUp => (0, 1),
            hal::PinMode::InputPullDown => (0, 2),
            hal::PinMode::OutputLow => {
                set_pad(port, pin, false);
                (1, 0)
            }
            hal::PinMode::OutputHigh => {
                set_pad(port, pin, true);
                (1, 0)
            }
        };
        set_mode(port, pin, moder, pupdr, None, 0);
    }
    fn set_high(&mut self, high: bool) {
        let (port, pin) = self.port_pin();
        set_pad(port, pin, high);
    }
    fn is_high(&self) -> bool {
        let (port, pin) = self.port_pin();
        pad_is_high(port, pin)
    }
}
